//! HTTP 客户端封装。
//!
//! 把「限流 → 缓存 → 请求 → 失败分类」串成一条路径，数据源只需要
//! 关心自己拿到的是 JSON 还是 HTML。失败分类很重要：网络故障、被限流、
//! 内容不存在这三种情况的后续处理完全不同，混成一个错误会让上层没法
//! 决定该重试还是该放弃。

use std::{
    sync::Arc,
    time::{Duration, SystemTime},
};

use reqwest::{StatusCode, Url, header};
use serde::de::DeserializeOwned;
use tokio::time::Instant;

use crate::{
    cache::{Cache, CacheKey},
    destination::{DestinationPolicy, VerifiedDns},
    throttle::{InflightLimiter, InflightPermit, InflightTicket, Permit, SiteLimiter},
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

    #[error("连接目标已拒绝：{0}")]
    Destination(&'static str),
}

/// 统一展示站点退避，秒数向上取整，避免提示过早重试。
pub fn rate_limit_reason(retry_after: Option<Duration>) -> String {
    match retry_after {
        Some(delay) => {
            let seconds = delay
                .as_secs()
                .saturating_add(u64::from(delay.subsec_nanos() != 0));
            format!("站点限流，本轮停止查询；请至少等待 {seconds} 秒后重试")
        }
        None => "站点限流，本轮停止查询；请稍后重试".into(),
    }
}

#[derive(Debug)]
enum PendingRequest {
    Cancelled,
    Deadline,
}

enum ResponseOutcome {
    Received(reqwest::Response, InflightPermit, Permit),
    Unsent(PendingRequest),
}

const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
const REQUEST_QUEUE_BUDGET: Duration = Duration::from_secs(8);
const DEFAULT_RETRY_AFTER: Duration = Duration::from_secs(5);
const MAX_REDIRECTS: usize = 5;

fn parse_retry_after(value: &str, now: SystemTime) -> Option<Duration> {
    let value = value.trim();
    if !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Some(Duration::from_secs(value.parse().unwrap_or(u64::MAX)));
    }
    let deadline = httpdate::parse_http_date(value).ok()?;
    Some(deadline.duration_since(now).unwrap_or(Duration::ZERO))
}

/// 单个响应的体积上限。
///
/// `timeout` 只限制时间不限制体积：20 秒内以 10 MB/s 灌进来就是 200 MB，
/// 而这只是一个查模组元数据的工具。超限直接判失败，不解析也不缓存。
const MAX_BODY_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Clone, Copy)]
enum ResponseKind<'a> {
    Json,
    Text,
    /// 固定官方文件查询，不允许携凭据跳转，也不读写响应缓存。
    CurseForgeFingerprint(&'a header::HeaderValue),
}

fn json_cache_key(provider: &str, url: &str, version: &str) -> CacheKey {
    CacheKey::with_version(provider, format!("\0json-utf8-v1:{url}"), version)
}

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
    ];

    MARKERS.iter().any(|m| lower.contains(m)) || crate::looks_like_mcmod_soft_limit(body)
}

fn is_mcmod_soft_limit(site: &str, body: &str) -> bool {
    site == "mcmod" && crate::looks_like_mcmod_soft_limit(body)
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
    destination: DestinationPolicy,
    #[cfg(any(test, feature = "test-support"))]
    fingerprint_fixture_port: Option<u16>,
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
        Self::build(limiter, cache, DestinationPolicy::Sources)
    }

    /// 供正常本机协议夹具使用；普通构造器始终使用生产来源策略。
    #[cfg(any(test, feature = "test-support"))]
    pub fn new_loopback_fixture(limiter: SiteLimiter, cache: Cache) -> Result<Self, FetchError> {
        Self::build(limiter, cache, DestinationPolicy::LoopbackFixture)
    }

    /// 离线假服务只能监听本机；不修改普通构造器和生产端点。
    #[cfg(any(test, feature = "test-support"))]
    pub fn new_fingerprint_fixture(port: u16) -> Result<Self, FetchError> {
        let mut client = Self::new_loopback_fixture(
            SiteLimiter::new(crate::ThrottleConfig::api()),
            Cache::with_default_ttl(),
        )?;
        client.fingerprint_fixture_port = Some(port);
        Ok(client)
    }

    fn build(
        limiter: SiteLimiter,
        cache: Cache,
        destination: DestinationPolicy,
    ) -> Result<Self, FetchError> {
        let builder = reqwest::Client::builder()
            .user_agent(user_agent())
            .timeout(REQUEST_TIMEOUT)
            .connect_timeout(Duration::from_secs(8))
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .dns_resolver(Arc::new(VerifiedDns));
        #[cfg(any(test, feature = "test-support"))]
        let builder = if matches!(destination, DestinationPolicy::LoopbackFixture) {
            builder.no_proxy()
        } else {
            builder
        };
        let inner = builder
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
            destination,
            #[cfg(any(test, feature = "test-support"))]
            fingerprint_fixture_port: None,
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

    /// 返回与发送许可一致的站点并发配置，供上层调度限制等待中的来源任务。
    pub fn site_concurrency(&self, site: &str) -> usize {
        self.limiter.concurrency(site)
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
        FetchError::Transport(
            if error.is_timeout() {
                "连接或响应超时"
            } else if error.is_connect() {
                "无法连接受信来源，请检查网络或代理配置"
            } else {
                "未能完整接收来源响应"
            }
            .into(),
        )
    }

    #[cfg(test)]
    async fn acquire_request(
        &self,
        site: &str,
        ticket: &InflightTicket,
    ) -> Result<(Permit, InflightPermit), PendingRequest> {
        self.acquire_before(site, ticket, Instant::now() + REQUEST_QUEUE_BUDGET)
            .await
    }

    async fn acquire_before(
        &self,
        site: &str,
        ticket: &InflightTicket,
        deadline: Instant,
    ) -> Result<(Permit, InflightPermit), PendingRequest> {
        tokio::select! {
            biased;
            () = ticket.cancelled() => Err(PendingRequest::Cancelled),
            () = tokio::time::sleep_until(deadline) => Err(PendingRequest::Deadline),
            result = async {
                if self.limiter.backoff_remaining(site) >= deadline.saturating_duration_since(Instant::now()) {
                    return Err(PendingRequest::Deadline);
                }
                let site_permit = self.limiter.acquire_slot(site).await;
                loop {
                    let inflight = ticket.acquire().await.ok_or(PendingRequest::Cancelled)?;
                    if ticket.is_closed() {
                        return Err(PendingRequest::Cancelled);
                    }
                    let wait = site_permit.wait_to_start_before(Some(deadline))
                        .ok_or(PendingRequest::Deadline)?;
                    if wait.is_zero() {
                        return Ok((site_permit, inflight));
                    }
                    // 站点间隔等待期间归还全局额度，其他站点可以继续。
                    drop(inflight);
                    tokio::time::sleep(wait).await;
                }
            } => result,
        }
    }

    fn request_not_sent<T>(&self, site: &str, reason: PendingRequest) -> FetchOutcome<T> {
        match reason {
            PendingRequest::Cancelled => FetchOutcome::Failed("本次扫描已取消".into()),
            PendingRequest::Deadline => {
                let backoff = self.limiter.backoff_remaining(site);
                tracing::warn!(
                    site,
                    backoff_secs = backoff.as_secs(),
                    "等待发送预算已用尽，未发送请求"
                );
                if backoff.is_zero() {
                    FetchOutcome::Failed("等待请求许可超时，本次请求未发出".into())
                } else {
                    FetchOutcome::RateLimited {
                        retry_after: Some(backoff),
                    }
                }
            }
        }
    }

    async fn request_response(
        &self,
        site: &str,
        mut url: Url,
        mut body: Option<&str>,
        kind: ResponseKind<'_>,
        ticket: &InflightTicket,
        timeout: Duration,
    ) -> Result<ResponseOutcome, FetchError> {
        // 排队和网络分别计时，跳转不能重置任何一种预算。
        let mut waiting_budget = REQUEST_QUEUE_BUDGET;
        let mut network_budget = timeout;
        for hop in 0..=MAX_REDIRECTS {
            if network_budget.is_zero() {
                return Err(FetchError::Transport("来源跳转链超过网络时限".into()));
            }
            let queued_at = Instant::now();
            let (site_permit, inflight) = match self
                .acquire_before(site, ticket, queued_at + waiting_budget)
                .await
            {
                Ok(permits) => permits,
                Err(reason) => return Ok(ResponseOutcome::Unsent(reason)),
            };
            waiting_budget = waiting_budget.saturating_sub(queued_at.elapsed());
            let request = match body {
                Some(body) => self
                    .inner
                    .post(url.clone())
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(body.to_owned()),
                None => self.inner.get(url.clone()),
            }
            .timeout(network_budget)
            .header(
                header::ACCEPT,
                "application/json, text/html;q=0.9, */*;q=0.8",
            );
            let request = match kind {
                ResponseKind::CurseForgeFingerprint(key) => request.header("x-api-key", key),
                _ => request,
            };
            let sent_at = Instant::now();
            let response = tokio::select! {
                biased;
                () = ticket.cancelled() => return Ok(ResponseOutcome::Unsent(PendingRequest::Cancelled)),
                response = request.send() => response.map_err(|error| self.transport_failure(site, &inflight, &error))?,
            };
            network_budget = network_budget.saturating_sub(sent_at.elapsed());
            let status = response.status();
            if !matches!(
                status,
                StatusCode::MOVED_PERMANENTLY
                    | StatusCode::FOUND
                    | StatusCode::SEE_OTHER
                    | StatusCode::TEMPORARY_REDIRECT
                    | StatusCode::PERMANENT_REDIRECT
            ) {
                if status == StatusCode::TOO_MANY_REQUESTS {
                    // 在释放许可前发布退避。无效字段沿用保守默认值。
                    let delay = response
                        .headers()
                        .get(header::RETRY_AFTER)
                        .and_then(|value| value.to_str().ok())
                        .and_then(|value| parse_retry_after(value, SystemTime::now()))
                        .unwrap_or(DEFAULT_RETRY_AFTER);
                    self.limiter.defer(site, delay);
                }
                return Ok(ResponseOutcome::Received(response, inflight, site_permit));
            }
            if matches!(kind, ResponseKind::CurseForgeFingerprint(_)) {
                return Err(FetchError::Destination("带凭据的文件指纹请求不允许跳转"));
            }
            if hop == MAX_REDIRECTS {
                return Err(FetchError::Destination("来源跳转次数超过上限"));
            }
            let location = response
                .headers()
                .get(header::LOCATION)
                .and_then(|value| value.to_str().ok())
                .ok_or(FetchError::Destination("跳转响应缺少有效地址"))?;
            let next = self.destination.redirect(site, &url, location)?;
            if body.is_some() {
                if matches!(
                    status,
                    StatusCode::MOVED_PERMANENTLY | StatusCode::FOUND | StatusCode::SEE_OTHER
                ) {
                    body = None;
                } else if url.origin() != next.origin() {
                    return Err(FetchError::Destination(
                        "批量查询正文不能随跳转发送至其他主机",
                    ));
                }
            }
            url = next;
        }
        Err(FetchError::Destination("来源跳转次数超过上限"))
    }

    /// 使用相同的目标校验、逐跳限制及站点退避探测响应状态，不读正文、不读写缓存。
    pub async fn check_endpoint(&self, site: &str, url: &str) -> (bool, String) {
        let result = async {
            let url = self.destination.parse(site, url)?;
            // 自检与扫描共享站点限额，取消扫描不会影响用户主动发起的只读自检。
            let ticket = InflightLimiter::new(1).ticket();
            self.request_response(
                site,
                url,
                None,
                ResponseKind::Text,
                &ticket,
                Duration::from_secs(8),
            )
            .await
        }
        .await;
        match result {
            Ok(ResponseOutcome::Received(response, _, _)) if response.status().is_success() => {
                (true, format!("响应正常（{}）", response.status()))
            }
            Ok(ResponseOutcome::Received(response, _, _))
                if response.status() == StatusCode::TOO_MANY_REQUESTS =>
            {
                (
                    false,
                    rate_limit_reason(Some(self.limiter.backoff_remaining(site))),
                )
            }
            Ok(ResponseOutcome::Received(response, _, _)) => {
                (false, format!("返回状态码 {}", response.status()))
            }
            Ok(ResponseOutcome::Unsent(reason)) => {
                match self.request_not_sent::<()>(site, reason) {
                    FetchOutcome::RateLimited { retry_after } => {
                        (false, rate_limit_reason(retry_after))
                    }
                    FetchOutcome::Failed(reason) => (false, reason),
                    _ => (false, "没有发送自检请求".into()),
                }
            }
            Err(error) => (false, error.to_string()),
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
        let ticket = self.inflight.ticket();
        self.get_json_versioned_with_ticket(site, provider, url, version, &ticket)
            .await
    }

    /// 用同一扫描票据贯穿文件哈希、缓存等待及请求许可，避免重建后误发旧请求。
    /// 票据应从本客户端的全局在途限流器捕获。
    pub async fn get_json_versioned_with_ticket<T: DeserializeOwned>(
        &self,
        site: &str,
        provider: &str,
        url: &str,
        version: &str,
        ticket: &InflightTicket,
    ) -> Result<FetchOutcome<T>, FetchError> {
        self.get_validated(
            site,
            json_cache_key(provider, url, version),
            url,
            (ResponseKind::Json, None, |body| {
                serde_json::from_str(body).map_err(|error| FetchError::Decode(error.to_string()))
            }),
            |_, value| FetchOutcome::Ok(value),
            ticket,
        )
        .await
    }

    /// 只读 JSON POST 查询；请求正文参与缓存身份，复用 GET 的限流与取消票据。
    /// 解码器在缓存与网络两条路径均执行，禁止把不合契约的响应固化。
    pub async fn post_json_versioned_with_ticket<T: DeserializeOwned>(
        &self,
        site: &str,
        provider: &str,
        url: &str,
        body: &str,
        ticket: &InflightTicket,
    ) -> Result<FetchOutcome<T>, FetchError> {
        const MAX_QUERY_BYTES: usize = 64 * 1024;
        if body.len() > MAX_QUERY_BYTES {
            return Err(FetchError::Decode("批量查询正文超过上限".into()));
        }
        // CacheKey 会折叠大小写；正文编码成十六进制，保留 JSON 字符串的大小写身份。
        let mut body_key = String::with_capacity(body.len() * 2);
        for byte in body.bytes() {
            use std::fmt::Write as _;
            write!(&mut body_key, "{byte:02x}").expect("写入字符串不会失败");
        }
        self.get_validated(
            site,
            json_cache_key(provider, &format!("POST:{url}\\0{body_key}"), ""),
            url,
            (ResponseKind::Json, Some(body), |text| {
                serde_json::from_str(text).map_err(|error| FetchError::Decode(error.to_string()))
            }),
            |_, value| FetchOutcome::Ok(value),
            ticket,
        )
        .await
    }

    /// 查询 Minecraft 的官方文件指纹。调用方不能选择目标或传入任意请求正文。
    pub async fn curseforge_fingerprints<T: DeserializeOwned>(
        &self,
        fingerprints: &[u32],
        key: &str,
        ticket: &InflightTicket,
    ) -> Result<FetchOutcome<T>, FetchError> {
        let url = "https://api.curseforge.com/v1/fingerprints/432";
        #[cfg(any(test, feature = "test-support"))]
        let fixture = self
            .fingerprint_fixture_port
            .map(|port| format!("http://127.0.0.1:{port}/v1/fingerprints/432"));
        #[cfg(any(test, feature = "test-support"))]
        let url = fixture.as_deref().unwrap_or(url);
        self.curseforge_fingerprints_at(url, fingerprints, key, ticket)
            .await
    }

    async fn curseforge_fingerprints_at<T: DeserializeOwned>(
        &self,
        url: &str,
        fingerprints: &[u32],
        key: &str,
        ticket: &InflightTicket,
    ) -> Result<FetchOutcome<T>, FetchError> {
        if fingerprints.is_empty() || fingerprints.len() > 64 {
            return Err(FetchError::Decode("文件指纹批次须含 1 至 64 项".into()));
        }
        if !(16..=4096).contains(&key.len()) || !key.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(FetchError::Destination("官方凭据格式无效"));
        }
        let mut header = header::HeaderValue::from_str(key)
            .map_err(|_| FetchError::Destination("官方凭据格式无效"))?;
        header.set_sensitive(true);
        let body = serde_json::json!({"fingerprints": fingerprints}).to_string();
        self.get_validated(
            "curseforge",
            json_cache_key("curseforge-fingerprint", url, ""),
            url,
            (
                ResponseKind::CurseForgeFingerprint(&header),
                Some(&body),
                |text| {
                    serde_json::from_str(text)
                        .map_err(|_| FetchError::Decode("官方文件匹配响应不符合协议".into()))
                },
            ),
            |_, value| FetchOutcome::Ok(value),
            ticket,
        )
        .await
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
        let ticket = self.inflight.ticket();
        self.get_validated(
            site,
            CacheKey::with_version(provider, url, version),
            url,
            (ResponseKind::Text, None, |body| Ok(body.to_owned())),
            |body, _| FetchOutcome::FromCache(body),
            &ticket,
        )
        .await
    }

    /// 文本与 JSON 共用传输路径，只有通过调用方解码后才允许缓存。
    /// 缓存命中也要按当前类型校验，旧坏条目逐出后在本次调用中重新请求。
    async fn get_validated<T>(
        &self,
        site: &str,
        key: CacheKey,
        url: &str,
        (kind, request_body, decode): (
            ResponseKind<'_>,
            Option<&str>,
            impl Fn(&str) -> Result<T, FetchError>,
        ),
        cached: impl FnOnce(String, T) -> FetchOutcome<T>,
        ticket: &InflightTicket,
    ) -> Result<FetchOutcome<T>, FetchError> {
        let private_query = matches!(kind, ResponseKind::CurseForgeFingerprint(_));
        let target = self.destination.parse(
            if private_query {
                "curseforge-fingerprint"
            } else {
                site
            },
            url,
        )?;
        if ticket.is_closed() {
            return Ok(self.request_not_sent(site, PendingRequest::Cancelled));
        }
        // 旧磁盘条目未经过逐跳验证，不作为新版可信证据复用。
        let key = if matches!(self.destination, DestinationPolicy::Sources) {
            CacheKey {
                provider: format!("https-vetted-v1:{}", key.provider),
                ..key
            }
        } else {
            key
        };
        let generation = self.cache.generation().await;
        if !private_query
            && let Some(hit) = self.cache.get(&key).await
            && !is_mcmod_soft_limit(site, &hit)
        {
            match decode(&hit) {
                Ok(value) => return Ok(cached(hit, value)),
                Err(_) => {
                    self.cache
                        .invalidate_if_current(&key, &hit, generation)
                        .await;
                }
            }
        }

        let (mut response, inflight, site_permit) = match self
            .request_response(site, target, request_body, kind, ticket, REQUEST_TIMEOUT)
            .await?
        {
            ResponseOutcome::Received(response, inflight, permit) => (response, inflight, permit),
            ResponseOutcome::Unsent(reason) => return Ok(self.request_not_sent(site, reason)),
        };
        let status = response.status();
        if status == StatusCode::NOT_FOUND {
            return Ok(FetchOutcome::NotFound);
        }
        if status == StatusCode::TOO_MANY_REQUESTS {
            return Ok(FetchOutcome::RateLimited {
                retry_after: Some(self.limiter.backoff_remaining(site)),
            });
        }

        if !status.is_success() {
            return Err(FetchError::Status {
                status: status.as_u16(),
            });
        }

        let encoding = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<mime::Mime>().ok())
            .and_then(|content_type| {
                content_type.get_param(mime::CHARSET).and_then(|charset| {
                    encoding_rs::Encoding::for_label(charset.as_str().as_bytes())
                })
            })
            .unwrap_or(encoding_rs::UTF_8);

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
        while let Some(chunk) = tokio::select! {
            biased;
            () = ticket.cancelled() => return Ok(FetchOutcome::Failed("本次扫描已取消".into())),
            chunk = response.chunk() => chunk.map_err(|error| self.transport_failure(site, &inflight, &error))?,
        } {
            if body_bytes.len() as u64 + chunk.len() as u64 > MAX_BODY_BYTES {
                return Err(FetchError::Decode(format!(
                    "响应体超过 {MAX_BODY_BYTES} 字节上限，已中止读取"
                )));
            }
            body_bytes.extend_from_slice(&chunk);
        }
        drop(response);

        let body = match kind {
            ResponseKind::Json | ResponseKind::CurseForgeFingerprint(_) => {
                let mut body = String::from_utf8(body_bytes)
                    .map_err(|error| FetchError::Decode(error.to_string()))?;
                if body.starts_with('\u{feff}') {
                    body.drain(..'\u{feff}'.len_utf8());
                }
                body
            }
            ResponseKind::Text => encoding.decode(&body_bytes).0.into_owned(),
        };
        if body.len() as u64 > MAX_BODY_BYTES {
            return Err(FetchError::Decode(format!(
                "解码后响应体超过 {MAX_BODY_BYTES} 字节上限"
            )));
        }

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
        // 完整接收并处理限流后，后续解码和缓存等待不占网络许可。
        drop((inflight, site_permit));
        // JSON 必须同时满足语法及调用方必填字段约束，不能把一次坏响应固化。
        let value = decode(&body)?;
        if !private_query && !soft_limited && !looks_like_block_page(&body) {
            self.cache.put_if_current(key, body, generation).await;
        }

        Ok(FetchOutcome::Ok(value))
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

    #[derive(Debug, serde::Deserialize)]
    struct 必填响应 {
        required: String,
    }

    #[tokio::test]
    async fn 官方指纹携凭据时拒绝同源跳转且不缓存回显() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let client =
            HttpClient::new_fingerprint_fixture(listener.local_addr().unwrap().port()).unwrap();
        let task = tokio::spawn(async move {
            for response in [
                "HTTP/1.1 307 Temporary Redirect\r\nLocation: /next\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_owned(),
                "HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\ntrue".to_owned(),
                "HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_owned(),
            ] {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut request = Vec::new();
                while !request.ends_with(b"}") {
                    let mut buf = [0; 1024]; let n = stream.read(&mut buf).await.unwrap();
                    assert!(n > 0 && request.len() < 8192);
                    request.extend_from_slice(&buf[..n]);
                }
                assert!(request.starts_with(b"POST /v1/fingerprints/432 HTTP/1.1\r\n"));
                stream.write_all(response.as_bytes()).await.unwrap();
            }
        });
        let ticket = client.inflight.ticket();
        let attempt =
            || client.curseforge_fingerprints::<bool>(&[123], "offline-fixture-only", &ticket);
        assert!(matches!(attempt().await, Err(FetchError::Destination(_))));
        assert!(matches!(attempt().await, Ok(FetchOutcome::Ok(true))));
        assert!(matches!(
            attempt().await,
            Err(FetchError::Status { status: 401 })
        ));
        tokio::time::timeout(Duration::from_secs(2), task)
            .await
            .unwrap()
            .unwrap();
    }

    /// 只接受预定次数的本机 GET；多发请求会因监听关闭而使调用失败。
    fn 模拟结构化服务(
        responses: Vec<&'static str>,
    ) -> (String, tokio::task::JoinHandle<()>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let server = tokio::task::spawn_blocking(move || {
            for body in responses {
                let deadline = std::time::Instant::now() + Duration::from_secs(5);
                let mut stream = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            assert!(std::time::Instant::now() < deadline, "应收到预定的请求");
                            std::thread::sleep(Duration::from_millis(2));
                        }
                        Err(error) => panic!("本机接收失败：{error}"),
                    }
                };
                // Windows 接收的套接字可能继承监听端的非阻塞模式。
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut request = Vec::new();
                while !request.windows(4).any(|bytes| bytes == b"\r\n\r\n") {
                    let mut buffer = [0; 1024];
                    let count = stream.read(&mut buffer).unwrap();
                    assert!(count > 0 && request.len() + count <= 16 * 1024);
                    request.extend_from_slice(&buffer[..count]);
                }
                assert!(request.starts_with(b"GET / HTTP/1.1\r\n"));
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
        });
        (url, server)
    }

    fn 本机客户端() -> HttpClient {
        let mut client = 测试客户端(2, Duration::ZERO, 2);
        client.inner = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        client
    }

    #[tokio::test]
    async fn 同源正常跳转由自检逐跳发送并返回最终状态() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/status", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            for (path, response) in [
                (
                    "/status",
                    "HTTP/1.1 302 Found\r\nLocation: /status/ready\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                ),
                (
                    "/status/ready",
                    "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                ),
            ] {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut request = [0; 4096];
                let len = stream.read(&mut request).await.unwrap();
                assert!(
                    String::from_utf8_lossy(&request[..len])
                        .starts_with(&format!("GET {path} HTTP/1.1\r\n"))
                );
                stream.write_all(response.as_bytes()).await.unwrap();
            }
        });
        let result = 本机客户端().check_endpoint("mcmod", &url).await;
        assert_eq!(result, (true, "响应正常（200 OK）".into()));
        tokio::time::timeout(Duration::from_secs(1), server)
            .await
            .unwrap()
            .unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn 一小时退避跨扫描保留且预算内不再发送() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let response = async {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = [0; 4096];
            assert!(stream.read(&mut request).await.unwrap() > 0);
            stream.write_all(b"HTTP/1.1 429 Too Many Requests\r\nRetry-After: 3600\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await.unwrap();
        };
        let client = 本机客户端();
        let (first, ()) = tokio::join!(client.get_text("mcmod", "测试", &url), response);
        assert!(
            matches!(first.unwrap(), FetchOutcome::RateLimited { retry_after: Some(delay) } if delay > Duration::from_secs(3599))
        );
        client.inflight.close();
        assert!(client.inflight.rebuild_if_closed());
        let started = Instant::now();
        let second = client.get_text("mcmod", "测试", &url).await.unwrap();
        let FetchOutcome::RateLimited {
            retry_after: Some(delay),
        } = second
        else {
            panic!("下一轮应报告仍在站点退避");
        };
        assert!(delay > Duration::from_secs(3599));
        assert!(rate_limit_reason(Some(delay)).contains("3600 秒"));
        assert!(started.elapsed() < REQUEST_QUEUE_BUDGET);
        assert_eq!(client.inflight.available_permits(), 2);
        assert!(
            client
                .acquire_request("另一来源", &client.inflight.ticket())
                .await
                .is_ok()
        );
        let no_request = tokio::time::timeout(REQUEST_QUEUE_BUDGET, listener.accept()).await;
        assert!(no_request.is_err(), "仍处于站点退避时不得连接");
        tokio::time::advance(Duration::from_hours(1)).await;
        assert!(
            client
                .acquire_request("mcmod", &client.inflight.ticket())
                .await
                .is_ok()
        );
    }

    #[test]
    fn 重试日期以指定时钟处理未来边界及过期() {
        let date = "Sun, 06 Nov 1994 08:49:37 GMT";
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(784_111_777);
        assert_eq!(parse_retry_after(date, now), Some(Duration::ZERO));
        assert_eq!(
            parse_retry_after(date, now - Duration::from_millis(500)),
            Some(Duration::from_millis(500))
        );
        assert_eq!(
            parse_retry_after(date, now + Duration::from_secs(1)),
            Some(Duration::ZERO)
        );
        for invalid in ["", "-10", "+10", "未指定", "Sun, 06 Nov 1994 88:49:37 GMT"] {
            assert_eq!(parse_retry_after(invalid, now), None);
        }
        assert_eq!(
            parse_retry_after(" 15 ", now),
            Some(Duration::from_secs(15))
        );
        assert_eq!(
            parse_retry_after("18446744073709551616", now),
            Some(Duration::from_secs(u64::MAX))
        );
    }

    #[tokio::test(start_paused = true)]
    async fn 一小时后的日期退避到期前不发送且到期后恢复请求() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let date = httpdate::fmt_http_date(SystemTime::now() + Duration::from_hours(1));
        let server = async {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = [0; 4096];
            assert!(stream.read(&mut request).await.unwrap() > 0);
            let response = format!(
                "HTTP/1.1 429 Too Many Requests\r\nRetry-After: {date}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            stream.write_all(response.as_bytes()).await.unwrap();
        };
        let client = 本机客户端();
        let (first, ()) = tokio::join!(client.get_text("mcmod", "测试", &url), server);
        let FetchOutcome::RateLimited {
            retry_after: Some(delay),
        } = first.unwrap()
        else {
            panic!("应报告日期型退避");
        };
        assert!(delay > Duration::from_secs(3590));
        assert!(
            rate_limit_reason(Some(delay))
                .contains(&format!("{} 秒", delay.as_secs_f64().ceil() as u64))
        );
        let (second, unexpected) = tokio::join!(
            async {
                let started = Instant::now();
                let second = client.get_text("mcmod", "测试", &url).await;
                assert!(started.elapsed() < REQUEST_QUEUE_BUDGET);
                second
            },
            tokio::time::timeout(REQUEST_QUEUE_BUDGET, listener.accept()),
        );
        assert!(unexpected.is_err(), "日期型退避到期前不能发送请求");
        assert!(matches!(second.unwrap(), FetchOutcome::RateLimited { .. }));
        assert_eq!(client.inflight.available_permits(), 2);

        tokio::time::advance(Duration::from_hours(1)).await;
        let success = async {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = [0; 4096];
            assert!(stream.read(&mut request).await.unwrap() > 0);
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                .await
                .unwrap();
        };
        let ((ok, _), ()) = tokio::time::timeout(Duration::from_secs(20), async {
            tokio::join!(client.check_endpoint("mcmod", &url), success)
        })
        .await
        .expect("退避结束后应收到新的自检请求");
        assert!(ok);
    }

    #[tokio::test(start_paused = true)]
    async fn 过期日期没有额外等待且无效日期沿用默认退避() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        for (date, expected) in [
            ("Sun, 06 Nov 1994 08:49:37 GMT", Duration::ZERO),
            ("not-a-date", DEFAULT_RETRY_AFTER),
        ] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}/", listener.local_addr().unwrap());
            let server = async {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut request = [0; 4096];
                assert!(stream.read(&mut request).await.unwrap() > 0);
                let response = format!(
                    "HTTP/1.1 429 Too Many Requests\r\nRetry-After: {date}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                stream.write_all(response.as_bytes()).await.unwrap();
            };
            let client = 本机客户端();
            let (result, ()) = tokio::join!(client.get_text("mcmod", "测试", &url), server);
            assert!(matches!(
                result.unwrap(),
                FetchOutcome::RateLimited { retry_after: Some(delay) } if delay == expected
            ));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn 全局排队到期不预占站点后续请求时刻() {
        let client = 测试客户端(1, Duration::from_secs(5), 1);
        let held = client.inflight.acquire().await.unwrap();
        let start = Instant::now();
        let result = client
            .acquire_request("麦块", &client.inflight.ticket())
            .await;
        assert!(matches!(result, Err(PendingRequest::Deadline)));
        assert!(start.elapsed() >= REQUEST_QUEUE_BUDGET);
        drop(held);
        let now = Instant::now();
        assert!(
            client
                .acquire_request("麦块", &client.inflight.ticket())
                .await
                .is_ok()
        );
        assert_eq!(
            now.elapsed(),
            Duration::ZERO,
            "到期未发送的请求不得预占下一次时刻"
        );
    }

    #[tokio::test]
    async fn 坏语法及缺必填字段不得缓存且下次能重请求() {
        for bad in ["不是JSON", "{}"] {
            let (url, server) = 模拟结构化服务(vec![bad, r#"{"required":"成功"}"#]);
            let client = 本机客户端();
            let key = json_cache_key("测试", &url, "版本1");
            assert!(matches!(
                client
                    .get_json_versioned::<必填响应>("测试", "测试", &url, "版本1")
                    .await,
                Err(FetchError::Decode(_))
            ));
            assert!(client.cache.get(&key).await.is_none(), "坏内容不可进入缓存");
            let outcome = client
                .get_json_versioned::<必填响应>("测试", "测试", &url, "版本1")
                .await
                .unwrap();
            assert!(matches!(outcome, FetchOutcome::Ok(value) if value.required == "成功"));
            server.await.unwrap();
        }
    }

    #[tokio::test]
    async fn 结构化响应成功命中不重发且仍返回解析结果() {
        let (url, server) = 模拟结构化服务(vec![r#"{"required":"成功"}"#]);
        let client = 本机客户端();
        let first = client
            .get_json::<必填响应>("测试", "测试", &url)
            .await
            .unwrap();
        assert!(matches!(first, FetchOutcome::Ok(value) if value.required == "成功"));
        server.await.unwrap();
        let second = client
            .get_json::<必填响应>("测试", "测试", &url)
            .await
            .unwrap();
        assert!(matches!(second, FetchOutcome::Ok(value) if value.required == "成功"));
        assert_eq!(client.cache.stats().await.hits, 1);
    }

    #[tokio::test]
    async fn 坏结构化缓存逐条失效并在本次调用重新请求() {
        for bad in ["坏JSON", "{}"] {
            let (url, server) = 模拟结构化服务(vec![r#"{"required":"新结果"}"#]);
            let client = 本机客户端();
            let key = json_cache_key("测试", &url, "v1");
            let other = CacheKey::new("测试", "保留条目");
            client.cache.put(key.clone(), bad.into()).await;
            client.cache.put(other.clone(), "其它结果".into()).await;
            let generation = client.cache.generation().await;
            let outcome = client
                .get_json_versioned::<必填响应>("测试", "测试", &url, "v1")
                .await
                .unwrap();
            assert!(matches!(outcome, FetchOutcome::Ok(value) if value.required == "新结果"));
            assert_eq!(
                client.cache.get(&key).await.as_deref(),
                Some(r#"{"required":"新结果"}"#)
            );
            assert_eq!(client.cache.get(&other).await.as_deref(), Some("其它结果"));
            assert_eq!(client.cache.generation().await, generation);
            server.await.unwrap();
        }
    }

    #[tokio::test]
    async fn 磁盘坏结构化缓存重启后也会逐出并重新请求() {
        let (url, server) = 模拟结构化服务(vec![r#"{"required":"磁盘新结果"}"#]);
        let port = reqwest::Url::parse(&url).unwrap().port().unwrap();
        let dir = std::env::temp_dir().join(format!(
            "modtriage_json_disk_{}_{}",
            std::process::id(),
            port
        ));
        let key = json_cache_key("测试", &url, "");
        let original = Cache::with_disk(Duration::from_hours(1), &dir);
        original.put(key.clone(), "{}".into()).await;
        let mut client = 本机客户端();
        client.cache = Cache::with_disk(Duration::from_hours(1), &dir);
        let outcome = client
            .get_json::<必填响应>("测试", "测试", &url)
            .await
            .unwrap();
        assert!(matches!(outcome, FetchOutcome::Ok(value) if value.required == "磁盘新结果"));
        server.await.unwrap();
        let fresh = Cache::with_disk(Duration::from_hours(1), &dir);
        assert_eq!(
            fresh.get(&key).await.as_deref(),
            Some(r#"{"required":"磁盘新结果"}"#)
        );
        drop(fresh);
        drop(client);
        drop(original);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn 旧坏缓存遇到仍坏的网络响应不会留下条目() {
        let (url, server) = 模拟结构化服务(vec!["{}"]);
        let client = 本机客户端();
        let key = json_cache_key("测试", &url, "");
        client.cache.put(key.clone(), "坏JSON".into()).await;
        assert!(matches!(
            client.get_json::<必填响应>("测试", "测试", &url).await,
            Err(FetchError::Decode(_))
        ));
        assert!(client.cache.get(&key).await.is_none());
        server.await.unwrap();
    }

    fn 模拟字节服务(
        content_type: &'static str,
        body: &[u8],
    ) -> (String, tokio::task::JoinHandle<()>) {
        use std::io::{Read, Write};
        let body = body.to_vec();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let server = tokio::task::spawn_blocking(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut request = [0; 4096];
            assert!(stream.read(&mut request).unwrap() > 0);
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
            stream.write_all(&body).unwrap();
        });
        (url, server)
    }

    #[tokio::test]
    async fn 带字符集的响应正确解码并命中缓存() {
        let (url, server) = 模拟字节服务("text/html; charset=GBK", &[0xd6, 0xd0, 0xce, 0xc4]);
        let client = 本机客户端();
        let first = client.get_text("测试", "测试", &url).await.unwrap();
        assert!(matches!(first, FetchOutcome::Ok(value) if value == "中文"));
        server.await.unwrap();
        let second = client.get_text("测试", "测试", &url).await.unwrap();
        assert!(matches!(second, FetchOutcome::FromCache(value) if value == "中文"));
    }

    #[tokio::test]
    async fn 字符集回退和结构化结果保持语义() {
        for content_type in [
            "text/plain; charset=UTF-8",
            "text/plain; charset=unknown-charset",
            "text/plain",
        ] {
            let (url, server) = 模拟字节服务(content_type, "中文".as_bytes());
            let client = 本机客户端();
            assert!(
                matches!(client.get_text("测试", "测试", &url).await.unwrap(), FetchOutcome::Ok(value) if value == "中文")
            );
            server.await.unwrap();
            assert!(
                matches!(client.get_text("测试", "测试", &url).await.unwrap(), FetchOutcome::FromCache(value) if value == "中文")
            );
        }
        let (url, server) = 模拟字节服务(
            "application/json; charset=GBK",
            r#"{"required":"中文"}"#.as_bytes(),
        );
        let client = 本机客户端();
        assert!(
            matches!(client.get_json::<必填响应>("测试", "测试", &url).await.unwrap(), FetchOutcome::Ok(value) if value.required == "中文")
        );
        server.await.unwrap();
        assert!(
            matches!(client.get_json::<必填响应>("测试", "测试", &url).await.unwrap(), FetchOutcome::Ok(value) if value.required == "中文")
        );
    }

    #[tokio::test]
    async fn 文本缓存不得污染结构化请求() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        listener.set_nonblocking(true).unwrap();
        let server = tokio::task::spawn_blocking(move || {
            for _ in 0..2 {
                let deadline = std::time::Instant::now() + Duration::from_secs(5);
                let mut stream = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            assert!(std::time::Instant::now() < deadline, "应收到第二次请求");
                            std::thread::sleep(Duration::from_millis(2));
                        }
                        Err(error) => panic!("监听失败：{error}"),
                    }
                };
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut request = [0; 4096];
                assert!(stream.read(&mut request).unwrap() > 0);
                let body = b"{\"required\":\"\xff\"}";
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=UTF-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
                stream.write_all(body).unwrap();
            }
        });
        let client = 本机客户端();
        assert!(
            matches!(client.get_text("测试", "测试", &url).await.unwrap(), FetchOutcome::Ok(value) if value.contains('�'))
        );
        assert!(matches!(
            client.get_json::<必填响应>("测试", "测试", &url).await,
            Err(FetchError::Decode(_))
        ));
        server.await.unwrap();
    }

    #[tokio::test]
    async fn 旧结构化乱码缓存不能证明原始编码安全() {
        let (url, server) = 模拟结构化服务(vec![r#"{"required":"新结果"}"#]);
        let client = 本机客户端();
        client
            .cache
            .put(CacheKey::new("测试", &url), r#"{"required":"�"}"#.into())
            .await;
        assert!(
            matches!(client.get_json::<必填响应>("测试", "测试", &url).await.unwrap(), FetchOutcome::Ok(value) if value.required == "新结果")
        );
        server.await.unwrap();
    }

    #[tokio::test]
    async fn 结构化响应可移除一个utf8标记后缓存() {
        let (url, server) =
            模拟字节服务("application/json", b"\xef\xbb\xbf{\"required\":\"ok\"}");
        let client = 本机客户端();
        assert!(
            matches!(client.get_json::<必填响应>("测试", "测试", &url).await.unwrap(), FetchOutcome::Ok(value) if value.required == "ok")
        );
        server.await.unwrap();
        assert!(
            matches!(client.get_json::<必填响应>("测试", "测试", &url).await.unwrap(), FetchOutcome::Ok(value) if value.required == "ok")
        );
    }

    #[tokio::test]
    async fn 非法编码和带标记的结构化内容不得缓存() {
        for bytes in [
            b"{\"required\":\"\xff\"}".as_slice(),
            b"\xef\xbb\xbf\xef\xbb\xbf{\"required\":\"ok\"}".as_slice(),
        ] {
            let (url, server) = 模拟字节服务("application/json; charset=UTF-8", bytes);
            let client = 本机客户端();
            assert!(matches!(
                client.get_json::<必填响应>("测试", "测试", &url).await,
                Err(FetchError::Decode(_))
            ));
            assert!(
                client
                    .cache
                    .get(&json_cache_key("测试", &url, ""))
                    .await
                    .is_none()
            );
            server.await.unwrap();
        }
    }

    #[tokio::test]
    async fn 解码后恰好达到上限的网页仍可缓存() {
        let mut bytes = vec![0x80; MAX_BODY_BYTES as usize / 3];
        bytes.push(b'a');
        let (url, server) = 模拟字节服务("text/html; charset=windows-1252", &bytes);
        let client = 本机客户端();
        assert!(
            matches!(client.get_text("测试", "测试", &url).await.unwrap(), FetchOutcome::Ok(value) if value.len() == MAX_BODY_BYTES as usize)
        );
        server.await.unwrap();
        assert!(
            matches!(client.get_text("测试", "测试", &url).await.unwrap(), FetchOutcome::FromCache(value) if value.len() == MAX_BODY_BYTES as usize)
        );
    }

    #[tokio::test]
    async fn 解码后超过缓存容量的网页不得返回或缓存() {
        let bytes = vec![0x80; (MAX_BODY_BYTES as usize / 3) + 1];
        let (url, server) = 模拟字节服务("text/html; charset=windows-1252", &bytes);
        let client = 本机客户端();
        assert!(matches!(
            client.get_text("测试", "测试", &url).await,
            Err(FetchError::Decode(_))
        ));
        assert!(
            client
                .cache
                .get(&CacheKey::new("测试", &url))
                .await
                .is_none()
        );
        server.await.unwrap();
    }

    #[tokio::test]
    async fn 无声明长度的超限响应不得缓存() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let server = tokio::task::spawn_blocking(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut request = [0; 4096];
            assert!(stream.read(&mut request).unwrap() > 0);
            stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=GBK\r\nConnection: close\r\n\r\n").unwrap();
            let _ = stream.write_all(&vec![b'a'; MAX_BODY_BYTES as usize + 1]);
        });
        let client = 本机客户端();
        assert!(matches!(
            client.get_text("测试", "测试", &url).await,
            Err(FetchError::Decode(_))
        ));
        assert!(
            client
                .cache
                .get(&CacheKey::new("测试", &url))
                .await
                .is_none()
        );
        server.await.unwrap();
    }

    #[tokio::test]
    async fn 旧文本缓存保持命中直到自然过期() {
        let client = 本机客户端();
        let url = "http://127.0.0.1:1/";
        let key = CacheKey::new("测试", url);
        client.cache.put(key, "旧乱码�".into()).await;
        assert!(
            matches!(client.get_text("测试", "测试", url).await.unwrap(), FetchOutcome::FromCache(value) if value == "旧乱码�")
        );
    }

    #[tokio::test]
    async fn 文本缓存命中仍保留原始文本语义() {
        let (url, server) = 模拟结构化服务(vec!["不是JSON"]);
        let client = 本机客户端();
        assert!(
            matches!(client.get_text("测试", "测试", &url).await.unwrap(), FetchOutcome::Ok(value) if value == "不是JSON")
        );
        server.await.unwrap();
        assert!(
            matches!(client.get_text("测试", "测试", &url).await.unwrap(), FetchOutcome::FromCache(value) if value == "不是JSON")
        );
    }

    #[tokio::test]
    async fn 百科两种软限流响应均不缓存且只退避本站() {
        for body in ["搜索太频繁，请稍后再试", "搜索过于频繁"] {
            let (url, server) = 模拟结构化服务(vec![body]);
            let client = 本机客户端();
            let outcome = client
                .get_text("mcmod", "mcmod-search", &url)
                .await
                .unwrap();
            assert!(matches!(outcome, FetchOutcome::Ok(value) if value == body));
            server.await.unwrap();
            assert!(
                client
                    .cache
                    .get(&CacheKey::new("mcmod-search", &url))
                    .await
                    .is_none()
            );
            assert!(
                client.limiter.acquire_slot("mcmod").await.wait_to_start()
                    > Duration::from_millis(500),
                "软限流应登记共享站点退避"
            );
            assert!(
                client
                    .limiter
                    .acquire_slot("其他站点")
                    .await
                    .wait_to_start()
                    .is_zero()
            );
        }
    }

    #[tokio::test]
    async fn 百科两种旧软限流缓存均跳过并重新请求() {
        for old in ["搜索太频繁，请稍后再试", "搜索过于频繁"] {
            let (url, server) = 模拟结构化服务(vec!["没有找到与查询词有关的内容"]);
            let client = 本机客户端();
            let key = CacheKey::new("mcmod-search", &url);
            client.cache.put(key.clone(), old.into()).await;
            let generation = client.cache.generation().await;
            let outcome = client
                .get_text("mcmod", "mcmod-search", &url)
                .await
                .unwrap();
            assert!(
                matches!(outcome, FetchOutcome::Ok(value) if value == "没有找到与查询词有关的内容")
            );
            server.await.unwrap();
            assert_eq!(
                client.cache.get(&key).await.as_deref(),
                Some("没有找到与查询词有关的内容")
            );
            assert_eq!(client.cache.generation().await, generation);
        }
    }

    #[tokio::test]
    async fn 正常无结果及通用提示仍缓存而挑战页不缓存() {
        for (body, cacheable) in [
            ("<div class=\"search-result-list\">Canary</div>", true),
            ("没有找到与查询词有关的内容，请教度娘", true),
            ("请稍后再试", true),
            ("<title>安全验证</title>", false),
            ("<title>Just a Moment</title><div>cf-challenge</div>", false),
        ] {
            let (url, server) = 模拟结构化服务(vec![body]);
            let client = 本机客户端();
            assert!(matches!(
                client.get_text("mcmod", "mcmod-search", &url).await.unwrap(),
                FetchOutcome::Ok(value) if value == body
            ));
            server.await.unwrap();
            assert_eq!(
                client
                    .cache
                    .get(&CacheKey::new("mcmod-search", &url))
                    .await
                    .as_deref(),
                cacheable.then_some(body),
                "缓存语义不应改变：{body}"
            );
            assert!(
                client
                    .limiter
                    .acquire_slot("mcmod")
                    .await
                    .wait_to_start()
                    .is_zero()
            );
        }
    }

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
        HttpClient::new_loopback_fixture(limiter, Cache::with_default_ttl())
            .expect("测试客户端应能构造")
            .with_inflight(InflightLimiter::new(inflight))
    }

    #[tokio::test]
    async fn 同站点排队不占全局额度且其他站点可通行() {
        let client = 测试客户端(1, Duration::ZERO, 1);
        let held = client.limiter.acquire("慢站").await;
        let waiting = {
            let client = client.clone();
            tokio::spawn(async move {
                client
                    .acquire_request("慢站", &client.inflight.ticket())
                    .await
            })
        };
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert!(!waiting.is_finished());
        assert_eq!(client.inflight.available_permits(), 1);
        let fast = tokio::time::timeout(
            Duration::from_millis(300),
            client.acquire_request("快站", &client.inflight.ticket()),
        )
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
        drop(
            client
                .acquire_request("慢站", &client.inflight.ticket())
                .await
                .expect("首次许可"),
        );
        let waiting = {
            let client = client.clone();
            tokio::spawn(async move {
                client
                    .acquire_request("慢站", &client.inflight.ticket())
                    .await
            })
        };
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert!(!waiting.is_finished());
        assert_eq!(client.inflight.available_permits(), 1);
        let fast = tokio::time::timeout(
            Duration::from_millis(200),
            client.acquire_request("快站", &client.inflight.ticket()),
        )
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
            client
                .acquire_request("新站", &client.inflight.ticket())
                .await
                .is_ok(),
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
        let (_, permit) = client
            .acquire_request("取消站点", &client.inflight.ticket())
            .await
            .unwrap();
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

    #[tokio::test]
    async fn 结构化在途响应不会在清除后回填() {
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
            let body = r#"{"required":"旧结果"}"#;
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        });
        let client = 本机客户端();
        let request = {
            let client = client.clone();
            let url = url.clone();
            tokio::spawn(async move { client.get_json::<必填响应>("测试", "测试", &url).await })
        };
        tokio::time::timeout(Duration::from_secs(5), started_rx)
            .await
            .unwrap()
            .unwrap();
        client.cache.clear().await;
        release.send(()).unwrap();
        assert!(
            matches!(request.await.unwrap().unwrap(), FetchOutcome::Ok(value) if value.required == "旧结果")
        );
        assert!(
            client
                .cache
                .get(&json_cache_key("测试", &url, ""))
                .await
                .is_none()
        );
        server.await.unwrap();
    }

    #[tokio::test]
    async fn 结构化取消及重建后排队请求不会发出() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let client = 本机客户端();
        let held = client.limiter.acquire("测试").await;
        let held_second = client.limiter.acquire("测试").await;
        let request = client.get_json::<必填响应>("测试", "测试", &url);
        let mut request = std::pin::pin!(request);
        let pending = std::future::poll_fn(|context| {
            std::task::Poll::Ready(request.as_mut().poll(context).is_pending())
        })
        .await;
        assert!(pending, "请求应在等待站点许可");
        client.inflight.close();
        assert!(client.inflight.rebuild_if_closed());
        assert!(matches!(request.await.unwrap(), FetchOutcome::Failed(_)));
        drop((held, held_second));
        assert!(
            matches!(listener.accept(), Err(error) if error.kind() == std::io::ErrorKind::WouldBlock),
            "已取消的JSON请求不得建立连接"
        );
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
