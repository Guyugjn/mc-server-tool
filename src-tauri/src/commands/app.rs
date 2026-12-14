//! 应用配置与启动状态。

use super::cache::{CACHE_TTL_MAX_DAYS, clear_cache_state};
use crate::AppState;
use serde::Serialize;
use std::sync::atomic::Ordering;
use tauri::{Manager, State};

/* ───────────────────────── 应用与配置 ───────────────────────── */

/// 恢复出厂设置：删掉所有用户数据，下次启动就是全新状态。
///
/// ── 删什么、不删什么 ──
///
/// 删（都是「用户做过的事」）：
/// - `config.json`       —— 所有设置：数据源、扫描参数、外观、服务端默认值、路径、改判记录
/// - `last-result.json`  —— 上次扫描结果
/// - `client-mods.json`  —— 学习的客户端名单及反向例外
/// - `background/`       —— 用户选的背景图副本
/// - `cache/`            —— 查询缓存
/// - 窗口位置与大小（在 `%APPDATA%/<identifier>/` 下，**不在** `data\` 里）
///
/// **不删** `logs/`：日志是排查问题的唯一线索，而且它不含用户隐私设置。
/// 清掉它只会让「恢复出厂之后出了问题」变得无法定位。
///
/// ⚠ **不删整个数据目录**：那样会把 logs 一起带走，也会在「目录正被本进程
/// 用于写日志」时引发奇怪的失败。逐个删是可控的。
///
/// ⚠ **窗口状态文件不在数据目录里。** `tauri-plugin-window-state` 用的是它
/// 自己的默认路径 `app_config_dir()`（Windows 上是 `%APPDATA%\<identifier>\`），
/// 而数据目录是 exe 旁边的 `data\`。曾经这里在 `data\` 下找
/// `.window-state.json`，`is_file()` 永远为假，于是「恢复出厂」删不掉窗口状态——
/// 用户点完之后窗口仍停在旧位置，而界面上说「已清空」。
///
/// ⚠ **必须在返回前把内存里的配置也复位**，否则前端拿到的还是旧配置：
/// 用户会看到「提示成功了，但界面纹丝不动」。
///
/// ⚠ 这个操作**不可撤销**，调用方必须先让用户确认。
#[tauri::command]
pub async fn reset_all_data(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let _resources = crate::acquire_operation([
        (state.scan_running(), "扫描仍在进行，结束后再恢复出厂设置。"),
        (
            state.build_running(),
            "构建仍在进行，结束后再恢复出厂设置。",
        ),
        (
            state.apply_running(),
            "复制仍在进行，结束后再恢复出厂设置。",
        ),
        (
            state.import_running(),
            "整合包仍在导入，结束后再恢复出厂设置。",
        ),
    ])?;
    reset_data_state(&state).await?;

    let cfg_dir = app.path().app_config_dir().map_err(|error| {
        format!("数据与配置已重置，但未能定位窗口状态，未完成全部清理：{error}")
    })?;
    remove_window_state(&cfg_dir)?;

    tracing::info!("已恢复出厂设置：用户数据已清空");

    Ok(())
}

fn remove_window_state(dir: &std::path::Path) -> Result<(), String> {
    let path = dir.join(".window-state.json");
    match std::fs::remove_file(&path) {
        Ok(()) => {
            tracing::info!(path = %path.display(), "已清空窗口状态");
            Ok(())
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!(
            "数据与配置已重置，但窗口状态删除失败，未完成全部清理：{}：{error}",
            path.display()
        )),
    }
}

/// 先备份原配置，保留原件直到其余清理完成且默认配置安全落盘。
async fn reset_data_state(state: &AppState) -> Result<(), String> {
    let backup = state
        .config
        .backup_before_reset()
        .map_err(|error| format!("配置原件备份失败，未执行重置：{error}"))?;
    reset_data_from_backup(state, backup).await
}

async fn reset_data_from_backup(
    state: &AppState,
    backup: triage_config::ConfigResetBackup<'_>,
) -> Result<(), String> {
    let backup_status = backup.path().map_or_else(
        || "开始时没有配置文件，无需备份。".into(),
        |path| format!("原配置备份：{}。", path.display()),
    );
    clear_cache_state(state)
        .await
        .map_err(|error| format!("缓存可能已部分清理，本次未替换配置：{error}。{backup_status}"))?;
    let data_dir = state.data_dir().to_path_buf();
    tokio::task::spawn_blocking(move || {
        crate::credentials::clear_curseforge_credential(&data_dir)
            .map_err(|error| format!("移除本机凭据失败：{error}"))?;
        remove_reset_data(&data_dir)
    })
    .await
    .map_err(|error| format!("缓存已清理，其余清理任务未完成，本次未替换配置：{error}。{backup_status}"))?
    .map_err(|error| {
        format!("缓存已清理，其他数据可能已部分清理，本次未替换配置：{error}。{backup_status} 请排除占用或权限问题后重试。")
    })?;
    let (_, _, result) = crate::persist_config_change(
        &state.config_cache,
        |config| *config = triage_config::Config::default(),
        |config| backup.commit(config),
        true,
    );
    result.map_err(|error| {
        format!("其余数据已清理，但默认配置保存失败，本次未替换配置：{error}。{backup_status} 请检查配置状态后重试。")
    })?;
    restore_http_after_reset(state);
    if let Ok(mut guard) = state.palette_cache().lock() {
        *guard = None;
    }
    Ok(())
}

/// 配置重置已提交；网络恢复失败仍保留新配置及初始化重试入口。
fn restore_http_after_reset(state: &AppState) {
    if let Err(error) = state.retry_http_init() {
        tracing::warn!(%error, "配置已恢复默认，但网络客户端仍未就绪");
        state.set_init_failure("初始化网络客户端", &error);
    }
}

fn remove_reset_data(dir: &std::path::Path) -> Result<(), String> {
    for name in reset_data_files()
        .into_iter()
        .filter(|name| *name != "config.json")
    {
        let path = dir.join(name);
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(format!("删除 {} 失败：{error}", path.display()));
            }
        }
    }
    // 缓存根目录由共享缓存清除屏障保留；日志、导入工作区与配置备份不在删除范围。
    for name in reset_data_dirs() {
        let path = dir.join(name);
        match std::fs::remove_dir_all(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(format!("清空 {} 失败：{error}", path.display()));
            }
        }
    }
    Ok(())
}

/// 出厂重置的用户文件范围；配置最后替换，日志单独保留。
pub(super) fn reset_data_files() -> [&'static str; 3] {
    [
        "config.json",
        "last-result.json",
        crate::clientlist::LIST_FILE_NAME,
    ]
}

/// 背景副本可删根目录；缓存根目录须保留供原进程继续写入。
pub(super) fn reset_data_dirs() -> [&'static str; 1] {
    ["background"]
}

/// 应用信息。
#[derive(Serialize)]
pub struct AppInfo {
    pub name: String,
    pub version: String,
    pub platform: String,
    /// 数据目录，界面提供「打开配置文件夹」
    pub data_dir: String,
    pub logging_warning: Option<String>,
}

#[tauri::command]
pub fn app_info(state: State<'_, AppState>) -> AppInfo {
    AppInfo {
        name: triage_core::PRODUCT_NAME.to_string(),
        version: triage_core::VERSION.to_string(),
        platform: std::env::consts::OS.to_string(),
        data_dir: state.data_dir().display().to_string(),
        logging_warning: match (
            state.logging_warning.as_deref(),
            state.runtime_log_warning.current(),
        ) {
            (Some(startup), Some(runtime)) => Some(format!("{startup}\n{runtime}")),
            (Some(startup), None) => Some(startup.to_owned()),
            (None, runtime) => runtime,
        },
    }
}

/* ───────────────────────── 数据目录探测 ───────────────────────── */

/// 探测 exe 所在目录与数据目录里有什么。
///
/// 用途：
/// 1. 首次启动的提示框（告诉用户「数据就在 exe 旁边的 data 里」，
///    同时如实报告这个目录周围还有些别的什么东西）；
/// 2. 设置页的「数据位置」区域，随时可查。
///
/// 文件读取异常时返回部分报告；阻塞任务本身失败或已在执行时可重试。
#[tauri::command]
pub async fn probe_data_dir(
    state: State<'_, AppState>,
) -> Result<crate::data_dir::DirReport, String> {
    let data_dir = state.data_dir().to_path_buf();
    static PROBES: std::sync::LazyLock<std::sync::Arc<tokio::sync::Semaphore>> =
        std::sync::LazyLock::new(|| std::sync::Arc::new(tokio::sync::Semaphore::new(1)));
    run_data_probe(&PROBES, move || {
        // exe 目录拿不到时退回数据目录的父级。
        let exe_dir = crate::data_dir::exe_dir().unwrap_or_else(|_| {
            data_dir
                .parent()
                .map_or_else(|| data_dir.clone(), std::path::Path::to_path_buf)
        });
        crate::data_dir::probe(&data_dir, &exe_dir)
    })
    .await
}

async fn run_data_probe<T: Send + 'static>(
    gate: &std::sync::Arc<tokio::sync::Semaphore>,
    probe: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    let permit = std::sync::Arc::clone(gate)
        .try_acquire_owned()
        .map_err(|_| "正在探测数据目录，请稍后重试。".to_owned())?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        probe()
    })
    .await
    .map_err(|error| format!("数据目录探测任务未完成，请重试：{error}"))
}

/// 是否已经给用户提示过数据位置。
///
/// 前端首次启动时查这个；`false` 才弹提示框，弹完立刻调下面的
/// `mark_data_location_seen`。
#[tauri::command]
pub fn data_location_seen(state: State<'_, AppState>) -> bool {
    crate::data_dir::has_seen_data_location(state.data_dir())
}

/// 记下「已经提示过」。写失败不算错误——最多下次再弹一次。
#[tauri::command]
pub fn mark_data_location_seen(state: State<'_, AppState>) {
    crate::data_dir::mark_data_location_seen(state.data_dir());
}

/* ───────────────────────── 启动链路 ───────────────────────── */

/// 前端上报「界面已挂载完成」。
///
/// ## 这个命令存在的唯一理由
///
/// 窗口是 `visible: false` 创建的（避免白闪），由前端在 React 首帧渲染完成后
/// 调本命令并自己 `show()`。于是「用户什么时候真的看到界面」这件事
/// 只有前端知道，后端必须被告知，否则启动链路四段打点就缺了最后一段。
///
/// `ms_since_start` 由前端算（它有自己的计时起点），后端只负责记录。
/// **不做校验、不返回 `Result`**：这是一个纯打点命令，没有任何失败路径。
/// 给它套一层 `Result` 只会让前端写一个永远不会进 catch 的 try。
///
/// 重复调用是安全的：StrictMode 下 effect 会跑两次，第二次覆盖第一次的序号。
/// 这里刻意**不拒绝**重复上报——把「多打一条日志」变成「报错」纯属自找麻烦。
#[tauri::command]
pub fn report_frontend_ready(state: State<'_, AppState>, ms_since_start: u64) {
    let seq = crate::FRONTEND_READY_SEQ.fetch_add(1, Ordering::SeqCst) + 1;

    tracing::info!(
        ms_since_start,
        backend_ms_since_start = crate::startup_ms(),
        seq,
        data_dir = %state.data_dir().display(),
        "前端已上报就绪"
    );

    // 前端已经能跑起来了，说明「界面挂载失败」这类问题不存在。
    // 但初始化失败仍然有效（比如网络客户端没建起来），所以不清空。
}

/// 仅接收固定诊断分类，不接收错误正文、堆栈、页面地址或任意附加文本。
#[tauri::command]
pub async fn report_frontend_error(
    source: crate::logging::FrontendErrorSource,
    kind: crate::logging::FrontendErrorKind,
    context: Option<crate::logging::FrontendErrorContext>,
) {
    if let Some(permit) = crate::logging::reserve_frontend_error() {
        // 日志文件写入可能阻塞。许可随任务存活，不因 IPC 等待方取消而提前释放。
        if let Err(error) =
            tokio::task::spawn_blocking(move || permit.record(source, kind, context)).await
        {
            tracing::warn!(%error, "前端错误上报任务未执行完成");
        }
    }
}

/// 初始化状态。前端用它决定要不要显示「重试」入口。
#[derive(Serialize)]
pub struct InitStatus {
    /// 是否有未处理的失败
    pub failed: bool,
    /// 失败环节（中文）
    pub stage: Option<String>,
    /// 具体原因
    pub detail: Option<String>,
    /// 发生时刻，ISO 8601
    pub at: Option<String>,
    /// 网络客户端当前是否可用
    pub http_ready: bool,
    /// 磁盘查询缓存仍在准备中，不阻塞应用首屏。
    pub cache_pending: bool,
    /// 磁盘查询缓存降级的原因；与网络或配置故障分别报告。
    pub cache_warning: Option<crate::InitFailure>,
}

/// 查询后台初始化是否失败。
///
/// 为什么需要这个命令：`setup` 里那些非首帧必须的初始化被挪进了
/// `tauri::async_runtime::spawn`，失败后没有人接住。只写日志的话，
/// 用户看到的是「功能莫名其妙不工作」，而日志只有开发者会看。
/// 把原因存进 `AppState` 并开一个查询口，前端就能给出明确提示与重试按钮。
#[tauri::command]
pub fn init_status(state: State<'_, AppState>) -> InitStatus {
    init_status_snapshot(&state)
}

fn init_status_snapshot(state: &AppState) -> InitStatus {
    let (cache_pending, cache_warning) = state.query_cache_status();
    let primary_failure = state.init_failure();
    let failure = primary_failure.as_ref().or(cache_warning.as_ref());
    let http_ready = state.http().is_ok();

    InitStatus {
        failed: failure.is_some() || !http_ready,
        stage: failure.map(|f| f.stage.clone()),
        detail: failure.map(|f| f.detail.clone()),
        at: failure.map(|f| f.at.clone()),
        http_ready,
        cache_pending,
        cache_warning,
    }
}

/// 重试初始化：先重读故障配置，再初始化网络客户端。
///
/// 返回 `true` 表示这次成功了。前端据此清掉错误提示。
///
/// 网络就绪后重新核验磁盘缓存；仍不可写时保持降级状态。
#[tauri::command]
pub async fn retry_init(state: State<'_, AppState>) -> Result<bool, String> {
    Ok(retry_init_state(&state).await)
}

async fn retry_init_state(state: &AppState) -> bool {
    if let Err(error) = state.retry_config_load() {
        state.set_init_failure("读取配置", &error);
        return false;
    }
    if let Err(error) = state.retry_http_init() {
        state.set_init_failure("初始化网络客户端", &error);
        return false;
    }
    match state.prepare_query_cache().await {
        Ok(()) => {
            tracing::info!("手动重试初始化：网络客户端和磁盘缓存已就绪");
            true
        }
        Err(error) => {
            tracing::warn!(%error, "手动重试初始化：磁盘缓存仍不可用");
            false
        }
    }
}

/// 配置的前端表示。
#[derive(Serialize)]
pub struct ConfigView {
    pub config: triage_config::Config,
    pub sources: Vec<SourceView>,
}

#[derive(Serialize)]
pub struct SourceView {
    pub id: String,
    pub label: String,
    pub enabled: bool,
    pub order: u32,
    pub scan_order: Option<usize>,
    pub concurrency: usize,
    pub concurrency_min: usize,
    pub concurrency_max: usize,
    pub note: String,
    pub default_enabled: bool,
    pub proxy_may_be_needed: bool,
    pub may_require_verification: bool,
    pub local: bool,
    pub verdict_priority: triage_core::Confidence,
}

pub(super) fn known_source_ids() -> Vec<&'static str> {
    crate::source_catalog::SOURCES
        .iter()
        .map(|source| source.id)
        .collect()
}

#[tauri::command]
pub fn load_config(state: State<'_, AppState>) -> ConfigView {
    config_view(state.config())
}

fn config_view(mut config: triage_config::Config) -> ConfigView {
    config.normalize_client_list_source();
    let defaults = triage_config::Config::default();
    let sources = crate::source_catalog::SOURCES
        .iter()
        .map(|source| {
            let id = source.id;
            let entry = config.sources.iter().find(|s| s.id == id);
            let default = defaults.sources.iter().find(|s| s.id == id);
            SourceView {
                id: id.to_string(),
                label: source.label.to_owned(),
                enabled: entry.is_some_and(|s| s.enabled),
                order: entry.map_or(99, |s| s.order),
                scan_order: crate::source_catalog::scan_order(id),
                concurrency: entry.map_or_else(
                    || triage_config::default_source_concurrency(id),
                    triage_config::SourceConfig::effective_concurrency,
                ),
                concurrency_min: triage_config::MIN_SOURCE_CONCURRENCY,
                concurrency_max: triage_config::MAX_SOURCE_CONCURRENCY,
                note: source.note.to_owned(),
                default_enabled: default.is_some_and(|s| s.enabled),
                proxy_may_be_needed: source.proxy_may_be_needed,
                may_require_verification: source.may_require_verification,
                local: source.is_local(),
                verdict_priority: source.verdict_priority,
            }
        })
        .collect();

    ConfigView { config, sources }
}

/// 保存设置；人工改判由专用命令维护，保留后端当前记录。
///
/// ## 为什么要在这里做范围校验
///
/// 配置是**可以被手改的文件**，也是前端整份覆盖写进来的东西。两类输入
/// 都可能带进非法值：
///
/// - 手改 `config.json` 写进 `opacity: 2.5`，会让背景全黑；
///   写进 `NaN` 会让 CSS 变量变成非法值，整条声明被丢弃（界面静默失去背景）。
/// - 前端滑杆理论上会夹，但那属于「前端校验」，不是边界。
///
/// 这里**只夹会直接影响渲染与安全的数值**，不碰判定策略相关的字段——
/// 后者是用户的判断，不该被程序悄悄改写。
///
/// 写盘失败必须拒绝 IPC，不能把未保存的设置发布到内存。
#[tauri::command]
pub fn save_config(
    state: State<'_, AppState>,
    config: triage_config::Config,
) -> Result<(), String> {
    save_config_state(&state, config)
}

fn save_config_state(state: &AppState, config: triage_config::Config) -> Result<(), String> {
    let mut config = config;
    config.normalize_client_list_source();

    // 背景显示参数：四个都是 0–1 的浮点，越界会直接坏在 CSS 上。
    let bg = &mut config.ui.background;
    bg.dim = crate::validate::clamp_f64(bg.dim as f64, 0.0, 1.0) as f32;
    bg.blur = crate::validate::clamp_f64(bg.blur as f64, 0.0, 1.0) as f32;
    bg.opacity = crate::validate::clamp_f64(bg.opacity as f64, 0.0, 1.0) as f32;
    bg.backdrop_blur = crate::validate::clamp_f64(bg.backdrop_blur as f64, 0.0, 1.0) as f32;

    // 缓存 TTL：与 `ttl_days_to_secs` 同一套区间，否则两条路径会给出不同结果——
    // 用户从设置页改是 [1,90] 天，从「保存配置」走却是任意值。
    config.cache_ttl_secs =
        crate::validate::clamp_u64(config.cache_ttl_secs, 60, CACHE_TTL_MAX_DAYS * 24 * 3600);

    // 并发：0 会让扫描一个模组都查不动，上限与 `effective_concurrency` 保持一致。
    config.scan.concurrency = config.scan.concurrency.clamp(1, 32);

    // 端口：0 会让服务端绑定操作系统分配的随机端口，用户与朋友都连不上，
    // 虽然端口 0 在个别工具里表示随机端口，但这里直接夹到 1 以上，避免用户拿到一个连不上的配置。
    // u16 已覆盖 65535 上限，这里只需兜住 0。
    config.server.properties.port = config.server.properties.port.max(1);

    state.try_mutate_config(|current| replace_settings(current, config))?;
    Ok(())
}

fn replace_settings(current: &mut triage_config::Config, mut incoming: triage_config::Config) {
    incoming.overrides = std::mem::take(&mut current.overrides);
    *current = incoming;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Mutex, mpsc};
    use triage_config::{Config, ConfigStore, OverrideEntry};
    use triage_core::SideRequirement;

    fn 回归目录(name: &str) -> tempfile::TempDir {
        tempfile::Builder::new().prefix(name).tempdir().unwrap()
    }

    #[test]
    fn 来源配置视图返回配置层边界和实际并发数() {
        let mut config = Config::default();
        for source in &mut config.sources {
            source.concurrency = match source.id.as_str() {
                "mcmod" => Some(0),
                "minekuai" => Some(usize::MAX),
                _ => None,
            };
        }
        let view = serde_json::to_value(config_view(config)).unwrap();
        let sources = view["sources"].as_array().unwrap();
        for source in sources {
            assert_eq!(
                source["concurrency_min"],
                triage_config::MIN_SOURCE_CONCURRENCY
            );
            assert_eq!(
                source["concurrency_max"],
                triage_config::MAX_SOURCE_CONCURRENCY
            );
        }
        let concurrency =
            |id: &str| &sources.iter().find(|source| source["id"] == id).unwrap()["concurrency"];
        assert_eq!(*concurrency("mcmod"), triage_config::MIN_SOURCE_CONCURRENCY);
        assert_eq!(
            *concurrency("minekuai"),
            triage_config::MAX_SOURCE_CONCURRENCY
        );
        assert_eq!(
            *concurrency("modrinth"),
            triage_config::default_source_concurrency("modrinth")
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn 数据探测不占调用线程且取消等待不释放在途执行额度() {
        use std::sync::Arc;
        use std::time::Duration;

        let gate = Arc::new(tokio::sync::Semaphore::new(1));
        let clone = Arc::clone(&gate);
        let caller = std::thread::current().id();
        let (began, ready) = tokio::sync::oneshot::channel();
        let (resume, wait) = std::sync::mpsc::channel();
        let task = tokio::spawn(async move {
            run_data_probe(&clone, move || {
                assert_ne!(std::thread::current().id(), caller);
                began.send(()).unwrap();
                wait.recv_timeout(Duration::from_secs(5)).unwrap();
            })
            .await
        });
        ready.await.unwrap();
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        assert!(
            run_data_probe(&gate, || true)
                .await
                .unwrap_err()
                .contains("正在探测")
        );
        resume.send(()).unwrap();
        let _permit = tokio::time::timeout(Duration::from_secs(5), gate.acquire())
            .await
            .unwrap()
            .unwrap();
    }

    #[tokio::test]
    async fn 缓存待准备不算首屏故障并在完成后公开降级及恢复() {
        let root = 回归目录("缓存状态");
        let state = crate::config_test_state(root.path());
        let cache = state.cache_dir();
        std::fs::write(&cache, "缓存路径被普通文件占用").unwrap();
        state.retry_http_init().unwrap();
        *state.cache_init_state.lock().unwrap() = crate::CacheInitState::Pending;

        let pending = serde_json::to_value(init_status_snapshot(&state)).unwrap();
        assert_eq!(pending["http_ready"], true);
        assert_eq!(pending["cache_pending"], true);
        assert_eq!(pending["cache_warning"], serde_json::Value::Null);
        assert_eq!(pending["failed"], false);

        assert!(state.prepare_query_cache().await.is_err());
        let degraded = serde_json::to_value(init_status_snapshot(&state)).unwrap();
        assert_eq!(degraded["http_ready"], true);
        assert_eq!(degraded["cache_pending"], false);
        assert_eq!(degraded["failed"], true);
        assert_eq!(degraded["cache_warning"]["stage"], "准备缓存目录");
        assert_eq!(degraded["cache_warning"]["detail"], degraded["detail"]);
        assert_ne!(degraded["detail"].as_str().unwrap(), "");

        std::fs::remove_file(&cache).unwrap();
        state.prepare_query_cache().await.unwrap();
        let ready = serde_json::to_value(init_status_snapshot(&state)).unwrap();
        assert_eq!(ready["http_ready"], true);
        assert_eq!(ready["cache_pending"], false);
        assert_eq!(ready["cache_warning"], serde_json::Value::Null);
        assert_eq!(ready["failed"], false);
    }

    #[tokio::test]
    async fn 重试初始化按阶段记录失败且不误报成功() {
        let root = 回归目录("重试初始化");
        let path = root.path().join("config.json");
        std::fs::write(&path, b"{broken").unwrap();
        let state = crate::config_test_state(root.path());

        assert!(!retry_init_state(&state).await);
        let status = serde_json::to_value(init_status_snapshot(&state)).unwrap();
        assert_eq!(status["stage"], "读取配置");
        assert!(
            status["detail"]
                .as_str()
                .is_some_and(|detail| !detail.is_empty())
        );

        std::fs::write(&path, serde_json::to_vec(&Config::default()).unwrap()).unwrap();
        let cache = state.cache_dir();
        std::fs::write(&cache, "缓存目录被文件占用").unwrap();
        assert!(!retry_init_state(&state).await);
        let status = serde_json::to_value(init_status_snapshot(&state)).unwrap();
        assert_eq!(status["cache_warning"]["stage"], "准备缓存目录");
        assert!(
            status["detail"]
                .as_str()
                .is_some_and(|detail| !detail.is_empty())
        );

        std::fs::remove_file(&cache).unwrap();
        assert!(retry_init_state(&state).await);
        let status = serde_json::to_value(init_status_snapshot(&state)).unwrap();
        assert_eq!(status["failed"], false);
        assert_eq!(status["cache_warning"], serde_json::Value::Null);
    }

    #[test]
    fn 普通保存写盘失败必须返回错误且保留内存与原件() {
        let root = 回归目录("普通保存失败");
        let state = crate::config_test_state(root.path());
        let original = state.config();
        state.config.save(&original).unwrap();
        let bytes = std::fs::read(state.config.path()).unwrap();
        let lock_path = state.config.path().with_extension("json.write-lock");
        let occupied = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&lock_path)
            .unwrap();
        occupied.try_lock().unwrap();
        let mut incoming = original.clone();
        incoming.ui.background.opacity = 0.17;
        assert!(save_config_state(&state, incoming.clone()).is_err());
        assert!(
            (state.config().ui.background.opacity - original.ui.background.opacity).abs() < 1e-6
        );
        assert_eq!(std::fs::read(state.config.path()).unwrap(), bytes);
        drop(occupied);
        save_config_state(&state, incoming).unwrap();
        assert!((state.config().ui.background.opacity - 0.17).abs() < 1e-6);
        assert!((state.config.try_load().unwrap().ui.background.opacity - 0.17).abs() < 1e-6);
    }

    #[test]
    fn 故障初始化可见且所有更新不得覆盖原件_重试只载入修复内容() {
        let root = 回归目录("故障初始化");
        let root = root.path();
        let path = root.join("config.json");
        std::fs::write(&path, b"{broken").unwrap();
        let state = crate::config_test_state(root);
        assert_eq!(state.init_failure().unwrap().stage, "读取配置");
        assert_eq!(state.config().enabled_sources().len(), 0);
        assert!(save_config_state(&state, Config::default()).is_err());
        state.mutate_config(|config| *config = Config::default());
        state.update_config(Config::default());
        assert_eq!(state.config().enabled_sources().len(), 0);
        assert_eq!(std::fs::read(&path).unwrap(), b"{broken");
        assert!(state.retry_config_load().is_err());
        let mut restored = Config::default();
        restored.scan.concurrency = 7;
        restored
            .sources
            .iter_mut()
            .for_each(|source| source.enabled = false);
        std::fs::write(&path, serde_json::to_vec(&restored).unwrap()).unwrap();
        state.retry_config_load().unwrap();
        assert!(state.config.load_failure().is_none());
        assert_eq!(state.config().scan.concurrency, 7);
        assert_eq!(state.config().enabled_sources().len(), 0);
    }

    #[tokio::test]
    async fn 重置删除失败保留原配置并可同进程重试() {
        let root = 回归目录("重置可重试");
        let root = root.path();
        let state = crate::config_test_state(root);
        state
            .try_mutate_config(|config| config.scan.concurrency = 7)
            .unwrap();
        let original = std::fs::read(state.config.path()).unwrap();
        std::fs::create_dir(root.join("last-result.json")).unwrap();
        std::fs::create_dir(root.join("logs")).unwrap();
        std::fs::write(root.join("logs/保留.txt"), "日志").unwrap();
        std::fs::create_dir(root.join("import-workspaces")).unwrap();
        std::fs::write(root.join("import-workspaces/保留.txt"), "导入进度").unwrap();
        let error = reset_data_state(&state).await.unwrap_err();
        assert!(error.contains("重试"));
        assert!(error.contains("缓存已清理"));
        assert!(error.contains("本次未替换配置"));
        assert!(error.contains("原配置备份"));
        assert_eq!(std::fs::read(state.config.path()).unwrap(), original);
        assert_eq!(state.config().scan.concurrency, 7);
        assert!(std::fs::read_dir(root).unwrap().flatten().any(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("config.json.backup-")
                && std::fs::read(entry.path()).unwrap() == original
        }));
        std::fs::remove_dir(root.join("last-result.json")).unwrap();
        reset_data_state(&state).await.unwrap();
        assert_eq!(
            state.config().scan.concurrency,
            Config::default().scan.concurrency
        );
        assert_eq!(
            state.config.try_load().unwrap().scan.concurrency,
            Config::default().scan.concurrency
        );
        assert_eq!(
            std::fs::read_to_string(root.join("logs/保留.txt")).unwrap(),
            "日志"
        );
        assert_eq!(
            std::fs::read_to_string(root.join("import-workspaces/保留.txt")).unwrap(),
            "导入进度"
        );
    }

    #[tokio::test]
    async fn 备份后第二个存储提交时报告部分清理并保留新原件() {
        let root = 回归目录("重置并发保存");
        let state = crate::config_test_state(root.path());
        state
            .try_mutate_config(|config| config.scan.concurrency = 7)
            .unwrap();
        let original = std::fs::read(state.config.path()).unwrap();
        let backup = state.config.backup_before_reset().unwrap();
        let backup_path = backup.path().unwrap().to_path_buf();

        let other = ConfigStore::default_location(root.path());
        let mut config = other.try_load().unwrap();
        config.scan.concurrency = 8;
        other.save(&config).unwrap();
        let newer = std::fs::read(other.path()).unwrap();
        let result_path = root.path().join("last-result.json");
        std::fs::write(&result_path, "旧扫描结果").unwrap();

        let error = reset_data_from_backup(&state, backup).await.unwrap_err();
        assert!(error.contains("其余数据已清理"));
        assert!(error.contains("配置已被其他窗口或程序更新"));
        assert!(error.contains(backup_path.to_str().unwrap()));
        assert_eq!(std::fs::read(backup_path).unwrap(), original);
        assert_eq!(std::fs::read(other.path()).unwrap(), newer);
        assert_eq!(state.config().scan.concurrency, 7);
        assert!(!result_path.exists());
    }

    #[test]
    fn 窗口状态删除失败不得报告全部完成() {
        let root = 回归目录("重置窗口状态");
        let state_path = root.path().join(".window-state.json");
        std::fs::create_dir(&state_path).unwrap();
        let error = remove_window_state(root.path()).unwrap_err();
        assert!(error.contains("数据与配置已重置"));
        assert!(error.contains("未完成全部清理"));
        assert!(state_path.is_dir());
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn 重置文件被占用释放后无需重启即可重试() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = 回归目录("重置文件占用");
        let root = root.path();
        let state = crate::config_test_state(root);
        state
            .try_mutate_config(|config| config.scan.concurrency = 7)
            .unwrap();
        let original = std::fs::read(state.config.path()).unwrap();
        std::fs::write(root.join("last-result.json"), "扫描结果").unwrap();
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(root.join("last-result.json"))
            .unwrap();
        assert!(reset_data_state(&state).await.is_err());
        assert_eq!(std::fs::read(state.config.path()).unwrap(), original);
        assert_eq!(state.config().scan.concurrency, 7);
        drop(lock);
        reset_data_state(&state).await.unwrap();
        assert!(!root.join("last-result.json").exists());
        assert_eq!(
            state.config().scan.concurrency,
            Config::default().scan.concurrency
        );
        assert!(state.config.load_failure().is_none());
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn 默认配置替换被锁住时不得提前发布内存() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = 回归目录("重置提交替换占用");
        let state = crate::config_test_state(root.path());
        state
            .try_mutate_config(|config| config.scan.concurrency = 7)
            .unwrap();
        let original = std::fs::read(state.config.path()).unwrap();
        // 允许备份读取，但不允许重命名替换。
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(state.config.path())
            .unwrap();
        assert!(
            reset_data_state(&state)
                .await
                .unwrap_err()
                .contains("默认配置保存失败")
        );
        assert_eq!(std::fs::read(state.config.path()).unwrap(), original);
        assert_eq!(state.config().scan.concurrency, 7);
        drop(lock);
        reset_data_state(&state).await.unwrap();
        assert_eq!(
            state.config().scan.concurrency,
            Config::default().scan.concurrency
        );
        assert_eq!(
            state.config.try_load().unwrap().scan.concurrency,
            Config::default().scan.concurrency
        );
    }

    #[tokio::test]
    async fn 重置写锁不可用时不清数据并保留原件与故障保护() {
        let root = 回归目录("重置写锁不可用");
        let root = root.path();
        let path = root.join("config.json");
        std::fs::write(&path, "{损坏配置").unwrap();
        let result_path = root.join("last-result.json");
        std::fs::write(&result_path, "扫描结果").unwrap();
        let state = crate::config_test_state(root);
        let original_failure = state.config.load_failure();
        std::fs::create_dir(path.with_extension("json.write-lock")).unwrap();
        assert!(
            reset_data_state(&state)
                .await
                .unwrap_err()
                .contains("配置原件备份失败，未执行重置")
        );
        assert!(result_path.is_file());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{损坏配置");
        assert_eq!(state.config.load_failure(), original_failure);
        assert_eq!(state.config().enabled_sources().len(), 0);
        std::fs::remove_dir(path.with_extension("json.write-lock")).unwrap();
        reset_data_state(&state).await.unwrap();
        assert!(!result_path.exists());
        assert!(state.config.load_failure().is_none());
        assert_eq!(
            state.config().enabled_sources().len(),
            Config::default().enabled_sources().len()
        );
        assert_eq!(
            state.config.try_load().unwrap().enabled_sources().len(),
            state.config().enabled_sources().len()
        );
    }

    #[tokio::test]
    async fn 重置前客户端缺失且有效期未变仍恢复网络再清故障() {
        let root = 回归目录("重置恢复缺失网络");
        let state = crate::config_test_state(root.path());
        state.config.save(&state.config()).unwrap();
        state.set_init_failure("初始化网络客户端", "先前构建失败");
        assert!(state.http().is_err());
        assert_eq!(
            state.config().cache_ttl_secs,
            Config::default().cache_ttl_secs
        );
        reset_data_state(&state).await.unwrap();
        assert!(state.http().is_ok());
        assert!(state.init_failure().is_none());
    }

    #[tokio::test]
    async fn 重置后网络恢复失败保留新配置与失败详情并可重试() {
        let root = 回归目录("重置网络恢复失败");
        let state = crate::config_test_state(root.path());
        state
            .try_mutate_config(|config| config.scan.concurrency = 7)
            .unwrap();
        state.set_init_failure("初始化网络客户端", "先前构建失败");
        std::thread::scope(|scope| {
            let state_ref = &state;
            let task = scope.spawn(move || {
                let _guard = state_ref.http.lock().unwrap();
                panic!("受控网络状态锁故障");
            });
            assert!(task.join().is_err());
        });
        reset_data_state(&state).await.unwrap();
        assert_eq!(
            state.config().scan.concurrency,
            Config::default().scan.concurrency
        );
        assert_eq!(
            state.config.try_load().unwrap().scan.concurrency,
            Config::default().scan.concurrency
        );
        assert!(state.http().is_err());
        let failure = state.init_failure().unwrap();
        assert_eq!(failure.stage, "初始化网络客户端");
        assert!(failure.detail.contains("网络客户端状态异常"));
        assert_ne!(failure.detail, "先前构建失败");
        state.http.clear_poison();
        restore_http_after_reset(&state);
        assert!(state.http().is_ok());
        assert!(state.init_failure().is_none());
    }

    #[tokio::test]
    async fn 重置备份失败不得清理任何数据() {
        let root = 回归目录("重置备份失败");
        let root = root.path();
        let path = root.join("config.json");
        std::fs::create_dir(&path).unwrap();
        std::fs::write(root.join("last-result.json"), "结果").unwrap();
        std::fs::create_dir(root.join("cache")).unwrap();
        std::fs::write(root.join("cache/保留.json"), "缓存").unwrap();
        let state = crate::config_test_state(root);
        assert!(
            reset_data_state(&state)
                .await
                .unwrap_err()
                .contains("备份失败")
        );
        assert!(path.is_dir());
        assert_eq!(
            std::fs::read_to_string(root.join("last-result.json")).unwrap(),
            "结果"
        );
        assert_eq!(
            std::fs::read_to_string(root.join("cache/保留.json")).unwrap(),
            "缓存"
        );
    }

    fn 改判(id: &str) -> OverrideEntry {
        OverrideEntry {
            mod_id: id.into(),
            requirement: SideRequirement::BothSides,
            note: "依据".into(),
            created_at: "原始时间".into(),
            last_used_at: Some("最近使用".into()),
            scope: triage_config::OverrideScope::All,
            mod_version: None,
            loader: None,
            file_sha256: None,
        }
    }

    #[test]
    fn 旧配置延迟保存不覆盖新改判或复活已撤销记录() {
        let root = 回归目录("旧配置交错");
        let store = ConfigStore::default_location(root.path());
        let mut base = Config::default();
        base.overrides.insert(改判("撤销"));
        let cache = Mutex::new(base.clone());
        let mut stale = base;
        stale.ui.background.opacity = 0.4;
        stale.cache_ttl_secs = 600;
        let (ready_tx, ready_rx) = mpsc::channel();
        let (go_tx, go_rx) = mpsc::channel();
        std::thread::scope(|scope| {
            let cache_ref = &cache;
            let store_ref = &store;
            scope.spawn(move || {
                ready_tx.send(()).unwrap();
                go_rx.recv().unwrap();
                let (_, changed, result) = crate::persist_config_change(
                    cache_ref,
                    |current| replace_settings(current, stale),
                    |current| store_ref.save(current),
                    false,
                );
                assert!(changed);
                result.unwrap();
            });
            ready_rx.recv().unwrap();
            let (_, _, result) = crate::persist_config_change(
                &cache,
                |current| {
                    current.overrides.remove("撤销");
                    current.overrides.insert(改判("新增"));
                },
                |current| store.save(current),
                false,
            );
            result.unwrap();
            go_tx.send(()).unwrap();
        });
        for actual in [cache.lock().unwrap().clone(), store.load()] {
            assert!(actual.overrides.get("撤销").is_none());
            let entry = actual.overrides.get("新增").unwrap();
            assert_eq!(entry.note, "依据");
            assert_eq!(entry.created_at, "原始时间");
            assert_eq!(entry.last_used_at.as_deref(), Some("最近使用"));
            assert!((actual.ui.background.opacity - 0.4).abs() < 1e-6);
            assert_eq!(actual.cache_ttl_secs, 600);
        }
    }
}
