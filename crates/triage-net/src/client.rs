//! HTTP 客户端封装。
//!
//! 把「限流 → 缓存 → 请求 → 失败分类」串成一条路径，数据源只需要
//! 关心自己拿到的是 JSON 还是 HTML。失败分类很重要：网络故障、被限流、
//! 内容不存在这三种情况的后续处理完全不同，混成一个错误会让上层没法
//! 决定该重试还是该放弃。

use std::time::Duration;

use serde::de::DeserializeOwned;

use crate::{
    cache::{Cache, CacheKey},
    throttle::{InflightLimiter, InflightPermit, Permit, SiteLimiter},
};

/// 一次取数的结果。
#[derive(Debug)]
pub enum FetchOutcome<T> {
    /// 成功拿到并解析
    Ok(T),
    /// 缓存命中，未发起请求
    FromCache(String),
    /// 目标站点说「你太频繁了」
    RateLimited { retry_after: Option<Duration> },
    /// 内容不存在（404 之类），不是错误，是「这个来源没有这条数据」
    NotFound,
    /// 其他失败
    Failed(String),
}

/// 请求失败的类型，用于决定上层要不要继续尝试别的来源。
#[derive(Debug, thiserror::Error)]
pub enum FetchError {
    #[error("网络请求失败：{0}")]
    Transport(String),

    #[error("响应状态码 {status}")]
    Status { status: u16 },

    #[error("响应内容无法解析：{0}")]
    Decode(String),
}

/// 单个响应的体积上限。
///
/// `timeout` 只限制时间不限制体积：20 秒内以 10 MB/s 灌进来就是 200 MB，
/// 而这只是一个查模组元数据的工具。超限直接判失败，不解析也不缓存。
const MAX_BODY_BYTES: u64 = 4 * 1024 * 1024;

/// 判断一段响应内容是不是「拦截页」而不是真数据。
///
/// 只做保守的特征嗅探：宁可漏判（照常缓存），也不要把正常内容误判成拦截页
/// 而永远不缓存——那样每次都要重新联网，损失更直接。
fn looks_like_block_page(body: &str) -> bool {
    // 正常响应动辄几 KB 的 JSON，拦截页通常很短
    if body.len() > 64 * 1024 {
        return false;
    }

    let lower = body.to_lowercase();
    const MARKERS: &[&str] = &[
        "cf-challenge",
        "just a moment",
        "checking your browser",
        "enable javascript and cookies",
        "安全验证",
        "验证码",
        "访问过于频繁",
        "access denied",
        "attention required",
        // MC百科的「软限流」：HTTP 200 + 页面结构完整，只把结果区换成
        // 「搜索太频繁，请稍后再试」。它不含上面任何一条标记（站点写的是
        // 「搜索太频繁」而不是「访问过于频繁」），所以必须单列。
        //
        // 不这样做的后果是实测过的：一份「太频繁」页会被当成「站点没有结果」
        // 缓存 7 天，于是 `Canary` 明明在 MC百科 上有条目，却七天里稳定显示
        // 「未找到」——用户看到的就是「我明明能在浏览器搜到」。
        //
        // 判定依据与 `triage_sources::mcmod::looks_like_too_frequent` 保持一致；
        // 两个 crate 之间没有依赖方向，故各自维护同一份文案。
        "搜索太频繁",
        "搜索过于频繁",
    ];

    MARKERS.iter().any(|m| lower.contains(m))
}

fn is_mcmod_soft_limit(site: &str, body: &str) -> bool {
    site == "mcmod" && (body.contains("搜索太频繁") || body.contains("搜索过于频繁"))
}

/// HTTP 客户端。
///
/// `Clone` 是必需的能力而不是便利：扫描时要并发查多个模组，每个并发任务
/// 需要一份客户端。如果克隆复制出独立的限流器与缓存，「按站点限流」和
/// 「已查过的不再查」两条约束会同时失效，并发会被放大成
/// 「任务数 × 站点上限」，几百个模组能把对方站点打挂。
///
/// 因此内部所有可变状态都通过 `Arc` 共享，克隆只增加引用计数。
///
/// **`Clone` 不等于「可以随便 new」**：`reqwest::Client` 内部持有一个连接池，
/// 每 `new` 一次就是一个全新的池。上层（`AppState`）只应构造一次并长期持有，
/// 否则连接池永远建立不起来——每次扫描都重新握手 TLS，
/// 而 TLS 握手恰好是这个工具里最贵的单次开销。
#[derive(Clone)]
pub struct HttpClient {
    inner: reqwest::Client,
    limiter: SiteLimiter,
    cache: Cache,
    /// 全局在途上限。与 `limiter` 是**两层**：这一层保护本机，那一层保护站点。
    ///
    /// 与 `limiter` 一起被 `Arc` 共享（`InflightLimiter` 内部就是 `Arc`），
    /// 所以克隆出去的所有任务共用同一份额度。
    inflight: InflightLimiter,
}

/// 连接池里每个站点保留的空闲连接数。
///
/// 为什么不是 reqwest 的默认值 `usize::MAX`：默认值意味着「有多少并发就留多少
/// 空闲连接」，听起来无害，实际是**没有上限**——本项目会同时访问四个站点，
/// 扫描几百个模组时瞬时并发能到几十，那些连接用完不会被回收，
/// 一直挂在池里占着 socket 与内存，直到进程退出。
///
/// 6 的依据：单站点并发上限是 3（`ThrottleConfig::DEFAULT_CONCURRENCY`），
/// 留 6 个空闲位足够吸收「3 个在跑 + 3 个刚跑完还没被复用」的正常抖动，
/// 又不会让池无限增长。真正的并发上限由 `SiteLimiter` 决定，这里只负责
/// **不浪费**。
const POOL_MAX_IDLE_PER_HOST: usize = 6;

/// 空闲连接保留时长。
///
/// 90 秒：一次扫描里对同一个站点的请求是连续发生的（同一批模组），
/// 间隔远小于 90 秒，连接能稳定复用；而扫描结束后用户可能十几分钟才点下一次，
/// 那时连接早该释放——留太久只是占着对端服务的连接数。
const POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(90);

/// TCP 层保活间隔。
///
/// 60 秒：网页抓取类站点（MC百科、CurseForge）响应可能很慢，
/// 中间链路（尤其是代理）会静默掐掉长时间无数据的连接。
/// 有保活包就能把这种「假死」变成一个可判定的错误，而不是干等到超时。
const TCP_KEEPALIVE: Duration = Duration::from_mins(1);

impl HttpClient {
    pub fn new(limiter: SiteLimiter, cache: Cache) -> Result<Self, FetchError> {
        let inner = reqwest::Client::builder()
            .user_agent(user_agent())
            .timeout(Duration::from_secs(20))
            .connect_timeout(Duration::from_secs(8))
            // ── 连接池：这几个参数必须显式写 ──
            //
            // reqwest 的默认值对「一次性的脚本」是合理的，对「长时间运行、
            // 反复扫描同一个站点的桌面程序」不合适：默认空闲连接无上限、
            // 保活靠系统默认（Windows 上通常是 2 小时，等于没有）。
            .pool_max_idle_per_host(POOL_MAX_IDLE_PER_HOST)
            .pool_idle_timeout(POOL_IDLE_TIMEOUT)
            .tcp_keepalive(TCP_KEEPALIVE)
            // `gzip` 在 Cargo.toml 里已经开启（否则这个调用会编译失败），
            // 但**特性开着不等于真的会发 `Accept-Encoding`**——必须显式调用。
            // 写在这里的另一个目的是让「本项目会解 gzip」这件事在代码里可查：
            // 光看 Cargo.toml 的人不会知道它有没有被用上。
            .gzip(true)
            .build()
            .map_err(|e| FetchError::Transport(e.to_string()))?;

        Ok(Self {
            inner,
            limiter,
            cache,
            inflight: InflightLimiter::with_default(),
        })
    }

    /// 换一个在途上限。**只在构造阶段用**，运行期改它没有意义
    /// （克隆出去的任务各自持有旧的 `Arc`，改了也影响不到它们）。
    #[must_use = "构造器风格的方法，丢掉返回值等于什么都没做"]
    pub fn with_inflight(mut self, inflight: InflightLimiter) -> Self {
        self.inflight = inflight;
        self
    }

    /// 全局在途限流器。取消扫描时用它 `close()`。
    pub fn inflight(&self) -> &InflightLimiter {
        &self.inflight
    }

    /// 在下一轮扫描开始前更新空闲来源的并发上限。
    pub fn set_site_concurrency_if_idle(&self, site: &str, concurrency: usize) -> bool {
        self.limiter.set_concurrency_if_idle(site, concurrency)
    }

    pub fn cache(&self) -> &Cache {
        &self.cache
    }

    /// 更新所有客户端克隆的共享缓存有效期，保留连接池、限流器与清除代次。
    #[must_use = "返回的客户端与原实例共享已更新的缓存有效期"]
    pub fn with_cache_ttl(&self, ttl: Duration) -> Self {
        Self {
            cache: self.cache.with_ttl(ttl),
            ..self.clone()
        }
    }

    fn transport_failure(
        &self,
        site: &str,
        permit: &InflightPermit,
        error: &reqwest::Error,
    ) -> FetchError {
        if !permit.is_cancelled() && !error.is_builder() {
            // 站点采用最大截止时间，与扫描层重试等待并行，不叠加整段延迟。
            self.limiter.defer(site, Duration::from_secs(1));
        }
        FetchError::Transport(error.to_string())
    }

    async fn acquire_request(&self, site: &str) -> Option<(Permit, InflightPermit)> {
        let ticket = self.inflight.ticket();
        let site_permit = tokio::select! {
            biased;
            () = ticket.cancelled() => return None,
            permit = self.limiter.acquire_slot(site) => permit,
        };
        loop {
            let inflight = tokio::select! {
                biased;
                () = ticket.cancelled() => return None,
                permit = ticket.acquire() => permit?,
            };
            if ticket.is_closed() {
                return None;
            }
            let wait = site_permit.wait_to_start();
            if wait.is_zero() {
                return Some((site_permit, inflight));
            }
            // 站点间隔等待期间归还全局额度，其他站点可以继续。
            drop(inflight);
            tokio::select! {
                biased;
                () = ticket.cancelled() => return None,
                () = tokio::time::sleep(wait) => {},
            }
        }
    }

    /// 取一个 JSON 并反序列化。
    ///
    /// `site` 是限流的分组键，通常就是来源名。`url` 是完整地址。
    ///
    /// **缓存命中统一归一成 `Ok`**：调用方关心的是「拿到数据了吗」，
    /// 不关心数据来自网络还是缓存。之前这里把 `FromCache` 改写成 `Ok`
    /// 却让 `get_text` 保留 `FromCache`，两套语义并存导致各来源出现了
    /// 四条互相矛盾的死分支（其中一处甚至在 `FromCache` 里再调一次自己）。
    pub async fn get_json<T: DeserializeOwned>(
        &self,
        site: &str,
        provider: &str,
        url: &str,
    ) -> Result<FetchOutcome<T>, FetchError> {
        self.get_json_versioned(site, provider, url, "").await
    }

    /// 取 JSON，并把 `version` 纳入缓存键。
    ///
    /// 与 [`Self::get_text_versioned`] 同一套语义：换版本 → 换键 → 立刻重查。
    /// 数据源查「某个具体版本的模组」时应当用这个。
    pub async fn get_json_versioned<T: DeserializeOwned>(
        &self,
        site: &str,
        provider: &str,
        url: &str,
        version: &str,
    ) -> Result<FetchOutcome<T>, FetchError> {
        let body = match self
            .get_text_versioned(site, provider, url, version)
            .await?
        {
            FetchOutcome::Ok(text) | FetchOutcome::FromCache(text) => text,
            FetchOutcome::RateLimited { retry_after } => {
                return Ok(FetchOutcome::RateLimited { retry_after });
            }
            FetchOutcome::NotFound => return Ok(FetchOutcome::NotFound),
            FetchOutcome::Failed(msg) => return Ok(FetchOutcome::Failed(msg)),
        };

        match serde_json::from_str(&body) {
            Ok(v) => Ok(FetchOutcome::Ok(v)),
            Err(e) => Err(FetchError::Decode(e.to_string())),
        }
    }

    /// 取文本。走完整的限流与缓存流程。
    ///
    /// 不带版本维度：适用于「与模组版本无关」的查询（搜索页、文件名降级）。
    pub async fn get_text(
        &self,
        site: &str,
        provider: &str,
        url: &str,
    ) -> Result<FetchOutcome<String>, FetchError> {
        self.get_text_versioned(site, provider, url, "").await
    }

    /// 取文本，并把 `version` 纳入缓存键。
    ///
    /// ⚠ **数据源应当优先用这个而不是 [`Self::get_text`]**：
    /// 模组换版本后，它的服务端归属结论可能变（作者改了 `side`、
    /// 站上条目被重新编辑）。只靠 TTL（3 天）的话，换了版本还要再等
    /// 最多三天才更新；把版本放进缓存键，**换版本即换键，立刻重新查**。
    ///
    /// 传空串等价于不带版本维度，行为与 `get_text` 完全一致。
    pub async fn get_text_versioned(
        &self,
        site: &str,
        provider: &str,
        url: &str,
        version: &str,
    ) -> Result<FetchOutcome<String>, FetchError> {
        let generation = self.cache.generation().await;
        let key = CacheKey::with_version(provider, url, version);
        if let Some(hit) = self.cache.get(&key).await
            && !is_mcmod_soft_limit(site, &hit)
        {
            return Ok(FetchOutcome::FromCache(hit));
        }

        let Some((_permit, inflight)) = self.acquire_request(site).await else {
            return Ok(FetchOutcome::Failed("本次扫描已取消，请求未发出".into()));
        };

        // 必须是 `mut`：下面用 `chunk()` 流式读取，它要可变借用
        let mut response = self
            .inner
            .get(url)
            .header("Accept", "application/json, text/html;q=0.9, */*;q=0.8")
            .send()
            .await
            .map_err(|error| self.transport_failure(site, &inflight, &error))?;

        let status = response.status();

        if status == reqwest::StatusCode::NOT_FOUND {
            return Ok(FetchOutcome::NotFound);
        }

        if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            // 优先读 Retry-After，没有就给一个保守的默认值
            let retry_after = response
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.trim().parse::<u64>().ok())
                .map(Duration::from_secs)
                .or(Some(Duration::from_secs(5)));
            if let Some(delay) = retry_after {
                self.limiter.defer(site, delay);
            }
            return Ok(FetchOutcome::RateLimited { retry_after });
        }

        if !status.is_success() {
            return Err(FetchError::Status {
                status: status.as_u16(),
            });
        }

        // 流式读取并**边读边限长**。
        //
        // 之前这里是 `response.text()` 读完再比较长度——那时内存已经吃满了，
        // 上限等于没防住。`timeout` 只限时间不限体积：20 秒内以 10 MB/s 灌进来
        // 就是 200 MB，而这份 body 之后还会再进缓存（内存 + 磁盘各一份）。
        //
        // 先看 Content-Length 快速拒绝，再逐块累加兜住「没声明长度」的情况。
        if let Some(len) = response.content_length()
            && len > MAX_BODY_BYTES
        {
            return Err(FetchError::Decode(format!(
                "响应体过大（声明 {len} 字节，上限 {MAX_BODY_BYTES}）"
            )));
        }

        let mut body_bytes: Vec<u8> = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|error| self.transport_failure(site, &inflight, &error))?
        {
            if body_bytes.len() as u64 + chunk.len() as u64 > MAX_BODY_BYTES {
                return Err(FetchError::Decode(format!(
                    "响应体超过 {MAX_BODY_BYTES} 字节上限，已中止读取"
                )));
            }
            body_bytes.extend_from_slice(&chunk);
        }

        // 编码由 reqwest 的 `charset` 特性处理过；这里再兜一次非 UTF-8，
        // 免得老站点返回 GBK 时整份内容被丢弃
        let body = match String::from_utf8(body_bytes) {
            Ok(text) => text,
            Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
        };

        // 只缓存成功结果，避免把临时故障固化下来。
        //
        // 但「HTTP 200」不等于「拿到了数据」：反爬站点会返回 200 + 验证码页，
        // 部分 CDN 会返回 200 + 一段错误提示 HTML。这类内容一旦进缓存，
        // 在 TTL 到期前（默认 7 天）同一个查询词永远命中同一份废页，
        // 用户过完验证码、换网络、开代理都无效，而且界面上只会看到
        // 「遇到安全验证」反复出现——看起来像站点坏了，其实是缓存把
        // 一次临时拦截固化成了七天的结论。
        let soft_limited = is_mcmod_soft_limit(site, &body);
        if soft_limited {
            self.limiter.defer(site, Duration::from_millis(1500));
        }
        if !soft_limited && !looks_like_block_page(&body) {
            self.cache
                .put_if_current(key, body.clone(), generation)
                .await;
        }

        Ok(FetchOutcome::Ok(body))
    }
}

/// 统一的 User-Agent。
///
/// 带上项目标识是礼貌做法，也让对方在需要封禁时能识别而不是无差别封 IP。
/// **不要写一个空的 `https://github.com/`**：那等于告诉运维方「去 GitHub 首页
/// 找我」，对方拿到这条 UA 什么也做不了，礼貌就变成了敷衍。
fn user_agent() -> String {
    format!("modtriage/{}", env!("CARGO_PKG_VERSION"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 百科软限流识别限定站点和文案() {
        assert!(is_mcmod_soft_limit("mcmod", "搜索太频繁，请稍后再试"));
        assert!(is_mcmod_soft_limit("mcmod", "搜索过于频繁"));
        assert!(!is_mcmod_soft_limit("mcmod", "没有找到结果"));
        assert!(!is_mcmod_soft_limit("minekuai", "搜索太频繁"));
    }

    fn 测试客户端(concurrency: usize, interval: Duration, inflight: usize) -> HttpClient {
        let limiter = SiteLimiter::new(crate::throttle::ThrottleConfig {
            concurrency,
            min_interval: interval,
        });
        HttpClient::new(limiter, Cache::with_default_ttl())
            .expect("测试客户端应能构造")
            .with_inflight(InflightLimiter::new(inflight))
    }

    #[tokio::test]
    async fn 同站点排队不占全局额度且其他站点可通行() {
        let client = 测试客户端(1, Duration::ZERO, 1);
        let held = client.limiter.acquire("慢站").await;
        let waiting = {
            let client = client.clone();
            tokio::spawn(async move { client.acquire_request("慢站").await })
        };
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert!(!waiting.is_finished());
        assert_eq!(client.inflight.available_permits(), 1);
        let fast = tokio::time::timeout(Duration::from_millis(300), client.acquire_request("快站"))
            .await
            .expect("其他站点不应被本站排队阻塞")
            .expect("未取消");
        drop(fast);
        drop(held);
        drop(waiting.await.expect("等待任务应正常结束"));
    }

    #[tokio::test]
    async fn 间隔等待不占全局额度() {
        let client = 测试客户端(2, Duration::from_millis(350), 1);
        drop(client.acquire_request("慢站").await.expect("首次许可"));
        let waiting = {
            let client = client.clone();
            tokio::spawn(async move { client.acquire_request("慢站").await })
        };
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert!(!waiting.is_finished());
        assert_eq!(client.inflight.available_permits(), 1);
        let fast = tokio::time::timeout(Duration::from_millis(200), client.acquire_request("快站"))
            .await
            .expect("其他站点不应被间隔等待阻塞")
            .expect("未取消");
        drop(fast);
        drop(waiting.await.expect("等待任务应正常结束"));
    }

    #[tokio::test]
    async fn 取消及重建后旧的排队请求不会发出() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("监听本机端口");
        listener.set_nonblocking(true).expect("设置非阻塞");
        let url = format!("http://{}/", listener.local_addr().expect("读取监听地址"));
        let client = 测试客户端(1, Duration::ZERO, 2);
        let held = client.limiter.acquire("慢站").await;
        let get = {
            let client = client.clone();
            let url = url.clone();
            tokio::spawn(async move { client.get_text("慢站", "测试", &url).await })
        };
        let second_get = {
            let client = client.clone();
            tokio::spawn(async move { client.get_text("慢站", "测试", &url).await })
        };
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert!(
            !get.is_finished() && !second_get.is_finished(),
            "请求应正在等待站点额度"
        );
        client.inflight.close();
        assert!(client.inflight.rebuild_if_closed());
        for task in [get, second_get] {
            let outcome = tokio::time::timeout(Duration::from_millis(300), task)
                .await
                .expect("取消应唤醒等待者")
                .expect("任务正常结束")
                .expect("不应发生网络错误");
            assert!(
                matches!(outcome, FetchOutcome::Failed(_)),
                "取消后的请求必须失败"
            );
        }
        drop(held);
        assert!(
            matches!(listener.accept(), Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock),
            "旧请求不得建立连接"
        );
        assert!(
            client.acquire_request("新站").await.is_some(),
            "重建后新请求可获取许可"
        );
    }

    #[tokio::test]
    async fn 传输失败延后本站但不影响其他站点() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        drop(listener);
        let mut client = 测试客户端(2, Duration::ZERO, 2);
        client.inner = reqwest::Client::builder().no_proxy().build().unwrap();
        let outcome = client
            .get_text("失败站点", "测试", &format!("http://{address}/"))
            .await;
        assert!(matches!(outcome, Err(FetchError::Transport(_))));
        let deferred = client.limiter.acquire_slot("失败站点").await;
        assert!(deferred.wait_to_start() > Duration::from_millis(500));
        let unaffected = client.limiter.acquire_slot("其他站点").await;
        assert!(unaffected.wait_to_start().is_zero());
    }

    #[tokio::test]
    async fn 取消后重建也不因旧传输错误退避() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        drop(listener);
        let client = 测试客户端(2, Duration::ZERO, 2);
        let (_, permit) = client.acquire_request("取消站点").await.unwrap();
        client.inflight.close();
        assert!(client.inflight.rebuild_if_closed());
        let error = reqwest::Client::builder()
            .no_proxy()
            .build()
            .unwrap()
            .get(format!("http://{address}/"))
            .send()
            .await
            .unwrap_err();
        assert!(matches!(
            client.transport_failure("取消站点", &permit, &error),
            FetchError::Transport(_)
        ));
        assert!(
            client
                .limiter
                .acquire_slot("取消站点")
                .await
                .wait_to_start()
                .is_zero()
        );
    }

    #[tokio::test]
    async fn 在途网络响应不会在清除后回填() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let (started, started_rx) = tokio::sync::oneshot::channel();
        let (release, release_rx) = std::sync::mpsc::channel();
        let server = tokio::task::spawn_blocking(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut request = [0; 4096];
            assert!(stream.read(&mut request).unwrap() > 0);
            started.send(()).unwrap();
            release_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nold")
                .unwrap();
        });
        let mut client = 测试客户端(2, Duration::ZERO, 2);
        client.inner = reqwest::Client::builder().no_proxy().build().unwrap();
        let request = {
            let client = client.clone();
            let url = url.clone();
            tokio::spawn(async move { client.get_text("测试", "测试", &url).await })
        };
        tokio::time::timeout(Duration::from_secs(5), started_rx)
            .await
            .unwrap()
            .unwrap();
        client.cache.clear().await;
        release.send(()).unwrap();
        assert!(matches!(
            request.await.unwrap().unwrap(),
            FetchOutcome::Ok(_)
        ));
        assert!(client.cache.is_empty().await);
        assert!(
            client
                .cache
                .get(&CacheKey::new("测试", &url))
                .await
                .is_none()
        );
        server.await.unwrap();
    }

    #[test]
    fn ua_包含版本号() {
        let ua = user_agent();
        assert!(ua.starts_with("modtriage/"));
        assert!(ua.contains(env!("CARGO_PKG_VERSION")));
    }

    #[tokio::test]
    async fn 客户端可以构造() {
        let limiter = SiteLimiter::new(crate::throttle::ThrottleConfig::api());
        let cache = Cache::with_default_ttl();
        assert!(HttpClient::new(limiter, cache).is_ok());
    }

    /// ⚠ 事故回归：MC百科的软限流页是 **HTTP 200 + 结构完整**，
    /// 只把结果区换成「搜索太频繁，请稍后再试」。
    ///
    /// 旧实现不认识它，于是照常写进缓存（TTL 7 天）。后果是 `Canary`
    /// 明明在站上有条目，却连续七天稳定显示「未找到」——用户看到的
    /// 就是「我明明能在浏览器搜到」。
    ///
    /// 这条测试守的是「能不能进缓存」这个决策点，不是页面长什么样。
    #[test]
    fn 搜索太频繁的页面不得进缓存() {
        let throttled = r#"<div class="search-result">
            <p class="info">小贴士：搜索索引为周期性更新</p>
            <p class="warning">搜索太频繁，请稍后再试。</p></div>"#;
        assert!(
            looks_like_block_page(throttled),
            "必须判为拦截页，否则它会被缓存 7 天，把「可救的限流」固化成「未收录」"
        );
    }

    /// 对照组：正常的搜索结果页与真正的「无结果」页都必须照常缓存。
    ///
    /// 如果把它们也判成拦截页，就变成每次都要重新联网——损失同样实在。
    #[test]
    fn 正常结果页与真无结果页照常缓存() {
        let normal = r#"<div class="search-result-list">
            <div class="result-item">Canary</div></div>"#;
        let no_result = r#"<div class="search-empty">没有找到与「zzqq」有关的内容</div>"#;

        assert!(!looks_like_block_page(normal), "正常结果页必须可缓存");
        assert!(
            !looks_like_block_page(no_result),
            "真正的「没收录」是有效信息，必须可缓存，否则每次都白请求"
        );
    }
}
