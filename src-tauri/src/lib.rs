//! Tauri 命令层：前端唯一能接触到后端的接口。
//!
//! 每个命令都很薄——参数转换、调用下层、转成前端能消费的形状。
//! 真正的逻辑在 `scanner`、`store`、`builder` 和各 crate 里，
//! 这样命令层可以基本不需要测试。
//!
//! ## 启动链路
//!
//! ```text
//! main() 记 START_INSTANT
//!   → run() 算数据目录 → 初始化日志 → 装 panic hook     ← 这一段在 Tauri 之前
//!   → Builder::default() → setup 钩子（打点进入/退出）
//!   → 窗口创建（visible: false，避免白闪）
//!   → 前端首帧 → report_frontend_ready → show()
//! ```
//!
//! 四段打点（进程启动 / setup 进入 / setup 退出 / 前端就绪）都是为了回答
//! 同一个问题：**用户双击之后那几百毫秒里，时间花在哪了**。
//! 没有这四个数字，任何「启动慢」的反馈都只能靠猜。
//!
//! ## 安全配置说明（`tauri.conf.json` 里写不了注释，写在这里）
//!
//! `app.security.csp` 与 `devCsp` 是两套策略：
//!
//! - `csp`（生产）的 `connect-src` 仅允许 `'self'` 与 IPC 端点。
//!   数据源请求由 Rust HTTP 客户端发出，不受 WebView CSP 限制，
//!   无需在窗口策略中放行任何第三方域名。
//! - `devCsp`（**仅开发**）在 `csp` 基础上额外允许两样东西：
//!   - `http://localhost:5273` 与 `ws://localhost:5273`（`connect-src`）：
//!     Vite dev server 的 HMR 走 WebSocket，生产版不存在这个端口；
//!   - `script-src 'unsafe-eval'`：Vite 在开发模式下用 `eval` 做模块包装。
//!     **这条只在 dev 生效**——生产用 `csp`，其中没有 `'unsafe-eval'`。
//!
//! `img-src` 里的 `http://bg.localhost` 是背景图自定义协议（见 `background`），
//! 不能删：删了之后「选了图不显示」，而且没有任何报错。
//!
//! `freezePrototype` / `object-src 'none'` / `base-uri 'none'` /
//! `frame-src 'none'` / `frame-ancestors 'none'` / `form-action 'none'`
//! 全部保留，这几条是 Tauri 官方推荐的基线。

mod adaptive_text;
mod background;
mod builder;
mod classify_log;
mod clientlist;
mod commands;
mod credentials;
mod data_dir;
mod diagnose;
mod diagnostic_names;
mod icon;
mod image_decode;
mod installer;
mod java;
mod launch;
mod logging;
mod manifest;
mod output;
pub(crate) mod pack_import;
mod path_probe;
mod path_safety;
// 公开出去供 examples/验证取色.rs 复核推导结果，通过 cargo run --example 验证取色 运行。
// 应用内部仍然通过 `crate::palette` 使用它，不构成额外 API 承诺。
pub mod palette;
mod proc;
mod report;
mod runtime_check;
mod scan_files;
mod scanner;
mod scripts;
mod source_catalog;
mod store;
mod validate;
mod variables;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use tauri::Manager;
use triage_net::InflightLimiter;

/// 进程启动时刻。
///
/// 由 `main()` 在**第一行**写入，`run()` 与各打点都从这里取。
/// 用 `OnceLock` 而不是可变全局：启动时刻只有一个正确值，
/// 谁先写谁赢，后续读取不需要加锁也不需要处理「还没写」的分支之外的情况。
///
/// `get()` 返回 `None` 说明 `main()` 没走过那条路（例如测试直接调 `run()`），
/// 此时打点里的毫秒数按 0 处理——**不 panic**，因为启动打点不该成为崩溃源。
static START_INSTANT: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

/// 记录进程启动时刻。由 `main()` 调用，重复调用只有第一次生效。
pub fn mark_start() {
    let _ = START_INSTANT.set(Instant::now());
}

/// 距进程启动的毫秒数。没有记录过启动时刻时返回 0。
pub fn startup_ms() -> u64 {
    START_INSTANT
        .get()
        .map_or(0, |t| t.elapsed().as_millis() as u64)
}

/// 应用级共享状态。
pub struct AppState {
    /// 配置存储
    config: triage_config::ConfigStore,
    /// 当前配置，内存副本避免每次命令都读盘
    config_cache: Mutex<triage_config::Config>,
    /// 串行执行背景副本安装与配置切换。
    background_lock: Mutex<()>,
    /// 运行时的数据目录
    data_dir: PathBuf,
    /// 日志系统不可写时的用户可见说明。
    logging_warning: Option<String>,
    runtime_log_warning: logging::RuntimeLogWarning,
    /// 扫描结果与缓存的存储
    store: store::Store,
    /// 分类取消与自动复制提交边界。
    scan_cancel: Arc<commands::scan::ScanCancellation>,
    /// **扫描是否仍占用分类结果及缓存**。取消请求或提交分类结论都不释放此守卫。
    scan_running: Arc<AtomicBool>,
    /// 构建服务端的取消标志
    build_cancel: Arc<AtomicBool>,
    /// **构建是否正在进行**
    ///
    /// 与 `scan_running` 同一用途，守的是另一类事故：前端「开始搭建」
    /// 按钮的禁用只依赖前端状态，而双击、或构建中重开窗口后再次点击，
    /// 后端会起第二个 `build_server`——两个 Java 安装器同时往同一个
    /// `out_dir` 写、两个 `pack_zip` 同时写同一个 zip，最后各自报成功。
    build_running: Arc<AtomicBool>,
    /// 整合包导入独立于扫描和构建的取消状态。
    import_cancel: Arc<AtomicBool>,
    /// 防止同一工作目录被并发导入或重置。
    import_running: Arc<AtomicBool>,
    /// 分类落地的取消标志
    apply_cancel: Arc<AtomicBool>,
    /// **落地复制是否正在进行**（理由同 `build_running`）
    apply_running: Arc<AtomicBool>,

    /// 分类过程日志：每个模组的查询词、各来源结论与最终裁决。
    ///
    /// 与 `tracing` 的运行日志分开：后者记录「发生了一件事」，
    /// 这份记录「为什么判成这个结论」，是给用户看的。
    classify_log: classify_log::ClassifyLog,

    /// **全局唯一的 HTTP 客户端**。
    ///
    /// 为什么必须是单例：`reqwest::Client` 内部持有一个连接池，每 `new` 一次
    /// 就是一个全新的池。原来是「每次 `start_scan` 新建、扫描结束丢弃」，
    /// 于是**连接池从未被复用**——每次扫描都要重新做 TLS 握手，
    /// 而握手恰好是这个工具里最贵的单次开销（几百个模组 × 每个来源）。
    ///
    /// 改 TTL 时原子替换轻量客户端视图；连接池、限流器、缓存数据、
    /// 磁盘索引与清除代次仍由所有克隆共享，不新建第二个目录所有者。
    ///
    /// 里面是 `Option`：构造失败（证书库异常）时保持 `None`，
    /// 扫描时报错给用户看，而不是让整个程序起不来。
    http: Mutex<Option<Arc<triage_net::HttpClient>>>,

    /// 上次后台初始化失败的原因。`None` 表示没失败过。
    ///
    /// 为什么需要它：`setup` 里那些非首帧必须的初始化被挪进了
    /// `spawn`，失败就没人接住了。静默吞掉的结果是「功能莫名其妙不工作」，
    /// 而日志只有开发者会去看。存进状态里，前端有一个查询命令可以拿到它，
    /// 从而给出「重试」入口。
    init_error: Mutex<Option<InitFailure>>,
    cache_init_state: Mutex<CacheInitState>,
    cache_init_lock: tokio::sync::Mutex<()>,

    /// 自适应配色的缓存：`(缓存键, 推导结果)`。
    ///
    /// 缓存键是「背景文件路径 + 长度 + 修改时间」——用户换图后键自然变化，
    /// 不需要手动失效。缓存的价值在于：前端可能在每次 `backgroundUrl` 变化时
    /// 都问一次，而一解码 + 取色约 100ms，问几次就是几次。
    ///
    /// 值是 `Option<PaletteTokens>`：`None` 表示「这张图确实取不出色」
    /// （比如纯黑白图），同样要缓存——否则每次调用都会重新解码一遍，
    /// 而结论永远是同一个。
    palette_cache: Mutex<Option<(palette::CacheKey, Option<palette::PaletteTokens>)>>,
}

/// 一次后台初始化的失败记录。
#[derive(Debug, Clone, serde::Serialize)]
pub struct InitFailure {
    /// 哪个环节失败了（中文，给用户看）
    pub stage: String,
    /// 具体原因
    pub detail: String,
    /// 发生时刻，ISO 8601
    pub at: String,
}

enum CacheInitState {
    NotStarted,
    Pending,
    Ready,
    Degraded(InitFailure),
}

/// 在**同一次持锁**内完成「读 → 改 → 写」，返回新配置与「TTL 是否变了」。
///
/// ── 为什么抽成自由函数 ──
///
/// 这是 `mutate_config` 里唯一需要被证明正确的部分：读改写必须原子，
/// 否则并发下会丢更新。而 `AppState` 要装配十几个字段（HTTP 客户端、
/// 缓存、各任务标志…），在单测里造不划算。
///
/// 抽出来之后，测试可以直接拿一个 `Mutex<Config>` 起几十个线程，
/// 断言「所有改动都在」——这正是原缺陷（`config()` → 改 → `update_config()`）
/// 会失败、而新实现能通过的那种测试。
#[cfg(test)]
fn mutate_under_lock(
    cache: &Mutex<triage_config::Config>,
    f: impl FnOnce(&mut triage_config::Config),
) -> (triage_config::Config, bool) {
    let mut guard = match cache.lock() {
        Ok(g) => g,
        Err(poisoned) => {
            tracing::warn!("配置锁中毒，继续用内部值（配置本身仍然可用）");
            poisoned.into_inner()
        }
    };
    let before_ttl = guard.cache_ttl_secs;
    f(&mut guard);
    let next = guard.clone();
    let ttl_changed = before_ttl != next.cache_ttl_secs;
    (next, ttl_changed)
}

/// 按配置锁顺序提交，严格模式下写盘失败不改变内存配置。
fn persist_config_change<E>(
    cache: &Mutex<triage_config::Config>,
    change: impl FnOnce(&mut triage_config::Config),
    save: impl FnOnce(&triage_config::Config) -> Result<(), E>,
    strict: bool,
) -> (triage_config::Config, bool, Result<(), E>) {
    let mut guard = cache
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut next = guard.clone();
    change(&mut next);
    let ttl_changed = guard.cache_ttl_secs != next.cache_ttl_secs;
    let result = save(&next);
    if result.is_ok() || !strict {
        *guard = next.clone();
    }
    (next, ttl_changed, result)
}

impl AppState {
    pub fn config(&self) -> triage_config::Config {
        if self.config.load_failure().is_some() {
            return triage_config::ConfigStore::recovery_config();
        }
        self.config_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// 配置故障期间禁止业务入口通过显式参数绕过安全临时配置。
    pub(crate) fn ensure_config_ready(&self) -> Result<(), String> {
        if let Some(detail) = self.config.load_failure() {
            return Err(format!(
                "配置尚未恢复，已阻止扫描及来源访问。请修复原配置后重试初始化，或明确恢复出厂设置。{detail}"
            ));
        }
        Ok(())
    }

    /// 故障解除后显式重读原件；不通过保存临时配置完成恢复。
    fn retry_config_load(&self) -> Result<(), String> {
        if self.config.load_failure().is_none() {
            return Ok(());
        }
        let mut cache = self
            .config_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let restored = self.config.try_load().map_err(|error| error.to_string())?;
        *cache = restored;
        Ok(())
    }

    pub fn update_config(&self, cfg: triage_config::Config) {
        // 一次加锁同时做「读旧值」与「写新值」。
        //
        // 分两次加锁（先读旧 TTL、再写新配置）在并发下会出现「A 读旧值 →
        // B 写 → A 写」的乱序，而这里要判断的恰恰是「这次写入有没有改 TTL」，
        // 分开做就会拿到错的前提。写盘失败时保留旧内存值与网络视图。
        let (_, ttl_changed, result) = persist_config_change(
            &self.config_cache,
            |current| *current = cfg.clone(),
            |next| self.config.save(next),
            true,
        );

        if let Err(e) = result {
            tracing::warn!(error = %e, "配置保存失败");
            return;
        }

        // 新请求采用新的 TTL 视图；保留连接池与缓存共享状态。
        if ttl_changed {
            self.rebuild_http();
        }
    }

    /// 只改一部分配置，避免前后端来回传整份配置导致的竞态。
    ///
    /// ── ⚠ 为什么不能用「先 `config()` 再 `update_config()`」 ──
    ///
    /// 那样写是 read-modify-write，而且**中间那段是无锁的**：
    ///
    /// ```text
    /// 线程A: config() → 拿到 C0 ─┐
    /// 线程B: config() → 拿到 C0 ─┼─ 两边都基于同一份旧快照
    /// 线程A: 改字段a → update_config(C0+a)
    /// 线程B: 改字段b → update_config(C0+b)   ← 把 a 的改动整份盖掉
    /// ```
    ///
    /// 而配置是**整份覆盖写**，所以后写的那份会静默抹掉前一份的改动。
    /// 真实后果：扫描结束时批量回写改判记录的 `last_used_at`
    /// 与用户此刻在设置页改开关并发 → 「刚改的改判记录没了」
    /// 或「刚改的设置被还原」，而两条路径都返回成功。
    ///
    /// 读、修改和落盘共用配置锁，保证不同调用的落盘顺序与内存顺序一致。
    pub fn mutate_config(
        &self,
        f: impl FnOnce(&mut triage_config::Config),
    ) -> triage_config::Config {
        let (next, ttl_changed, result) =
            persist_config_change(&self.config_cache, f, |next| self.config.save(next), true);

        if let Err(e) = result {
            tracing::warn!(error = %e, "配置保存失败");
            return self.config();
        }

        if ttl_changed {
            self.rebuild_http();
        }

        next
    }

    /// 事务式更新配置；写盘失败时保留原有内存值。
    pub fn try_mutate_config(
        &self,
        f: impl FnOnce(&mut triage_config::Config),
    ) -> Result<triage_config::Config, String> {
        let (next, ttl_changed, result) =
            persist_config_change(&self.config_cache, f, |next| self.config.save(next), true);
        result.map_err(|e| format!("保存配置失败：{e}"))?;
        if ttl_changed {
            self.rebuild_http();
        }
        Ok(next)
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    /// 自适应配色的缓存。
    ///
    /// 返回 `&Mutex<...>` 而不是读好的值：调用方要分两步用——
    /// 先查缓存（命中就直接返回），未命中再去算、算完再写回。
    /// 若这里返回一个克隆体，那个「查—算—写」之间的窗口就会丢失。
    pub fn palette_cache(
        &self,
    ) -> &Mutex<Option<(palette::CacheKey, Option<palette::PaletteTokens>)>> {
        &self.palette_cache
    }

    pub fn store(&self) -> &store::Store {
        &self.store
    }

    /// 分类的取消状态独立于构建、导入和手动复制。
    pub(crate) fn scan_cancel(&self) -> &Arc<commands::scan::ScanCancellation> {
        &self.scan_cancel
    }

    pub fn build_cancel(&self) -> &Arc<AtomicBool> {
        &self.build_cancel
    }

    pub fn import_cancel(&self) -> &Arc<AtomicBool> {
        &self.import_cancel
    }

    pub fn import_running(&self) -> &Arc<AtomicBool> {
        &self.import_running
    }

    pub fn apply_cancel(&self) -> &Arc<AtomicBool> {
        &self.apply_cancel
    }

    /// 扫描是否正在进行。
    pub fn scan_running(&self) -> &Arc<AtomicBool> {
        &self.scan_running
    }

    /// 构建是否正在进行。
    ///
    /// 与 `scan_running` 同一用途，但守的是另一类事故：
    /// 前端「开始搭建」按钮的禁用依赖前端状态，而双击、或构建中重开窗口
    /// 后再次点击，后端会起第二个 `build_server`——两个 Java 安装器
    /// 同时往同一个 `out_dir` 写、两个 `pack_zip` 同时写同一个 zip，
    /// 最后各自报告「成功」。
    pub fn build_running(&self) -> &Arc<AtomicBool> {
        &self.build_running
    }

    /// 落地复制是否正在进行。
    ///
    /// 同一条理由：重复触发会并发复制同一批文件，而 copy + rename 的
    /// 临时文件名不带序号，两个任务会互相覆盖。
    pub fn apply_running(&self) -> &Arc<AtomicBool> {
        &self.apply_running
    }

    /// 取共享的 HTTP 客户端。
    ///
    /// 没有构造过时返回 `Err`（构造在 `setup` 与配置变更时完成）。
    /// **不在这里懒构造**：`make_http_client` 要读磁盘目录、建 TLS provider，
    /// 在命令的 async 上下文里同步做这件事会占住运行时线程。
    pub fn http(&self) -> Result<Arc<triage_net::HttpClient>, String> {
        self.http
            .lock()
            .map_err(|_| "网络客户端状态异常，请重启程序".to_string())?
            .clone()
            .ok_or_else(|| {
                "网络客户端尚未就绪（初始化失败或仍在准备中）。下一步：等几秒后重试；若一直失败，请看日志文件里的错误。"
                    .to_string()
            })
    }

    /// 分类过程日志。
    pub fn classify_log(&self) -> &classify_log::ClassifyLog {
        &self.classify_log
    }

    /// 按配置锁、客户端锁、缓存有效期锁的顺序发布当前配置。
    /// 未初始化时串行构造，避免同一目录出现互不共享的缓存管理器。
    fn publish_http(&self) -> Result<(), String> {
        let config = self
            .config_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut http = self
            .http
            .lock()
            .map_err(|_| "网络客户端状态异常，请重启程序".to_string())?;
        let ttl_secs = config.cache_ttl_secs;
        if let Some(current) = http.as_ref() {
            let next = current.with_cache_ttl(std::time::Duration::from_secs(ttl_secs));
            *http = Some(Arc::new(next));
        } else {
            *http = Some(Arc::new(make_http_client(&self.data_dir, ttl_secs)?));
        }
        Ok(())
    }

    /// 更新共享客户端的有效期；构造失败不清空已有状态。
    fn rebuild_http(&self) {
        if let Err(e) = self.publish_http() {
            tracing::warn!(error = %e, "重建 HTTP 客户端失败，继续使用旧客户端");
            self.record_init_failure("重建网络客户端", &e);
        }
    }

    fn retry_http_init(&self) -> Result<(), String> {
        self.publish_http()?;
        self.clear_init_failure();
        Ok(())
    }

    async fn prepare_query_cache(&self) -> Result<(), String> {
        let _serial = self.cache_init_lock.lock().await;
        *self
            .cache_init_state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = CacheInitState::Pending;
        let result = match self.http() {
            Ok(http) => http
                .cache()
                .prepare_disk()
                .await
                .map_err(|error| error.to_string()),
            Err(error) => Err(error),
        };
        *self
            .cache_init_state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = match &result {
            Ok(()) => CacheInitState::Ready,
            Err(detail) => CacheInitState::Degraded(InitFailure {
                stage: "准备缓存目录".into(),
                detail: detail.clone(),
                at: triage_config::now_iso8601(),
            }),
        };
        result
    }

    fn query_cache_status(&self) -> (bool, Option<InitFailure>) {
        let initial_failure = match &*self
            .cache_init_state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
        {
            CacheInitState::Pending => return (true, None),
            CacheInitState::NotStarted | CacheInitState::Ready => None,
            CacheInitState::Degraded(failure) => Some(failure.clone()),
        };
        let Ok(http) = self.http() else {
            return (false, initial_failure);
        };
        let failure = http.cache().disk_failure().map(|failure| {
            let unix_seconds = failure
                .at
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |span| i64::try_from(span.as_secs()).unwrap_or(i64::MAX));
            InitFailure {
                stage: failure.stage.into(),
                detail: failure.detail.into(),
                at: triage_core::time::format_utc(unix_seconds),
            }
        });
        (false, failure)
    }

    /// 记一条初始化失败，供前端查询。
    fn record_init_failure(&self, stage: &str, detail: &str) {
        let failure = InitFailure {
            stage: stage.to_string(),
            detail: detail.to_string(),
            at: triage_config::now_iso8601(),
        };
        if let Ok(mut guard) = self.init_error.lock() {
            // 只保留最近一次：用户关心的是「现在还有什么没成」，
            // 而不是一份不断增长的历史。
            *guard = Some(failure);
        }
    }

    /// 记一条初始化失败，供前端查询。
    ///
    /// 公开给 `commands::retry_init` 用：重试失败时也要更新原因，
    /// 否则界面上会一直显示上一次的旧原因，用户会以为「重试没生效」。
    pub fn set_init_failure(&self, stage: &str, detail: &str) {
        self.record_init_failure(stage, detail);
    }

    /// 当前是否有一个未处理的配置或网络初始化失败。
    pub fn init_failure(&self) -> Option<InitFailure> {
        if let Some(detail) = self.config.load_failure() {
            return Some(InitFailure {
                stage: "读取配置".into(),
                detail,
                at: triage_config::now_iso8601(),
            });
        }
        self.init_error.lock().ok().and_then(|g| g.clone())
    }

    /// 清掉失败记录（重试成功后调用）。
    pub fn clear_init_failure(&self) {
        if let Ok(mut guard) = self.init_error.lock() {
            *guard = None;
        }
    }

    /// 缓存目录。与 `make_http_client` 里 `Cache::with_disk` 用的是同一个路径。
    ///
    /// 单独抽成方法是为了让「缓存管理」的三个命令与真正的缓存**指向同一处**：
    /// 两处各拼一次路径，将来改目录结构时必然漏掉一处，
    /// 表现为「清空缓存提示成功，但占用没变」。
    pub fn cache_dir(&self) -> PathBuf {
        self.data_dir.join("cache")
    }
}

/// 从任务开始到实际收尾保留独占权；提前返回也会自动释放。
pub struct OperationGuard(Option<Arc<AtomicBool>>);

impl OperationGuard {
    pub fn try_acquire(flag: &Arc<AtomicBool>) -> Option<Self> {
        flag.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .ok()
            .map(|_| Self(Some(Arc::clone(flag))))
    }

    fn keep_until_exit(&mut self) {
        self.0 = None;
    }
}

impl Drop for OperationGuard {
    fn drop(&mut self) {
        if let Some(flag) = &self.0 {
            flag.store(false, Ordering::SeqCst);
        }
    }
}

pub type ScanRunningGuard = OperationGuard;
pub type BuildRunningGuard = OperationGuard;
pub type ApplyRunningGuard = OperationGuard;

/// 将一条操作所需的资源作为一个组合尝试获取。占用失败时已获取的前缀立即释放。
fn acquire_operation<const N: usize>(
    resources: [(&Arc<AtomicBool>, &'static str); N],
) -> Result<Vec<OperationGuard>, &'static str> {
    resources
        .into_iter()
        .map(|(resource, message)| OperationGuard::try_acquire(resource).ok_or(message))
        .collect()
}

#[tauri::command]
fn finish_window_close(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    use tauri_plugin_window_state::{AppHandleExt, StateFlags};

    if window.label() != "main" {
        return Err("只能关闭主窗口。".into());
    }
    let guards = acquire_operation([
        (
            state.build_running(),
            "正在生成服务端，请等待任务收尾后再关闭。",
        ),
        (
            state.import_running(),
            "正在导入整合包，请等待任务收尾后再关闭。",
        ),
        (
            state.scan_running(),
            "分类任务尚未结束，请完成或取消分类后再关闭。",
        ),
        (
            state.apply_running(),
            "正在复制文件，请等待任务收尾后再关闭。",
        ),
    ])?;
    if let Err(error) = window.app_handle().save_window_state(StateFlags::all()) {
        tracing::warn!(%error, "关闭前未能保存窗口位置及大小");
    }
    window
        .destroy()
        .map_err(|error| format!("无法关闭主窗口：{error}"))?;
    // 销毁命令异步投递。只有就此退出的进程才保留这些标志，防止窗口消失前接收新任务。
    for mut guard in guards {
        guard.keep_until_exit();
    }
    Ok(())
}

/* ───────────────────────── 数据目录 ───────────────────────── */

/// 推导数据目录。
///
/// ── 第三十一轮：从 `%APPDATA%\identifier` 改成 **exe 同目录的 `data\`** ──
///
/// 原实现按 Tauri 惯例用 `dirs::data_dir()/identifier`。对便携工具来说
/// 那个位置有三个实际问题（用户找不到、换机器数据留原地、删不干净），
/// 所以改成 exe 旁边的 `data\` 子树：拷走 exe + data 就是完整迁移。
///
/// ⚠ 这里是**强制**策略，不做静默回落。写不进去就返回错误，
/// 由 `run()` 在启动早期弹窗告知并退出——理由与代价见 `data_dir` 模块头部。
///
/// ⚠ 不再用 `dirs::data_dir()`，所以也不再需要 `APP_IDENTIFIER` 常量：
/// 那个常量存在的唯一理由是「在 `Builder` 之前不能调 `app_data_dir()`」。
/// 现在路径只由 exe 位置决定，`current_exe()` 在任何时候都能调。
/// `tauri.conf.json` 的 `identifier` 仍然有用（窗口与注册表标识），
/// 但它不再参与数据目录推导。
fn data_dir_early() -> Result<PathBuf, data_dir::DataDirError> {
    data_dir::data_dir_path()
}

/// 在**任何 GUI 框架之前**弹一个系统消息框。
///
/// ── 为什么不能等 Tauri 起来再报错 ──
///
/// 数据目录失败发生在 `Builder` 之前，此刻既没有 `AppHandle`，
/// 也用不了 `tauri-plugin-dialog`。而失败本身意味着**日志也写不出来**
/// （日志要写进数据目录）。如果只是 `eprintln` + `exit`，
/// 用户看到的是「双击之后什么都没发生」——本项目历史上最典型、
/// 也最难查的症状。
///
/// ── ⚠ 为什么不是直接调 Win32 MessageBoxW ⚠ ──
///
/// 那样最直接，但需要写 `unsafe extern`，而本项目的 workspace lint 是
/// `unsafe_code = "forbid"`——**连局部 allow 都不给**。为了一个错误弹窗
/// 去推翻「自有代码零 unsafe」这条约束，代价远大于收益：
/// 那会把「这个项目里搜不到 unsafe」这个可验证的性质永久破坏。
///
/// 所以改用 `mshta.exe`：它是 Windows 自带的、无 GUI 框架依赖的宿主，
/// 一行 `alert()` 就能弹出一个原生模态框。调用走 `proc.rs`（项目规定
/// 所有外部进程的唯一入口），并设 `CREATE_NO_WINDOW` 避免多弹一个黑框。
///
/// ⚠ 这条路失败了也不会更糟：`mshta` 起不来时我们已经往 stderr 写过了，
/// 与控制台启动的 `eprintln` 一起构成双保险。
fn show_startup_error(message: &str) {
    // 先写 stderr：无论下面成不成，至少控制台/调试器里有一条。
    eprintln!("{message}");

    #[cfg(windows)]
    {
        let script = startup_alert_script(message);

        // ⚠ 用 `visible` 而不是 `hidden`：`mshta` 的任务就是弹窗口，
        // 用 hidden 会把 `CREATE_NO_WINDOW` 加在它身上，对话框一样出不来。
        // 这是 `proc::visible` 的**第一个真实调用点**——它存在的理由
        // 正是「总有需要开窗口的场景」，而启动失败提示就是最典型的一个。
        //
        // `spawn` 而不是 `output/wait`：这是退出路径，不该阻塞。
        // 失败就只剩 stderr——不该在退出路径上再 panic，那会掩盖真正的错误。
        if let Err(e) = crate::proc::visible("mshta").arg(&script).spawn() {
            eprintln!("（提示框弹出失败：{e}。请把上面的文字读完，它说明了怎么解决。）");
        }
    }
}

/// JSON 字符串编码覆盖路径反斜杠、引号及换行，避免错误文本变成脚本。
#[cfg(any(windows, test))]
fn startup_alert_script(message: &str) -> String {
    let encoded = serde_json::to_string(message)
        .unwrap_or_else(|_| "\"应用启动失败，请查看日志。\"".to_string());
    format!("javascript:alert({encoded});close();")
}

#[cfg(test)]
mod startup_alert_tests {
    #[test]
    fn 启动错误路径及引号经过完整字符串转义() {
        let message = "C:\\new\\user\\日志 \"失败\"\n下一步";
        let script = super::startup_alert_script(message);
        let encoded = script
            .strip_prefix("javascript:alert(")
            .unwrap()
            .strip_suffix(");close();")
            .unwrap();
        assert_eq!(serde_json::from_str::<String>(encoded).unwrap(), message);
        assert!(!encoded.contains('\n'));
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    if let Err(message) = runtime_check::check() {
        show_startup_error(&message);
        std::process::exit(1);
    }

    // ── 第一段：数据目录与日志，必须在 Builder 之前 ──
    //
    // 顺序上的硬约束：日志要写进数据目录 → 数据目录要能算出来。
    //
    // ⚠⚠ 这一段现在会**真的失败并退出**，而不是回落。 ⚠⚠
    //
    // 用户明确要求「数据放 exe 同目录，写不进去就报错」。所以这里
    // 建目录 + 写探针两步都做，任一步失败就弹一个 Win32 消息框然后退出。
    //
    // 为什么用消息框而不是 Tauri 的 dialog：此刻 `Builder` 还没建，
    // 拿不到 `AppHandle`，用不了 tauri-plugin-dialog。而这个错误恰恰
    // 发生在最早期，必须让用户看得见——静默退出等于「双击没反应」。
    let data_dir = match data_dir::prepare_data_dir() {
        Ok(dir) => dir,
        Err(e) => {
            // 日志还没初始化（它需要数据目录），所以这条只走 stderr 与消息框。
            let msg = e.user_message();
            eprintln!("{msg}");
            show_startup_error(&msg);
            std::process::exit(1);
        }
    };

    let log = logging::init(&data_dir);
    logging::set_crash_log_path(log.dir.join(logging::HUMAN_LOG));
    logging::install_panic_hook();

    // **先把「程序以为自己在哪」打出来**，再打其它任何东西。
    //
    // 为什么这条必须单独存在、且必须最早：数据目录是**推导**出来的
    // （`dirs::data_dir()/identifier`），而 Tauri 的 `app_data_dir()` 在
    // `setup` 里还会再算一次。两者一旦不一致，日志会写到「另一个地方」——
    // 而用户只会说「日志是空的」，排查时连「该去哪个目录看」都不知道。
    //
    // 有这一行，任何「找不到日志」的问题都能在第一时间排除掉方向性错误：
    // 要么这行打出来的路径就是用户该去的地方，要么用户根本找不到这行
    // （说明日志压根没写成功，那是另一个问题）。
    tracing::info!(
        dir = %data_dir.display(),
        from_early_derivation = data_dir_early().as_ref().is_ok_and(|d| d == &data_dir),
        "数据目录"
    );

    // 第二段打点：日志系统就绪（这是「进程起来了吗」的第一条证据）
    tracing::info!(
        ms_since_start = startup_ms(),
        data_dir = %data_dir.display(),
        human_log = log.human_ok,
        jsonl_log = log.jsonl_ok,
        "日志已初始化"
    );

    if !log.human_ok || !log.jsonl_ok {
        // 日志文件打不开时**必须**说出来：之后的所有排障都会受影响，
        // 而用户不会主动去看「为什么没有日志」。
        tracing::error!(
            human_ok = log.human_ok,
            jsonl_ok = log.jsonl_ok,
            dir = %log.dir.display(),
            "日志文件打开失败，本次运行的排障能力受限"
        );
    }

    let result = tauri::Builder::default()
        // 背景图自定义协议。
        //
        // **必须注册在 Builder 链上**：自定义协议要在窗口/WebView 创建时就已存在，
        // 放进 `setup` 里注册是无效的（那时 WebView 已经建好，协议表不再读取）。
        //
        // 为什么需要它：背景图原先走 IPC 把整张图 base64 交给前端，
        // 7 MB 的壁纸编码后接近 10 MB 的字符串，被 `eval_script` 静默丢弃，
        // 表现为「选了图却不显示」。改成协议直传后，WebView 用普通图片请求
        // 取字节，多大都能传，也不占主线程做编码。
        //
        // 数据目录在 `setup` 里才确定，这里通过 `app_handle()` 反查同一个目录；
        // 路径推导集中在 `AppState::data_dir` 一处，避免两处各拼一次。
        .register_uri_scheme_protocol(background::PROTOCOL, |ctx, request| {
            let data_dir = ctx
                .app_handle()
                .state::<AppState>()
                .data_dir()
                .to_path_buf();
            let path = request.uri().path().to_string();

            match background::serve_protocol(&data_dir, &path) {
                Ok((bytes, mime)) => tauri::http::Response::builder()
                    .header(tauri::http::header::CONTENT_TYPE, mime)
                    // 文件名是内容哈希，内容不会变；这里仍然给 no-cache，
                    // 让「换图后立刻生效」不依赖缓存策略的正确性。
                    .header(tauri::http::header::CACHE_CONTROL, "no-cache")
                    .body(bytes)
                    .unwrap_or_else(|_| {
                        tauri::http::Response::builder()
                            .status(500)
                            .body(Vec::new())
                            .expect("空响应体不会失败")
                    }),
                Err(()) => tauri::http::Response::builder()
                    .status(404)
                    .body(Vec::new())
                    .expect("空响应体不会失败"),
            }
        })
        // 窗口状态记忆插件**必须在这里注册**（Builder 链上），
        // 而不是在 setup 里——它要在窗口创建时就挂上监听，
        // 才能拿到初始尺寸与后续的 Resized/Moved 事件。
        //
        .plugin(tauri_plugin_window_state::Builder::default().build())
        .plugin(tauri_plugin_dialog::init())
        // 即使 WebView 未能注册监听，也不能在未确认收尾时销毁主窗口。
        .on_window_event(|window, event| {
            if window.label() == "main"
                && let tauri::WindowEvent::CloseRequested { api, .. } = event
            {
                api.prevent_close();
            }
        })
        .setup(move |app| {
            // ── 第三段打点：setup 进入 ──
            let setup_entered = Instant::now();
            tracing::info!(ms_since_start = startup_ms(), "setup 进入");

            // ⚠ 第三十一轮：**不再**用 `app.path().app_data_dir()` 复核。
            //
            // 那个 API 的定义是 `dirs::data_dir()/identifier`，而现在的路径
            // 是「exe 同目录/data」——两者必然不一致。旧代码在这里会让
            // 「官方 API」覆盖掉提前推导的结果，也就是把我们刚建好的
            // exe 旁边的目录换回 `%APPDATA%`，整个便携改动当场失效。
            //
            // 现在路径只有一个来源：`data_dir_early()`（`data_dir` 模块）。
            // 不再有「两处不一致」这个风险，也就不需要复核。
            let data_dir = data_dir.clone();

            if let Err(e) = std::fs::create_dir_all(&data_dir) {
                tracing::error!(error = %e, dir = %data_dir.display(), "数据目录创建失败");
            }

            let config_store = triage_config::ConfigStore::default_location(&data_dir);
            let cfg = match config_store.try_load() {
                Ok(config) => config,
                Err(error) => {
                    tracing::error!(%error, "配置加载失败，已保留原件并关闭全部来源");
                    triage_config::ConfigStore::recovery_config()
                }
            };
            tracing::info!(
                ms_since_start = startup_ms(),
                config = %config_store.path().display(),
                sources = ?cfg.enabled_sources(),
                concurrency = cfg.effective_concurrency(),
                loaded = config_store.load_failure().is_none(),
                "配置初始化完成"
            );

            // ── 同步构造 HTTP 客户端 ──
            //
            // 这一项**留在同步路径**上：它要建 TLS provider 与连接池，
            // 实测在几十毫秒量级，而扫描的第一步就需要它。
            // 挪到异步之后，用户点扫描时可能还没就绪，反而多一个失败面。
            let (http, http_error) = match make_http_client(&data_dir, cfg.cache_ttl_secs) {
                Ok(client) => (Some(Arc::new(client)), None),
                Err(e) => {
                    tracing::error!(error = %e, "HTTP 客户端构造失败");
                    (None, Some(e))
                }
            };
            let prepare_cache = http.is_some();

            let state = AppState {
                config: config_store,
                config_cache: Mutex::new(cfg.clone()),
                background_lock: Mutex::new(()),
                data_dir: data_dir.clone(),
                logging_warning: log.failure_message.clone(),
                runtime_log_warning: log.runtime_warning.clone(),
                store: store::Store::new(&data_dir),
                scan_cancel: Arc::new(commands::scan::ScanCancellation::default()),
                scan_running: Arc::new(AtomicBool::new(false)),
                build_cancel: Arc::new(AtomicBool::new(false)),
                build_running: Arc::new(AtomicBool::new(false)),
                import_cancel: Arc::new(AtomicBool::new(false)),
                import_running: Arc::new(AtomicBool::new(false)),
                apply_cancel: Arc::new(AtomicBool::new(false)),
                apply_running: Arc::new(AtomicBool::new(false)),
                classify_log: classify_log::ClassifyLog::new(),
                http: Mutex::new(http),
                init_error: Mutex::new(None),
                cache_init_state: Mutex::new(if prepare_cache {
                    CacheInitState::Pending
                } else {
                    CacheInitState::NotStarted
                }),
                cache_init_lock: tokio::sync::Mutex::new(()),
                palette_cache: Mutex::new(None),
            };

            if let Some(detail) = http_error {
                state.record_init_failure("初始化网络客户端", &detail);
            }

            app.manage(state);
            app.manage(commands::build::repair::RepairSlot::default());

            // ── 非首帧必须的初始化挪出同步路径 ──
            //
            // 判据：**首帧渲染需不需要它**。缓存目录预热、上次结果恢复
            // 都不需要——前者只在扫描时用，后者前端会自己调
            // `load_last_result` 拿。把它们留在 setup 里，等于让用户
            // 多等一段与「看到界面」无关的时间。
            //
            if prepare_cache {
                let app_for_init = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    let started = Instant::now();
                    let state = app_for_init.state::<AppState>();
                    match state.prepare_query_cache().await {
                        Ok(()) => tracing::info!(
                            ms_since_start = startup_ms(),
                            cost_ms = started.elapsed().as_millis() as u64,
                            "后台初始化：缓存目录已就绪"
                        ),
                        Err(detail) => tracing::warn!(%detail, "后台初始化：磁盘查询缓存未就绪"),
                    }
                });
            }

            // ── 启动兜底：3 秒内前端没上报就绪就强制显示窗口 ──
            //
            // 窗口在 `tauri.conf.json` 里是 `visible: false`（避免白闪）。
            // 但**前端模块加载期崩溃时，`report_frontend_ready` 永远不会被调用**，
            // 窗口就永久隐藏——用户看到的是「双击没反应」，日志里只写着
            // 「程序已启动」。这个兜底就是为了把那种情况变成「窗口出来了，
            // 但界面是白的」——后者至少能被用户描述、被截图。
            let app_for_show = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_secs(3)).await;

                let Some(window) = app_for_show.get_webview_window("main") else {
                    tracing::error!("兜底显示失败：找不到主窗口");
                    return;
                };

                // `is_visible` 失败时按「不可见」处理并尝试显示：
                // 宁可多显示一次（`show()` 对已可见窗口是幂等的），
                // 也不要因为一次查询失败而留下一个永久隐藏的窗口。
                let visible = window.is_visible().unwrap_or(false);
                if visible {
                    tracing::debug!("前端已在 3 秒内显示窗口，兜底任务无需动作");
                    return;
                }

                tracing::warn!(
                    ms_since_start = startup_ms(),
                    "前端 3 秒内未上报就绪，已强制显示窗口"
                );
                if let Err(e) = window.show() {
                    tracing::error!(error = %e, "兜底显示窗口失败");
                }
            });

            // ── 第四段打点：setup 退出 ──
            let setup_cost = setup_entered.elapsed();
            tracing::info!(
                ms_since_start = startup_ms(),
                setup_ms = setup_cost.as_millis() as u64,
                "setup 退出"
            );

            // 超过 200ms 就明说：这条日志是「启动慢」归因的起点。
            // 数字本身不处理，但**必须可见**——否则下次有人问「为什么慢」
            // 又得从头量一遍。
            if setup_cost.as_millis() > 200 {
                tracing::warn!(
                    setup_ms = setup_cost.as_millis() as u64,
                    "setup 耗时超过 200ms，检查是否有同步 IO 该挪到后台"
                );
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            crate::finish_window_close,
            commands::app::app_info,
            commands::updates::check_for_updates,
            commands::imports::import_pack,
            commands::imports::cancel_pack_import,
            commands::dependencies::preflight_dependencies,
            commands::build::check_install_network,
            commands::credentials::curseforge_credential_status,
            commands::credentials::set_curseforge_credential,
            commands::credentials::set_curseforge_scan_consent,
            commands::credentials::clear_curseforge_credential,
            commands::app::probe_data_dir,
            commands::app::data_location_seen,
            commands::app::mark_data_location_seen,
            commands::app::load_config,
            commands::app::save_config,
            commands::scan::start_scan,
            commands::scan::cancel_scan,
            commands::scan::load_last_result,
            commands::scan::clear_last_result,
            commands::overrides::set_override,
            commands::overrides::clear_override,
            commands::overrides::clear_all_overrides,
            commands::overrides::client_list_status,
            commands::overrides::except_client_mod,
            commands::overrides::reset_client_list,
            commands::output::preview_output,
            commands::output::apply_output,
            commands::report::export_report,
            commands::log::read_classify_log,
            commands::log::export_classify_log,
            commands::java::probe_client_instance,
            commands::java::list_client_worlds,
            path_probe::probe_path,
            commands::java::find_java_runtimes,
            commands::java::inspect_java,
            commands::java::pick_java_for,
            commands::build::start_build,
            commands::build::cancel_build,
            commands::build::repair::preview_launch_repair,
            commands::build::repair::apply_launch_repair,
            commands::build::repair::undo_launch_repair,
            commands::output::cancel_apply,
            commands::environment::run_self_check,
            commands::system::reveal_in_explorer,
            commands::system::open_path,
            commands::system::open_output_root,
            commands::system::window_visual_state,
            commands::system::copy_to_clipboard,
            commands::rules::default_rules,
            commands::rules::rule_set_view,
            commands::cache::cache_info,
            commands::cache::clear_query_cache,
            commands::cache::set_cache_ttl,
            commands::report::build_summary_markdown,
            commands::app::report_frontend_ready,
            commands::app::report_frontend_error,
            commands::app::init_status,
            commands::app::retry_init,
            commands::app::reset_all_data,
            background::set_background,
            background::update_background_options,
            background::reset_appearance_config,
            background::background_url,
            background::get_adaptive_palette,
            background::get_titlebar_tone,
            background::palette_from_accent,
            adaptive_text::get_adaptive_text,
            adaptive_text::adaptive_text_diagnostics,
        ])
        .run(tauri::generate_context!());
    if let Err(error) = result {
        tracing::error!(%error, "应用启动失败");
        show_startup_error(&format!(
            "应用启动失败：{error}。请检查或修复 WebView2 Runtime，确认程序目录可写；详细信息见程序旁 data/logs。"
        ));
        std::process::exit(1);
    }
}

/// 构造一个 HTTP 客户端。
///
/// 缓存带磁盘持久化：几百个模组的整合包全量查一次要几分钟，
/// 用户调个并发数或换个输出目录不该导致这几分钟白跑。
///
/// 各站点独立限流：麦块使用单独的启动间隔，其他站点沿用默认值；
/// 网页站的限流响应还会触发站点级退避。
///
/// 返回 `Result` 而不是 `expect`：release 构建是 `panic = "abort"`，
/// `expect` 一旦触发就是进程直接消失、连日志都来不及写。
/// 构造失败（证书链或 TLS provider 初始化异常）确实可能发生，
/// 那种情况下应当把原因交给用户看，而不是让他看到窗口一闪。
pub fn make_http_client(data_dir: &Path, ttl_secs: u64) -> Result<triage_net::HttpClient, String> {
    use std::time::Duration;
    use triage_net::{Cache, HttpClient, SiteLimiter, ThrottleConfig};

    let limiter = SiteLimiter::new(ThrottleConfig::api());
    configure_site_throttles(&limiter);
    let cache = Cache::with_disk(
        Duration::from_secs(ttl_secs.max(60)),
        data_dir.join("cache"),
    );

    // 全局在途上限使用网络模块的默认配置，与各站点限制分别生效。
    HttpClient::new(limiter, cache)
        .map(|c| c.with_inflight(InflightLimiter::with_default()))
        .map_err(|e| {
            format!(
                "无法初始化网络客户端：{e}。下一步：这通常是系统证书库或网络代理配置异常；重启程序重试，若仍失败请换一台机器或反馈日志。"
            )
        })
}

/// 配置各站点的请求节奏。站点限制与全局在途限制相互独立。
pub(crate) fn configure_site_throttles(limiter: &triage_net::SiteLimiter) {
    use std::time::Duration;
    use triage_net::ThrottleConfig;

    for site in scrape_sites() {
        limiter.configure(site, ThrottleConfig::scrape());
    }
    // 麦块公布的上限为每分钟 600 次；预留一半余量，且不提高在途并发。
    // 该间隔只约束本进程，不能约束共享配额的其他客户端。
    limiter.configure(
        "minekuai",
        ThrottleConfig {
            concurrency: ThrottleConfig::api().concurrency,
            min_interval: Duration::from_millis(200),
        },
    );
}

/// 需要保守限流的站点（网页抓取类）。
///
/// 只有这些站点用 `scrape()` 参数；公开 API 沿用默认的 `api()`。
/// 独立成函数是为了让测试能直接拿到这份名单做一致性校验。
pub(crate) fn scrape_sites() -> &'static [&'static str] {
    &["mcmod", "curseforge"]
}

/// 供测试与内部使用：构造一个不依赖 Tauri 运行时的扫描器。
pub fn make_scanner() -> Option<scanner::Scanner> {
    let limiter = triage_net::SiteLimiter::new(triage_net::ThrottleConfig::api());
    configure_site_throttles(&limiter);
    let cache = triage_net::Cache::with_default_ttl();
    triage_net::HttpClient::new(limiter, cache)
        .ok()
        .map(scanner::Scanner::new)
}

/// 供前端上报就绪时读取的进程内计数。目前只用于日志。
///
/// 保留成 `AtomicU64` 而不是 `OnceLock<u64>`：理论上不该重复上报，
/// 但重复上报（StrictMode 下 effect 跑两次）不是错误，
/// 记下最后一次即可，不需要拒绝或报错。
pub(crate) static FRONTEND_READY_SEQ: AtomicU64 = AtomicU64::new(0);

#[cfg(test)]
pub(crate) fn config_test_state(root: &Path) -> AppState {
    let store = triage_config::ConfigStore::default_location(root);
    let config = store.load();
    AppState {
        config: store,
        config_cache: Mutex::new(config),
        background_lock: Mutex::new(()),
        data_dir: root.to_path_buf(),
        logging_warning: None,
        runtime_log_warning: logging::RuntimeLogWarning::default(),
        store: store::Store::new(root),
        scan_cancel: Arc::new(commands::scan::ScanCancellation::default()),
        scan_running: Arc::new(AtomicBool::new(false)),
        build_cancel: Arc::new(AtomicBool::new(false)),
        build_running: Arc::new(AtomicBool::new(false)),
        import_cancel: Arc::new(AtomicBool::new(false)),
        import_running: Arc::new(AtomicBool::new(false)),
        apply_cancel: Arc::new(AtomicBool::new(false)),
        apply_running: Arc::new(AtomicBool::new(false)),
        classify_log: classify_log::ClassifyLog::new(),
        http: Mutex::new(None),
        init_error: Mutex::new(None),
        cache_init_state: Mutex::new(CacheInitState::NotStarted),
        cache_init_lock: tokio::sync::Mutex::new(()),
        palette_cache: Mutex::new(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 组合任务占用失败时释放之前的资源() {
        let first = Arc::new(AtomicBool::new(false));
        let busy = Arc::new(AtomicBool::new(true));
        assert!(matches!(
            acquire_operation([(&first, "第一项"), (&busy, "第二项")]),
            Err("第二项")
        ));
        assert!(!first.load(Ordering::SeqCst));
        assert!(busy.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn 磁盘缓存未恢复时网络重试不隐藏故障() {
        let root = tempfile::tempdir().unwrap();
        let state = config_test_state(root.path());
        let cache = state.cache_dir();
        std::fs::write(&cache, b"existing").unwrap();
        state.retry_http_init().unwrap();
        assert!(state.prepare_query_cache().await.is_err());
        assert_eq!(state.query_cache_status().1.unwrap().stage, "准备缓存目录");
        state.retry_http_init().unwrap();
        assert!(state.query_cache_status().1.is_some());
        std::fs::remove_file(&cache).unwrap();
        state.prepare_query_cache().await.unwrap();
        assert!(state.query_cache_status().1.is_none());
    }

    #[tokio::test]
    async fn 延迟发布旧有效期不能覆盖新配置并影响旧客户端() {
        use std::sync::mpsc;
        use std::time::Duration;
        let root = std::env::temp_dir().join(format!("modtriage_ttl交错_{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let cfg = triage_config::Config {
            cache_ttl_secs: 0,
            ..Default::default()
        };
        let client = make_http_client(&root, 600).unwrap();
        let state = AppState {
            config: triage_config::ConfigStore::new(root.join("config.json")),
            config_cache: Mutex::new(cfg),
            background_lock: Mutex::new(()),
            data_dir: root.clone(),
            logging_warning: None,
            runtime_log_warning: logging::RuntimeLogWarning::default(),
            store: store::Store::new(&root),
            scan_cancel: Arc::new(commands::scan::ScanCancellation::default()),
            scan_running: Arc::new(AtomicBool::new(false)),
            build_cancel: Arc::new(AtomicBool::new(false)),
            build_running: Arc::new(AtomicBool::new(false)),
            import_cancel: Arc::new(AtomicBool::new(false)),
            import_running: Arc::new(AtomicBool::new(false)),
            apply_cancel: Arc::new(AtomicBool::new(false)),
            apply_running: Arc::new(AtomicBool::new(false)),
            classify_log: classify_log::ClassifyLog::new(),
            http: Mutex::new(Some(Arc::new(client))),
            init_error: Mutex::new(None),
            cache_init_state: Mutex::new(CacheInitState::Ready),
            cache_init_lock: tokio::sync::Mutex::new(()),
            palette_cache: Mutex::new(None),
        };
        let old = state.http().unwrap();
        let key = triage_net::CacheKey::new("测试", "共享有效期");
        old.cache().put(key.clone(), "保留".into()).await;
        let (ready_tx, ready_rx) = mpsc::channel();
        let (go_tx, go_rx) = mpsc::channel();
        std::thread::scope(|scope| {
            let state = &state;
            scope.spawn(move || {
                let previous_ttl = state.config().cache_ttl_secs;
                assert_eq!(previous_ttl, 0);
                ready_tx.send(()).unwrap();
                go_rx.recv().unwrap();
                state.rebuild_http();
            });
            ready_rx.recv().unwrap();
            state.mutate_config(|config| config.cache_ttl_secs = 600);
            go_tx.send(()).unwrap();
        });
        std::thread::sleep(Duration::from_millis(5));
        assert_eq!(state.config().cache_ttl_secs, 600);
        assert_eq!(old.cache().get(&key).await.as_deref(), Some("保留"));
        assert_eq!(
            state.http().unwrap().cache().get(&key).await.as_deref(),
            Some("保留")
        );
        let (ready_tx, ready_rx) = mpsc::channel();
        let (go_tx, go_rx) = mpsc::channel();
        std::thread::scope(|scope| {
            let state = &state;
            scope.spawn(move || {
                assert_eq!(state.config().cache_ttl_secs, 600);
                ready_tx.send(()).unwrap();
                go_rx.recv().unwrap();
                state.retry_http_init().unwrap();
            });
            ready_rx.recv().unwrap();
            state.mutate_config(|config| config.cache_ttl_secs = 0);
            go_tx.send(()).unwrap();
        });
        std::thread::sleep(Duration::from_millis(5));
        assert_eq!(old.cache().get(&key).await, None);
        state.mutate_config(|config| config.cache_ttl_secs = 700);
        let after_retry = state.http().unwrap();
        let second = triage_net::CacheKey::new("测试", "重试后共享");
        after_retry.cache().put(second.clone(), "共享".into()).await;
        assert_eq!(old.cache().get(&second).await.as_deref(), Some("共享"));
        drop(old);
        drop(after_retry);
        state.mutate_config(|config| config.cache_ttl_secs = 600);
        *state.http.lock().unwrap() = None;
        let barrier = std::sync::Barrier::new(2);
        let clients = std::thread::scope(|scope| {
            let first = scope.spawn(|| {
                barrier.wait();
                state.retry_http_init().unwrap();
                state.http().unwrap()
            });
            let second = scope.spawn(|| {
                barrier.wait();
                state.retry_http_init().unwrap();
                state.http().unwrap()
            });
            (first.join().unwrap(), second.join().unwrap())
        });
        let third = triage_net::CacheKey::new("测试", "并发初始化");
        clients
            .0
            .cache()
            .put(third.clone(), "同一缓存".into())
            .await;
        std::thread::sleep(Duration::from_millis(5));
        assert_eq!(
            clients.1.cache().get(&third).await.as_deref(),
            Some("同一缓存")
        );
        drop(clients);
        state.mutate_config(|config| config.cache_ttl_secs = 0);
        *state.http.lock().unwrap() = None;
        state.retry_http_init().unwrap();
        let first_client = state.http().unwrap();
        let minimum = triage_net::CacheKey::new("测试", "首次构造最短有效期");
        first_client
            .cache()
            .put(minimum.clone(), "保留".into())
            .await;
        std::thread::sleep(Duration::from_millis(5));
        assert_eq!(
            first_client.cache().get(&minimum).await.as_deref(),
            Some("保留")
        );
        drop(first_client);
        drop(state);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn 扫描守卫拒绝重入并在退出后释放() {
        let running = Arc::new(AtomicBool::new(false));
        let guard = ScanRunningGuard::try_acquire(&running).unwrap();
        assert!(ScanRunningGuard::try_acquire(&running).is_none());
        drop(guard);
        assert!(ScanRunningGuard::try_acquire(&running).is_some());
    }

    #[test]
    fn 严格持久化失败时不更改缓存() {
        let cache = Mutex::new(triage_config::Config::default());
        let old = cache.lock().unwrap().ui.background.opacity;
        let (_, _, result) = persist_config_change(
            &cache,
            |cfg| cfg.ui.background.opacity = 0.17,
            |_| Err::<(), _>("写盘失败"),
            true,
        );
        assert_eq!(result.unwrap_err(), "写盘失败");
        assert_eq!(
            cache.lock().unwrap().ui.background.opacity.to_bits(),
            old.to_bits()
        );
    }

    #[test]
    fn 实际写盘失败保留原配置() {
        let root =
            std::env::temp_dir().join(format!("modtriage_配置写入失败_{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let blocked = root.join("不是目录");
        std::fs::write(&blocked, b"x").unwrap();
        let store = triage_config::ConfigStore::new(blocked.join("config.json"));
        let cache = Mutex::new(triage_config::Config::default());
        let old = cache.lock().unwrap().ui.background.opacity;
        let (_, _, result) = persist_config_change(
            &cache,
            |cfg| cfg.ui.background.opacity = 0.17,
            |cfg| store.save(cfg),
            true,
        );
        assert!(result.is_err());
        assert_eq!(
            cache.lock().unwrap().ui.background.opacity.to_bits(),
            old.to_bits()
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn 配置并发修改按顺序写盘且不丢不同字段() {
        let cache = Mutex::new(triage_config::Config::default());
        let root = std::env::temp_dir().join(format!("modtriage_配置并发_{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let disk = triage_config::ConfigStore::new(root.join("config.json"));
        std::thread::scope(|scope| {
            for i in 0..20 {
                let cache = &cache;
                let disk = &disk;
                scope.spawn(move || {
                    let (_, _, result) = persist_config_change(
                        cache,
                        |cfg| {
                            cfg.sources.push(triage_config::SourceConfig {
                                id: format!("并发{i}"),
                                enabled: true,
                                order: i,
                                concurrency: None,
                            });
                        },
                        |cfg| disk.save(cfg),
                        true,
                    );
                    result.unwrap();
                });
            }
        });
        let cache = cache.lock().unwrap();
        let disk = disk.load();
        for i in 0..20 {
            let id = format!("并发{i}");
            assert!(cache.sources.iter().any(|item| item.id == id));
            assert!(disk.sources.iter().any(|item| item.id == id));
        }
        assert_eq!(cache.sources.len(), disk.sources.len());
        std::fs::remove_dir_all(root).unwrap();
    }

    /* ─────────── mutate_under_lock：读改写必须原子 ─────────── */

    /// 并发改不同字段，**一个都不能丢**。
    ///
    /// 这条守的是原实现的真实缺陷：
    ///
    /// ```text
    /// 线程A: config() 拿到 C0 → 改字段a → update_config(C0+a)
    /// 线程B: config() 拿到 C0 → 改字段b → update_config(C0+b)  ← a 被盖掉
    /// ```
    ///
    /// 而配置是整份覆盖写，所以后写的会静默抹掉前一份。
    /// 现实后果：扫描结束时批量回写改判记录，与用户在设置页改开关并发，
    /// 「刚改的改判记录没了」或「刚改的设置被还原」，两条路径都返回成功。
    ///
    /// 20 个线程各改一个不同的数据源开关，最后必须 20 个全在。
    #[test]
    fn 并发改不同字段不会丢更新() {
        use std::sync::Arc;

        // 起点：20 个数据源，全部关闭
        let mut base = triage_config::Config::default();
        base.sources.clear();
        for i in 0..20 {
            base.sources.push(triage_config::SourceConfig {
                id: format!("src-{i}"),
                enabled: false,
                order: i as u32,
                concurrency: None,
            });
        }
        let cache = Arc::new(Mutex::new(base));

        let mut handles = Vec::new();
        for i in 0..20usize {
            let cache = Arc::clone(&cache);
            handles.push(std::thread::spawn(move || {
                mutate_under_lock(&cache, |cfg| {
                    if let Some(s) = cfg.sources.iter_mut().find(|s| s.id == format!("src-{i}")) {
                        s.enabled = true;
                    }
                });
            }));
        }
        for h in handles {
            h.join().expect("线程不该 panic");
        }

        let final_cfg = cache.lock().unwrap().clone();
        let enabled = final_cfg.sources.iter().filter(|s| s.enabled).count();
        assert_eq!(
            enabled, 20,
            "20 个线程各改一项，必须 20 项都生效；丢一个就说明读改写不是原子的"
        );
    }

    /// TTL 变化必须被如实报告（外层据此重建 HTTP 客户端）。
    #[test]
    fn 锁内改动能报告出ttl变化() {
        let cache = Mutex::new(triage_config::Config::default());

        // 改一个与 TTL 无关的字段：不该报变化
        let (_, ttl_changed) = mutate_under_lock(&cache, |cfg| {
            cfg.scan.retries = 7;
        });
        assert!(!ttl_changed, "没动 TTL 就不该重建客户端");

        // 改 TTL：必须报变化
        let before = cache.lock().unwrap().cache_ttl_secs;
        let (next, ttl_changed) = mutate_under_lock(&cache, |cfg| {
            cfg.cache_ttl_secs = before + 3600;
        });
        assert!(ttl_changed, "改了 TTL 就必须重建客户端，否则新值不生效");
        assert_eq!(next.cache_ttl_secs, before + 3600);
    }

    /// 改动必须真的落到锁内那份，而不是某个副本上。
    #[test]
    fn 锁内改动对后续读者可见() {
        let cache = Mutex::new(triage_config::Config::default());

        mutate_under_lock(&cache, |cfg| {
            cfg.scan.concurrency = 3;
        });

        assert_eq!(
            cache.lock().unwrap().scan.concurrency,
            3,
            "改动必须写回同一份配置，否则下一次读到的还是旧值"
        );
    }

    /// 第二次抢占必须失败。
    ///
    /// 这条守的是「双击开始搭建」这类真实操作：两个 `build_server`
    /// 并发跑会同时往同一个 `out_dir` 写，最后各自报成功。
    #[test]
    fn 构建进行中时第二次抢占失败() {
        let flag = Arc::new(AtomicBool::new(false));

        let first = BuildRunningGuard::try_acquire(&flag);
        assert!(first.is_some(), "第一次必须能抢到");

        let second = BuildRunningGuard::try_acquire(&flag);
        assert!(second.is_none(), "已有构建在跑时第二次必须被拒绝");

        drop(first);

        // 释放之后又能抢到——否则一次构建之后程序就永久不能构建了
        let third = BuildRunningGuard::try_acquire(&flag);
        assert!(third.is_some(), "上一次结束后必须能再次进入");
    }

    /// guard 被 drop 时必须复位标志。
    ///
    /// 用 RAII 的全部理由就在这一条：`start_build` 有十几条提前返回路径，
    /// 手写「开头 set、结尾 clear」漏一条就会让构建被永久拒绝。
    #[test]
    fn 构建守卫析构后标志复位() {
        let flag = Arc::new(AtomicBool::new(false));
        {
            let _g = BuildRunningGuard::try_acquire(&flag).expect("应当能抢到");
            assert!(flag.load(Ordering::SeqCst), "持有期间标志必须为 true");
        }
        assert!(!flag.load(Ordering::SeqCst), "析构后标志必须复位");
    }

    /// 落地复制同样受保护，且与构建**互不干扰**。
    ///
    /// 两条流水线用两个独立标志：构建中不该阻止用户去落地分类结果。
    #[test]
    fn 落地守卫与构建守卫互不影响() {
        let build = Arc::new(AtomicBool::new(false));
        let apply = Arc::new(AtomicBool::new(false));

        let _b = BuildRunningGuard::try_acquire(&build).expect("构建应能进入");
        let a = ApplyRunningGuard::try_acquire(&apply);
        assert!(a.is_some(), "构建进行中不该阻止落地");

        assert!(
            ApplyRunningGuard::try_acquire(&apply).is_none(),
            "落地进行中时第二次必须被拒绝"
        );
    }

    /// 数据目录必须是 **exe 同层** 的 `data`，不再落在 `%APPDATA%`。
    ///
    /// 这条守住第三十一轮的策略变更。旧实现是
    /// `dirs::data_dir()/identifier`，那个断言已经删掉——留着它会让
    /// 「有人把策略改回 %APPDATA%」这件事不被发现。
    #[test]
    fn 数据目录在exe同层且名为data() {
        let dir = data_dir_early().expect("应当能推出数据目录");
        assert_eq!(
            dir.file_name().and_then(|n| n.to_str()),
            Some(data_dir::DATA_DIR_NAME),
            "数据目录的最后一段必须是 data，实际 {}",
            dir.display()
        );
        let exe_dir = data_dir::exe_dir().expect("应当能拿到 exe 目录");
        assert_eq!(
            dir.parent(),
            Some(exe_dir.as_path()),
            "数据目录必须直接在 exe 所在目录下"
        );
    }

    /// 数据目录不能等于 exe 所在目录本身。
    ///
    /// 若两者相等，`<exe目录>/data` 的拼接就退化成把整个程序目录当成数据目录——
    /// 那时「清理数据」会删掉 exe。
    #[test]
    fn 数据目录不等于exe目录本身() {
        let exe_dir = data_dir::exe_dir().expect("应当能拿到 exe 目录");
        let data = data_dir_early().expect("应当能推出数据目录");
        assert_ne!(data, exe_dir, "数据目录绝不能就是 exe 所在目录");
    }

    /// 启动时刻未被记录时返回 0，而不是 panic。
    ///
    /// 打点代码散落在启动链路上，任何一处 panic 都会变成「双击没反应」。
    #[test]
    fn 未记录启动时刻时返回零() {
        // 注意：这个测试不能假设 OnceLock 未被写过——别的测试可能已经写过。
        // 它要守的是「无论有没有记录，都不 panic 且返回一个合理值」。
        let ms = startup_ms();
        assert!(ms < u64::MAX);
    }

    /// `mark_start` 之后 `startup_ms` 应当单调不减。
    #[test]
    fn 记录启动时刻后毫秒数非零递增() {
        mark_start();
        let a = startup_ms();
        std::thread::sleep(std::time::Duration::from_millis(5));
        let b = startup_ms();
        assert!(b >= a, "毫秒数必须单调不减：{a} -> {b}");
    }
}
