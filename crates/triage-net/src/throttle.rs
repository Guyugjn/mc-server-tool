//! 按站点独立的限流。
//!
//! 为什么必须按站点分开：不同站点的承受能力差着一个数量级。Modrinth 是
//! 正经公开 API，可以并发；而网页抓取的目标站点可能几个请求就要求验证。
//! 用一把全局锁会让快的被慢的拖住，整体耗时等于最慢站点的耗时。
//!
//! 实现上用 tokio 的信号量而不是自己数计数器：信号量天然支持异步等待，
//! 且释放是 RAII 的，不会因为某个分支提前 return 而漏放。
//!
//! 本模块提供**两层**互不替代的限流：
//!
//! | 层 | 类型 | 管什么 | 为什么不能合并 |
//! |---|---|---|---|
//! | 站点级 | [`SiteLimiter`] | 单站并发 + 最小间隔 | 保护**某一个**站点不被自己打挂 |
//! | 数据源级 | [`InflightLimiter`] | 全局在途总数 | 保护**本机**的连接数、文件句柄与内存 |
//!
//! 两者职责不同：四个站点各 4 并发时，全局在途能到 16，站点限流一个都不会报警，
//! 但本机同时开着 16 个 socket 做 TLS 握手，内存与句柄都会抖。
//! 反过来只有全局上限时，一个慢站点会占满全部额度，把快的站点一起拖住。

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use tokio::{sync::Semaphore, time::Instant};

/// 单个站点的限流参数。
#[derive(Debug, Clone)]
pub struct ThrottleConfig {
    /// 同时在途的请求上限
    pub concurrency: usize,
    /// 两次请求之间的最小间隔
    pub min_interval: Duration,
}

/// 所有来源统一的并发上限。
///
/// 2026-11-05 用户拍板：**所有源一律 3 路，间隔 0.5 秒**。
/// 此前是「API 类 4 路 / 网页类 1 路 + 1.2 秒」两档，用户认为整体太慢。
///
/// ⚠ 这个 3 是对**网页抓取类站点**也生效的，而 MC百科 的软限流实测数据是：
/// 8 并发时 5/8 返回「搜索太频繁」，串行（1 路）时 6/6 正常。
/// 3 路介于两者之间，**没有实测证明它必然安全**——首次触发时会走
/// `mcmod::fetch_search_page` 的退避重试（1.5 秒后再试一次）；
/// 若重试仍失败，该模组本轮会显示「站点提示搜索太频繁」，而不是误报未收录。
///
/// 换句话说：这里调高并发把「变慢」换成了「偶尔重试」，
/// 正确性由 A+C 那层兜住，不会退回到「把限流当成没收录并缓存 7 天」。
pub const DEFAULT_CONCURRENCY: usize = 3;

/// 所有来源统一的最小请求间隔。
///
/// 0.5 秒：用户明确要求（原值 API 类 80ms、网页类 1200ms）。
/// 相邻请求至少间隔 0.5 秒，单站点理论启动速率上限约为每秒 2 次。
pub const DEFAULT_MIN_INTERVAL: Duration = Duration::from_millis(500);

impl Default for ThrottleConfig {
    fn default() -> Self {
        Self {
            concurrency: DEFAULT_CONCURRENCY,
            min_interval: DEFAULT_MIN_INTERVAL,
        }
    }
}

impl ThrottleConfig {
    /// 公开 API 用的参数。
    ///
    /// 2026-11-05 起与网页抓取类**完全一致**（3 路 / 0.5 秒）：
    /// 用户要求「所有源都改为 3」，不再区分两档。
    /// 保留这个构造函数而不是让调用方直接用 `default()`，
    /// 是因为 `api()` / `scrape()` 的名字本身就在表达「这里原本有分档」，
    /// 将来若要重新分档，改动点仍然只有这两个函数。
    pub fn api() -> Self {
        Self {
            concurrency: DEFAULT_CONCURRENCY,
            min_interval: DEFAULT_MIN_INTERVAL,
        }
    }

    /// 网页抓取用的参数。
    ///
    /// ⚠ 历史上这里更保守（1 路 / 1.2 秒），因为这类站点会反爬。
    /// 现在按用户要求与 `api()` 统一；反爬风险由数据源层的
    /// 「软限流识别 + 退避重试」承担，而不是继续靠压低并发。
    pub fn scrape() -> Self {
        Self {
            concurrency: DEFAULT_CONCURRENCY,
            min_interval: DEFAULT_MIN_INTERVAL,
        }
    }
}

/// 一个站点的限流器：信号量 + 最近一次请求时间。
struct SiteGate {
    semaphore: Arc<Semaphore>,
    /// 最近一次请求的时刻。`None` 表示「这个站点还没请求过」。
    ///
    /// 曾经这里用「当前时刻减去一小时」当作「很久以前」的哨兵值。
    /// 但 `Instant` 的零点是**开机时刻**，所以只要系统 uptime 不到一小时，
    /// `Instant::now() - Duration::from_secs(3600)` 就会下溢并 panic。
    /// 而 release 构建是 `panic = "abort"`——用户重启电脑后打开本工具点扫描，
    /// 进程直接消失，连日志都来不及写。
    ///
    /// 用 `Option` 表达「没有上一次」是唯一不会踩到这个坑的写法：
    /// 不需要伪造一个过去的时间点。
    timing: std::sync::Mutex<SiteTiming>,
    config: std::sync::Mutex<ThrottleConfig>,
}

#[derive(Default)]
struct SiteTiming {
    last_request: Option<Instant>,
    deferred: Option<(Instant, Duration)>,
}

impl SiteTiming {
    fn backoff_remaining(&self, now: Instant) -> Duration {
        self.deferred.map_or(Duration::ZERO, |(started, delay)| {
            delay.saturating_sub(now.saturating_duration_since(started))
        })
    }
}

/// 所有站点的限流器集合。
///
/// 内部是 `Arc<Mutex<HashMap>>`：外层 `Arc` 让限流器可以被克隆到多个
/// 并发任务里而**共享同一份状态**。这点很关键——如果克隆复制出一份新的
/// map，每个任务就有自己独立的信号量，「按站点限流」立刻失效，
/// 并发上限变成「任务数 × 站点上限」。
///
/// 只在取站点信息时短暂加锁；实际等待发生在信号量上，不会长时间占着 map 锁。
#[derive(Clone)]
pub struct SiteLimiter {
    gates: Arc<std::sync::Mutex<HashMap<String, Arc<SiteGate>>>>,
    default_config: ThrottleConfig,
}

impl SiteLimiter {
    pub fn new(default_config: ThrottleConfig) -> Self {
        Self {
            gates: Arc::new(std::sync::Mutex::new(HashMap::new())),
            default_config,
        }
    }

    /// 为一个站点单独设置参数。
    ///
    /// **同步方法，不是 async。** 它只做一次 HashMap 插入，没有任何 await 点。
    /// 之前写成 async 逼得调用方在 async 上下文里用 `block_on` 去调它，
    /// 而 tokio 的 `block_on` 在「已进入 runtime 的线程」上调用会直接 panic
    /// （"Cannot start a runtime from within a runtime"），
    /// 配上 release 的 `panic = "abort"` 就是进程无声消失。
    ///
    /// 内部用 `std::sync::Mutex`：临界区只有一次插入，不会跨 await，
    /// 用同步锁既正确又省掉一个 async 边界。
    pub fn configure(&self, site: &str, config: ThrottleConfig) {
        let mut gates = self
            .gates
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        gates.insert(
            site.to_string(),
            Arc::new(SiteGate {
                semaphore: Arc::new(Semaphore::new(config.concurrency)),
                timing: std::sync::Mutex::new(SiteTiming::default()),
                config: std::sync::Mutex::new(config),
            }),
        );
    }

    /// 仅在没有正在使用或等待该站点许可的请求时调整并发。
    /// 保留信号量和退避时间，避免不同代际同时放行。
    pub fn set_concurrency_if_idle(&self, site: &str, concurrency: usize) -> bool {
        let mut gates = self
            .gates
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let gate = gates.entry(site.to_string()).or_insert_with(|| {
            Arc::new(SiteGate {
                semaphore: Arc::new(Semaphore::new(self.default_config.concurrency)),
                timing: std::sync::Mutex::new(SiteTiming::default()),
                config: std::sync::Mutex::new(self.default_config.clone()),
            })
        });
        if Arc::strong_count(gate) != 1 {
            return false;
        }
        let mut config = gate
            .config
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let wanted = concurrency.max(1);
        if wanted > config.concurrency {
            gate.semaphore.add_permits(wanted - config.concurrency);
        } else {
            let removed = gate.semaphore.forget_permits(config.concurrency - wanted);
            if removed != config.concurrency - wanted {
                return false;
            }
        }
        config.concurrency = wanted;
        true
    }

    /// 返回该站点当前配置的并发上限，而非此刻剩余的许可数。
    pub(crate) fn concurrency(&self, site: &str) -> usize {
        self.gate(site)
            .config
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .concurrency
    }

    /// 延后该站点的新请求，不影响其他站点或已经在途的请求。
    ///
    /// 多个响应并发报告限流时只延长等待，不会缩短已有退避。
    pub fn defer(&self, site: &str, duration: Duration) {
        let gate = self.gate(site);
        let mut timing = gate
            .timing
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let now = Instant::now();
        if duration > timing.backoff_remaining(now) {
            timing.deferred = Some((now, duration));
        }
    }

    pub(crate) fn backoff_remaining(&self, site: &str) -> Duration {
        self.gate(site)
            .timing
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .backoff_remaining(Instant::now())
    }

    fn gate(&self, site: &str) -> Arc<SiteGate> {
        let mut gates = self
            .gates
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Arc::clone(gates.entry(site.to_string()).or_insert_with(|| {
            Arc::new(SiteGate {
                semaphore: Arc::new(Semaphore::new(self.default_config.concurrency)),
                timing: std::sync::Mutex::new(SiteTiming::default()),
                config: std::sync::Mutex::new(self.default_config.clone()),
            })
        }))
    }

    /// 取得一个访问许可。
    ///
    /// 返回的 guard 持有信号量许可，drop 时自动释放。调用方只需要
    /// 在请求期间持有它，不需要显式释放。
    pub async fn acquire(&self, site: &str) -> Permit {
        let permit = self.acquire_slot(site).await;
        loop {
            let wait = permit.wait_to_start();
            if wait.is_zero() {
                return permit;
            }
            tokio::time::sleep(wait).await;
        }
    }

    pub(crate) async fn acquire_slot(&self, site: &str) -> Permit {
        let gate = self.gate(site);
        let semaphore = Arc::clone(&gate.semaphore);

        // 只有信号量被 close 时才会拿不到许可。
        //
        // 注意：`SiteLimiter` 自己的信号量**从不 close**——取消扫描时关的是
        // `InflightLimiter` 那一个（见本文件下半部分）。两层各有自己的
        // 生命周期，混在一起会让「取消一次之后站点限流永久失效」。
        // 万一真拿到 None（理论上不该发生），照常放行而不是让调用方永久卡住。
        let permit = semaphore.clone().acquire_owned().await.ok();

        Permit {
            _guard: permit,
            _semaphore: semaphore,
            gate,
        }
    }
}

/// 访问许可。持有期间表示「正在访问该站点」。
pub struct Permit {
    _guard: Option<tokio::sync::OwnedSemaphorePermit>,
    _semaphore: Arc<Semaphore>,
    gate: Arc<SiteGate>,
}

impl Permit {
    /// 可立即发送时记录启动时刻，否则返回仍需等待的时长。
    pub(crate) fn wait_to_start(&self) -> Duration {
        self.wait_to_start_before(None).unwrap_or(Duration::ZERO)
    }

    pub(crate) fn wait_to_start_before(&self, deadline: Option<Instant>) -> Option<Duration> {
        let mut timing = self
            .gate
            .timing
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let now = Instant::now();
        let min_interval = self
            .gate
            .config
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .min_interval;
        let interval_wait = timing.last_request.map_or(Duration::ZERO, |prev| {
            min_interval.saturating_sub(now.duration_since(prev))
        });
        let wait = interval_wait.max(timing.backoff_remaining(now));
        if deadline.is_some_and(|deadline| {
            now >= deadline || wait >= deadline.saturating_duration_since(now)
        }) {
            return None;
        }
        if wait.is_zero() {
            timing.last_request = Some(now);
            timing.deferred = None;
        }
        Some(wait)
    }
}

/* ───────────────────────── 数据源级：全局在途上限 ───────────────────────── */

/// 默认的全局在途上限。
///
/// 2026-11-05 改为 12（单站点 3 路 × 4 个来源）。
///
/// 原来的 8 是按「单站点 4 路」算的：4 × 4 = 16 的理论峰值压到 8，
/// 让「四个站点各跑两个」成为常态。现在单站点上限降到 3，
/// 四站点全开的理论峰值就是 12，把它当上限正好**既不浪费也不超发**：
///
/// - 小于 12（比如继续留 8）：四个站点无法同时跑满各自的 3 路，
///   站点限流形同虚设，整体会被这一层串行拖慢——而用户这次要的正是变快。
/// - 大于 12：允许某几个站点超额占用额度，等于变相突破单站点 3 路。
///
/// **它不替代站点限流**：单站点该等 0.5 秒的仍然要等 0.5 秒，
/// 这一层只保证「总共别同时开太多」。
pub const DEFAULT_MAX_INFLIGHT: usize = 12;

/// 全局在途请求数上限。
///
/// ## 为什么需要它（与 `SiteLimiter` 的分工）
///
/// `SiteLimiter` 管的是「**某个站点**同时收到几个请求、间隔多久」——
/// 它的保护对象是对方服务器。但本机自己也有限度：同时开着的 socket、
/// TLS 会话、响应缓冲区都要占内存与句柄。四个站点各 4 并发时，
/// 站点限流一个都不会报警，本机却要同时维护 16 条连接。
///
/// 所以这一层管的是「**全局**同时有多少请求在飞」，保护对象是本机。
///
/// ## 为什么需要 `close()`，以及为什么必须能重建
///
/// 用户点「取消扫描」时，光靠取消标志不够：**已经卡在信号量上等待的任务
/// 根本走不到检查标志那一步**——它们要等前面那些请求跑完才轮到自己，
/// 而那可能要几十秒。`Semaphore::close()` 会让所有等待者立刻拿到
/// `Err(AcquireError)`，从而真正停下来。
///
/// ⚠ **`close()` 是永久的**：tokio 的信号量一旦关闭，之后所有
/// `acquire` 都立刻返回错误，没法「重新打开」。所以下一次扫描**必须**
/// 换一个新的信号量，否则第二次扫描会表现为「一个请求都不发」或者
/// 「永久卡住」——两种都极难归因，因为日志里只会显示「扫描开始」。
///
/// 内部按扫描代际持有信号量和取消通知，[`Self::rebuild_if_closed`]
/// 在发现已关闭时换一个新的代际。旧代际的等待者仍能观察到取消，
/// 不会因为下一次扫描重建了信号量而继续执行。
#[derive(Clone)]
pub struct InflightLimiter {
    /// 容量。重建时用同一个值，避免「取消一次之后上限变松/变紧」。
    capacity: usize,
    /// 当前的信号量。**整体替换**而不是就地改，因为 `Semaphore` 没有「重新打开」。
    ///
    /// 用 `std::sync::Mutex` 而不是 `tokio::sync::Mutex`：临界区只有
    /// 「读一个 Arc / 换一个 Arc」，不含任何 await。用异步锁会逼调用方
    /// 在 async 上下文里再 await 一次，纯属自找麻烦。
    current: Arc<std::sync::Mutex<Arc<InflightGeneration>>>,
}

struct InflightGeneration {
    semaphore: Arc<Semaphore>,
    cancelled: tokio::sync::watch::Sender<bool>,
}

impl InflightGeneration {
    fn new(capacity: usize) -> Self {
        let (cancelled, _) = tokio::sync::watch::channel(false);
        Self {
            semaphore: Arc::new(Semaphore::new(capacity)),
            cancelled,
        }
    }
}

/// 固定扫描代次的取消票据，重建全局额度不会让旧票据重新生效。
/// 可在阻塞文件读取或备用查询前检查，不持有任何在途许可。
#[derive(Clone)]
pub struct InflightTicket(Arc<InflightGeneration>);

impl InflightTicket {
    pub(crate) async fn cancelled(&self) {
        let mut receiver = self.0.cancelled.subscribe();
        if *receiver.borrow_and_update() {
            return;
        }
        let _ = receiver.changed().await;
    }

    pub(crate) async fn acquire(&self) -> Option<InflightPermit> {
        self.0
            .semaphore
            .clone()
            .acquire_owned()
            .await
            .ok()
            .map(|permit| InflightPermit {
                _permit: Some(permit),
                generation: Arc::clone(&self.0),
            })
    }

    /// 查询捕获代次是否已取消；不受下一轮扫描重建的影响。
    pub fn is_closed(&self) -> bool {
        self.0.semaphore.is_closed()
    }
}

impl InflightLimiter {
    /// 用给定上限创建。
    ///
    /// `capacity` 为 0 会被抬到 1：容量 0 的信号量永远拿不到许可，
    /// 等于把「所有请求都卡死」写进配置。宁可给 1 也不接受 0。
    pub fn new(capacity: usize) -> Self {
        let capacity = capacity.max(1);
        Self {
            capacity,
            current: Arc::new(std::sync::Mutex::new(Arc::new(InflightGeneration::new(
                capacity,
            )))),
        }
    }

    /// 用默认上限创建。
    pub fn with_default() -> Self {
        Self::new(DEFAULT_MAX_INFLIGHT)
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// 当前还剩多少额度。只用于测试与诊断，不参与判定。
    pub fn available_permits(&self) -> usize {
        let sem = self.snapshot();
        sem.semaphore.available_permits()
    }

    /// 当前信号量是否已被关闭。只用于测试与诊断。
    pub fn is_closed(&self) -> bool {
        self.snapshot().semaphore.is_closed()
    }

    /// 取当前信号量的一份引用。
    fn snapshot(&self) -> Arc<InflightGeneration> {
        Arc::clone(
            &self
                .current
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
    }

    /// 取得一个在途许可。
    ///
    /// 返回 `None` 表示**本次扫描已被取消**（信号量在等待期间或之前被 close），
    /// 调用方应当直接放弃这次请求，而不是照常发出去。
    ///
    /// ## 为什么这里**不**自动重建（重要）
    ///
    /// 直觉上「发现已关闭就顺手换一个新的」很贴心，实际会让取消功能失效：
    /// 用户点了停止 → 扫描 `close()` → 但取消之后还在排队的任务继续调
    /// `acquire`，每次都会自动重建一个信号量并成功拿到许可 → 请求照发不误。
    /// 表现就是「按钮点了、程序还在联网」，最伤信任的一种。
    ///
    /// 所以这里的选择是：**已关闭就快速失败**（立刻返回 `None`，绝不 hang），
    /// 重建的责任交给扫描生命周期的起点（`Scanner::run` 与 `start_scan`），
    /// 它们每次都会调 [`Self::rebuild_if_closed`]。
    ///
    /// 两条性质分别有测试守着：
    /// - `关闭后获取立刻返回取消而不是卡住`（取消要能真正生效）
    /// - `关闭后重建仍能正常获取许可`（下一次扫描不能被永久废掉）
    ///
    /// **不是 `block_on`，也不该被包进 `block_on`**：这是纯 async 方法，
    /// 在 tokio 运行时里直接 `.await` 即可。曾经 `SiteLimiter::configure`
    /// 被写成 async 逼出过 `block_on`，那次在已进入 runtime 的线程上
    /// 直接 panic，配上 `panic = "abort"` 就是「点一下扫描、进程消失」。
    pub async fn acquire(&self) -> Option<InflightPermit> {
        self.ticket().acquire().await
    }

    /// 捕获当前扫描代次，供多阶段操作持续观察同一次取消。
    pub fn ticket(&self) -> InflightTicket {
        InflightTicket(self.snapshot())
    }

    /// 关闭当前信号量，唤醒所有等待者。
    ///
    /// 只应在「取消扫描」时调用。关闭之后必须靠
    /// [`Self::rebuild_if_closed`] 换新的（下一次扫描开始时调）。
    pub fn close(&self) {
        let guard = self
            .current
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.semaphore.close();
        guard.cancelled.send_replace(true);
        tracing::info!("已关闭在途信号量，等待中的请求将被唤醒");
    }

    /// 若当前信号量已关闭则换一个新的，返回是否真的重建了。
    ///
    /// **每次扫描开始时必须调一次。** 这是「取消之后还能再扫」的关键：
    /// 少了它，第二次扫描的所有请求都会立刻拿到 `None`，表现为
    /// 「扫描跑完了但一条都没查」——而用户看到的只是「结果全是待确认」。
    pub fn rebuild_if_closed(&self) -> bool {
        let mut guard = self
            .current
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !guard.semaphore.is_closed() {
            return false;
        }
        *guard = Arc::new(InflightGeneration::new(self.capacity));
        tracing::info!(
            capacity = self.capacity,
            "已重建在途信号量，本次扫描可正常发请求"
        );
        true
    }
}

/// 在途许可。持有期间计入全局在途数，drop 时自动归还。
pub struct InflightPermit {
    _permit: Option<tokio::sync::OwnedSemaphorePermit>,
    generation: Arc<InflightGeneration>,
}

impl InflightPermit {
    pub(crate) fn is_cancelled(&self) -> bool {
        self.generation.semaphore.is_closed()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 取消票据跨重建仍绑定旧扫描代次() {
        let limiter = InflightLimiter::new(1);
        let old = limiter.ticket();
        assert!(!old.is_closed());
        limiter.close();
        assert!(old.is_closed());
        assert!(limiter.rebuild_if_closed());
        assert!(!limiter.is_closed());
        assert!(old.is_closed(), "重建不得掩盖旧代次的取消");
        let current = limiter.ticket();
        assert!(!current.is_closed());
        limiter.close();
        assert!(current.is_closed());
        assert!(old.is_closed());
    }

    #[tokio::test]
    async fn 不同来源使用独立并发限制() {
        let limiter = SiteLimiter::new(ThrottleConfig {
            concurrency: 1,
            min_interval: Duration::ZERO,
        });
        assert!(limiter.set_concurrency_if_idle("mcmod", 1));
        assert!(limiter.set_concurrency_if_idle("modrinth", 4));
        let mcmod = limiter.acquire("mcmod").await;
        let mut modrinth = Vec::new();
        for _ in 0..4 {
            modrinth.push(limiter.acquire("modrinth").await);
        }
        assert!(
            tokio::time::timeout(Duration::from_millis(30), limiter.acquire("mcmod"))
                .await
                .is_err()
        );
        assert!(
            tokio::time::timeout(Duration::from_millis(30), limiter.acquire("modrinth"))
                .await
                .is_err()
        );
        drop((mcmod, modrinth));
        assert!(limiter.set_concurrency_if_idle("mcmod", 2));
        let a = limiter.acquire("mcmod").await;
        let b = limiter.acquire("mcmod").await;
        assert!(
            tokio::time::timeout(Duration::from_millis(30), limiter.acquire("mcmod"))
                .await
                .is_err()
        );
        drop((a, b));
    }

    #[tokio::test]
    async fn 站点并发只能空闲时调整且保留退避() {
        let limiter = SiteLimiter::new(ThrottleConfig {
            concurrency: 1,
            min_interval: Duration::ZERO,
        });
        let held = limiter.acquire("mcmod").await;
        assert!(!limiter.set_concurrency_if_idle("mcmod", 3));
        drop(held);
        limiter.defer("mcmod", Duration::from_millis(150));
        assert!(limiter.set_concurrency_if_idle("mcmod", 3));
        assert!(
            tokio::time::timeout(Duration::from_millis(30), limiter.acquire("mcmod"))
                .await
                .is_err()
        );
        tokio::time::sleep(Duration::from_millis(160)).await;
        let first = limiter.acquire("mcmod").await;
        let second = limiter.acquire("mcmod").await;
        let third = limiter.acquire("mcmod").await;
        assert!(
            tokio::time::timeout(Duration::from_millis(30), limiter.acquire("mcmod"))
                .await
                .is_err()
        );
        assert!(!limiter.set_concurrency_if_idle("mcmod", 1));
        drop((first, second, third));
        assert!(limiter.set_concurrency_if_idle("mcmod", 1));
        let held = limiter.acquire("mcmod").await;
        assert!(
            tokio::time::timeout(Duration::from_millis(30), limiter.acquire("mcmod"))
                .await
                .is_err()
        );
        drop(held);
    }
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[tokio::test]
    async fn 并发不超过配置上限() {
        let limiter = SiteLimiter::new(ThrottleConfig {
            concurrency: 2,
            min_interval: Duration::ZERO,
        });
        limiter.configure(
            "t",
            ThrottleConfig {
                concurrency: 2,
                min_interval: Duration::ZERO,
            },
        );

        let in_flight = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));

        let barrier = Arc::new(tokio::sync::Barrier::new(9));
        let mut handles = Vec::new();
        for _ in 0..8 {
            let limiter = limiter.clone();
            let in_flight = Arc::clone(&in_flight);
            let peak = Arc::clone(&peak);
            let barrier = Arc::clone(&barrier);
            handles.push(tokio::spawn(async move {
                barrier.wait().await;
                let _permit = limiter.acquire("t").await;
                let now = in_flight.fetch_add(1, Ordering::SeqCst) + 1;
                peak.fetch_max(now, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(30)).await;
                in_flight.fetch_sub(1, Ordering::SeqCst);
            }));
        }
        barrier.wait().await;
        for handle in handles {
            handle.await.expect("任务不得异常退出");
        }

        assert_eq!(peak.load(Ordering::SeqCst), 2, "应真实并发且不超过上限");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn 并发请求和额度积压后仍保持最小间隔() {
        let interval = Duration::from_millis(100);
        let limiter = SiteLimiter::new(ThrottleConfig {
            concurrency: 2,
            min_interval: interval,
        });
        let first = limiter.acquire("t").await;
        let second = limiter.acquire("t").await;
        let barrier = Arc::new(tokio::sync::Barrier::new(5));
        let mut handles = Vec::new();
        for _ in 0..4 {
            let limiter = limiter.clone();
            let barrier = Arc::clone(&barrier);
            handles.push(tokio::spawn(async move {
                barrier.wait().await;
                let _permit = limiter.acquire("t").await;
                Instant::now()
            }));
        }
        barrier.wait().await;
        tokio::time::sleep(Duration::from_millis(180)).await;
        drop((first, second));

        let mut times = Vec::new();
        for handle in handles {
            times.push(handle.await.expect("请求任务不得异常退出"));
        }
        times.sort_unstable();
        for pair in times.windows(2) {
            assert!(
                pair[1].duration_since(pair[0]) >= Duration::from_millis(85),
                "相邻许可时间过近：{:?}",
                pair[1].duration_since(pair[0])
            );
        }
    }

    #[tokio::test]
    async fn 取消等待不会占用未来时刻或遗失配额() {
        let interval = Duration::from_millis(200);
        let limiter = SiteLimiter::new(ThrottleConfig {
            concurrency: 1,
            min_interval: interval,
        });
        drop(limiter.acquire("t").await);
        let cancelled = {
            let limiter = limiter.clone();
            tokio::spawn(async move { limiter.acquire("t").await })
        };
        tokio::time::sleep(Duration::from_millis(30)).await;
        cancelled.abort();
        assert!(matches!(cancelled.await, Err(err) if err.is_cancelled()));
        tokio::time::sleep(interval).await;
        let permit = tokio::time::timeout(Duration::from_millis(100), limiter.acquire("t"))
            .await
            .expect("取消后不应保留额度或预定时间");
        drop(permit);
    }

    #[tokio::test(start_paused = true)]
    async fn 不同站点互不阻塞() {
        let limiter = SiteLimiter::new(ThrottleConfig {
            concurrency: 1,
            min_interval: Duration::from_millis(200),
        });

        let first = limiter.acquire("site-a").await;
        let mut same = std::pin::pin!(limiter.acquire("site-a"));
        let mut other = std::pin::pin!(limiter.acquire("site-b"));
        assert!(
            std::future::poll_fn(|cx| std::task::Poll::Ready(same.as_mut().poll(cx).is_pending()))
                .await
        );
        let second =
            std::future::poll_fn(|cx| std::task::Poll::Ready(other.as_mut().poll(cx))).await;
        assert!(
            second.is_ready(),
            "站点 A 持有唯一许可时，站点 B 仍可同时取得许可"
        );
        drop((first, second));
    }

    #[tokio::test]
    async fn 站点退避被克隆和已排队请求共享且不影响其他站点() {
        let limiter = SiteLimiter::new(ThrottleConfig {
            concurrency: 3,
            min_interval: Duration::ZERO,
        });
        let waiting_slot = limiter.acquire_slot("mcmod").await;
        let clone = limiter.clone();
        clone.defer("mcmod", Duration::from_millis(300));
        assert!(waiting_slot.wait_to_start() > Duration::from_millis(200));
        let other = tokio::time::timeout(Duration::from_millis(100), limiter.acquire("other"))
            .await
            .expect("其他站点不应受退避影响");
        drop(other);
        assert!(
            tokio::time::timeout(Duration::from_millis(60), limiter.acquire("mcmod"))
                .await
                .is_err()
        );
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(waiting_slot.wait_to_start().is_zero());
    }

    #[tokio::test]
    async fn 后来的较短退避不会缩短已有保护期() {
        let limiter = SiteLimiter::new(ThrottleConfig {
            concurrency: 3,
            min_interval: Duration::ZERO,
        });
        limiter.defer("mcmod", Duration::from_secs(3));
        limiter.clone().defer("mcmod", Duration::from_millis(1));
        let slot = limiter.acquire_slot("mcmod").await;
        assert!(slot.wait_to_start() > Duration::from_secs(2));
    }

    #[tokio::test]
    async fn 极大退避不会造成时钟溢出() {
        let limiter = SiteLimiter::new(ThrottleConfig {
            concurrency: 1,
            min_interval: Duration::ZERO,
        });
        limiter.defer("mcmod", Duration::MAX);
        let slot = limiter.acquire_slot("mcmod").await;
        assert!(slot.wait_to_start() > Duration::ZERO);
    }

    /* ── 数据源级在途上限 ── */

    #[tokio::test]
    async fn 在途数不超过上限() {
        let limiter = InflightLimiter::new(2);

        // 先占满两个额度
        let a = limiter.acquire().await.expect("未关闭时应当能拿到许可");
        let b = limiter.acquire().await.expect("未关闭时应当能拿到许可");
        assert_eq!(limiter.available_permits(), 0);

        // 第三个必须等待：用带超时的 acquire 验证「真的在等」
        let pending = tokio::time::timeout(Duration::from_millis(80), limiter.acquire()).await;
        assert!(pending.is_err(), "额度用完时第三次获取必须阻塞");

        // 释放一个之后应当立刻能拿到
        drop(a);
        assert_eq!(limiter.available_permits(), 1);
        let c = tokio::time::timeout(Duration::from_millis(500), limiter.acquire())
            .await
            .expect("释放额度后应当能拿到")
            .expect("未关闭");
        drop((b, c));
    }

    /// **核心回归测试**：取消（close）之后，下一次扫描必须还能正常发请求。
    ///
    /// 曾经担心的写法是「close 之后复用同一个信号量」——那会让第二次扫描的
    /// 每一个请求都立刻失败，表现为「扫描跑完了但一条都没查」，
    /// 而日志里只有「扫描开始」。这条测试直接钉住「重建之后能用」。
    #[tokio::test]
    async fn 关闭后重建仍能正常获取许可() {
        let limiter = InflightLimiter::new(2);

        // 第一次扫描：正常拿到许可，然后被取消（close）
        let first = limiter.acquire().await.expect("第一次应当能拿到");
        limiter.close();
        assert!(limiter.is_closed(), "close 之后应当处于关闭状态");
        drop(first);

        // close 是永久的：不重建的话拿不到
        assert!(
            limiter.acquire().await.is_none(),
            "close 之后、重建之前，获取必须返回 None（表示已取消）"
        );

        // 下一次扫描开始时重建
        assert!(limiter.rebuild_if_closed(), "已关闭时应当真的重建");
        assert!(!limiter.is_closed(), "重建后不该还是关闭状态");
        assert_eq!(limiter.available_permits(), 2, "重建后额度应当满额");

        // 重建之后必须能正常拿到许可——这是本测试的重点
        let again = limiter.acquire().await.expect("重建后必须能拿到许可");
        drop(again);

        // 没关闭时 rebuild 是空操作，不能每次都换新的（那会让上限翻倍）
        assert!(!limiter.rebuild_if_closed(), "未关闭时不该重建");
    }

    /// 调用方忘了重建也不能永久卡住：`acquire` 会快速失败而不是 hang。
    ///
    /// 这条守的是「漏调 `rebuild_if_closed` 时的行为是**可诊断的**」：
    /// 返回 `None` 让调用方记一条警告，比无声 hang 好得多。
    #[tokio::test]
    async fn 忘记重建时表现为快速失败而不是卡住() {
        let limiter = InflightLimiter::new(3);
        limiter.close();

        let got = tokio::time::timeout(Duration::from_millis(500), limiter.acquire())
            .await
            .expect("不能卡住");
        assert!(got.is_none(), "已关闭时应当快速失败");

        // 显式重建之后就恢复正常——这是「下一次扫描能跑」的正路
        assert!(limiter.rebuild_if_closed());
        assert!(
            limiter.acquire().await.is_some(),
            "重建之后必须能正常拿到许可"
        );
    }

    /// 关闭信号量必须**唤醒**正在等待的任务，而不是让它们干等。
    ///
    /// 这是取消功能的实质：用户点停止时，卡在信号量上的任务要立刻退出，
    /// 而不是等前面那些请求跑完（可能几十秒）。
    #[tokio::test]
    async fn 关闭会唤醒等待中的任务() {
        let limiter = InflightLimiter::new(1);
        let held = limiter.acquire().await.expect("应当能拿到唯一额度");

        let waiter = {
            let limiter = limiter.clone();
            tokio::spawn(async move { limiter.acquire().await.is_none() })
        };

        // 给它一点时间真正进入等待
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!waiter.is_finished(), "额度被占满时应当还在等待");

        limiter.close();

        // 关闭后应当**立刻**返回，而不是等到超时
        let cancelled = tokio::time::timeout(Duration::from_secs(2), waiter)
            .await
            .expect("close 必须唤醒等待者，不能让它干等到超时")
            .expect("等待任务不该 panic");
        assert!(cancelled, "被 close 唤醒时应当返回 None（表示已取消）");

        drop(held);
    }

    /// 关闭之后获取必须**立刻**返回 `None`，绝不能卡住。
    ///
    /// 这是取消功能能真正生效的前提：用户点停止后，还在排队的任务不能
    /// 傻等前面那些请求跑完，也不能「自动重建一个信号量继续发请求」。
    #[tokio::test]
    async fn 关闭后获取立刻返回取消而不是卡住() {
        let limiter = InflightLimiter::new(2);
        limiter.close();

        let got = tokio::time::timeout(Duration::from_millis(500), limiter.acquire())
            .await
            .expect("关闭之后获取必须立刻返回，不能挂住");

        assert!(
            got.is_none(),
            "关闭之后必须返回 None——若这里拿到许可，说明 acquire 偷偷重建了信号量，\
             取消功能会因此失效（点了停止还在联网）"
        );
    }

    /// 容量 0 会被抬到 1。
    ///
    /// 容量 0 的信号量永远拿不到许可，等于把「所有请求永久卡死」写进配置。
    #[tokio::test]
    async fn 容量为零被抬到一() {
        let limiter = InflightLimiter::new(0);
        assert_eq!(limiter.capacity(), 1);
        assert!(
            limiter.acquire().await.is_some(),
            "容量 0 被抬到 1 之后应当能拿到许可"
        );
    }

    /// 克隆共享同一份信号量。
    ///
    /// 若克隆复制出独立信号量，全局在途上限会被放大成「克隆数 × 上限」——
    /// 与 `SiteLimiter` 踩过的那个坑是同一类。
    #[tokio::test]
    async fn 克隆共享同一份额度() {
        let limiter = InflightLimiter::new(1);
        let clone = limiter.clone();

        let held = limiter.acquire().await.expect("应当能拿到");
        let pending = tokio::time::timeout(Duration::from_millis(80), clone.acquire()).await;
        assert!(
            pending.is_err(),
            "克隆必须共享同一份额度，否则全局上限会翻倍"
        );

        drop(held);
    }

    /// 契约：所有来源统一的并发与间隔（2026-11-05 用户拍板 3 路 / 0.5 秒）。
    ///
    /// 这两条被钉在测试里，是因为它们是**用户明确要求的行为**：
    /// - 调高并发会让 MC百科 的软限流更容易触发（实测 8 并发时 5/8 中招）；
    /// - 调高前必须先重测一遍命中率，不能顺手改。
    #[test]
    fn 并发与间隔按用户要求统一为_3_路_0豆5秒() {
        assert_eq!(DEFAULT_CONCURRENCY, 3, "用户要求所有源统一 3 路");
        assert_eq!(
            DEFAULT_MIN_INTERVAL,
            Duration::from_millis(500),
            "用户要求请求间隔 0.5 秒"
        );

        // 三个构造入口必须给出同一组值，否则「统一」只是名义上的。
        for (name, cfg) in [
            ("default", ThrottleConfig::default()),
            ("api", ThrottleConfig::api()),
            ("scrape", ThrottleConfig::scrape()),
        ] {
            assert_eq!(cfg.concurrency, DEFAULT_CONCURRENCY, "{name} 的并发未统一");
            assert_eq!(
                cfg.min_interval, DEFAULT_MIN_INTERVAL,
                "{name} 的间隔未统一"
            );
        }
    }

    /// 全局在途上限必须能容纳「四个站点各跑满 3 路」。
    ///
    /// 留得太小（比如原来的 8）会让站点限流形同虚设：
    /// 四个站点抢 8 个全局额度，谁也跑不满自己的 3 路，整体被这一层串行拖慢。
    #[test]
    fn 全局在途上限容得下四个站点各三路() {
        assert_eq!(
            DEFAULT_MAX_INFLIGHT,
            DEFAULT_CONCURRENCY * 4,
            "全局上限应当等于「单站点并发 × 站点数」，否则站点限流不生效"
        );
    }
}
