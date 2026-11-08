//! Tauri 命令。
//!
//! 每个命令都只做三件事：校验输入、调用下层、把结果转成前端能直接用的形状。
//! 业务逻辑一律不写在这里。

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
// `Manager` 提供 `AppHandle::path()`：`reset_all_data` 要用它拿插件的
// app_config_dir（窗口状态文件在那儿，不在数据目录里）。
use tauri::{Emitter, Manager, State};

use triage_core::{ScanStage, ScanSummary, SideRequirement, rules::RuleSet};

use crate::AppState;
use crate::builder::ClientInstance;
use crate::java::JavaRuntime;
use crate::output::{OutputPlan, OutputPreview, OutputReport};
use crate::scanner::ScanRequest;
use crate::store::SavedResult;

/// 运行序号。每次扫描/构建递增，前端用它丢弃过期的进度事件。
static RUN_SEQ: AtomicU64 = AtomicU64::new(0);

/* ───────────────────────── 应用与配置 ───────────────────────── */

/// 恢复出厂设置：删掉所有用户数据，下次启动就是全新状态。
///
/// ── 删什么、不删什么 ──
///
/// 删（都是「用户做过的事」）：
/// - `config.json`       —— 所有设置：数据源、扫描参数、外观、服务端默认值、路径、改判记录
/// - `last-result.json`  —— 上次扫描结果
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
pub fn reset_all_data(app: tauri::AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let dir = state.data_dir().to_path_buf();

    // 1) 数据目录里的配置文件与结果
    for name in ["config.json", "last-result.json"] {
        let p = dir.join(name);
        if p.is_file() {
            std::fs::remove_file(&p).map_err(|e| {
                format!(
                    "删除 {} 失败：{e}。下一步：关闭程序后手动删掉这个文件。",
                    p.display()
                )
            })?;
        }
    }

    // 2) 背景图副本 / 查询缓存（整个目录删掉，它们没有需要保留的东西）
    for name in ["background", "cache"] {
        let p = dir.join(name);
        if p.is_dir() {
            std::fs::remove_dir_all(&p).map_err(|e| {
                format!(
                    "清空 {} 失败：{e}。下一步：关闭程序后手动删掉这个目录。",
                    p.display()
                )
            })?;
        }
    }

    // 3) 窗口状态：在插件的 app_config_dir 下，与数据目录不是同一个地方。
    //
    // 用 `app.path().app_config_dir()` 取而不是硬编码 identifier：
    // 后者一改就要同步两处，而这类「两处各拼一次」正是最容易漏的形态。
    // 删不掉不算失败——窗口位置只是观感，不该让「恢复出厂」整个失败。
    if let Ok(cfg_dir) = app.path().app_config_dir() {
        let p = cfg_dir.join(".window-state.json");
        if p.is_file() {
            match std::fs::remove_file(&p) {
                Ok(()) => tracing::info!(path = %p.display(), "已清空窗口状态"),
                Err(e) => tracing::warn!(
                    path = %p.display(),
                    error = %e,
                    "窗口状态删除失败，继续清其余数据"
                ),
            }
        }
    }

    // 3) 内存里的配置复位成默认值。
    //    用 mutate_config 走同一套落盘路径：它会重新写一份默认 config.json，
    //    于是「删了文件但内存还是旧的」这种不一致不会发生。
    let _ = state.mutate_config(|c| {
        *c = triage_config::Config::default();
    });

    // 4) 清掉上次结果的内存副本
    if let Ok(mut guard) = state.palette_cache().lock() {
        *guard = None;
    }

    tracing::info!("已恢复出厂设置：用户数据已清空");

    Ok(())
}

/// 应用信息。
#[derive(Serialize)]
pub struct AppInfo {
    pub name: String,
    pub version: String,
    pub platform: String,
    /// 数据目录，界面提供「打开配置文件夹」
    pub data_dir: String,
}

#[tauri::command]
pub fn app_info(state: State<'_, AppState>) -> AppInfo {
    AppInfo {
        name: triage_core::PRODUCT_NAME.to_string(),
        version: triage_core::VERSION.to_string(),
        platform: std::env::consts::OS.to_string(),
        data_dir: state.data_dir().display().to_string(),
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
/// ⚠ 探测失败不返回错误：它是说明性信息，不是运行前提。
/// 读不到某个子目录就少报一项，比弹一个「探测失败」的错误框有用。
#[tauri::command]
pub fn probe_data_dir(state: State<'_, AppState>) -> crate::data_dir::DirReport {
    let data_dir = state.data_dir().to_path_buf();
    // exe 目录拿不到时退回数据目录的父级——两者正常情况下就是同一个。
    let exe_dir = crate::data_dir::exe_dir().unwrap_or_else(|_| {
        data_dir
            .parent()
            .map_or_else(|| data_dir.clone(), std::path::Path::to_path_buf)
    });
    crate::data_dir::probe(&data_dir, &exe_dir)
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
}

/// 查询后台初始化是否失败。
///
/// 为什么需要这个命令：`setup` 里那些非首帧必须的初始化被挪进了
/// `tauri::async_runtime::spawn`，失败后没有人接住。只写日志的话，
/// 用户看到的是「功能莫名其妙不工作」，而日志只有开发者会看。
/// 把原因存进 `AppState` 并开一个查询口，前端就能给出明确提示与重试按钮。
#[tauri::command]
pub fn init_status(state: State<'_, AppState>) -> InitStatus {
    let failure = state.init_failure();
    let http_ready = state.http().is_ok();

    InitStatus {
        failed: failure.is_some() || !http_ready,
        stage: failure.as_ref().map(|f| f.stage.clone()),
        detail: failure.as_ref().map(|f| f.detail.clone()),
        at: failure.as_ref().map(|f| f.at.clone()),
        http_ready,
    }
}

/// 重试初始化（目前只覆盖网络客户端）。
///
/// 返回 `true` 表示这次成功了。前端据此清掉错误提示。
///
/// **不重试缓存目录**：那是一个 `create_dir_all`，失败原因几乎只有权限，
/// 重试同样是失败，只会让用户反复点。真要修必须先改权限。
#[tauri::command]
pub fn retry_init(state: State<'_, AppState>) -> bool {
    let ttl = state.config().cache_ttl_secs;

    match crate::make_http_client(state.data_dir(), ttl) {
        Ok(client) => {
            if let Ok(mut guard) = state.http.lock() {
                *guard = Some(std::sync::Arc::new(client));
            }
            state.clear_init_failure();
            tracing::info!("手动重试初始化：网络客户端已就绪");
            true
        }
        Err(e) => {
            tracing::warn!(error = %e, "手动重试初始化失败");
            // 失败原因也要更新，否则界面上会一直显示旧的原因
            state.set_init_failure("初始化网络客户端", &e);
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
    pub concurrency: usize,
    pub prerequisite: Option<String>,
}

/// 所有已知来源的静态描述。
fn source_catalog() -> Vec<(&'static str, &'static str, Option<&'static str>)> {
    vec![
        (
            "minekuai",
            "麦块",
            Some("公开接口，自带中文标题与描述，国内模组识别率较好"),
        ),
        ("modrinth", "Modrinth", None),
        (
            "mcmod",
            "MC百科",
            Some("该站点有反爬保护，可能需要人工完成一次验证"),
        ),
        (
            "curseforge",
            "CurseForge",
            Some("该站点在国内通常需要代理，且响应较慢"),
        ),
    ]
}

/// 全部已知来源 id。`source_catalog` 与校验共用同一份事实。
///
/// 从 `source_catalog()` 现算而不是再写一遍字面量：两处各写一份，
/// 新增来源时必然漏一处，而漏掉的表现是「设置页里有这个开关，
/// 但扫描永远忽略它」——静默的。
fn known_source_ids() -> Vec<&'static str> {
    source_catalog().into_iter().map(|(id, _, _)| id).collect()
}

#[tauri::command]
pub fn load_config(state: State<'_, AppState>) -> ConfigView {
    let config = state.config();
    let sources = source_catalog()
        .into_iter()
        .map(|(id, label, prereq)| {
            let entry = config.sources.iter().find(|s| s.id == id);
            SourceView {
                id: id.to_string(),
                label: label.to_string(),
                enabled: entry.is_some_and(|s| s.enabled),
                order: entry.map_or(99, |s| s.order),
                concurrency: entry.map_or_else(
                    || triage_config::default_source_concurrency(id),
                    triage_config::SourceConfig::effective_concurrency,
                ),
                prerequisite: prereq.map(std::string::ToString::to_string),
            }
        })
        .collect();

    ConfigView { config, sources }
}

/// 保存整份配置。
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
/// 返回值保持 `()`：这是既有契约，前端 `saveConfig` 声明的是 `Promise<void>`。
/// 改成 `Result` 会破坏 `ipc_contract` 里已登记的调用形状。
#[tauri::command]
pub fn save_config(state: State<'_, AppState>, config: triage_config::Config) {
    let mut config = config;

    // 背景显示参数：四个都是 0–1 的浮点，越界会直接坏在 CSS 上。
    let bg = &mut config.ui.background;
    bg.dim = crate::validate::clamp_f64(bg.dim as f64, 0.0, 1.0) as f32;
    bg.blur = crate::validate::clamp_f64(bg.blur as f64, 0.0, 1.0) as f32;
    bg.opacity = crate::validate::clamp_f64(bg.opacity as f64, 0.0, 1.0) as f32;
    bg.backdrop_blur = crate::validate::clamp_f64(bg.backdrop_blur as f64, 0.0, 1.0) as f32;

    // 缓存 TTL：与 `set_cache_ttl` 同一套区间，否则两条路径会给出不同结果——
    // 用户从设置页改是 [1,90] 天，从「保存配置」走却是任意值。
    config.cache_ttl_secs =
        crate::validate::clamp_u64(config.cache_ttl_secs, 60, CACHE_TTL_MAX_DAYS * 24 * 3600);

    // 并发：0 会让扫描一个模组都查不动，上限与 `effective_concurrency` 保持一致。
    config.scan.concurrency = config.scan.concurrency.clamp(1, 32);

    state.update_config(config);
}

/* ───────────────────────── 扫描 ───────────────────────── */

#[derive(Deserialize)]
pub struct ScanParams {
    pub directory: String,
    #[serde(default)]
    pub source_ids: Option<Vec<String>>,
    #[serde(default)]
    pub recheck: Option<bool>,
    /// 只重扫上次结果里仍待确认的那些 jar。
    ///
    /// **筛选由后端自己完成**，前端只传这一个意图标记：模式是「上次结果 +
    /// 目录一致性核对」，把规则复制到前端必然漂移。目录对不上时退化为全量重扫
    /// 并记一条警告——拿 A 整合包的待确认名单去筛 B 整合包的文件，
    /// 只会筛出 0 个。
    #[serde(default)]
    pub only_unresolved: bool,
}

/// 扫描结果。
#[derive(Serialize)]
pub struct ScanResult {
    pub run_id: u64,
    pub profiles: Vec<triage_core::ModProfile>,
    pub summary: ScanSummary,
    pub cancelled: bool,
    pub finished_at: String,
    pub directory: String,
}

/// 进度事件载荷。
#[derive(Serialize, Clone)]
pub struct ProgressPayload {
    pub run_id: u64,
    pub stage: ScanStage,
}

/// 单条结果就绪事件。
#[derive(Serialize, Clone)]
pub struct ScanRow {
    pub run_id: u64,
    pub index: usize,
    pub total: usize,
    pub profile: triage_core::ModProfile,
}

/// 启动扫描。
///
/// 这是唯一耗时较长的命令。用 `async` 让 Tauri 把它放到自己的运行时里，
/// 不阻塞 UI 线程；进度通过事件推送，前端监听 `scan-progress` 与 `scan-row`。
fn scan_task_concurrency(config: &triage_config::Config, source_ids: &[String]) -> usize {
    source_ids
        .iter()
        .map(|id| {
            config.sources.iter().find(|s| &s.id == id).map_or_else(
                || triage_config::default_source_concurrency(id),
                |s| s.effective_concurrency(),
            )
        })
        .max()
        .unwrap_or(1)
        .max(config.effective_concurrency())
        .clamp(1, 12)
}

#[tauri::command]
pub async fn start_scan(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    params: ScanParams,
) -> Result<ScanResult, String> {
    let config = state.config();
    let run_id = RUN_SEQ.fetch_add(1, Ordering::SeqCst) + 1;

    let Some(_scan_running) = crate::ScanRunningGuard::try_acquire(state.scan_running()) else {
        return Err("上一次扫描还没有结束，请等待完成或取消后重试。".into());
    };
    state.scan_cancel().store(false, Ordering::SeqCst);

    let source_ids = params
        .source_ids
        .unwrap_or_else(|| config.enabled_sources());
    let recheck = params.recheck.unwrap_or(config.recheck.enabled);

    // ── 来源 id 校验 ──
    //
    // 未知 id 在 `Scanner::build_sources` 里会被**静默忽略**（那是对的：
    // 配置文件里可能残留已删除的来源名）。但前端传进来的 id 不是那种情况——
    // 拼错一个字母就会导致「这个来源一次都没查，而界面没有任何提示」。
    //
    // 所以这里把未知 id 挑出来记一条警告，并**继续用剩下的**：
    // 报错会让用户连其它来源都用不了，而记日志至少留下线索。
    //
    // ⚠ 这条检查**不改变「访问哪些来源」的语义**：它只做减法（去掉不认识的），
    // 绝不做加法。用户关掉的来源不会因为这里而被打。
    let known = known_source_ids();
    let (valid, unknown): (Vec<String>, Vec<String>) = source_ids
        .into_iter()
        .partition(|id| known.contains(&id.as_str()));

    if !unknown.is_empty() {
        tracing::warn!(
            unknown = ?unknown,
            "扫描参数里有未知的来源 id，已忽略（不影响其余来源）"
        );
    }
    let source_ids = valid;

    let overrides: Vec<(String, SideRequirement)> = config
        .overrides
        .list()
        .into_iter()
        .map(|e| (e.mod_id.clone(), e.requirement))
        .collect();

    // ── 局部重扫：只扫上次结果里仍待确认的那些 ──
    //
    // 筛什么由后端决定，前端只传 `only_unresolved`。「上次结果 + 目录一致性」
    // 这套判断已经存在于 `start_build`，这里复用同一套思路：
    // 拿整合包 A 的待确认名单去筛整合包 B 的 mods，只会筛出 0 个 jar，
    // 然后静默生成一份「扫了 0 个」的结果。
    let only_files = if params.only_unresolved {
        match unresolved_targets(&state, &params.directory) {
            Ok(list) => {
                tracing::info!(count = list.len(), "局部重扫：只处理待确认项");
                Some(list)
            }
            Err(reason) => {
                // 退化为全量而不是报错：用户的意图是「把没定论的再查一遍」，
                // 全量重扫能满足这个意图，只是慢一些。原因写进日志。
                tracing::warn!(%reason, "局部重扫条件不满足，退化为全量重扫");
                None
            }
        }
    } else {
        None
    };

    // 内置客户端名单：从数据目录读，读不出来按空名单处理（不阻断扫描）。
    // 用户在设置里关掉时传 None，这样扫描侧连匹配都不做。
    let client_list = if config.client_list.enabled {
        let mut list = crate::clientlist::ClientModList::load(state.data_dir());
        // 文件里还没有条目时，用内置表垫底——首次使用的用户也该拿到这份提示
        if list.entries.is_empty() {
            list.entries = crate::clientlist::ClientModList::builtin().entries;
        }
        list.enabled = true;
        Some(list)
    } else {
        None
    };

    let task_concurrency = scan_task_concurrency(&config, &source_ids);

    let request = ScanRequest {
        directory: PathBuf::from(&params.directory),
        source_ids,
        rules: config.rules.clone(),
        client_list,
        recheck,
        only_files,
        policy: triage_core::Policy::PreferServerWhenConfident,
        concurrency: task_concurrency,
        retries: config.scan.retries,
        overrides,
    };

    // ── 共享的 HTTP 客户端（单例，连接池复用） ──
    //
    // 原来这里是 `make_http_client(...)`：每次扫描新建一个 `reqwest::Client`，
    // 扫描结束即丢弃，**连接池从未复用**。几百个模组 × 每个来源都要重新
    // 握手 TLS，而握手是这个工具里最贵的单次开销。
    //
    // 现在是 `AppState` 里那个长期持有的客户端；改缓存 TTL 时会重建并
    // 原子替换（见 `AppState::update_config`），所以这里每次读都是最新配置。
    //
    // 取不到时如实返回错误，不能 expect：release 是 panic = "abort"，
    // 一旦触发就是进程直接消失、没有任何提示。
    let http = state.http()?;
    for id in &request.source_ids {
        let concurrency = config.sources.iter().find(|s| &s.id == id).map_or_else(
            || triage_config::default_source_concurrency(id),
            |s| s.effective_concurrency(),
        );
        if !http.set_site_concurrency_if_idle(id, concurrency) {
            return Err(format!("来源 {id} 仍有请求未结束，请稍后重新扫描。"));
        }
    }

    // ── 在途信号量：上一次扫描被取消时它已被 close，这里必须重建 ──
    //
    // **这是「取消之后还能再扫」的关键一步。** `Semaphore::close()` 是永久的，
    // 不重建的话第二次扫描的每个请求都会立刻拿到「已取消」，
    // 表现为「扫描跑完了但一条都没查」——而日志里只有「扫描开始」，
    // 用户看到的只是「结果全是待确认」。有测试守着这条
    // （`关闭后重建仍能正常获取许可`）。
    if http.inflight().rebuild_if_closed() {
        tracing::info!("本次扫描开始前重建了在途信号量（上次取消遗留）");
    }

    let scanner = crate::scanner::Scanner::new((*http).clone());

    let app_progress = app.clone();
    let progress: crate::scanner::ProgressFn = std::sync::Arc::new(move |stage: ScanStage| {
        let _ = app_progress.emit("scan-progress", ProgressPayload { run_id, stage });
    });

    let app_row = app.clone();
    let on_row: crate::scanner::RowFn =
        std::sync::Arc::new(move |index: usize, total: usize, profile| {
            let _ = app_row.emit(
                "scan-row",
                ScanRow {
                    run_id,
                    index,
                    total,
                    profile,
                },
            );
        });

    let cancel_flag = std::sync::Arc::clone(state.scan_cancel());
    let cancel: crate::scanner::CancelFn =
        std::sync::Arc::new(move || cancel_flag.load(Ordering::SeqCst));

    // ── 分类过程日志 ──
    //
    // 每轮扫描清空重来：这份日志回答的是「这一轮为什么这么判」，
    // 混入上一轮的内容会让用户对着一份跨越两次扫描的记录排查。
    //
    // 日志通过 Tauri 事件实时推给界面，同时留在 AppState 里供导出。
    // 事件推送失败（窗口已关）不影响扫描，故忽略返回值。
    state.classify_log().reset();
    let log_sink = state.classify_log().clone();
    let app_log = app.clone();
    let on_log: crate::scanner::LogFn =
        std::sync::Arc::new(move |level, category, mod_id, file_name, source, message| {
            // push 返回的就是落库的那一条，直接推出去，
            // 保证界面看到的与导出文件里的逐字一致。
            if let Some(entry) = log_sink.push(level, category, mod_id, file_name, source, message)
            {
                let _ = app_log.emit("classify-log", entry);
            }
        });

    let outcome = scanner
        .run(request, progress, on_row, cancel, on_log)
        .await
        .map_err(|e| e.to_string())?;

    let finished_at = triage_config::now_iso8601();
    let directory = params.directory.clone();
    let partial = params.only_unresolved;

    // ── 命中过的改判：这一轮一次性回写 last_used_at ──
    //
    // 这里刻意**不在扫描过程中逐条写盘**：几百个模组里命中几十条改判，
    // 每条都 `mutate_config` 就是几十次整份配置序列化 + 落盘，
    // 而配置是整份覆盖写的（见 `AppState::update_config`）。
    // 收集到扫描结束后批量更新一次，行为等价、代价低两个数量级。
    //
    // 在任何 return 之前做，因为用户点取消也希望「用过就算用过」。
    record_override_usage(&state, &outcome.profiles);

    let mut result = ScanResult {
        run_id,
        profiles: outcome.profiles,
        summary: outcome.summary,
        cancelled: outcome.cancelled,
        finished_at: finished_at.clone(),
        directory: directory.clone(),
    };

    // 存下来，下次打开软件能直接看到。
    //
    // **取消的结果不覆盖已有结果**：用户扫 300 个模组、读到第 50 个时点取消，
    // `profiles` 只有 50 条、`summary.total` 也变成 50。直接存下去的话，
    // 下次打开软件会显示「共 50 个模组」，而实际有 300 个——用户会以为
    // 程序漏扫了 250 个。保存的应当是「一次完整扫描」的结果快照。
    if result.cancelled {
        tracing::info!("扫描被取消，本次结果不写入上次结果文件");
    } else if partial {
        // 局部重扫：把这一批的新结论**按 id 覆盖回上次结果**再整份写回。
        //
        // 直接整份覆盖会让重启后只剩这十几条：用户明明扫过 128 个，
        // 下次打开却显示「共 12 个模组」——和「取消后覆盖」是同一类数据丢失。
        let merged = merge_into_saved(&state, &result);
        if let Err(e) = state.store().save_result(&merged) {
            tracing::warn!(error = %e, "局部重扫结果合并保存失败");
        }
        // 回给前端的仍是这一批（前端按 id 自行合并），但汇总要给合并后的口径，
        // 否则结果页的指标卡会停在「12 个」。
        result.summary = merged.summary.clone();
    } else {
        let saved = SavedResult {
            run_id,
            profiles: result.profiles.clone(),
            summary: result.summary.clone(),
            cancelled: result.cancelled,
            finished_at: finished_at.clone(),
            directory: directory.clone(),
        };

        if let Err(e) = state.store().save_result(&saved) {
            tracing::warn!(error = %e, "扫描结果保存失败");
        }
    }

    // 记住这个目录，下次打开自动填上
    state.mutate_config(|c| {
        c.paths.last_mods_dir = Some(directory);
    });

    Ok(result)
}

/// 收集上次结果里仍待确认的文件名，供局部重扫过滤。
///
/// 返回 `Err` 表示条件不满足（没有上次结果 / 目录对不上 / 上次被取消），
/// 调用方据此退化为全量重扫。**返回空 `Ok(Vec::new())` 也不等于没问题**：
/// 那意味着上次结果里确实没有待确认项，此时只该扫 0 个，
/// 而不是把几百个重扫一遍。
fn unresolved_targets(state: &AppState, directory: &str) -> Result<Vec<String>, String> {
    let Some(saved) = state.store().load_result() else {
        return Err("没有上次扫描结果".into());
    };

    if saved.cancelled {
        return Err("上次扫描被中止，结果不完整".into());
    }

    // 目录一致性：与 `start_build` 同一套判据——扫描目录可能记成
    // 整合包根，也可能是它下面的 mods。
    let want = PathBuf::from(directory);
    let saved_dir = PathBuf::from(&saved.directory);
    let same_dir = saved_dir == want || saved_dir == want.join("mods");

    if !same_dir {
        return Err(format!(
            "上次扫描的是「{}」，与当前目录不一致",
            saved.directory
        ));
    }

    Ok(saved
        .profiles
        .iter()
        .filter(|p| p.verdict.requirement == SideRequirement::Unresolved)
        .map(|p| p.file_name.clone())
        .collect())
}

/// 把局部重扫的结果按 id 合并进上次结果。
fn merge_into_saved(state: &AppState, result: &ScanResult) -> SavedResult {
    let Some(mut saved) = state.store().load_result() else {
        // 没有上次结果（理论上不该走到这里，前面已核对过）：当作全量写。
        return SavedResult {
            run_id: result.run_id,
            profiles: result.profiles.clone(),
            summary: result.summary.clone(),
            cancelled: false,
            finished_at: result.finished_at.clone(),
            directory: result.directory.clone(),
        };
    };

    let fresh: std::collections::HashMap<&str, &triage_core::ModProfile> =
        result.profiles.iter().map(|p| (p.id.as_str(), p)).collect();

    // 同名按 id 覆盖；不在本批里的条目原样保留。
    for p in &mut saved.profiles {
        if let Some(new) = fresh.get(p.id.as_str()) {
            *p = (*new).clone();
        }
    }

    saved.run_id = result.run_id;
    saved.finished_at.clone_from(&result.finished_at);
    saved.summary = ScanSummary::tally(&saved.profiles, result.summary.elapsed_ms);
    saved
}

/// 把本轮真正命中的改判记录的 `last_used_at` 更新为现在。
///
/// 「命中」的定义是：某个模组的 `mod_id` 在覆写表里，且它的结论确实来自改判
/// （`overridden == true`）。只更新有变化的条目，**一次 `mutate_config` 写完**。
fn record_override_usage(state: &AppState, profiles: &[triage_core::ModProfile]) {
    let used: std::collections::HashSet<&str> = profiles
        .iter()
        .filter(|p| p.overridden && !p.mod_id.is_empty())
        .map(|p| p.mod_id.as_str())
        .collect();

    if used.is_empty() {
        return;
    }

    let now = triage_config::now_iso8601();
    let touched = std::sync::atomic::AtomicUsize::new(0);

    state.mutate_config(|c| {
        c.overrides.touch_used(&used, &now, &touched);
    });

    tracing::info!(
        count = touched.load(Ordering::SeqCst),
        "已更新命中改判的最近使用时刻"
    );
}

/// 请求取消扫描。
///
/// ## 为什么还要 close 在途信号量
///
/// 光设取消标志不够：**已经卡在信号量上等待的任务走不到检查标志那一步**——
/// 它们要等前面那些请求跑完才轮到自己，而那可能要几十秒。
/// `close()` 会让所有等待者立刻拿到 `Err`，从而真正停下来。
///
/// ⚠ `close()` 是永久的。下一次扫描开始时 `start_scan` 会
/// `rebuild_if_closed()` 换一个新的——**少了那一步，第二次扫描
/// 会一个请求都不发**（有测试守着）。
///
/// 拿不到客户端时只设标志：那种情况下扫描根本没在发请求，
/// 也就没有等待者需要唤醒。
#[tauri::command]
pub fn cancel_scan(state: State<'_, AppState>) -> bool {
    let was_running = !state.scan_cancel().swap(true, Ordering::SeqCst);

    if let Ok(http) = state.http() {
        http.inflight().close();
    }

    was_running
}

#[tauri::command]
pub fn load_last_result(state: State<'_, AppState>) -> Option<SavedResult> {
    state.store().load_result()
}

#[tauri::command]
pub fn clear_last_result(state: State<'_, AppState>) -> Result<(), String> {
    state.store().clear_result().map_err(|e| e.to_string())
}

/* ───────────────────────── 手动改判 ───────────────────────── */

/// 记录一次手动改判。
///
/// **备注是「不传就保留」，不是「不传就清空」。** 前端在只想改分类、
/// 不重填备注时会传空字符串；而配置是整份覆盖写的，一次空串就会把
/// 用户之前写下的判据永久抹掉。清空备注的意图由 `clear_override` 表达
/// （整条删除），不靠把 note 写空。
///
/// 返回落盘后的整条记录（含后端补上的时间戳），前端据此同步 `config.overrides`——
/// 不同步的话，之后任意一次 `patchConfig` 都会把旧数组整份存回去，
/// 把刚做的改判抹掉。
#[tauri::command]
pub fn set_override(
    state: State<'_, AppState>,
    mod_id: String,
    requirement: SideRequirement,
    note: String,
) -> triage_config::OverrideEntry {
    let entry = triage_config::OverrideEntry {
        mod_id: mod_id.clone(),
        requirement,
        note,
        created_at: String::new(),
        last_used_at: None,
    };

    let mut saved = entry.clone();
    state.mutate_config(|c| {
        saved = c.overrides.upsert_keeping_note(entry.clone());
    });

    tracing::info!(mod_id = %mod_id, ?requirement, "已记录手动改判");

    // 本地学习：用户把这个模组改判成「仅客户端」，说明它确实是客户端模组。
    // 记进名单，下次扫描时直接给一条 Hint 提示。
    //
    // 只在**改判成仅客户端**时学：改判成「两端都需要」说明名单可能误伤了它，
    // 那正是反向例外的场景，由用户显式标（`except_client_mod`），不自动做——
    // 自动标例外会把一个真的客户端模组从名单里永久踢出去。
    if requirement == SideRequirement::DisplayOnly {
        let mut list = crate::clientlist::ClientModList::load(state.data_dir());
        if list.entries.is_empty() {
            list = crate::clientlist::ClientModList::builtin();
        }
        list.learn(&mod_id, "");
        match list.save(state.data_dir()) {
            Ok(path) => tracing::info!(path = %path.display(), "已把这个模组学进客户端名单"),
            // 写不进去只记日志：学习是锦上添花，不该让改判本身失败
            Err(e) => tracing::warn!(error = %e, "客户端名单落盘失败"),
        }
    }

    saved
}

#[tauri::command]
pub fn clear_override(state: State<'_, AppState>, mod_id: String) {
    state.mutate_config(|c| {
        c.overrides.remove(&mod_id);
    });
}

#[tauri::command]
pub fn clear_all_overrides(state: State<'_, AppState>) {
    state.mutate_config(|c| {
        c.overrides.clear();
    });
}

/* ───────────────────────── 内置客户端名单 ───────────────────────── */

/// 名单的展示状态。
#[derive(Serialize)]
pub struct ClientListStatus {
    /// 用户是否在设置里启用了它
    pub enabled: bool,
    /// 有效条目数
    pub active: usize,
    /// 被标为反向例外的条目数
    pub excepted: usize,
    /// 名单文件路径（可能还没生成）
    pub path: String,
}

/// 读名单状态。只读，不改任何东西。
#[tauri::command]
pub fn client_list_status(state: State<'_, AppState>) -> ClientListStatus {
    let enabled = state.config().client_list.enabled;
    let mut list = crate::clientlist::ClientModList::load(state.data_dir());
    if list.entries.is_empty() {
        list = crate::clientlist::ClientModList::builtin();
    }
    let (active, excepted) = list.stats();
    ClientListStatus {
        enabled,
        active,
        excepted,
        path: state
            .data_dir()
            .join(crate::clientlist::LIST_FILE_NAME)
            .display()
            .to_string(),
    }
}

/// 把一个模组标为「名单误伤了它」，从此不再命中。
///
/// 这是误伤的唯一出口。没有它，一次误判会让用户永久不信这份名单。
/// 保留条目而不是删除，是为了让它下次更新名单时不会被重新加回来。
#[tauri::command]
pub fn except_client_mod(state: State<'_, AppState>, mod_id: String) -> Result<(), String> {
    if mod_id.trim().len() < 2 {
        return Err("模组 ID 太短，标例外没有意义。".into());
    }
    let mut list = crate::clientlist::ClientModList::load(state.data_dir());
    if list.entries.is_empty() {
        list = crate::clientlist::ClientModList::builtin();
    }
    list.except(&mod_id);
    list.save(state.data_dir())
        .map(|_| ())
        .map_err(|e| format!("写入客户端名单失败：{e}"))
}

/// 恢复内置名单：把用户的学习记录与例外全部清掉，回到出厂状态。
#[tauri::command]
pub fn reset_client_list(state: State<'_, AppState>) -> Result<(), String> {
    let list = crate::clientlist::ClientModList::builtin();
    list.save(state.data_dir())
        .map(|_| ())
        .map_err(|e| format!("写入客户端名单失败：{e}"))
}

/* ───────────────────────── 分类落地 ───────────────────────── */

fn remember_output_paths(
    paths: &mut triage_config::PathConfig,
    original: &triage_config::PathConfig,
    plan: &OutputPlan,
) {
    if paths.output_mode == original.output_mode
        && paths.server_out_dir == original.server_out_dir
        && paths.client_out_dir == original.client_out_dir
        && paths.pending_out_dir == original.pending_out_dir
    {
        paths.output_mode = plan.mode;
        paths.server_out_dir = Some(plan.server_dir.clone());
        paths.client_out_dir = Some(plan.client_dir.clone());
        paths.pending_out_dir = Some(plan.pending_dir.clone());
    }
}

#[tauri::command]
pub fn preview_output(
    plan: OutputPlan,
    profiles: Vec<triage_core::ModProfile>,
) -> Result<OutputPreview, String> {
    crate::output::validate(&plan)?;
    Ok(crate::output::preview(&plan, &profiles))
}

/// 执行落地复制。
///
/// **必须是 async**：同步命令跑在 Tauri 的主线程上，复制几百个 jar
/// （几百 MB 到几 GB）会把整个窗口冻住——进度条不动、取消按钮点不到，
/// 连 `cancel_scan` 这种同步命令也排不上队。用户除了等就只能强杀。
///
/// 阻塞的文件操作放进 `spawn_blocking`，不占运行时线程。
///
/// ## 输入校验
///
/// 三个目标目录与扫描目录都要过 `validate::openable_path`：
/// 它们是**会被写入**的路径，`\\?\` 设备路径或 UNC 共享写起来会以
/// 一种极难归因的方式失败（权限、延迟、部分成功）。提前拒掉，
/// 用户至少知道是哪一条不通过。
///
/// `output::validate` 仍然照常调用：它管的是「三个目录之间不能重叠」
/// 这类**语义**约束，与这里的**形状**校验互补，不能互相替代。
#[tauri::command]
pub async fn apply_output(
    state: State<'_, AppState>,
    plan: OutputPlan,
    profiles: Vec<triage_core::ModProfile>,
) -> Result<OutputReport, String> {
    /*
     * ⚠ **重入保护**，理由同 `start_build`：前端按钮的禁用只依赖前端
     * 状态，双击或重开窗口后会并发复制同一批文件。而 copy + rename 的
     * 临时文件名不带序号，两个任务会互相覆盖，最终目录内容不确定。
     */
    let Some(_apply_running) = crate::ApplyRunningGuard::try_acquire(state.apply_running()) else {
        return Err("上一次复制还没结束，请等它完成或先点「停止」。".into());
    };

    crate::output::validate(&plan)?;

    // 形状校验：失败时把「哪一条不通过」原样交给用户。
    for (label, dir) in [
        ("扫描目录", &plan.mods_dir),
        ("服务端目录", &plan.server_dir),
        ("客户端目录", &plan.client_dir),
        ("待确认目录", &plan.pending_dir),
    ] {
        crate::validate::openable_path(dir).map_err(|e| format!("{label}：{}", e.message()))?;
    }

    let original_paths = state.config().paths;
    state.apply_cancel().store(false, Ordering::SeqCst);
    let cancel_flag = std::sync::Arc::clone(state.apply_cancel());

    let plan_for_copy = plan.clone();
    let report = tokio::task::spawn_blocking(move || {
        crate::output::apply(
            &plan_for_copy,
            &profiles,
            Box::new(move || cancel_flag.load(Ordering::SeqCst)),
            |_, _, _| {},
        )
    })
    .await
    .map_err(|e| format!("复制过程出错：{e}"))?;

    state.mutate_config(|c| remember_output_paths(&mut c.paths, &original_paths, &plan));

    Ok(report)
}

/* ───────────────────────── 分类过程日志 ───────────────────────── */

/// 读取分类过程日志。
///
/// `after` 是已有记录的最后一个序号；传 0 取全部。
/// 前端首屏拉全量、之后每次只拉增量，避免几百条日志反复全量传输。
#[tauri::command]
pub fn read_classify_log(
    state: State<'_, AppState>,
    after: Option<u64>,
) -> crate::classify_log::LogSnapshot {
    let log = state.classify_log();
    match after {
        Some(seq) if seq > 0 => {
            let entries = log.since(seq);
            crate::classify_log::LogSnapshot {
                total: entries.len() as u64,
                entries,
                dropped: 0,
            }
        }
        _ => log.snapshot(),
    }
}

/// 导出分类过程日志到指定目录，返回写出的文件路径。
///
/// 同时产出人读的 `.txt` 与机器可读的 `.jsonl`：
/// 前者直接发给别人或贴进工单，后者便于脚本按模组、来源统计。
/// 目标目录沿用与报告导出同一套形状校验。
#[tauri::command]
pub fn export_classify_log(
    state: State<'_, AppState>,
    directory: String,
) -> Result<Vec<String>, String> {
    crate::validate::openable_path(&directory).map_err(|e| format!("导出目录：{}", e.message()))?;

    let snapshot = state.classify_log().snapshot();
    if snapshot.entries.is_empty() {
        return Err("这一轮还没有分类日志。下一步：先运行一次分类，再导出。".to_string());
    }

    let dir = PathBuf::from(&directory);
    std::fs::create_dir_all(&dir).map_err(|e| format!("无法创建导出目录：{e}"))?;

    let stamp = crate::report::timestamp_for_filename();
    let text_path = dir.join(format!("分类日志_{stamp}.txt"));
    let jsonl_path = dir.join(format!("分类日志_{stamp}.jsonl"));

    std::fs::write(&text_path, snapshot.to_text())
        .map_err(|e| format!("写入分类日志失败（{}）：{e}", text_path.display()))?;
    std::fs::write(&jsonl_path, snapshot.to_jsonl())
        .map_err(|e| format!("写入分类日志 JSONL 失败（{}）：{e}", jsonl_path.display()))?;

    Ok(vec![
        text_path.display().to_string(),
        jsonl_path.display().to_string(),
    ])
}

/* ───────────────────────── 报告导出 ───────────────────────── */

#[derive(Deserialize)]
pub struct ExportParams {
    pub directory: String,
    pub profiles: Vec<triage_core::ModProfile>,
    pub summary: ScanSummary,
    pub formats: crate::report::ExportFormats,
    #[serde(default)]
    pub prefix: Option<String>,
}

/// 导出报告。
///
/// 与 `apply_output` 同理必须是 async：一次导出会写 5 个文件，
/// 几百个模组的 CSV / HTML 都是 MB 级，同步命令会把窗口冻住。
/// 从配置里取出「模组 ID → 改判备注」的映射。
///
/// 只收**非空备注**：空字符串的条目放进去只会让下游多一次 `is_empty` 判断，
/// 而导出层已经用 `note_of` 做了同样的检查。
fn override_notes(cfg: &triage_config::Config) -> crate::report::OverrideNotes {
    cfg.overrides
        .list()
        .into_iter()
        .filter(|e| !e.note.trim().is_empty())
        .map(|e| (e.mod_id.clone(), e.note.clone()))
        .collect()
}

#[tauri::command]
pub async fn export_report(
    state: State<'_, AppState>,
    params: ExportParams,
) -> Result<Vec<String>, String> {
    let stamp = crate::report::timestamp_for_filename();

    /*
     * ⚠ 目标目录要过一遍形状校验，与 `apply_output` 同一套边界。
     *
     * `apply_output` 逐个过 `validate::openable_path`，而这里原来是
     * `PathBuf::from(&params.directory)` 直接用——同一个界面上两个
     * 「往某个目录写文件」的动作，安全边界不一致。
     *
     * 挡的是这几种：UNC 设备路径（`\\?\C:\...`）、裸设备名、跨盘符的
     * 奇怪串。它们不会让正常用户觉得痛，但会绕过 `apply_output` 那边的
     * 拒绝逻辑，把文件写到预期之外的地方。
     */
    crate::validate::openable_path(&params.directory)
        .map_err(|e| format!("导出目录：{}", e.message()))?;

    let dir = PathBuf::from(&params.directory);
    let directory_for_config = params.directory.clone();

    // 改判备注来自**配置的覆写表**，不是扫描产物。
    // 导出时在这里取一次快照，交给报告层——报告层不持有 AppState。
    let notes = override_notes(&state.config());
    let notes_for_export = notes.clone();

    let files = tokio::task::spawn_blocking(move || {
        crate::report::export_all(
            &dir,
            &params.profiles,
            &params.summary,
            &params.formats,
            params.prefix.as_deref(),
            &stamp,
            &notes_for_export,
        )
        .map(|r| r.files)
        .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("导出过程出错：{e}"))??;

    state.mutate_config(|c| {
        c.paths.last_export_dir = Some(directory_for_config.clone());
    });

    Ok(files)
}

/* ───────────────────────── 搭服务端 ───────────────────────── */

#[tauri::command]
pub fn probe_client_instance(
    root: String,
    allow_unrecognized: Option<bool>,
) -> Result<ClientInstance, String> {
    // 必须是已存在的目录：`probe` 会去读它下面的目录结构，
    // 传一个不存在的路径只会得到一堆空字段，看起来像「没装加载器」。
    let path = crate::validate::existing_dir(&root)?;
    let mut instance = if allow_unrecognized.unwrap_or(false) {
        crate::builder::probe_with_confirmation(&path, true)?
    } else {
        crate::builder::probe(&path)?
    };

    // 目录结构判断不出加载器时，读几个 jar
    if instance.loader == triage_core::Loader::Unknown {
        let mods = path.join("mods");
        if mods.is_dir() {
            instance.loader = crate::builder::detect_loader_from_jars(&mods);
        }
    }

    Ok(instance)
}

#[tauri::command]
pub async fn find_java_runtimes(force: Option<bool>) -> Result<Vec<JavaRuntime>, String> {
    // 扫注册表、遍历目录要几百毫秒，还要跑十几次 java -version，
    // 放阻塞线程池里，别占运行时。
    //
    // `force` 为真时绕过进程内缓存：用户刚装完 Java、点「重新扫描」时用得上。
    let force = force.unwrap_or(false);
    tokio::task::spawn_blocking(move || {
        if force {
            crate::java::discover_fresh()
        } else {
            crate::java::discover()
        }
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn inspect_java(path: String) -> Result<JavaRuntime, String> {
    // 必须是已存在的文件：`inspect` 会去跑 `java -version`，
    // 传一个不存在的路径时子进程启动失败，错误信息是系统级的
    // 「系统找不到指定的文件」，用户看不懂那是路径错了。
    let path = crate::validate::existing_file(&path)?;
    crate::java::inspect(&path, "manual")
        .ok_or_else(|| format!("这个文件不是可用的 Java：{}", path.display()))
}

/// 按游戏版本从已发现的 Java 里挑一个最合适的。
///
/// 前端用它做「自动选择」：用户选了客户端实例之后，不必自己在列表里
/// 判断哪个版本对得上。挑法见 `java::pick_for`——优先精确匹配，
/// 其次是最小的够用版本，绝不给更低的版本。
///
/// 返回 `None` 表示没有够用的版本（本机 Java 全低于要求），
/// 这时前端应当提示用户装一个新的，而不是替他选一个跑不起来的。
///
/// `game_version` 会先做范围校验：它不是自由文本，而是从版本列表里选的。
/// 传一个明显异常的长串（比如整段 HTML）进去只会在 `required_java_for`
/// 里做无意义的解析，提前拒掉更清楚。
#[tauri::command]
pub async fn pick_java_for(game_version: String) -> Result<Option<JavaRuntime>, String> {
    // 长度上限：真实的版本号最长也就 `1.20.4-pre2` 这个量级，
    // 32 字符已经很宽松。超长输入只可能来自异常调用。
    if game_version.len() > 32 {
        return Err(format!(
            "游戏版本号过长（{} 个字符）。下一步：从版本列表里选择，不要手工输入。",
            game_version.len()
        ));
    }

    let Some(required) = crate::builder::required_java_for(&game_version) else {
        // 版本号解析不出来就不猜，交回给用户手动选
        return Ok(None);
    };

    let runtimes = tokio::task::spawn_blocking(crate::java::discover)
        .await
        .map_err(|e| e.to_string())?;

    Ok(crate::java::pick_for(required, &runtimes).cloned())
}

#[tauri::command]
pub async fn list_client_worlds(client_root: String) -> Result<Vec<String>, String> {
    tokio::task::spawn_blocking(move || {
        crate::builder::list_worlds(std::path::Path::new(&client_root))
    })
    .await
    .map_err(|e| format!("读取存档列表失败：{e}"))?
}

/* ───────────────────────── 构建 ───────────────────────── */

#[derive(Deserialize)]
pub struct BuildRequest {
    pub client_root: String,
    pub out_dir: String,
    #[serde(default)]
    pub world_name: Option<String>,
    pub loader: triage_core::Loader,
    #[serde(default)]
    pub loader_version: Option<String>,
    #[serde(default)]
    pub game_version: Option<String>,
    pub java_path: String,
    #[serde(default)]
    pub copy_dirs: Vec<String>,
    /// 已明确选择复制目录；为真时空列表表示不复制任何目录。
    #[serde(default)]
    pub copy_dirs_resolved: bool,
    /// 复制规格（新）。为空表示沿用 `copy_dirs` 的等价规格
    #[serde(default)]
    pub copy_specs: Vec<triage_config::CopySpec>,
    pub jvm: triage_config::JvmConfig,
    pub properties: triage_config::ServerPropertiesDefaults,
    #[serde(default)]
    pub verify_launch: bool,
    /// 开服检测：真的跑一次服务端，失败时把日志与诊断交出来。
    ///
    /// 与 `verify_launch` 的区别在**失败之后怎么办**：
    /// `verify_launch` 只回报一个布尔（能不能开服），
    /// 这个开关还要求把「为什么开不了」整理成能直接问 AI 的一页。
    /// 两者共用同一次启动，不重复跑。
    #[serde(default)]
    pub check_launch: bool,
    #[serde(default)]
    pub zip_after: bool,
    /// 仅输出压缩包，构建目录使用独立临时目录。
    #[serde(default)]
    pub zip_only: bool,
    /// 服务端图标（`server-icon.png`）的来源图片路径。
    ///
    /// 为空表示不生成——刻意不内置默认图：作者没选图标说明他不在乎，
    /// 塞一张无关的默认图反而让人以为是自己的。
    #[serde(default)]
    pub server_icon: Option<String>,
    /// 勾选「同意 EULA」。开启启动验证时只有它能让服务端真的跑完一次。
    #[serde(default)]
    pub accept_eula: bool,
    /// 用户已知风险、坚持用这个 Java 继续。
    ///
    /// 这是 Java 版本**阻断的逃生舱**，不是绕过校验的后门：
    /// 本机只装了低版本 Java、或用户明确知道自己要用哪个运行时（比如
    /// 想用 Java 22 开 1.20.1 的服）时，得有一条能走下去的路，
    /// 否则他会被永久卡在预检查这一步。为 `true` 时跳过阻断，
    /// 把原来那条警告原样写进 `warnings`，用户仍能看到风险提示。
    #[serde(default)]
    pub accept_java_risk: bool,
    /// 服务端要装的模组文件名。名单已确认时允许为空，表示无需复制模组。
    /// 旧调用未确认名单时，空列表沿用上次扫描结果，再为空则复制全部并警告。
    #[serde(default)]
    pub server_mods: Vec<String>,
    /// 已提供完整分类名单；为真时空列表也有明确含义，不再回退。
    #[serde(default)]
    pub server_mods_resolved: bool,

    /// 命令层在解析扫描结果时累积的警告（不从前端传，不序列化）。
    #[serde(skip)]
    pub scan_warnings: Vec<String>,
}

fn validate_world_copy_specs(
    specs: &[triage_config::CopySpec],
    client: &std::path::Path,
    output: &std::path::Path,
) -> Result<(), String> {
    let saves_real = crate::path_probe::resolve_path(&client.join("saves"))?;
    let world_real = crate::path_probe::resolve_path(&output.join("World"))?;
    for spec in specs {
        let source = spec.source.replace('\\', "/");
        let target = spec.target().replace('\\', "/");
        let source_first = source
            .split('/')
            .find(|s| !s.is_empty() && *s != ".")
            .unwrap_or("");
        let target_first = target
            .split('/')
            .find(|s| !s.is_empty() && *s != ".")
            .unwrap_or("");
        let source_real = crate::path_probe::resolve_path(&client.join(&source))?;
        let target_real = crate::path_probe::resolve_path(&output.join(&target))?;
        if source_first.is_empty()
            || source_first.eq_ignore_ascii_case("saves")
            || crate::path_probe::contains_path(&saves_real, &source_real)
        {
            return Err(
                "选择存档时不能同时复制 saves 或整个客户端目录，请取消对应复制目录选择。".into(),
            );
        }
        if target_first.is_empty()
            || target_first.eq_ignore_ascii_case("World")
            || crate::path_probe::contains_path(&world_real, &target_real)
            || crate::path_probe::contains_path(&target_real, &world_real)
        {
            return Err("复制规格不能写入输出根目录或 World，请修改目标路径。".into());
        }
    }
    Ok(())
}

fn preflight_world(
    client: &std::path::Path,
    world_name: Option<&str>,
    specs: &[triage_config::CopySpec],
    output: &std::path::Path,
    cancel: &dyn Fn() -> bool,
    scan_tree: bool,
) -> Result<Option<PathBuf>, String> {
    let Some(name) = world_name else {
        return Ok(None);
    };
    crate::builder::reject_world_link_ancestors(output)?;
    triage_config::copyspec::validate_all(specs)?;
    validate_world_copy_specs(specs, client, output)?;
    let source = crate::builder::validate_world(client, name, cancel, scan_tree)?;
    let src_real = crate::path_probe::resolve_path(&source)?;
    let out_real = crate::path_probe::resolve_path(output)?;
    if crate::path_probe::contains_path(&src_real, &out_real)
        || crate::path_probe::contains_path(&out_real, &src_real)
    {
        return Err("输出路径与原存档重叠，请选择独立目录。".into());
    }
    match std::fs::symlink_metadata(output) {
        Ok(meta) if !meta.is_dir() || crate::builder::world_is_link(&meta) => {
            return Err("输出路径不是安全的普通目录。".into());
        }
        Ok(_) => {
            for item in std::fs::read_dir(output).map_err(|e| format!("无法检查输出目录：{e}"))?
            {
                let item = item.map_err(|e| format!("无法检查输出目录：{e}"))?;
                if item
                    .file_name()
                    .to_string_lossy()
                    .eq_ignore_ascii_case("World")
                {
                    return Err("输出目录已存在 World（含大小写变体或链接），为保护数据已停止，请选择其他输出目录。".into());
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("无法检查输出目录：{e}")),
    }
    Ok(Some(source))
}

fn build_copy_specs(req: &BuildRequest) -> Vec<triage_config::CopySpec> {
    if !req.copy_specs.is_empty() {
        return req.copy_specs.clone();
    }
    if !req.copy_dirs.is_empty() || req.copy_dirs_resolved {
        return triage_config::copyspec::from_dir_names(&req.copy_dirs);
    }
    triage_config::copyspec::defaults()
}

/// 缺省空名单才允许兼容回退，明确空名单不能被解释成「复制全部」。
fn server_mods_need_fallback(server_mods: &[String], resolved: bool) -> bool {
    !resolved && server_mods.is_empty()
}

fn select_build_mods(jars: Vec<PathBuf>, wanted: &[String], resolved: bool) -> Vec<PathBuf> {
    if server_mods_need_fallback(wanted, resolved) {
        return jars;
    }
    jars.into_iter()
        .filter(|path| {
            let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase());
            name.is_some_and(|name| wanted.iter().any(|w| w.to_lowercase() == name))
        })
        .collect()
}

/// 明确零模组也不能代替用户清空旧目录，但必须提示已有 jar 仍会留在服务端。
fn empty_selection_existing_mods_warning(mods_dir: &std::path::Path) -> Option<String> {
    match std::fs::read_dir(mods_dir) {
        Ok(entries) => entries
            .flatten()
            .map(|entry| entry.path())
            .any(|path| {
                path.is_file()
                    && path.extension().and_then(|s| s.to_str())
                        .is_some_and(|s| s.eq_ignore_ascii_case("jar"))
            })
            .then(|| "分类结果中没有需要复制到服务端的模组，但输出目录已有 jar，已原样保留。若需要不含模组的服务端，请选择新的空目录或手动清理旧模组。".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => Some(format!("本轮无需复制模组，但无法检查输出目录中的旧模组：{e}。请手动确认已有文件。")),
    }
}

/// 构建阶段。与前端 `BuildStage` 联合类型逐个对齐（`kind` 用 kebab-case）。
#[derive(Serialize, Clone)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum BuildStage {
    Precheck {
        message: String,
    },
    ResolveLoader {
        loader: triage_core::Loader,
    },
    DownloadInstaller {
        url: String,
        done: u64,
        total: u64,
    },
    InstallServer {
        message: String,
    },
    CopyMods {
        done: usize,
        total: usize,
    },
    CopyConfigs {
        done: usize,
        total: usize,
        current: String,
    },
    WriteScripts {
        message: String,
    },
    FirstLaunch {
        message: String,
    },
    VerifyLaunch {
        message: String,
    },
    Packaging {
        message: String,
    },
    Done {
        out_dir: String,
        zip: Option<String>,
    },
    Failed {
        stage_label: String,
        error: String,
        retryable: bool,
    },
}

#[derive(Serialize)]
pub struct BuildResult {
    pub run_id: u64,
    pub out_dir: String,
    pub zip_path: Option<String>,
    pub copied_mods: usize,
    pub copied_configs: usize,
    pub warnings: Vec<String>,
    /// 是否真的启动验证过并等到就绪标志。没验证过、或只跑了首次启动，都是 false
    pub launch_verified: bool,
    /// 启动验证日志，失败时这是唯一有用的排查入口
    pub launch_log: Option<String>,
    /// 开服检测：真的跑了一次服务端并失败了
    pub launch_failed: bool,
    /// 失败诊断。只有 `launch_failed` 为 true 时才有值。
    ///
    /// 界面上会把它铺成一整页，让用户能把日志与关键行一起复制去问 AI。
    pub diagnosis: Option<LaunchDiagnosis>,
}

/// 开服检测失败的结构化诊断，直接映射到前端那一页。
#[derive(Serialize)]
pub struct LaunchDiagnosis {
    /// 故障类别标识，用于界面选图标与配色
    pub kind: String,
    /// 故障类别的中文标题
    pub title: String,
    /// 一句话说清发生了什么
    pub summary: String,
    /// 下一步该怎么做（能直接执行的动作，不是「请检查」）
    pub advice: String,
    /// 从日志里抽出的关键行，已去重限长
    pub highlights: Vec<String>,
    /// 日志里点名到的模组
    pub mods: Vec<String>,
    /// 日志全文（带长度上限，见 `read_log_for_report`）
    pub log_text: String,
    /// 日志文件在磁盘上的路径，用户也可以直接打开它
    pub log_path: String,
}

impl LaunchDiagnosis {
    /// 从诊断结果 + 日志原文组装成前端结构。
    fn build(d: crate::diagnose::Diagnosis, log_text: String, log_path: String) -> Self {
        Self {
            kind: format!("{:?}", d.kind),
            title: d.kind.title().to_string(),
            summary: d.summary,
            advice: d.kind.advice().to_string(),
            highlights: d.highlights,
            mods: d.mods,
            log_text,
            log_path,
        }
    }
}

/// 构建服务端。
///
/// 完整流水线：预检查 → 解析加载器版本 → 下载并运行官方安装器
/// → 按分类结果复制模组 → 复制配置目录 → 写启动文件
/// → （可选）首次启动 + 验证启动 → （可选）打包 zip。
///
/// 每个阶段失败都返回能在当前界面直接看懂的失败原因，并保留已完成的产物，
/// 用户修好问题后重新点构建即可从该阶段继续，不需要从头再来。
#[tauri::command]
pub async fn start_build(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    request: BuildRequest,
) -> Result<BuildResult, String> {
    /*
     * ⚠ **重入保护。**
     *
     * 前端「开始搭建」的禁用只依赖前端状态。而双击、或构建中重开窗口
     * 后再点一次，都会发来第二个 `start_build`：两个 Java 安装器
     * 同时往同一个 `out_dir` 写、两个 `pack_zip` 同时写同一个 zip，
     * 最后各自返回「成功」——用户拿到一个内容不确定的目录。
     *
     * 用 RAII guard 而不是手写「开头 set、结尾 clear」：本函数有
     * 十几条提前返回路径（预检查失败、取消、安装失败…），漏一条就会
     * 让后续构建被永久拒绝。Drop 在任何退出路径上都会复位。
     */
    let Some(_build_running) = crate::BuildRunningGuard::try_acquire(state.build_running()) else {
        return Err("上一次构建还没结束，请等它完成或先点「停止」。".into());
    };

    let run_id = RUN_SEQ.fetch_add(1, Ordering::SeqCst) + 1;
    state.build_cancel().store(false, Ordering::SeqCst);

    // 服务端模组名单：优先用前端传来的（来自已确认的分类结果），
    // 否则回退到上次扫描里判为「两端都需要」的条目。
    //
    // 回退时必须核对这份结果是不是**当前这个客户端目录**的：
    // 扫了整合包 A、再去给整合包 B 生成服务端时，拿 A 的名单去筛 B 的 mods
    // 只会筛出 0 个，然后静默生成一个没有任何模组的服务端。
    let mut req = request;
    if server_mods_need_fallback(&req.server_mods, req.server_mods_resolved)
        && let Some(saved) = state.store().load_result()
    {
        let expected_mods = PathBuf::from(&req.client_root).join("mods");
        let saved_dir = PathBuf::from(&saved.directory);
        let same_dir = saved_dir == expected_mods || saved_dir == req.client_root;

        if saved.cancelled {
            req.scan_warnings.push(
                "上次扫描被中止，结果不完整，已忽略它的模组名单。建议先完整跑一次分类。".into(),
            );
        } else if !same_dir {
            req.scan_warnings.push(format!(
                    "上次扫描的是「{}」，与当前客户端目录不一致，已忽略它的模组名单。请先对这个目录跑一次分类。",
                    saved.directory
                ));
        } else {
            req.server_mods = saved
                .profiles
                .iter()
                .filter(|p| p.verdict.requirement == SideRequirement::BothSides)
                .map(|p| p.file_name.clone())
                .collect();
        }
    }

    let app_cb = app.clone();
    let emit = move |stage: crate::commands::BuildStage| {
        let _ = app_cb.emit("build-progress", BuildProgressPayload { run_id, stage });
    };

    let cancel_flag = std::sync::Arc::clone(state.build_cancel());
    let cancel: crate::scanner::CancelFn =
        std::sync::Arc::new(move || cancel_flag.load(Ordering::SeqCst));

    // 构建里既有阻塞文件操作，又有异步下载和子进程；整体放进 async 流程，
    // 阻塞部分各自用 spawn_blocking 包起来，避免占住运行时线程。
    let requested_out_dir = req.out_dir.clone();
    let result = build_server(req, emit, app.clone(), run_id, cancel).await?;

    let mut out = result;
    out.run_id = run_id;

    // 记住输出目录；客户端根目录单独记，别覆盖成输出目录
    state.mutate_config(|c| {
        c.paths.last_build_dir = Some(requested_out_dir);
    });

    Ok(out)
}

/// 构建进度事件。
#[derive(Serialize, Clone)]
pub struct BuildProgressPayload {
    pub run_id: u64,
    pub stage: BuildStage,
}

/// 构建输入校验的结果。
#[derive(Debug, PartialEq, Eq)]
enum JavaCheck {
    /// 版本够用，什么都不用说
    Ok,
    /// 能继续，但要让用户知道风险（目前只有「版本偏高」与「用户已确认风险」两种）
    Warn(String),
    /// 必须停下，附可操作的错误文案
    Blocked(String),
}

/// 加载器是否是本程序支持自动生成服务端的那几种。
///
/// 只有 Fabric / Forge / NeoForge 有可用的官方服务端安装方式。
/// Quilt 没有官方服务端安装器；Unknown 连该下哪个安装器都不知道。
///
/// 返回 `Err` 时要给**用户能读懂并且能照做**的话，不是「不支持的加载器」。
fn check_loader_supported(loader: triage_core::Loader) -> Result<(), String> {
    match loader {
        triage_core::Loader::Fabric
        | triage_core::Loader::Forge
        | triage_core::Loader::NeoForge => Ok(()),
        triage_core::Loader::Quilt => Err(
            "本程序不支持 Quilt 服务端，只能复制模组，需要你自己安装 Quilt 服务端。".to_string(),
        ),
        triage_core::Loader::Unknown => Err(
            "没能识别出加载器，无法自动生成正确的服务端。请先确认这个整合包的加载器。".to_string(),
        ),
    }
}

/// 校验选中的 Java 是否够跑这个游戏版本的服务端。
///
/// **这是最容易「差一个小版本就崩」的地方**：1.20.4 要 17、1.20.5 起要 21。
/// 用 17 去开 1.20.6 的服，服务端在启动阶段就退出，报的是 Java 自己的
/// `UnsupportedClassVersionError`，用户很难把它和「选错 Java」联系起来。
///
/// 这里只负责**取数**：从游戏版本算要求、从 java.exe 读出实际主版本，
/// 然后把判断交给纯函数 [`judge_java_major`]。分成两层是因为取数要跑
/// 一次 `java -version` 子进程，而「拦还是放」的判断必须能被测试逐个断言——
/// 一台没装 Java 17 的机器上，测不了「Java 17 开 1.20.6 会被拦住」。
fn check_java_version(game_version: &str, java: &std::path::Path, accept_risk: bool) -> JavaCheck {
    let required = crate::builder::required_java_for(game_version);
    let actual = crate::java::inspect(java, "manual").map(|r| r.major);
    judge_java_major(game_version, required, actual, accept_risk)
}

/// 根据要求版本与实际版本决定「放行 / 警告 / 阻断」。
///
/// 三种出口：
/// - 版本够用 → `Ok`
/// - 版本偏低 → `Blocked`（文案给出可执行的三条路），除非 `accept_risk`
/// - 版本偏高 → `Warn`。**这个方向不阻断**：向后兼容是常态，
///   拦下来会挡住「用 Java 21 跑 1.20.1」这种最常见的好路径。
///
/// 任一版本号取不到时都返回 `Ok`（既不猜也不阻断）：
/// 那时任何阈值都是编的，而阻断是破坏性操作。
fn judge_java_major(
    game_version: &str,
    required: Option<u32>,
    actual: Option<u32>,
    accept_risk: bool,
) -> JavaCheck {
    let (Some(required), Some(actual)) = (required, actual) else {
        return JavaCheck::Ok;
    };

    // 用 match 的 guard 而不是 if-else 链：四种情况的**优先级**在这里是
    // 判定语义的一部分（低于要求 > 高于要求 > 正好相等），
    // 写成 guard 后一眼能看出「先比下界、再比上界」，也满足 clippy 的
    // `if_same_then_else` / `manual_let_else` 系列规则。
    match actual.cmp(&required) {
        std::cmp::Ordering::Less => {
            let baseline = format!(
                "Minecraft {game_version} 需要 Java {required}，当前选择的是 Java {actual}。"
            );

            if accept_risk {
                JavaCheck::Warn(format!(
                    "{baseline}你已确认要承担风险继续，程序不再阻断。\
                     服务端很可能在启动阶段直接退出（报 UnsupportedClassVersionError）。\
                     若启动验证失败，优先换成 Java {required} 或更高版本再试。"
                ))
            } else {
                JavaCheck::Blocked(format!(
                    "{baseline}请重新选择 Java {required} 或更高版本。\
                     下一步：安装 Java {required} 或更高版本的 64 位 JDK，\
                     然后点击「重新扫描」；也可以直接手动指定 java.exe。"
                ))
            }
        }
        std::cmp::Ordering::Greater => JavaCheck::Warn(format!(
            "选中的 Java {actual} 高于 Minecraft {game_version} 要求的 Java {required}。\
             多数情况下可以正常运行；若启动验证失败，优先换成 Java {required} 再试。"
        )),
        std::cmp::Ordering::Equal => JavaCheck::Ok,
    }
}

/// 某个阶段失败时：先发一条失败事件，再把错误原样交回调用方。
///
/// 单独抽出来是因为每个阶段的失败处理都一样，
/// 复制粘贴六遍迟早会漏掉某一次 emit，界面就会卡在「进行中」。
fn stage_fail(emit: &impl Fn(BuildStage), stage_label: &str, message: String) -> String {
    emit(BuildStage::Failed {
        stage_label: stage_label.to_string(),
        error: message.clone(),
        retryable: true,
    });
    message
}

fn create_zip_staging(base: &std::path::Path, run_id: u64) -> Result<PathBuf, String> {
    for attempt in 0..1000 {
        let path = base.join(format!(
            "modtriage-build-{}-{run_id}-{attempt}",
            std::process::id()
        ));
        match std::fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(format!("创建临时目录失败：{e}")),
        }
    }
    Err("临时目录重名过多，请检查系统临时目录。".into())
}

fn cleanup_zip_staging(
    staging: &std::path::Path,
    zip_path: Option<&str>,
) -> Result<Option<String>, String> {
    if zip_path.is_none() {
        return Err(format!(
            "未能生成压缩包；临时文件保留在：{}",
            staging.display()
        ));
    }
    Ok(std::fs::remove_dir_all(staging).err().map(|e| {
        format!(
            "压缩包已生成，但未能清理临时目录 {}：{e}",
            staging.display()
        )
    }))
}

async fn build_server(
    mut req: BuildRequest,
    emit: impl Fn(BuildStage) + Send + Sync,
    app_for_progress: tauri::AppHandle,
    run_id: u64,
    cancel: crate::scanner::CancelFn,
) -> Result<BuildResult, String> {
    if !req.zip_only {
        return build_server_inner(req, &emit, app_for_progress, run_id, cancel, None).await;
    }
    let output = PathBuf::from(&req.out_dir);
    let client = PathBuf::from(&req.client_root);
    if let Some(msg) = out_dir_overlaps_client(&output, &client) {
        return Err(stage_fail(&emit, "预检查", msg));
    }
    validate_build_real_paths(&output, &client).map_err(|e| stage_fail(&emit, "预检查", e))?;
    let staging = create_zip_staging(&std::env::temp_dir(), run_id)
        .map_err(|e| stage_fail(&emit, "准备目录", e))?;
    req.out_dir = staging.display().to_string();
    req.zip_after = true;
    let result =
        build_server_inner(req, &emit, app_for_progress, run_id, cancel, Some(&output)).await;
    match result {
        Err(e) => Err(stage_fail(
            &emit,
            "生成服务端",
            format!("{e}；临时文件保留在：{}", staging.display()),
        )),
        Ok(mut result) => {
            let cleanup_warning = cleanup_zip_staging(&staging, result.zip_path.as_deref())
                .map_err(|e| {
                    stage_fail(
                        &emit,
                        "打包",
                        format!("{e}。{}", result.warnings.join("；")),
                    )
                })?;
            if let Some(warning) = cleanup_warning {
                result.warnings.push(warning);
            }
            result.out_dir = output.parent().unwrap_or(&output).display().to_string();
            result.launch_log = None;
            if let Some(diagnosis) = &mut result.diagnosis {
                diagnosis.log_path.clear();
            }
            emit(BuildStage::Done {
                out_dir: result.out_dir.clone(),
                zip: result.zip_path.clone(),
            });
            Ok(result)
        }
    }
}

async fn build_server_inner(
    req: BuildRequest,
    emit: impl Fn(BuildStage) + Send + Sync,
    app_for_progress: tauri::AppHandle,
    run_id: u64,
    cancel: crate::scanner::CancelFn,
    zip_output: Option<&std::path::Path>,
) -> Result<BuildResult, String> {
    use crate::builder::server_paths;

    let mut warnings: Vec<String> = Vec::new();
    // 命令层解析扫描结果时累积的警告先带进来，
    // 否则「上次结果目录对不上」这类提示会在这里被丢掉
    warnings.extend(req.scan_warnings.iter().cloned());
    let mut launch_verified = false;
    let mut launch_log: Option<String> = None;
    // 开服检测：真的跑了一次服务端但没起来。与「启动验证通过」互斥。
    let mut launch_failed = false;
    let mut diagnosis: Option<LaunchDiagnosis> = None;

    // ── 预检查 ──
    emit(BuildStage::Precheck {
        message: "检查输入目录".into(),
    });

    let client = PathBuf::from(&req.client_root);
    if !client.is_dir() {
        let msg = format!("客户端目录不存在：{}", client.display());
        return Err(stage_fail(&emit, "预检查", msg));
    }

    let java = PathBuf::from(&req.java_path);
    if !java.is_file() {
        let msg = format!("Java 不存在：{}", java.display());
        return Err(stage_fail(&emit, "预检查", msg));
    }

    let Some(game_version) = req.game_version.clone().filter(|v| !v.trim().is_empty()) else {
        let msg = format!(
            "没有识别出游戏版本，无法下载对应加载器。\
             已按顺序查过这些位置：{}\n\
             你的启动器一般不生成 minecraftinstance.json（那是 CurseForge 专用格式），\
             常见情况是选到了层级不对的目录——请选到实例本身，\
             也就是里面有 `mods` 和 `<实例名>.json` 的那一层（例如 \
             `.minecraft/versions/实例名`），而不是上层的 `.minecraft`。",
            crate::builder::manifest_search_hint(&PathBuf::from(&req.client_root))
        );
        return Err(stage_fail(&emit, "预检查", msg));
    };

    // ── 加载器前置拦截（P2）+ Java 版本阻断（P0）──
    //
    // 两条判定都抽成纯函数，`build_server` 只负责把结论翻译成阶段事件。
    // 抽出来的理由很实际：这两条是「拦还是放」的许可判断，必须能被测试
    // 逐个断言；而 `build_server` 里带着 Tauri 的 emit 与 spawn_blocking，
    // 在单测里根本跑不起来。
    if let Err(msg) = check_loader_supported(req.loader) {
        return Err(stage_fail(&emit, "预检查", msg));
    }

    match check_java_version(&game_version, &java, req.accept_java_risk) {
        JavaCheck::Blocked(msg) => return Err(stage_fail(&emit, "预检查", msg)),
        JavaCheck::Warn(w) => warnings.push(w),
        JavaCheck::Ok => {}
    }

    let out_dir = PathBuf::from(&req.out_dir);

    /*
     * ⚠⚠ **输出目录不得与客户端实例重叠。** ⚠⚠
     *
     * 两个目录选择器在界面上相邻，把「服务端输出」误填成客户端实例根
     * 是很容易发生的操作。一旦重叠，后果不是「多几个文件」而是**数据损坏**：
     *
     *   1. 服务端 mods 路径 = `out_dir/mods`，正好就是客户端的 `mods/`；
     *   2. 第一次构建把 `.modtriage-mods.json` 写进**客户端的** mods；
     *   3. 第二次构建改了名单 → `prune_stale_mods` 按清单删掉
     *      客户端 `mods/` 里「本轮不需要」的 jar。
     *
     * 而项目的第一条硬约束是「**只复制，不动原文件**」。原 mods 目录
     * 永远不该被写、被删——这条拦截就是为了守住它。
     *
     * 同时检查字面路径和真实路径，防止上级路径及目录链接产生别名。
     */
    if let Some(msg) = out_dir_overlaps_client(&out_dir, &client) {
        return Err(stage_fail(&emit, "预检查", msg));
    }
    validate_build_real_paths(&out_dir, &client).map_err(|e| stage_fail(&emit, "预检查", e))?;
    let selected_world = if let Some(name) = req.world_name.clone() {
        let check_client = client.clone();
        let check_output = out_dir.clone();
        let check_specs = build_copy_specs(&req);
        let check_cancel = cancel.clone();
        tokio::task::spawn_blocking(move || {
            preflight_world(
                &check_client,
                Some(&name),
                &check_specs,
                &check_output,
                check_cancel.as_ref(),
                true,
            )
        })
        .await
        .map_err(|e| stage_fail(&emit, "预检查", format!("存档预检查任务失败：{e}")))?
        .map_err(|e| stage_fail(&emit, "预检查", e))?
    } else {
        None
    };

    if out_dir.exists() {
        // 输出目录已有内容：警告但不阻止。用户可能想覆盖重建
        if std::fs::read_dir(&out_dir).is_ok_and(|mut e| e.next().is_some()) {
            warnings.push(format!(
                "输出目录不是空的，生成过程可能更新启动脚本、服务端配置及已有文件：{}",
                out_dir.display()
            ));
        }
    }

    emit(BuildStage::ResolveLoader { loader: req.loader });

    // ── 建目录 ──
    let paths = server_paths(&out_dir);
    let mk = paths.out_dir.clone();
    let mk_mods = paths.mods.clone();
    let mk_config = paths.config.clone();
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        for d in [&mk, &mk_mods, &mk_config] {
            std::fs::create_dir_all(d).map_err(|e| format!("创建目录失败 {}：{e}", d.display()))?;
        }
        Ok(())
    })
    .await
    .map_err(|e| stage_fail(&emit, "准备目录", format!("准备目录时出错：{e}")))??;
    validate_build_real_paths(&out_dir, &client).map_err(|e| stage_fail(&emit, "准备目录", e))?;
    if let Some(world) = selected_world {
        let target = out_dir.join("World");
        let copy_cancel = cancel.clone();
        let check_client = client.clone();
        let check_output = out_dir.clone();
        let check_specs = build_copy_specs(&req);
        let name = req.world_name.clone();
        tokio::task::spawn_blocking(move || {
            preflight_world(
                &check_client,
                name.as_deref(),
                &check_specs,
                &check_output,
                copy_cancel.as_ref(),
                false,
            )?;
            crate::builder::copy_world(&world, &target, copy_cancel.as_ref())
        })
        .await
        .map_err(|e| stage_fail(&emit, "复制存档", format!("复制存档任务失败：{e}")))?
        .map_err(|e| {
            stage_fail(
                &emit,
                "复制存档",
                format!("{e}。若已生成部分 World，请重新选择输出目录或手动检查；原存档未修改。"),
            )
        })?;
        warnings.push(
            "已复制存档并跳过 session.lock；请在复制前关闭游戏，避免存档处于写入状态。".into(),
        );
    }

    // ── 安装加载器本体 ──
    // 服务端能开起来的前提是加载器先装好。以前这一步被跳过，
    // 生成的目录看起来齐全但实际开不了服。
    if cancel() {
        let msg = "构建已取消".to_string();
        return Err(stage_fail(&emit, "安装加载器", msg));
    }

    {
        let install_emit = &emit;
        let progress = move |msg: &str| {
            install_emit(BuildStage::InstallServer {
                message: msg.to_string(),
            });
        };
        // 下载进度单独走一条事件，界面能看到百分比。
        //
        // 这条回调之前只是被构造出来、从未传下去（`let _ = &dl_emit_progress;`），
        // 于是 `DownloadInstaller` 事件一次都没发过，前端那段百分比计算
        // 全在算空气——Forge 首次安装要拉几百个依赖、跑十几分钟，
        // 用户全程只看到卡在「安装服务端」不动。
        let dl_emit_progress = move |done: u64, total: u64| {
            install_emit(BuildStage::DownloadInstaller {
                url: String::new(),
                done,
                total,
            });
        };

        let cancel_ref: &(dyn Fn() -> bool + Send + Sync) = cancel.as_ref();
        crate::installer::install(crate::installer::InstallRequest {
            loader: req.loader,
            game_version: &game_version,
            loader_version: req.loader_version.as_deref(),
            java: &java,
            out_dir: &out_dir,
            cancel: cancel_ref,
            progress: &progress,
            on_bytes: &dl_emit_progress,
        })
        .await
        .map_err(|e| stage_fail(&emit, "安装加载器", e))?;
    }

    // ── 复制模组 ──
    // 只复制「两端都需要」的那些。判定不在这里做，依据是分类结果——
    // 用户已经看过证据链、也可能手动改判过。只有未确认名单的旧调用
    // 才在空名单时复制全部并警告；已确认的空名单表示明确不复制模组。
    let client_mods = client.join("mods");
    let mut copied_mods = 0usize;
    if req.server_mods_resolved
        && req.server_mods.is_empty()
        && let Some(warning) = empty_selection_existing_mods_warning(&paths.mods)
    {
        warnings.push(warning);
    }

    if client_mods.is_dir() {
        let wanted = req.server_mods.clone();
        if server_mods_need_fallback(&wanted, req.server_mods_resolved) {
            warnings.push(
                "没有可用的分类结果，已复制全部模组。建议先跑一次分类，只装服务端需要的那些。"
                    .into(),
            );
        }
        let mods_resolved = req.server_mods_resolved;
        let copy_paths = paths.mods.clone();
        let wanted_for_copy = wanted.clone();
        let client_mods_for_copy = client_mods.clone();
        let cancel_copy = std::sync::Arc::new({
            let c = std::sync::Arc::clone(&cancel);
            move || c()
        });
        // 进度事件需要一个自己拥有所有权的闭包：spawn_blocking 里的任务必须 'static
        let app_for_copy = app_for_progress.clone();
        let emit_copy = move |stage: BuildStage| {
            let _ = app_for_copy.emit("build-progress", BuildProgressPayload { run_id, stage });
        };

        // 复制结果带回来的额外信息：既有数量，也有需要让用户知道的情况
        let copied = tokio::task::spawn_blocking(
            move || -> Result<(usize, usize, Option<String>, ModsPruneResult), String> {
                let jars: Vec<PathBuf> = std::fs::read_dir(&client_mods_for_copy)
                    .map_err(|e| format!("读取 mods 失败：{e}"))?
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| {
                        p.is_file()
                            && p.extension()
                                .and_then(|x| x.to_str())
                                .is_some_and(|x| x.eq_ignore_ascii_case("jar"))
                    })
                    .collect();

                let selected = select_build_mods(jars, &wanted_for_copy, mods_resolved);

                // 名单非空却一个都没匹配上：说明名单和当前 mods 目录对不上。
                // 以前这条路径静默通过，用户拿到一个没有任何模组的服务端，
                // 界面上却显示构建成功。
                let mismatch = if !wanted_for_copy.is_empty() && selected.is_empty() {
                    Some(format!(
                        "分类结果里的 {} 个模组在客户端 mods 目录里一个都没找到，\
                         这次生成的服务端不会包含任何模组。请确认选的是同一个整合包，或重新跑一次分类。",
                        wanted_for_copy.len()
                    ))
                } else {
                    None
                };

                let total = selected.len();
                let mut n = 0usize;
                let mut skipped = 0usize;
                let mut written = Vec::new();
                let mut copy_failures = Vec::new();
                for (i, src) in selected.iter().enumerate() {
                    if cancel_copy() {
                        break;
                    }
                    emit_copy(BuildStage::CopyMods { done: i, total });

                    let Some(name) = src.file_name() else {
                        continue;
                    };
                    let dst = copy_paths.join(name);
                    if dst.exists() {
                        // 目标已有同名文件：不覆盖，但要计数。
                        // 以前这里是静默 continue，用户看到「已复制 3 个」
                        // 而目录里有 200 个 jar，无从判断发生了什么。
                        skipped += 1;
                        continue;
                    }
                    match std::fs::copy(src, &dst) {
                        Ok(_) => {
                            n += 1;
                            written.push(dst);
                        }
                        Err(e) => copy_failures.push(format!(
                            "复制模组 {} 失败：{e}。请检查目标磁盘空间与文件占用。",
                            name.to_string_lossy()
                        )),
                    }
                }

                // ── 清掉上一轮写进来、这一轮不再需要的 jar ──
                //
                // 没有这一步，把某个模组从「两端都需要」改判成「仅客户端」后
                // 重新构建，旧 jar 会一直留在服务端 mods/ 里——而它正是
                // 项目文档说的「装进去会把一个本来能开的服拖成启动失败」。
                //
                // 只删**本程序上次记录过**的文件：靠 mods 目录里的 manifest
                // 区分「我放的」和「用户自己放的」，绝不碰后者。
                let mut pruned = prune_stale_mods(&copy_paths, &selected, &written);
                pruned.warnings.extend(copy_failures);
                Ok((n, skipped, mismatch, pruned))
            },
        )
        .await
        .map_err(|e| stage_fail(&emit, "复制模组", format!("复制模组时出错：{e}")))??;

        copied_mods = copied.0;
        if copied.1 > 0 {
            warnings.push(format!(
                "服务端 mods 目录里已有 {} 个同名文件，本次跳过（未覆盖）。如需替换请先手动清理。",
                copied.1
            ));
        }
        if let Some(msg) = copied.2 {
            warnings.push(msg);
        }
        if copied.3.removed > 0 {
            // 清理残留是正常行为，但要告诉用户——否则他会疑惑
            // 「我明明没删，为什么目录里少了个 jar」
            warnings.push(format!(
                "已清理 {} 个上一轮放进服务端、但这次不再需要的模组（多为改判为「仅客户端」或「待确认」的条目）。",
                copied.3.removed
            ));
        }
        warnings.extend(copied.3.warnings.iter().take(5).cloned());
        if copied.3.warnings.len() > 5 {
            warnings.push(format!(
                "模组复制或清理还有 {} 条警告（其余略）。请检查目标目录权限与文件占用。",
                copied.3.warnings.len() - 5
            ));
        }
    } else {
        warnings
            .push("客户端目录里没有 mods，本轮不会复制模组；输出目录中已有文件不会被删除。".into());
    }

    // ── 复制配置目录（按规格装配）──
    //
    // 这里走「规格」而不是「目录名列表」，但**默认行为逐字不变**：
    // 前端只传目录名时，它们被转成 `source=名字, destination=名字, 无过滤`
    // 的等价规格，效果与旧代码完全一致。
    //
    // 规格带来的三件旧表达力做不到的事：换落点、按模式裁剪、全局过滤。
    let mut copied_configs = 0usize;
    let specs = build_copy_specs(&req);

    // 先整体校验：一条规格越界就整体拒绝，不要「复制了一半才报错」
    if let Err(e) = triage_config::copyspec::validate_all(&specs) {
        return Err(stage_fail(&emit, "复制配置", e));
    }

    let total_specs = specs.len();
    for (i, spec) in specs.iter().enumerate() {
        emit(BuildStage::CopyConfigs {
            done: i,
            total: total_specs,
            current: spec.source.clone(),
        });

        let src = if spec.source.trim().is_empty() {
            client.clone()
        } else {
            client.join(&spec.source)
        };
        if !src.is_dir() {
            continue;
        }
        let dst = out_dir.join(spec.target());
        match copy_spec_tree(&src, &dst, spec, &*cancel, &client) {
            Ok((n, failures)) => {
                copied_configs += n;
                /*
                 * ⚠ 单个文件复制失败必须进 warnings。
                 *
                 * 原实现只 `if copy(..).is_ok() { count += 1 }`——失败的文件
                 * 既不在目标里、也不在任何提示里，而 `copied_configs`
                 * 仍是个看起来正常的数字。用户开服后才发现某个模组的配置
                 * 缺失，却没有任何线索指向「复制失败过」。
                 *
                 * 只报前若干条：某个目录整体不可读时可能有上千条，
                 * 全塞进 warnings 会把界面刷爆，反而什么都看不见。
                 */
                const MAX_SHOWN: usize = 5;
                for f in failures.iter().take(MAX_SHOWN) {
                    warnings.push(format!("复制 {} 时有文件失败：{f}", spec.source));
                }
                if failures.len() > MAX_SHOWN {
                    warnings.push(format!(
                        "复制 {} 时还有 {} 个文件失败（其余略）。请检查目标磁盘空间与文件占用。",
                        spec.source,
                        failures.len() - MAX_SHOWN
                    ));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                return Err(stage_fail(
                    &emit,
                    "复制配置",
                    format!("输出路径不安全：{e}"),
                ));
            }
            Err(e) => warnings.push(format!("复制 {} 失败：{e}", spec.source)),
        }
    }

    // ── 写文件 ──
    //
    // 已有输出目录中的配置和脚本可能被更新，预检查会明确提醒。
    emit(BuildStage::WriteScripts {
        message: "写入 eula、server.properties 与启动脚本".into(),
    });

    // eula.txt：只有用户勾了「同意 EULA」才写。
    //
    // **绝不主动写 eula=false**：那个字段是 `#[serde(default)] bool`，
    // 前端漏传、旧前端、用户重开页面都会让它变成 false。如果这时写
    // eula=false，一个上周还开得好好的服务端会突然要求重新同意 EULA，
    // 用户第二天双击启动就懵了。不写等于「没表态」，服务端自己会处理。
    if req.accept_eula {
        if paths.eula.is_file() {
            // 已经有文件：只在里面确实没同意过时才补写，避免覆盖用户的注释
            let existing = std::fs::read_to_string(&paths.eula).unwrap_or_default();
            if !existing.lines().any(|l| l.trim() == "eula=true") {
                let body = "# 使用本服务端即表示你同意 Minecraft EULA：https://aka.ms/MinecraftEULA\neula=true\n";
                std::fs::write(&paths.eula, body).map_err(|e| {
                    stage_fail(&emit, "写启动文件", format!("更新 eula.txt 失败：{e}"))
                })?;
            }
        } else {
            let body = "# 使用本服务端即表示你同意 Minecraft EULA：https://aka.ms/MinecraftEULA\neula=true\n";
            std::fs::write(&paths.eula, body)
                .map_err(|e| stage_fail(&emit, "写启动文件", format!("写入 eula.txt 失败：{e}")))?;
        }
    } else if !paths.eula.is_file() {
        warnings.push(
            "没有勾选同意 EULA，eula.txt 未生成。启动前需要你自己在 eula.txt 里写入 eula=true。"
                .into(),
        );
    }

    // server.properties：存在就按设置合并（只改用户暴露的那几项，其余保留），
    // 不存在才整份写默认值。之前是每次整份覆盖，把服务端生成的上百项清空。
    if paths.properties.is_file() {
        if let Err(e) =
            merge_properties(&paths.properties, &req.properties, req.world_name.is_some())
        {
            if req.world_name.is_some() {
                return Err(stage_fail(
                    &emit,
                    "写启动文件",
                    format!("更新 server.properties 失败：{e}"),
                ));
            }
            warnings.push(format!("更新 server.properties 失败：{e}"));
        }
    } else {
        let mut rendered = req.properties.render();
        if req.world_name.is_some() {
            rendered.push_str("\nlevel-name=World\n");
        }
        std::fs::write(&paths.properties, rendered).map_err(|e| {
            stage_fail(
                &emit,
                "写启动文件",
                format!("写入 server.properties 失败：{e}"),
            )
        })?;
    }

    // JVM 参数写进 user_jvm_args.txt：三种加载器都读这个文件，
    // 这样用户以后想改内存只需要改这一个文本文件。
    //
    // 已存在时**不覆盖**：用户按自己机器的内存手改过 -Xmx，
    // 覆盖回默认的 8G 可能让 8G 内存的机器直接 OOM。
    if !paths.jvm_args.is_file() {
        let jvm_args = req.jvm.expand();
        std::fs::write(&paths.jvm_args, jvm_args.join("\n") + "\n").map_err(|e| {
            stage_fail(
                &emit,
                "写启动文件",
                format!("写入 user_jvm_args.txt 失败：{e}"),
            )
        })?;
    }

    // 启动脚本：用用户选中的那个 java，而不是让系统 PATH 去猜。
    // 与 launch.rs 的启动验证共用同一套参数拼装，避免「验证用一个 java、
    // 交付的脚本用另一个」。
    //
    // 脚本**每次重写**：它完全由程序生成（依赖选中的 java 与
    // win_args 路径），用户不该手改它；留着旧的反而会让脚本指向错的 java。
    //
    // 三平台一起写：包是要发给别人的，作者的机器是 Windows，
    // 拿到包的人可能开在 Linux 上。探测当前平台等于替对方做决定。
    let scripts = crate::scripts::build_all(req.loader, &java, &out_dir);
    for (name, body) in [
        (crate::scripts::BAT_NAME, &scripts.bat),
        (crate::scripts::SH_NAME, &scripts.sh),
        (crate::scripts::PS1_NAME, &scripts.ps1),
    ] {
        // 换行符按后缀定，不看模板内容——内容可能被任何编辑器改过。
        // `to_file_bytes` 同时负责 `.ps1` 的 UTF-8 BOM：PowerShell 5.1
        // 在没有 BOM 时按系统 ANSI 代码页（中文 Windows 上是 GBK）解码脚本，
        // 中文注释会变乱码并触发语法错误，整个脚本一行都跑不了。
        let bytes = crate::scripts::to_file_bytes(body, name);
        let path = out_dir.join(name);
        std::fs::write(&path, bytes)
            .map_err(|e| stage_fail(&emit, "写启动文件", format!("写入 {name} 失败：{e}")))?;
    }
    // 兼容旧路径常量：`启动服务器.bat` 就是上面写的那一份
    debug_assert_eq!(paths.launch_bat, out_dir.join(crate::scripts::BAT_NAME));

    // variables.txt：三份脚本共读的单一可调面。
    //
    // **已存在时不覆盖**：用户按自己机器的内存改过 `XMX`，
    // 覆盖回默认值可能让 8G 内存的机器直接 OOM。
    // 这一点与 user_jvm_args.txt 的处置一致。
    if paths.variables.is_file() {
        // 已经存在就只做**校验**，不覆盖。校验的目的是尽早告诉用户
        // 「你写的 XMX 我读不懂」——脚本那边会静默退回默认值，
        // 用户会以为改生效了，实际还是旧内存。
        let existing = std::fs::read_to_string(&paths.variables).unwrap_or_default();
        for key in ["XMS", "XMX"] {
            if let Some(raw) = crate::variables::read_key(&existing, key)
                && crate::variables::normalize_memory(&raw).is_none()
            {
                warnings.push(format!(
                    "variables.txt 里的 {key}={raw} 读不懂（要写成 2G 或 512M 这样）。\
                     启动脚本会自动退回默认值，所以你改的这项不会生效。"
                ));
            }
        }
    } else {
        let vars = crate::variables::LaunchVariables {
            default_java: java.display().to_string(),
            xms: req.jvm.xms.clone(),
            xmx: req.jvm.xmx.clone(),
            extra_args: req.jvm.extra_args.clone(),
            port: req.properties.port,
            auto_restart: false,
            motd: req.properties.motd.clone(),
        };
        std::fs::write(&paths.variables, crate::variables::render(&vars)).map_err(|e| {
            stage_fail(&emit, "写启动文件", format!("写入 variables.txt 失败：{e}"))
        })?;
    }

    // server-icon.png：**只在用户指定时才生成**。不内置默认图——
    // 作者没选图标说明他不在乎，塞一张无关的默认图反而让人以为是自己的。
    if let Some(icon_src) = req.server_icon.as_deref().filter(|s| !s.trim().is_empty()) {
        match crate::icon::make_server_icon(std::path::Path::new(icon_src), &out_dir) {
            Ok(_) => {}
            Err(e) => warnings.push(format!("服务端图标没有生成：{e}")),
        }
    }

    // ── 启动验证（默认关闭）──
    // 开服检测与启动验证共用同一次启动：两者都要「真的跑一次服务端」，
    // 跑两次既慢又会让第二次受第一次残留影响（世界已生成、日志被覆盖）。
    // 任一开关打开就执行，区别只在失败后交出的东西多不多。
    if req.verify_launch || req.check_launch {
        if req.accept_eula {
            emit(BuildStage::FirstLaunch {
                message: "第一次启动：生成 eula 与配置".into(),
            });
            let cancel_ref: &(dyn Fn() -> bool + Send + Sync) = cancel.as_ref();
            // 进度回调借用 emit：run_once 只是同步调用它，不需要 'static
            let progress_first = |msg: &str| {
                emit(BuildStage::FirstLaunch {
                    message: msg.to_string(),
                });
            };

            crate::launch::run_once(
                &java,
                &out_dir,
                req.loader,
                false,
                cancel_ref,
                &progress_first,
            )
            .await
            .map_err(|e| stage_fail(&emit, "首次启动", e))?;

            // 首次启动会自己写一份 server.properties；用用户的设置覆盖回去，
            // 但保留文件里我们没暴露的那些键。
            merge_properties(&paths.properties, &req.properties, req.world_name.is_some())
                .map_err(|e| {
                    stage_fail(
                        &emit,
                        "首次启动",
                        format!("合并 server.properties 失败：{e}"),
                    )
                })?;

            emit(BuildStage::VerifyLaunch {
                message: "第二次启动：等待服务端就绪".into(),
            });
            let progress_verify = |msg: &str| {
                emit(BuildStage::VerifyLaunch {
                    message: msg.to_string(),
                });
            };

            let outcome = crate::launch::run_once(
                &java,
                &out_dir,
                req.loader,
                true,
                cancel_ref,
                &progress_verify,
            )
            .await
            .map_err(|e| stage_fail(&emit, "验证启动", e))?;

            // 只有真的等到就绪标志才算验证通过。日志路径一律返回，
            // 用户以后想回看这次启动过程时不用到处找。
            launch_verified = outcome.reached_done;
            launch_log = Some(outcome.log_path.clone());

            if !outcome.reached_done {
                // 开服检测失败：读日志、判原因、把证据整理好交给界面。
                //
                // 这里不把失败当成「构建失败」抛错——服务端目录已经生成好了，
                // 用户可能只是某个模组冲突。抛错会让整次构建白跑，也拿不到
                // 那份能问 AI 的日志。所以只标记失败并附诊断，构建照常完成。
                launch_failed = true;
                let log_text = read_log_for_report(&outcome.log_path);
                if let Some(d) = crate::diagnose::diagnose(&log_text, false) {
                    warnings.push(format!("开服检测失败：{}", d.summary));
                    diagnosis = Some(LaunchDiagnosis::build(
                        d,
                        log_text,
                        outcome.log_path.clone(),
                    ));
                } else {
                    // 理论上到不了：reached_done 为 false 时 diagnose 必给结果。
                    // 但仍要有个出口，不能把失败吞掉。
                    warnings.push(format!(
                        "开服检测失败，但没有识别出具体原因，请自己看一眼「{}」。",
                        outcome.log_path
                    ));
                }
            }
        } else {
            warnings.push(
                "没有勾选同意 EULA，已跳过启动验证与开服检测。服务端第一次启动会停在 EULA 确认并退出。"
                    .into(),
            );
        }
    }

    // 服务端本体缺失时给出明确提示，而不是假装能开
    if !has_server_jar(&out_dir, req.loader) {
        warnings.push(format!(
            "没有找到 {} 服务端本体的可执行文件。请手动运行一次官方安装器，或用官方安装器生成 {}",
            req.loader.label(),
            loader_jar_hint(req.loader)
        ));
    }

    // ── 账本与版本变更 ──
    //
    // 顺序是刻意的：**先读旧账本，再写新账本**。
    // 反过来会把旧账本覆盖掉，于是永远无法知道上一版产出了什么、
    // 也无法告诉用户「你改过这些文件」。
    //
    // 这一轮只做「写清单 + 保护 + 报告」，**不删除**任何东西。
    // 删除（prune）等账本跑稳一两轮之后再单独开。
    {
        let previous = crate::manifest::Manifest::read_from(&out_dir);

        // 版本变更：不自动清空重装，只如实告诉用户，让他决定是否换个空目录
        let change = crate::manifest::compare_versions(
            previous.as_ref(),
            &game_version,
            req.loader.label(),
            req.loader_version.as_deref(),
        );
        if change.needs_confirm()
            && let crate::manifest::VersionChange::Changed { detail } = &change
        {
            warnings.push(format!(
                "输出目录里上一份服务端是另一个版本（{detail}）。\
                 本次会按新版本生成，但**不会**删除旧版本留下的文件。\
                 如果两者混在一起导致开不了服，请换一个空目录重新生成。"
            ));
        }

        // 用户改过的文件：告诉他们「这次会覆盖掉你改过的东西」
        if let Some(prev) = &previous {
            let modified = crate::manifest::user_modified(prev, &out_dir);
            if !modified.is_empty() {
                let shown = modified
                    .iter()
                    .take(5)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("、");
                let more = if modified.len() > 5 {
                    format!(" 等 {} 个", modified.len())
                } else {
                    String::new()
                };
                warnings.push(format!(
                    "这些文件你手动改过，本次可能已按设置覆盖：{shown}{more}。\
                     不想被覆盖的话，下次把它们放到输出目录之外再改。"
                ));
            }
        }

        // 写新账本：把输出目录下**除账本自身以外**的所有文件记进去
        let all = collect_files_for_manifest(&out_dir);
        let fingerprints = crate::manifest::fingerprint_files(&out_dir, &all);
        let manifest = crate::manifest::Manifest::new(
            &game_version,
            req.loader.label(),
            req.loader_version.as_deref(),
            fingerprints,
        );
        if let Err(e) = manifest.write_to(&out_dir) {
            warnings.push(format!("写入生成清单 manifest.json 失败：{e}"));
        }
    }

    // ── 打包 ──
    //
    // ⚠ 取消检查放在**开始打包之前**，而不是打包过程中。
    //
    // `pack_zip` 是单次阻塞调用（遍历 out_dir → 写一个 zip），
    // 内部没有分块，加取消要么改成流式写、要么塞一个回调参数——
    // 前者改动面比收益大，后者会把一个纯打包函数绑上取消语义。
    //
    // 而「用户点了停止之后还花几十秒打一个他不要的 zip」是这条缺陷里
    // 最实际的浪费。所以在入口挡住：已经取消就不打包，并如实说一句。
    // 打包开始后仍然会跑完——这一点写进警告，不假装能中断。
    let zip_path = if req.zip_after {
        if cancel() {
            warnings.push(
                "构建已取消，跳过打包。目录里的文件仍然可用，需要 zip 可以重新构建一次。".into(),
            );
            None
        } else {
            emit(BuildStage::Packaging {
                message: "打包 zip".into(),
            });
            let out_for_zip = out_dir.clone();
            let zip_output = zip_output.map(std::path::Path::to_path_buf);
            match tokio::task::spawn_blocking(move || {
                if let Some(output) = zip_output {
                    if let Some(parent) = output.parent() {
                        std::fs::create_dir_all(parent)
                            .map_err(|e| format!("创建输出目录失败：{e}"))?;
                    }
                    crate::builder::pack_zip_named(&out_for_zip, &output)
                } else {
                    crate::builder::pack_zip(&out_for_zip)
                }
            })
            .await
            {
                Ok(Ok(p)) => Some(p.display().to_string()),
                Ok(Err(e)) => {
                    warnings.push(format!("打包失败：{e}"));
                    None
                }
                Err(e) => {
                    warnings.push(format!("打包失败：{e}"));
                    None
                }
            }
        }
    } else {
        None
    };

    let out_str = out_dir.display().to_string();
    if zip_output.is_none() {
        emit(BuildStage::Done {
            out_dir: out_str.clone(),
            zip: zip_path.clone(),
        });
    }

    Ok(BuildResult {
        run_id: 0,
        out_dir: out_str,
        zip_path,
        copied_mods,
        copied_configs,
        warnings,
        launch_verified,
        launch_log,
        launch_failed,
        diagnosis,
    })
}

/// 列出输出目录下所有文件，供写账本用。
///
/// 三个刻意的取舍：
/// - **排除账本自身**：把 manifest 记进 manifest 会让它自己每轮都变，
///   而且算指纹时读到的是上一版的内容，永远对不上。
/// - **跳过 `.modtriage-mods.json`**：那是 mods 目录自己的清单，
///   同样由程序维护，记进总账本没有意义。
/// - **用栈而不是递归**：服务端目录可能很深（`libraries/`），
///   递归在极端情况下会把调用栈打爆。
///
/// 跳过符号链接与非常规文件：读它们可能永久阻塞（命名管道），
/// 也可能指到目录之外。
fn collect_files_for_manifest(out_dir: &std::path::Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let mut stack = vec![out_dir.to_path_buf()];

    while let Some(cur) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&cur) else {
            continue;
        };
        for e in entries.flatten() {
            let p = e.path();
            // 用 symlink_metadata：跟随链接可能在坏链接上报错，
            // 也可能读到目录之外
            let Ok(meta) = std::fs::symlink_metadata(&p) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                stack.push(p);
                continue;
            }
            if !meta.is_file() {
                continue;
            }

            let name = p.file_name().map(|n| n.to_string_lossy().to_string());
            if let Some(name) = name
                && (name == crate::manifest::MANIFEST_NAME || name == MODS_MANIFEST)
            {
                continue;
            }
            out.push(p);
        }
    }

    out
}
///
/// 两个上限一起生效：
/// - **字节上限**：日志文件本身有 8 MB 上限，但这里再夹一次，
///   防止历史遗留的超大日志把整页界面拖垮；
/// - **从尾部取**：失败原因几乎总在最后——前面的 `Loading mods` 对定位没帮助，
///   而 `Caused by:` 那一串总在收尾处。
///
/// 读不出来时返回一句说明而不是空串：空串会让界面显示「日志为空」，
/// 用户会以为程序没写日志，实际可能是文件被占用或权限不足。
fn read_log_for_report(path: &str) -> String {
    /// 交给界面的日志最大字节数。
    const REPORT_LIMIT_BYTES: usize = 512 * 1024;

    let data = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) => {
            return format!("（无法读取日志文件 {path}：{e}。下一步：手动打开该文件查看。）");
        }
    };

    // 超长时从尾部取：开服失败的根因在最后，不在前几千行加载信息里
    let slice = if data.len() > REPORT_LIMIT_BYTES {
        &data[data.len() - REPORT_LIMIT_BYTES..]
    } else {
        &data[..]
    };

    let mut text = String::from_utf8_lossy(slice).into_owned();

    // 从中间截断可能切在一个多字节字符中间，lossy 会留下替换符；
    // 去掉开头的残字，避免第一行是乱码。
    if data.len() > REPORT_LIMIT_BYTES {
        if let Some(pos) = text.find('\n') {
            text = text[pos + 1..].to_string();
        }
        text.insert_str(
            0,
            "（日志过长，以下只保留最后一部分，失败原因通常在末尾）\n\n",
        );
    }

    text
}

/// 复制模组时记录「本次写了哪些文件」的清单文件名。
///
/// 放在 mods 目录里，用来区分「程序放的 jar」与「用户自己放的 jar」。
/// 只删清单里记过、而本次不再需要的文件，绝不碰用户手工放进去的。
const MODS_MANIFEST: &str = ".modtriage-mods.json";

/// 清掉上一轮由本程序写入、这一轮不再需要的 jar，并更新清单。
///
/// 返回删掉的个数。
///
/// 为什么需要：把某个模组从「两端都需要」改判成「仅客户端」后重新构建，
/// 旧 jar 会一直留在服务端 `mods/` 里。而项目文档反复强调「待确认/仅客户端的
/// 模组装进服务端会把一个本来能开的服拖成启动失败」——留着旧 jar 等于
/// 让改判失效。
///
/// 安全性：只处理清单里出现过的文件名。用户手工拖进 `mods/` 的 jar
/// 不在清单里，永远不会被删。
/// 判断服务端输出目录是否与客户端实例重叠，重叠则返回一句可读的拒绝原因。
///
/// ── 为什么必须是硬拒绝而不是警告 ──
///
/// 重叠时服务端的 `mods/` 就是客户端的 `mods/`。而构建流程里有一步
/// `prune_stale_mods`：它会按上一轮的清单删掉「本轮不再需要」的 jar。
/// 也就是说第二次构建会**删掉原整合包的模组**——直接违反项目第一条
/// 硬约束「只复制，不动原文件」。
///
/// 警告做不到这件事：用户点了「开始搭建」就已经默认接受提示，
/// 而删文件发生在几十秒之后，那时他早就不看警告了。
///
/// ── 判据 ──
///
/// 「相等」或「互为祖先」。三种都算重叠：
/// - `out == client`；
/// - `out` 是 `client` 的子目录（例如填成 `client/mods`）；
/// - `out` 是 `client` 的父目录（例如填成整合包根的上层）。
///
/// 第三种同样危险：服务端会把自己的 `mods/` 建在客户端实例旁边，
/// 虽然不直接删客户端的 jar，但「输出目录包含客户端实例」意味着
/// 后续任何清理都会波及它，而且用户几乎必然是选错了。
///
/// ⚠ 比较用 `Path::starts_with`（按**路径段**匹配，不是字符串前缀），
/// 所以 `D:\a\mods2` 不会被误判成 `D:\a\mods` 的子目录。
fn out_dir_overlaps_client(out: &std::path::Path, client: &std::path::Path) -> Option<String> {
    let same = out == client;
    let out_inside_client = out.starts_with(client);
    let client_inside_out = client.starts_with(out);

    if !(same || out_inside_client || client_inside_out) {
        return None;
    }

    Some(format!(
        "服务端输出目录不能和客户端实例重叠。\n\
         客户端实例：{}\n\
         输出目录：{}\n\
         重叠时构建会往原整合包里写清单，并在下一次构建时删掉里面的模组——\
         这违反「只复制、不动原文件」。请换一个独立目录（例如放在客户端实例旁边的 \
         「服务端」文件夹）。",
        client.display(),
        out.display()
    ))
}

fn validate_build_real_paths(
    out: &std::path::Path,
    client: &std::path::Path,
) -> Result<(), String> {
    let out_real = crate::path_probe::resolve_path(out)?;
    let client_real = crate::path_probe::resolve_path(client)?;
    let target_mods = crate::path_probe::resolve_path(&out.join("mods"))?;
    let client_mods = crate::path_probe::resolve_path(&client.join("mods"))?;
    let overlap = |a: &std::path::Path, b: &std::path::Path| {
        crate::path_probe::contains_path(a, b) || crate::path_probe::contains_path(b, a)
    };
    if overlap(&out_real, &client_real) || overlap(&target_mods, &client_mods) {
        return Err("服务端输出路径与客户端实例或原始模组目录重叠，请选择独立目录。".into());
    }
    for name in [
        "config",
        "defaultconfigs",
        "libraries",
        "eula.txt",
        "server.properties",
        "variables.txt",
        "user_jvm_args.txt",
        "启动服务器.bat",
        "启动服务器.sh",
        "启动服务器.ps1",
    ] {
        let target = crate::path_probe::resolve_path(&out.join(name))?;
        if crate::path_probe::contains_path(&client_real, &target) {
            return Err(format!("输出路径 {name} 指向客户端实例，请检查目录链接。"));
        }
    }
    Ok(())
}

#[cfg(all(test, windows))]
mod real_path_tests {
    use super::{copy_spec_tree, validate_build_real_paths};
    #[test]
    fn 配置复制不会通过硬链接修改原模组() {
        let root =
            std::env::temp_dir().join(format!("modtriage_build_hardlink_{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let client = root.join("client");
        let src = client.join("config");
        let mods = client.join("mods");
        let dest = root.join("server").join("config");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&mods).unwrap();
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(src.join("x.toml"), b"new").unwrap();
        std::fs::write(mods.join("original.jar"), b"original").unwrap();
        std::fs::hard_link(mods.join("original.jar"), dest.join("x.toml")).unwrap();
        let spec = triage_config::CopySpec::from_dir_name("config");
        let result = copy_spec_tree(&src, &dest, &spec, &|| false, &client).unwrap();
        assert_eq!(result.0, 1);
        assert_eq!(
            std::fs::read(mods.join("original.jar")).unwrap(),
            b"original"
        );
        assert_eq!(std::fs::read(dest.join("x.toml")).unwrap(), b"new");
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn 构建路径拒绝目录联接及模组联接() {
        let root =
            std::env::temp_dir().join(format!("modtriage_build_alias_{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let client = root.join("client");
        std::fs::create_dir_all(client.join("mods")).unwrap();
        let alias = root.join("alias");
        let link = |target: &std::path::Path, name: &std::path::Path| {
            let result = crate::proc::hidden("cmd.exe")
                .args(["/C", "mklink", "/J"])
                .arg(name)
                .arg(target)
                .status()
                .unwrap();
            assert!(result.success());
        };
        link(&client, &alias);
        assert!(validate_build_real_paths(&alias, &client).is_err());
        std::fs::remove_dir(&alias).unwrap();
        let out = root.join("server");
        std::fs::create_dir(&out).unwrap();
        link(&client.join("mods"), &out.join("mods"));
        assert!(validate_build_real_paths(&out, &client).is_err());
        std::fs::remove_dir(out.join("mods")).unwrap();
        assert!(validate_build_real_paths(&out, &client).is_ok());
        std::fs::remove_dir_all(root).unwrap();
    }
}

struct ModsPruneResult {
    removed: usize,
    warnings: Vec<String>,
}

/// 清单只接受单层 jar 文件名，不允许通过绝对路径或分隔符越出 mods。
fn managed_mod_name(name: &str) -> bool {
    !name.contains(['/', '\\', ':', '\0'])
        && matches!(
            std::path::Path::new(name).components().next(),
            Some(std::path::Component::Normal(_))
        )
        && std::path::Path::new(name)
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.eq_ignore_ascii_case("jar"))
}

fn prune_stale_mods(
    mods_dir: &std::path::Path,
    keep: &[PathBuf],
    written: &[PathBuf],
) -> ModsPruneResult {
    let manifest = mods_dir.join(MODS_MANIFEST);
    let mut warnings = Vec::new();

    // 清单必须是普通文件，防止跟随链接读取或覆盖 mods 之外的文件。
    if std::fs::symlink_metadata(&manifest)
        .is_ok_and(|m| !m.is_file() || m.file_type().is_symlink())
    {
        return ModsPruneResult {
            removed: 0,
            warnings: vec!["模组清单不是普通文件，已跳过清理和清单更新。".into()],
        };
    }

    // 首次构建或内容损坏时不删任何东西；读取失败则保留原清单并报告。
    let previous: Vec<String> = match std::fs::read_to_string(&manifest) {
        Ok(text) => match serde_json::from_str(&text) {
            Ok(names) => names,
            Err(e) => {
                warnings.push(format!("模组清单无法解析，已跳过清理：{e}"));
                Vec::new()
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => {
            warnings.push(format!("无法读取模组清单，已跳过清理：{e}"));
            return ModsPruneResult {
                removed: 0,
                warnings,
            };
        }
    };

    // 本次保留下来的文件名（小写比较，符合 Windows 习惯）
    let keep_names: std::collections::HashSet<String> = keep
        .iter()
        .filter_map(|p| p.file_name())
        .map(|n| n.to_string_lossy().to_lowercase())
        .collect();

    /*
     * ⚠⚠ **空名单保护：这一轮什么都没要 ≠ 上一轮的东西都不要。** ⚠⚠
     *
     * 调用方在「名单非空但一个都没匹配上」时会传一个空 `keep`
     * （名单与当前 mods 目录对不上，通常是换了整合包但忘了重扫）。
     * 原来这里照常往下走，`previous` 里每一条都判为残留 → 把上一轮
     * 全部 jar 删光，而构建照样返回「成功」。用户拿到一个空的服务端
     * 目录，上一版还能开服的东西没了。
     *
     * 现在的语义：
     *   - `keep` 非空 → 正常清理（这是常规路径，改判后旧 jar 要清掉）；
     *   - `keep` 为空但上一轮清单也空 → 无事可做，只写新清单；
     *   - `keep` 为空而上一轮有东西 → **一个都不删**，原样保留清单。
     *     真要清空必须由用户显式操作，不能靠一次「对不上」的构建顺手完成。
     */
    if keep_names.is_empty() && !previous.is_empty() {
        tracing::warn!(
            dir = %mods_dir.display(),
            previous = previous.len(),
            "本轮没有任何模组要保留，跳过清理（避免误删上一轮的服务端模组）"
        );
        return ModsPruneResult {
            removed: 0,
            warnings,
        };
    }

    let mut pruned = 0usize;
    let mut current = Vec::new();
    for name in &previous {
        if !managed_mod_name(name) {
            warnings.push(format!("模组清单含无效文件名，已忽略：{name}"));
            continue;
        }
        let target = mods_dir.join(name);
        match std::fs::symlink_metadata(&target) {
            Ok(meta) if meta.is_file() && !meta.file_type().is_symlink() => {}
            Ok(_) => continue,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => {
                warnings.push(format!("无法检查上一轮模组 {name}，已保留：{e}"));
                current.push(name.clone());
                continue;
            }
        }
        if keep_names.contains(&name.to_lowercase()) {
            current.push(name.clone());
            continue;
        }
        match std::fs::remove_file(&target) {
            Ok(()) => {
                pruned += 1;
                tracing::info!(file = %name, "清理上一轮残留的模组");
            }
            Err(e) => {
                warnings.push(format!("清理上一轮模组 {name} 失败，已保留：{e}"));
                current.push(name.clone());
            }
        }
    }

    // 只认领本轮确实写成功的文件。跳过的同名文件可能由用户放入，不能领为己有。
    for path in written {
        if path.parent() != Some(mods_dir) {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if managed_mod_name(name)
            && std::fs::symlink_metadata(path)
                .is_ok_and(|m| m.is_file() && !m.file_type().is_symlink())
            && !current.iter().any(|n| n.eq_ignore_ascii_case(name))
        {
            current.push(name.to_string());
        }
    }
    if let Ok(text) = serde_json::to_string_pretty(&current)
        && let Err(e) = std::fs::write(&manifest, text)
    {
        warnings.push(format!(
            "更新模组清单失败：{e}。下次构建可能无法清理旧模组。"
        ));
    }

    ModsPruneResult {
        removed: pruned,
        warnings,
    }
}

/// 按规格递归复制。
///
/// 与 `copy_tree` 的差别只有两处：**过滤**与**换落点**。
/// 落点由调用方算好（`dst` 已经是目标目录），这里只管「哪些文件搬」。
///
/// 过滤用相对路径匹配（相对 `src`），这样 `include: ["toml"]` 这种写法
/// 在任意子目录里都能命中，用户不必写全路径。
///
/// 返回 `(复制成功的个数, 失败清单)`。
///
/// ⚠ **失败必须交出去，不能只返回一个成功计数。**
/// 原来这里是 `if std::fs::copy(..).is_ok() { count += 1 }`，
/// 磁盘满、文件被占用、路径过长时那些文件**既不在目标里、也不在警告里**，
/// 而 `copied_configs` 仍是一个看起来正常的数字。用户开服后才发现
/// 某个模组的配置缺失，且没有任何线索指向「复制失败过」。
fn copy_spec_tree(
    src: &std::path::Path,
    dst: &std::path::Path,
    spec: &triage_config::CopySpec,
    cancel: &(dyn Fn() -> bool + Send + Sync),
    client: &std::path::Path,
) -> std::io::Result<(usize, Vec<String>)> {
    let client_real = crate::path_probe::resolve_path(client).map_err(std::io::Error::other)?;
    let check_target = |target: &std::path::Path| -> std::io::Result<()> {
        let real = crate::path_probe::resolve_path(target).map_err(std::io::Error::other)?;
        if crate::path_probe::contains_path(&client_real, &real) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "配置目标指向客户端实例",
            ));
        }
        Ok(())
    };
    check_target(dst)?;
    std::fs::create_dir_all(dst)?;
    let mut count = 0;
    let mut failures: Vec<String> = Vec::new();

    // 用栈而不是递归：`config/` 可能很深（某些整合包上千个子目录）
    let mut stack = vec![src.to_path_buf()];
    while let Some(cur) = stack.pop() {
        /*
         * ⚠ 取消检查放在**每处理完一个目录**的边界上。
         *
         * 原来这个函数完全没有取消检查：用户点了「停止构建」时若正处在
         * 复制 `config/` 阶段（某些整合包上千个子文件），程序会继续跑完，
         * 取消按钮变成「只是把状态改成取消中」。
         *
         * 粒度选「一个目录」而不是「一个文件」：`read_dir` + 逐个 copy
         * 通常只有几毫秒，再细就到不了收益；而一个目录边界足以把
         * 最坏等待从「几分钟」压到「毫秒级」。
         */
        if cancel() {
            break;
        }
        let Ok(entries) = std::fs::read_dir(&cur) else {
            continue;
        };
        for entry in entries.flatten() {
            let from = entry.path();
            let Ok(meta) = std::fs::symlink_metadata(&from) else {
                continue;
            };
            // 跳过符号链接：跟随它可能指到源目录之外，也可能成环
            if meta.file_type().is_symlink() {
                continue;
            }

            let Ok(rel) = from.strip_prefix(src) else {
                continue;
            };
            let rel_str = rel.to_string_lossy().replace('\\', "/");

            if meta.is_dir() {
                /*
                 * ⚠ 目录用 `should_descend`（只查 exclude），**不用 `matches`**。
                 *
                 * `matches` 的 include 是「路径里含该子串」。目录名通常不含
                 * 文件扩展名，于是 `include: ["toml"]` 会把每一个子目录都
                 * 判成不匹配 → 整棵树被剪掉，一个文件都不复制，而构建报成功。
                 * 那正是这个特性最核心的用法，却完全不工作。
                 */
                if spec.should_descend(&rel_str) {
                    stack.push(from);
                }
                continue;
            }
            if !meta.is_file() {
                continue;
            }
            if !spec.matches(&rel_str) {
                continue;
            }

            let to = dst.join(rel);
            check_target(&to)?;
            if let Some(parent) = to.parent()
                && let Err(e) = std::fs::create_dir_all(parent)
            {
                failures.push(format!("{rel_str}：建目录失败 {e}"));
                continue;
            }
            check_target(&to)?;
            // 与分类复制共用同一实现：残留的临时文件不该让这个文件永远复制不成功。
            let (temporary, mut output) = match crate::output::open_unique_temp(&to) {
                Ok(pair) => pair,
                Err(e) => {
                    failures.push(format!("{rel_str}：{e}"));
                    continue;
                }
            };
            let result = {
                let copied = std::fs::File::open(&from)
                    .and_then(|mut input| std::io::copy(&mut input, &mut output));
                drop(output);
                match copied {
                    Ok(_) => {
                        check_target(&to)?;
                        let result = std::fs::rename(&temporary, &to);
                        if result.is_err() {
                            let _ = std::fs::remove_file(&temporary);
                        }
                        result
                    }
                    Err(e) => {
                        let _ = std::fs::remove_file(&temporary);
                        Err(e)
                    }
                }
            };
            match result {
                Ok(()) => count += 1,
                Err(e) => failures.push(format!("{rel_str}：{e}")),
            }
        }
    }

    Ok((count, failures))
}

/// 把用户的设置合并进服务端自己生成的 `server.properties`。
///
/// 只覆盖用户显式暴露的那几项，其余键（服务端跑起来后自己写的一堆）
/// 原样保留——直接整份重写会把它们全删掉。
///
/// **读失败不能当成空文件。** 曾经这里是 `read_to_string(..).unwrap_or_default()`，
/// 权限不足、文件被服务端进程占用、或内容含非法 UTF-8 时，`existing` 变成空串，
/// 于是整份文件被重写成那六行——服务端生成的上百项配置（difficulty、
/// spawn-protection、pvp、enable-command-block……）全没了，下次启动重新生成默认值。
/// 现在只有「文件确实不存在」才当空处理，其余错误如实返回。
fn merge_properties(
    path: &std::path::Path,
    want: &triage_config::ServerPropertiesDefaults,
    use_world: bool,
) -> std::io::Result<()> {
    let existing = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };

    let mut desired: Vec<(&str, String)> = vec![
        ("server-port", want.port.to_string()),
        ("max-players", want.max_players.to_string()),
        ("view-distance", want.view_distance.to_string()),
        ("simulation-distance", want.simulation_distance.to_string()),
        ("online-mode", want.online_mode.to_string()),
        // properties 用反斜杠做转义符，用户 motd 里的 `\` 必须先转义，
        // 否则 `我的服务器\新周目` 会被解析成「我的服务器」+ 换行转义。
        (
            "motd",
            want.motd.replace('\\', "\\\\").replace(['\n', '\r'], " "),
        ),
    ];
    if use_world {
        desired.push(("level-name", "World".into()));
    }

    let mut lines: Vec<String> = Vec::new();
    let mut seen: Vec<&str> = Vec::new();

    for line in existing.lines() {
        let key = line
            .trim_start()
            .split(['=', ':', ' ', '\t'])
            .next()
            .unwrap_or("");
        match desired.iter().find(|(k, _)| *k == key) {
            Some((k, v)) => {
                lines.push(format!("{k}={v}"));
                seen.push(k);
            }
            None => lines.push(line.to_string()),
        }
    }

    for (k, v) in &desired {
        if !seen.contains(k) {
            lines.push(format!("{k}={v}"));
        }
    }

    std::fs::write(path, lines.join("\n") + "\n")
}

fn has_server_jar(dir: &std::path::Path, loader: triage_core::Loader) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };

    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().to_lowercase();
        match loader {
            triage_core::Loader::Forge | triage_core::Loader::NeoForge => {
                if name == "run.bat" || name.starts_with("forge-") || name.starts_with("neoforge-")
                {
                    return true;
                }
            }
            _ => {
                if name.starts_with("fabric-server") || name == "server.jar" {
                    return true;
                }
            }
        }
    }
    false
}

fn loader_jar_hint(loader: triage_core::Loader) -> &'static str {
    match loader {
        triage_core::Loader::Forge => "forge-<版本>-installer.jar",
        triage_core::Loader::NeoForge => "neoforge-<版本>-installer.jar",
        triage_core::Loader::Fabric => "fabric-server-launch.jar",
        _ => "服务端 jar",
    }
}

/* ───────────────────────── 环境自检 ───────────────────────── */

#[derive(Serialize)]
pub struct SelfCheckItem {
    pub id: String,
    pub label: String,
    pub ok: bool,
    pub detail: String,
    pub advice: Option<String>,
}

#[derive(Serialize)]
pub struct SelfCheckReport {
    pub items: Vec<SelfCheckItem>,
    pub all_ok: bool,
}

#[tauri::command]
pub async fn run_self_check(state: State<'_, AppState>) -> Result<SelfCheckReport, String> {
    let mut items = Vec::new();

    // 1. 数据目录可写
    let data_dir = state.data_dir().to_path_buf();
    let probe_file = data_dir.join(".write-test");
    let writable = std::fs::write(&probe_file, b"x").is_ok();
    let _ = std::fs::remove_file(&probe_file);

    items.push(SelfCheckItem {
        id: "data-dir".into(),
        label: "配置目录可写".into(),
        ok: writable,
        detail: data_dir.display().to_string(),
        advice: if writable {
            None
        } else {
            Some("程序无法写入配置目录，设置将无法保存。请检查目录权限。".into())
        },
    });

    // 2. 至少有一个数据源启用
    let cfg = state.config();
    let enabled = cfg.enabled_sources();
    items.push(SelfCheckItem {
        id: "sources".into(),
        label: "已启用数据源".into(),
        ok: !enabled.is_empty(),
        detail: if enabled.is_empty() {
            "没有启用任何数据源".into()
        } else {
            enabled.join("、")
        },
        advice: if enabled.is_empty() {
            Some("去设置页启用至少一个来源，否则所有模组都会归入待确认。".into())
        } else {
            None
        },
    });

    // 3. 网络能否访问已启用的数据源
    //
    // 这里必须只看 `enabled_sources()`：用户关掉某个站点就是明确表示别去访问它。
    // 曾有一版自检无条件请求麦块的探活接口，即使该来源已被关闭。
    //
    // **标题与文案不能写死某个站点名**。曾经这一项固定叫「网络可访问麦块」，
    // 而用户只启用 Modrinth 时实际探的是 Modrinth——界面在说一件没发生过的事。
    // 现在标题是中性的，来源名由 `check_any_endpoint` 按**实际探过的**来源拼出来。
    let enabled_for_check = state.config().enabled_sources();
    let outcome = if enabled_for_check.is_empty() {
        NetworkCheck {
            ok: false,
            detail: "没有启用任何数据源，跳过网络检查".to_string(),
            checked: Vec::new(),
            failed: Vec::new(),
        }
    } else {
        check_any_endpoint(&enabled_for_check).await
    };

    items.push(SelfCheckItem {
        id: "network".into(),
        label: "已启用数据源网络可访问性".into(),
        ok: outcome.ok,
        detail: outcome.detail.clone(),
        advice: if outcome.ok {
            None
        } else if outcome.checked.is_empty() {
            // 一个都没探：说明启用列表里的 id 都不认识，这时给的建议该不同
            Some(format!(
                "已启用的来源（{}）没有可用的探活地址。请去设置页确认来源开关，或反馈这个问题。",
                outcome.checked.join("、")
            ))
        } else {
            // 只列**实际连不上**的来源名，不写死任何一个站
            Some(format!(
                "连不上：{}。检查网络或代理设置；也可以先只依赖本地判定，但待确认项会变多。",
                outcome.failed.join("、")
            ))
        },
    });

    // 4. 有可用 Java
    let java = tokio::task::spawn_blocking(crate::java::discover)
        .await
        .unwrap_or_default();
    items.push(SelfCheckItem {
        id: "java".into(),
        label: "找到 Java".into(),
        ok: !java.is_empty(),
        detail: if java.is_empty() {
            "没有找到可用的 Java".into()
        } else {
            java.iter()
                .take(3)
                .map(|j| format!("Java {}（{}）", j.major, j.vendor))
                .collect::<Vec<_>>()
                .join("、")
        },
        advice: if java.is_empty() {
            Some(
                "搭服务端需要 Java。装一个 21 或 17 的 64 位 JDK，或已有的话在搭服务端页手动指定。"
                    .into(),
            )
        } else {
            None
        },
    });

    let all_ok = items.iter().all(|i| i.ok);
    Ok(SelfCheckReport { items, all_ok })
}

/// 网络自检的结果。
///
/// 单独成结构体是因为失败时界面需要**两份不同的名单**：`detail` 里要写
/// 「实际通过了哪个来源」，`advice` 里要点名「具体哪几个连不上」。
/// 只返回一个 `(bool, String)` 时，调用方拿不到来源名，只能写死一个站名——
/// 那正是这个功能之前说谎的原因。
struct NetworkCheck {
    ok: bool,
    /// 给用户看的一句话结论
    detail: String,
    /// 实际探过的来源名（含成功与失败）
    checked: Vec<String>,
    /// 连不上的来源名
    failed: Vec<String>,
}

/// 逐一探测已启用来源的探活地址，任意一个可达就算网络正常。
///
/// 只探测传入的来源——这里不维护「兜底多查几个」的逻辑，
/// 因为那等于绕过用户对来源开关的选择。
///
/// 成功时 `detail` 用 `"{label}：{detail}"` 的形式带上**实际通过的那个来源**，
/// 而不是一句泛泛的「网络正常」：用户看到「Modrinth：响应正常（200 OK）」
/// 才知道程序真的去敲了他选的那个站。
async fn check_any_endpoint(source_ids: &[String]) -> NetworkCheck {
    let mut checked: Vec<String> = Vec::new();
    let mut failed: Vec<String> = Vec::new();
    let mut failures: Vec<String> = Vec::new();

    for id in source_ids {
        let Some((label, url)) = probe_endpoint_for(id) else {
            continue;
        };
        checked.push(label.to_string());

        let (ok, detail) = check_endpoint(url).await;
        if ok {
            return NetworkCheck {
                ok: true,
                detail: format!("{label}：{detail}"),
                checked,
                failed,
            };
        }
        failures.push(format!("{label}：{detail}"));
        failed.push(label.to_string());
    }

    let detail = if failures.is_empty() {
        "已启用的来源没有可用的探活地址".to_string()
    } else {
        failures.join("；")
    };

    NetworkCheck {
        ok: false,
        detail,
        checked,
        failed,
    }
}

/// 每个来源的探活地址。
fn probe_endpoint_for(id: &str) -> Option<(&'static str, &'static str)> {
    match id {
        "minekuai" => Some((
            "麦块",
            "https://api.minekuai.cn/panel/public/mc-mods?q=jei&limit=1",
        )),
        "modrinth" => Some((
            "Modrinth",
            "https://api.modrinth.com/v2/search?query=jei&limit=1",
        )),
        "mcmod" => Some(("MC百科", "https://www.mcmod.cn/")),
        "curseforge" => Some(("CurseForge", "https://www.curseforge.com/")),
        _ => None,
    }
}

/// 检查一个 HTTP 端点是否可达。
///
/// **必须带与主客户端一致的 User-Agent**。之前这里用 `reqwest::Client::builder()`
/// 裸建一个客户端，UA 是默认的 `reqwest/x.y`——而自检会对用户已启用的站点
/// 各发一次请求。以「默认 reqwest UA + 无节流」的形态去敲门，与爬虫特征高度相似，
/// 等于自检本身在给站点留下坏印象。限流不适用于单次探活，但 UA 必须统一。
async fn check_endpoint(url: &str) -> (bool, String) {
    let client = match reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(8))
        .user_agent(concat!("modtriage/", env!("CARGO_PKG_VERSION")))
        .build()
    {
        Ok(c) => c,
        Err(e) => return (false, format!("无法创建连接：{e}")),
    };

    match client.get(url).send().await {
        Ok(resp) => {
            let status = resp.status();
            if status.is_success() {
                (true, format!("响应正常（{status}）"))
            } else {
                (false, format!("返回状态码 {status}"))
            }
        }
        Err(e) => (false, format!("连接失败：{e}")),
    }
}

/* ───────────────────────── 系统集成 ───────────────────────── */

// 下面几个命令都会启动外部程序。**全部经 `crate::proc`**：
// 这个程序是 GUI 子系统，启动控制台程序时不加隐藏标志会闪黑框。
// 这几种调用恰好都是「用户点一下才发生」，闪一次也不算灾难，
// 但既然有统一入口，就不该留着零散的不一致。

/// 在资源管理器里定位一个文件。
///
/// 目标的路径本身是用户给的，能不能打开取决于系统。所以这里**等它退出**
/// 并检查退出码：`explorer /select` 在路径不存在时会返回非 0，
/// 而只 `spawn` 不等待的实现会让前端拿到 `Ok(())` 并提示「已打开」——
/// 用户点了一下，什么也没发生，程序还说成功了。
#[tauri::command]
pub fn reveal_in_explorer(path: String) -> Result<(), String> {
    // ── 输入校验 ──
    //
    // 与 `open_path` 同一套口径，只有一条差别：**不接受网址**。
    // 「在资源管理器里定位一个网址」没有意义，放行只会让下游传一个
    // 不存在的路径给 `explorer /select`，然后失败得莫名其妙。
    //
    // 校验放在 `cfg` 分支之外：三个平台都要走同一套规则，
    // 否则「Windows 上被拒的路径在 macOS 上能过」会让安全边界变成平台相关的。
    let path = crate::validate::revealable_path(&path).map_err(|e| e.message())?;

    #[cfg(target_os = "windows")]
    {
        if !std::path::Path::new(&path).exists() {
            return Err(format!("这个文件不存在了：{path}"));
        }
        // 路径含双引号时无法安全拼进 /select 参数：引号会把后面的内容切断，
        // explorer 可能定位到别的目录。这种路径在 Windows 上合法（虽极罕见），
        // 所以明确拒绝并说明原因，而不是静默定位错地方。
        if path.contains('"') {
            return Err(format!(
                "这个路径含双引号，无法在资源管理器中定位：{path}。请在资源管理器里手动打开它所在的目录。"
            ));
        }
        // explorer 的 /select 参数要求路径与开关紧邻，不能拆成两个参数。
        //
        // ⚠ 路径必须用双引号包起来。`/select,` 之后的内容由 explorer 自己解析，
        // 它把逗号当参数分隔符——路径里一旦有逗号（例如 `整合包,备份`），
        // 不加引号就会被切成两段，定位到不存在的位置或直接打开上级目录。
        // 本项目处理的正是中文路径与用户自定义目录名，逗号并不罕见。
        let status = crate::proc::hidden_output("explorer")
            .arg(format!("/select,\"{path}\""))
            .status()
            .map_err(|e| format!("无法启动资源管理器：{e}"))?;
        // explorer 即使在成功时也可能返回非 0（它是个特殊的老程序），
        // 所以这里只用它做事后判断，不把非 0 一律当失败。
        if !status.success() {
            tracing::debug!(code = ?status.code(), "explorer /select 返回非零退出码");
        }
    }
    #[cfg(target_os = "macos")]
    {
        crate::proc::hidden_output("open")
            .args(["-R", &path])
            .status()
            .map_err(|e| format!("无法打开访达：{e}"))?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let parent = std::path::Path::new(&path)
            .parent()
            .map(|p| p.display().to_string())
            .unwrap_or(path);
        crate::proc::hidden_output("xdg-open")
            .arg(parent)
            .status()
            .map_err(|e| format!("无法打开文件管理器：{e}"))?;
    }
    Ok(())
}

/// 用系统默认方式打开一个目录、文件或网址。
///
/// 与 `reveal_in_explorer` 一样要检查目标是否存在：
/// 传一个不存在的路径时 explorer 什么都不会做，但程序会返回成功。
///
/// ## 安全口径（用户已拍板）
///
/// 校验是**形状校验**，不是根目录白名单：必须是绝对路径、拒绝 UNC、
/// 拒绝 Windows 设备路径、拒绝系统关键目录，但**允许任意位置的普通路径**
/// 与 `http(s)` 链接。
///
/// 为什么不加根目录白名单：那会让三个真实功能失效——打开日志文件、
/// 打开构建产物（在用户自己选的输出目录里）、打开外部链接。
/// 用户主动打开自己电脑上的某个文件本来就是这个功能该做的事；
/// 白名单挡不住恶意，只会挡住正常使用。详见 `validate` 模块头。
#[tauri::command]
pub fn open_path(path: String) -> Result<(), String> {
    let path = crate::validate::openable_path(&path).map_err(|e| e.message())?;

    #[cfg(target_os = "windows")]
    {
        // 网址不需要存在性检查，交给默认浏览器
        let is_url = path.starts_with("http://") || path.starts_with("https://");
        if !is_url && !std::path::Path::new(&path).exists() {
            return Err(format!("这个位置不存在了：{path}"));
        }
        crate::proc::hidden_output("explorer")
            .arg(&path)
            .spawn()
            .map_err(|e| format!("无法打开：{e}"))?;
    }
    #[cfg(target_os = "macos")]
    {
        crate::proc::hidden_output("open")
            .arg(&path)
            .spawn()
            .map_err(|e| format!("无法打开：{e}"))?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        crate::proc::hidden_output("xdg-open")
            .arg(&path)
            .spawn()
            .map_err(|e| format!("无法打开：{e}"))?;
    }
    Ok(())
}

/// 把文本放进剪贴板。
///
/// 用命令写而不是用前端 API，是为了不引入额外插件依赖——
/// Windows 上通过 `clip` 实现，够用且零依赖。
///
/// **两个坑都必须处理，缺一不可**：
///
/// 1. `clip` 在文本包含非法字符时会失败退出。只看 spawn 成功就返回 `Ok`，
///    界面会提示「已复制」而剪贴板是空的。
/// 2. `clip` 按**控制台代码页**解码 stdin，而代码页默认是 GBK（936）。
///    直接把 UTF-8 字节喂进去，`clip` 不报错、退出码是 0，但剪贴板里
///    是乱码——`D:\我的世界` 变成 `D:\鎴戠殑涓栫晫`。只检查退出码
///    完全抓不到这个错误，而本项目处理的恰恰全是中文路径。
///
/// 所以：先 `chcp 65001` 把代码页切到 UTF-8，再跑 `clip`。
#[tauri::command]
pub fn copy_to_clipboard(text: String) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        write_to_stdin_command(
            crate::proc::hidden_output("cmd").args(["/C", "chcp 65001 >nul & clip"]),
            &text,
        )?;
    }
    #[cfg(target_os = "macos")]
    {
        write_to_stdin_command(crate::proc::hidden_output("pbcopy"), &text)?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        write_to_stdin_command(
            crate::proc::hidden_output("xclip").args(["-selection", "clipboard"]),
            &text,
        )?;
    }
    Ok(())
}

/// 把文本写进子进程的 stdin，并确认它真的成功了。
///
/// 收 `&mut Command` 而不是 `Command`：调用点普遍是
/// `hidden_output("x").args([..])` 这种链式形式，它返回的就是 `&mut Command`。
#[cfg(any(target_os = "windows", target_os = "macos", unix))]
fn write_to_stdin_command(cmd: &mut std::process::Command, text: &str) -> Result<(), String> {
    use std::io::Write;

    let mut child = cmd
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("无法启动剪贴板程序：{e}"))?;

    // 写 stdin 失败时也必须把子进程回收掉，不能直接 `?` 走人。
    // `std::process::Child` 的 Drop 不会 wait，留下的是孤儿进程 +
    // 泄漏的管道句柄。这里先把错误记下来，继续走到 wait_with_output。
    let write_error = match child.stdin.take() {
        Some(mut stdin) => {
            // 写完要 drop，否则子进程等不到 EOF 会一直挂在那里
            stdin.write_all(text.as_bytes()).err()
        }
        None => None,
    };

    let out = child
        .wait_with_output()
        .map_err(|e| format!("等待剪贴板程序失败：{e}"))?;

    if let Some(e) = write_error {
        return Err(format!("写入剪贴板失败：{e}"));
    }

    if !out.status.success() {
        let detail = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if detail.is_empty() {
            format!("剪贴板程序退出码 {:?}", out.status.code())
        } else {
            format!("复制失败：{detail}")
        });
    }

    Ok(())
}

/// 让 `RuleSet` 的默认值可以从前端查询。
///
/// **保留这个命令名是为了兼容前端已有的包装**（`bridge.ts` 的 `defaultRules()`
/// 调的就是 `default_rules`）。它返回的是**渲染好的** [`RuleSetView`]，
/// 与 [`rule_set_view`] 完全等价——两个命令共用同一个实现，
/// 不存在「哪个是新的、哪个是旧的」的行为差异。
///
/// 为什么返回形状从 `RuleSet` 变成了 `RuleSetView`：`RuleSet` 里的 `when`
/// 是带参枚举（`FlagSet { field }` / `EntrypointShape { shape }` / ...），
/// 前端要渲染它就得把后端的判定语义复制一份，必然漂移。
/// 所以渲染在 Rust 侧做，前端只负责排版。
#[tauri::command]
pub fn default_rules() -> RuleSetView {
    rule_set_view()
}

/* ───────────────────────── 缓存管理 ───────────────────────── */

/// 缓存目录的统计结果。
///
/// 字段名全部 snake_case，前端 `types.ts` 里的 `CacheInfo` 逐字对应。
#[derive(Serialize)]
pub struct CacheInfo {
    /// 缓存目录绝对路径
    pub dir: String,
    /// 磁盘占用字节数
    pub bytes: u64,
    /// cache 目录下的文件数
    pub entries: u64,
    /// 当前 TTL，秒
    pub ttl_secs: u64,
}

/// 缓存保留天数的合法区间。
///
/// **不提供「永久」**：缓存无限膨胀既占盘又让过时数据永远不被刷新，
/// 而配置里 `cache_ttl_secs` 是 `u64`，用 0 或极大值表示「永久」会让
/// 读取方各自解释一遍。90 天足够覆盖任何真实的模组换代周期。
const CACHE_TTL_MIN_DAYS: u64 = 1;
const CACHE_TTL_MAX_DAYS: u64 = 90;

/// 读缓存占用。
///
/// 只读，不触发任何网络请求，也不会在扫描进行中失败——
/// 用户想看「现在占了多少」不该被别的事情挡住。
#[tauri::command]
pub async fn cache_info(state: State<'_, AppState>) -> Result<CacheInfo, String> {
    let dir = state.cache_dir();
    let ttl_secs = state.config().cache_ttl_secs;

    // 遍历目录可能上万条，放阻塞线程池，别占 tokio 的 worker。
    let (bytes, entries) = tokio::task::spawn_blocking(move || measure_dir(&dir))
        .await
        .map_err(|e| format!("统计缓存占用时出错：{e}"))?;

    Ok(CacheInfo {
        dir: state.cache_dir().display().to_string(),
        bytes,
        entries,
        ttl_secs,
    })
}

/// 统计一个目录下的文件数与总字节数。
///
/// 不递归：缓存目录是**平铺**的（`Cache::with_disk` 只往里写 `<hash>.json`
/// 与同级的 `.json.tmp`），递归只会让「条目数」这个指标变得没有意义。
/// 目录不存在时返回 `(0, 0)`——还没扫过就没有缓存，这不是错误。
fn measure_dir(dir: &std::path::Path) -> (u64, u64) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return (0, 0);
    };

    let mut bytes = 0u64;
    let mut count = 0u64;
    for entry in entries.flatten() {
        if let Ok(meta) = entry.metadata()
            && meta.is_file()
        {
            bytes += meta.len();
            count += 1;
        }
    }
    (bytes, count)
}

/// 清空查询缓存，返回删掉的文件数。
///
/// **只删 `cache/` 目录的内容**，不删配置、不删上次结果——
/// 那两样是用户的数据，清缓存不该连带清掉。
///
/// **扫描进行中必须拒绝**。判断依据是 `scan_running` 而不是 `scan_cancel`：
/// 用户点了取消之后扫描还在收尾，这段时间缓存仍在被读写，
/// 此时删文件会让扫描读到半截条目或写入到已删除的目录。
#[tauri::command]
pub async fn clear_query_cache(state: State<'_, AppState>) -> Result<u64, String> {
    if state
        .scan_running()
        .load(std::sync::atomic::Ordering::SeqCst)
    {
        return Err("扫描进行中，结束后再清缓存".to_string());
    }

    let dir = state.cache_dir();
    let removed = tokio::task::spawn_blocking(move || clear_dir_files(&dir))
        .await
        .map_err(|e| format!("清空缓存时出错：{e}"))?
        .map_err(|e| format!("清空缓存失败：{e}"))?;

    tracing::info!(removed, "已清空查询缓存");
    Ok(removed)
}

/// 删掉目录下的所有**文件**，返回个数。
///
/// 只删文件不删子目录：缓存目录是平铺的，出现子目录说明那里有程序不认识的东西，
/// 保守起见不动它。目录不存在时返回 `Ok(0)`。
fn clear_dir_files(dir: &std::path::Path) -> std::io::Result<u64> {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(e),
    };

    let mut removed = 0u64;
    // 记下删不掉的文件：**不能静默忽略**。缓存目录里有被占用的条目时，
    // 用户会看到「清了但占用没变」，而没有任何线索。至少让日志里有名字。
    let mut failed: Vec<String> = Vec::new();

    for entry in entries.flatten() {
        let path = entry.path();
        if !entry.metadata().is_ok_and(|m| m.is_file()) {
            continue;
        }
        match std::fs::remove_file(&path) {
            Ok(()) => removed += 1,
            Err(e) => {
                tracing::warn!(path = %path.display(), error = %e, "缓存条目删除失败");
                failed.push(path.display().to_string());
            }
        }
    }

    if removed == 0 && !failed.is_empty() {
        return Err(std::io::Error::other(format!(
            "{} 个缓存文件删不掉，可能被其他程序占用。关掉占用它的程序再试。",
            failed.len()
        )));
    }

    Ok(removed)
}

/// 改缓存保留天数，返回落盘后的实际秒数。
///
/// 夹到 `[1, 90]` 天：调用方传 0 或 10000 都不会让配置进入无意义状态。
/// **返回值是落盘后重新读出来的**，而不是入参换算的结果——
/// 前端据此显示「已保存为 X 天」，必须与磁盘一致。
///
/// 返回裸 `u64` 而不是 `Result`：这个操作没有失败路径。
/// 夹取永远成功，`mutate_config` 的写盘失败只会打日志、不会让内存态失效。
/// 套一层 `Result` 只会逼前端写一个永远不会进 catch 的 try，
/// 那是假的错误处理（clippy 的 `unnecessary_wraps` 也这么判）。
#[tauri::command]
pub fn set_cache_ttl(state: State<'_, AppState>, days: u64) -> u64 {
    let secs = ttl_days_to_secs(days);

    state.mutate_config(|c| {
        c.cache_ttl_secs = secs;
    });

    // 回读确认真的写进去了。配置是整份覆盖写的，写失败只会打日志；
    // 这里回读一次，把「内存改了但盘上没改」这种情况暴露出来。
    let saved = state.config().cache_ttl_secs;
    tracing::info!(days, secs = saved, "缓存保留时长已更新");
    saved
}

/// 把用户给的天数夹到合法区间并换算成秒。
///
/// 抽成纯函数只为一件事：**让夹取行为能被测试覆盖**。原来这段逻辑内联在
/// 命令里，而命令要 `State<AppState>`，测试根本构造不出来——于是「传 0 会怎样」
/// 「传 u64::MAX 会不会溢出」这两个问题谁也没验过。
///
/// 顺序很重要：**先夹再乘**。先乘的话 `u64::MAX * 86400` 会溢出，
/// debug 构建直接 panic，release 构建静默回绕成一个很小的数——
/// 那会让缓存变成「立刻全过期」，而用户以为自己设的是永久。
///
/// 夹取走 `validate::clamp_u64`：数值型 IPC 参数的区间规则集中在一处，
/// 免得「这里夹了、那里忘了」。
fn ttl_days_to_secs(days: u64) -> u64 {
    crate::validate::clamp_u64(days, CACHE_TTL_MIN_DAYS, CACHE_TTL_MAX_DAYS) * 24 * 3600
}

/* ───────────────────────── 判定规则（只读展示） ───────────────────────── */

/// 判定规则表的前端表示。
///
/// 只读：文档已确定不提供开关、排序、恢复默认——没有可改的东西，
/// 规则本身在配置里，改它需要编辑 config.json。
#[derive(Serialize)]
pub struct RuleSetView {
    /// 按优先级排好的规则行（`order` 从 1 起）
    pub rows: Vec<RuleRow>,
    /// 用于识别「仅客户端入口」的词表
    pub client_entrypoint_hints: Vec<String>,
}

/// 规则表里的一行。
#[derive(Serialize)]
pub struct RuleRow {
    /// 序号，1 起。顺序即优先级，第一条命中即生效
    pub order: usize,
    pub id: String,
    pub description: String,
    /// 触发条件的中文短语，由后端渲染
    pub condition: String,
    /// 结论的中文短语，如「仅客户端」
    pub verdict: String,
    /// 结论对应的语义值，供前端着色
    pub requirement: SideRequirement,
}

/// 把内置规则表渲染成前端可直接展示的形状。
///
/// 数据来源是 `RuleSet::default()`，**不是前端硬编码的列表**：
/// 后端新增一条规则时，这一页必须自动出现。
///
/// 与 [`default_rules`] 等价，后者是兼容前端现有包装保留的别名。
#[tauri::command]
pub fn rule_set_view() -> RuleSetView {
    let rules = RuleSet::default();

    let rows = rules
        .rules
        .iter()
        .enumerate()
        .map(|(i, rule)| RuleRow {
            order: i + 1,
            id: rule.id.clone(),
            description: rule.description.clone(),
            condition: render_condition(&rule.when),
            verdict: verdict_label(rule.verdict).to_string(),
            requirement: rule.verdict,
        })
        .collect();

    RuleSetView {
        rows,
        client_entrypoint_hints: rules.client_entrypoint_hints.clone(),
    }
}

/// 结论的中文短语。
///
/// 与 `SideRequirement::label()` 一致，但**单独写一份**而不是直接调它：
/// 前者是「分类名」，会出现在表格、CSV、报告里，改它会影响导出格式；
/// 这里是「规则页的结论列」，将来如果要写成「仅客户端（不装服务端）」
/// 这种更适合规则页的措辞，不该连带改掉导出。
fn verdict_label(requirement: SideRequirement) -> &'static str {
    match requirement {
        SideRequirement::BothSides => "两端都需要",
        SideRequirement::DisplayOnly => "仅客户端",
        SideRequirement::Unresolved => "待确认",
    }
}

/// 把一条触发条件渲染成中文短语。
///
/// **兜底返回 `id` 本身，绝不 panic**：规则表是配置的一部分，用户可以手改
/// config.json 塞进任意 `when`。渲染函数如果 `unwrap` 或 `unreachable!()`，
/// 一次手改就能让整个规则页打不开——而用户改配置时最需要看到的恰恰是这一页。
fn render_condition(trigger: &triage_core::rules::Trigger) -> String {
    use triage_core::rules::{EntrypointShape, Trigger};

    match trigger {
        Trigger::FlagSet { field } => {
            format!("元数据声明 {field}")
        }
        Trigger::DependencySide { side } => {
            format!("依赖块 side={side}")
        }
        // 与上一条的差别对用户很关键：上一条是「存在一条 side=X」，
        // 这一条是「**全部**平台依赖都是 side=X」。后者才是「本模组只在
        // 客户端」的判据，前者只对 SERVER 有意义。
        Trigger::DependencySidesAll { side } => {
            format!("全部平台依赖 side={side}")
        }
        Trigger::DisplayTestEquals { value } => {
            format!("元数据声明 displayTest={value}")
        }
        Trigger::EnvironmentEquals { value } => {
            format!("environment 声明 {value}")
        }
        Trigger::EntrypointShape { shape } => match shape {
            EntrypointShape::ClientOnly => "只有客户端入口".to_string(),
            EntrypointShape::HasServerEntry => "入口点含 server".to_string(),
            EntrypointShape::HasMainEntry => "只有 main 入口".to_string(),
            EntrypointShape::Ambiguous => "入口点无法判断倾向".to_string(),
            EntrypointShape::Absent => "没有声明入口点".to_string(),
        },
        Trigger::LoaderIs { loader } => {
            format!("加载器识别为 {}", loader.label())
        }
        Trigger::Always => "以上都不匹配".to_string(),
    }
}

/// 把扫描结果渲染成 Markdown 摘要，供「复制摘要」按钮直接贴到聊天窗口。
///
/// **复用 `report::build_markdown`，不在前端重写一份格式**：两处实现必然漂移，
/// 而用户会同时看到导出的 .md 文件和复制到的文本——同一份结果出现两种排版
/// 生成一段可直接复制的 Markdown 摘要。
///
/// 复用 `report::build_markdown`，**不在前端重写一份**：
/// 两处格式必然漂移，而用户会同时看到导出的文件和复制到的文本。
///
/// 返回裸 `String` 而不是 `Result`：`build_markdown` 是纯函数，
/// 没有 IO、没有可失败的分支。套 `Result` 等于让前端写假的 try/catch。
#[tauri::command]
pub fn build_summary_markdown(
    state: State<'_, AppState>,
    profiles: Vec<triage_core::ModProfile>,
    summary: ScanSummary,
) -> String {
    // 与 `export_report` 同一份备注：复制到的摘要和导出的 .md 必须一致，
    // 否则用户会拿两份内容不同、却都叫「摘要」的东西。
    let notes = override_notes(&state.config());
    crate::report::build_markdown(&profiles, &summary, &notes)
}

#[tauri::command]
pub fn cancel_build(state: State<'_, AppState>) -> bool {
    !state.build_cancel().swap(true, Ordering::SeqCst)
}

/// 取消「分类落地」。
///
/// 三个长任务各有自己的取消标志，不能互相替代——`lib.rs` 的注释记过
/// 共用标志造成的误伤：扫描在跑时点落地，`apply_output` 开头那句
/// `store(false)` 会把用户刚点的「取消扫描」撤销掉。
///
/// 返回值语义与 `cancel_build` 一致：`true` 表示这次真的从「没取消」
/// 变成了「取消中」；`false` 表示本来就已经在取消（重复点不该被当成失败）。
#[tauri::command]
pub fn cancel_apply(state: State<'_, AppState>) -> bool {
    !state.apply_cancel().swap(true, Ordering::SeqCst)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 扫描任务容量覆盖启用来源设定() {
        let mut config = triage_config::Config::default();
        config.scan.concurrency = 2;
        let ids = vec!["mcmod".to_string(), "modrinth".to_string()];
        assert_eq!(scan_task_concurrency(&config, &ids), 4);
        config
            .sources
            .iter_mut()
            .find(|s| s.id == "modrinth")
            .unwrap()
            .concurrency = Some(10);
        assert_eq!(scan_task_concurrency(&config, &ids), 10);
        config
            .sources
            .iter_mut()
            .find(|s| s.id == "modrinth")
            .unwrap()
            .concurrency = Some(99);
        assert_eq!(scan_task_concurrency(&config, &ids), 12);
        assert_eq!(scan_task_concurrency(&config, &["mcmod".to_string()]), 2);
    }

    #[test]
    fn 复制完成时保留期间修改的输出路径() {
        let original = triage_config::PathConfig::default();
        let mut paths = original.clone();
        let plan = OutputPlan {
            mods_dir: "mods".into(),
            mode: triage_config::OutputMode::Subdir,
            server_dir: "旧服务端".into(),
            client_dir: "旧客户端".into(),
            pending_dir: "旧待确认".into(),
            overwrite: false,
            dry_run: false,
        };
        paths.server_out_dir = Some("新目标".into());
        remember_output_paths(&mut paths, &original, &plan);
        assert_eq!(paths.server_out_dir.as_deref(), Some("新目标"));
        assert_eq!(paths.client_out_dir, None);

        let mut unchanged = original.clone();
        remember_output_paths(&mut unchanged, &original, &plan);
        assert_eq!(unchanged.server_out_dir.as_deref(), Some("旧服务端"));
    }

    fn 临时目录(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("modtriage_cmd_{}_{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn 构建请求_json() -> serde_json::Value {
        serde_json::json!({
            "client_root": "D:\\客户端",
            "out_dir": "D:\\服务端",
            "loader": triage_core::Loader::Fabric,
            "java_path": "D:\\运行时\\bin\\java.exe",
            "jvm": triage_config::JvmConfig::default(),
            "properties": triage_config::ServerPropertiesDefaults::default(),
        })
    }

    #[test]
    fn 存档预检拒绝目标冲突并兼容旧请求() {
        let root = 临时目录("world_preflight");
        let client = root.join("客户端");
        let source = client.join("saves").join("世界");
        let output = root.join("服务端");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::create_dir_all(output.join("wOrLd")).unwrap();
        std::fs::write(source.join("level.dat"), b"level").unwrap();
        let mut json = 构建请求_json();
        let old: BuildRequest = serde_json::from_value(json.clone()).unwrap();
        assert!(old.world_name.is_none());
        json["client_root"] = client.to_string_lossy().to_string().into();
        json["out_dir"] = output.to_string_lossy().to_string().into();
        json["world_name"] = "世界".into();
        json["copy_dirs_resolved"] = true.into();
        let req: BuildRequest = serde_json::from_value(json.clone()).unwrap();
        assert!(
            preflight_world(
                &client,
                req.world_name.as_deref(),
                &build_copy_specs(&req),
                &output,
                &|| false,
                true
            )
            .is_err()
        );
        std::fs::remove_dir(output.join("wOrLd")).unwrap();
        assert!(
            preflight_world(
                &client,
                req.world_name.as_deref(),
                &build_copy_specs(&req),
                &output,
                &|| false,
                true
            )
            .is_ok()
        );
        json["copy_dirs"] = serde_json::json!(["saves"]);
        let req: BuildRequest = serde_json::from_value(json).unwrap();
        assert!(
            preflight_world(
                &client,
                req.world_name.as_deref(),
                &build_copy_specs(&req),
                &output,
                &|| false,
                true
            )
            .is_err()
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn 合并属性时指定世界且保留其他配置() {
        let root = 临时目录("world_properties");
        let path = root.join("server.properties");
        std::fs::write(
            &path,
            "level-name=旧世界\nlevel-name: 旧世界二\nlevel-name 旧世界三\ncustom-setting=保留\n",
        )
        .unwrap();
        merge_properties(
            &path,
            &triage_config::ServerPropertiesDefaults::default(),
            true,
        )
        .unwrap();
        let result = std::fs::read_to_string(&path).unwrap();
        assert!(result.contains("level-name=World\n"));
        assert!(result.contains("custom-setting=保留\n"));
        assert_eq!(result.matches("level-name=World").count(), 3);
        assert!(!result.contains("旧世界"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn 复制目录明确选择与旧请求兼容() {
        let mut json = 构建请求_json();
        let req: BuildRequest = serde_json::from_value(json.clone()).unwrap();
        assert!(!req.copy_dirs_resolved);
        assert_eq!(build_copy_specs(&req), triage_config::copyspec::defaults());
        json["copy_dirs"] = serde_json::json!([]);
        let req: BuildRequest = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(build_copy_specs(&req), triage_config::copyspec::defaults());
        json["copy_dirs_resolved"] = serde_json::json!(true);
        let req: BuildRequest = serde_json::from_value(json.clone()).unwrap();
        assert!(build_copy_specs(&req).is_empty());
        json["copy_dirs"] = serde_json::json!(["自定义"]);
        let req: BuildRequest = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(
            build_copy_specs(&req),
            triage_config::copyspec::from_dir_names(&["自定义".into()])
        );
        json["copy_specs"] = serde_json::json!([{ "source": "脚本" }]);
        let req: BuildRequest = serde_json::from_value(json).unwrap();
        assert_eq!(
            build_copy_specs(&req),
            triage_config::copyspec::from_dir_names(&["脚本".into()])
        );
    }

    #[test]
    fn 明确不复制目录不会生成配置文件() {
        let root = 临时目录("empty_copy_dirs");
        let client = root.join("客户端");
        let output = root.join("服务端");
        for name in ["config", "defaultconfigs"] {
            std::fs::create_dir_all(client.join(name)).unwrap();
            std::fs::write(client.join(name).join("配置.txt"), "数据").unwrap();
        }
        std::fs::create_dir_all(&output).unwrap();
        let mut json = 构建请求_json();
        json["copy_dirs_resolved"] = serde_json::json!(true);
        let req: BuildRequest = serde_json::from_value(json).unwrap();
        for spec in build_copy_specs(&req) {
            copy_spec_tree(
                &client.join(&spec.source),
                &output.join(spec.target()),
                &spec,
                &|| false,
                &client,
            )
            .unwrap();
        }
        assert!(!output.join("config").exists());
        assert!(!output.join("defaultconfigs").exists());
        assert!(client.join("config").join("配置.txt").exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn 仅压缩包临时目录碰撞和清理() {
        let root = 临时目录("zip_only");
        let first = create_zip_staging(&root, 17).unwrap();
        std::fs::write(first.join("文件"), b"data").unwrap();
        let second = create_zip_staging(&root, 17).unwrap();
        assert_ne!(first, second);
        let error = cleanup_zip_staging(&first, None).unwrap_err();
        assert!(error.contains("临时文件保留"));
        assert!(first.join("文件").exists());
        assert_eq!(
            cleanup_zip_staging(&second, Some("完成.zip")).unwrap(),
            None
        );
        assert!(!second.exists());
        assert!(first.join("文件").exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn 仅压缩包请求兼容旧字段() {
        let mut input = 构建请求_json();
        let old: BuildRequest = serde_json::from_value(input.clone()).unwrap();
        assert!(!old.zip_only);
        input["zip_only"] = true.into();
        let selected: BuildRequest = serde_json::from_value(input).unwrap();
        assert!(selected.zip_only);
    }

    #[test]
    fn 旧构建请求缺省名单标记时保留兼容回退() {
        let req: BuildRequest = serde_json::from_value(构建请求_json()).unwrap();
        assert!(!req.server_mods_resolved);
        assert!(req.server_mods.is_empty());
        assert!(server_mods_need_fallback(
            &req.server_mods,
            req.server_mods_resolved
        ));
        let jars = vec![PathBuf::from("客户端.jar"), PathBuf::from("两端.jar")];
        assert_eq!(
            select_build_mods(jars.clone(), &req.server_mods, req.server_mods_resolved),
            jars
        );
    }

    #[test]
    fn 明确空名单不读旧结果也不复制全部模组() {
        let mut json = 构建请求_json();
        json["server_mods_resolved"] = serde_json::json!(true);
        json["server_mods"] = serde_json::json!([]);
        let req: BuildRequest = serde_json::from_value(json).unwrap();
        assert!(req.server_mods_resolved, "IPC必须识别明确名单标记");
        assert!(!server_mods_need_fallback(
            &req.server_mods,
            req.server_mods_resolved
        ));
        let jars = vec![
            PathBuf::from("客户端.jar"),
            PathBuf::from("另一个客户端.jar"),
        ];
        assert!(select_build_mods(jars, &req.server_mods, req.server_mods_resolved).is_empty());
    }

    #[test]
    fn 明确和旧调用的非空名单都只复制指定文件() {
        for resolved in [true, false] {
            let mut json = 构建请求_json();
            json["server_mods_resolved"] = serde_json::json!(resolved);
            json["server_mods"] = serde_json::json!(["保留.JAR"]);
            let req: BuildRequest = serde_json::from_value(json).unwrap();
            assert!(!server_mods_need_fallback(
                &req.server_mods,
                req.server_mods_resolved
            ));
            let keep = PathBuf::from("目录/保留.jar");
            let jars = vec![keep.clone(), PathBuf::from("目录/客户端.jar")];
            assert_eq!(
                select_build_mods(jars, &req.server_mods, req.server_mods_resolved),
                [keep]
            );
        }
    }

    #[test]
    fn 显式未确认的空名单仍然兼容复制全部() {
        let mut json = 构建请求_json();
        json["server_mods_resolved"] = serde_json::json!(false);
        json["server_mods"] = serde_json::json!([]);
        let req: BuildRequest = serde_json::from_value(json).unwrap();
        assert!(server_mods_need_fallback(
            &req.server_mods,
            req.server_mods_resolved
        ));
        let jars = vec![PathBuf::from("模组.jar")];
        assert_eq!(
            select_build_mods(jars.clone(), &req.server_mods, req.server_mods_resolved),
            jars
        );
    }

    #[test]
    fn 明确空名单遇到旧模组时警告但不删除文件() {
        let dir = 临时目录("resolved_empty_previous");
        assert!(empty_selection_existing_mods_warning(&dir).is_none());
        let old = dir.join("上一轮.jar");
        std::fs::write(&old, "旧模组").unwrap();
        std::fs::write(dir.join(MODS_MANIFEST), "[\"上一轮.jar\"]").unwrap();
        let selected = select_build_mods(vec![PathBuf::from("客户端.jar")], &[], true);
        let warning = empty_selection_existing_mods_warning(&dir).unwrap();
        assert!(warning.contains("原样保留"));
        assert!(warning.contains("新的空目录"));
        let result = prune_stale_mods(&dir, &selected, &[]);
        assert_eq!(result.removed, 0, "不能借空名单清空旧目录");
        assert_eq!(std::fs::read_to_string(&old).unwrap(), "旧模组");
        assert_eq!(
            std::fs::read_to_string(dir.join(MODS_MANIFEST)).unwrap(),
            "[\"上一轮.jar\"]"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// 这是删除文件的功能，最重要的性质是「只删自己记录的、且这次不要的」。
    #[test]
    fn 清理只删上一轮记录过的残留() {
        let dir = 临时目录("prune");

        // 上一轮程序写了 a.jar 与 b.jar
        for name in ["a.jar", "b.jar"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        // 用户自己手工放进去的 c.jar —— 不在清单里，绝不能动
        std::fs::write(dir.join("c.jar"), b"x").unwrap();
        std::fs::write(
            dir.join(MODS_MANIFEST),
            serde_json::to_string(&vec!["a.jar", "b.jar"]).unwrap(),
        )
        .unwrap();

        // 这一轮只要 a.jar：b.jar 应当被清理，c.jar 必须保留
        let keep = vec![dir.join("a.jar")];
        let pruned = prune_stale_mods(&dir, &keep, &[]).removed;

        assert_eq!(pruned, 1, "应当只删掉 b.jar");
        assert!(dir.join("a.jar").is_file(), "这次还要的不能被删");
        assert!(!dir.join("b.jar").exists(), "上一轮残留应当被清理");
        assert!(
            dir.join("c.jar").is_file(),
            "用户手工放进去的 jar 绝不能被删——这是这个功能最要紧的边界"
        );

        // 清单应当更新成本次保留的内容
        let text = std::fs::read_to_string(dir.join(MODS_MANIFEST)).unwrap();
        let list: Vec<String> = serde_json::from_str(&text).unwrap();
        assert_eq!(list, vec!["a.jar".to_string()]);

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 首次构建（没有清单）时不能删任何东西。
    #[test]
    fn 没有清单时不做任何删除() {
        let dir = 临时目录("nomanifest");
        std::fs::write(dir.join("a.jar"), b"x").unwrap();
        std::fs::write(dir.join("b.jar"), b"x").unwrap();

        let pruned = prune_stale_mods(&dir, &[dir.join("a.jar")], &[]).removed;

        assert_eq!(pruned, 0, "没有清单就不知道该删什么，不能猜");
        assert!(dir.join("b.jar").is_file(), "不能动没记录过的文件");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 清单损坏时同样保守处理：不删，只重建。
    #[test]
    fn 清单损坏时不删除() {
        let dir = 临时目录("badmanifest");
        std::fs::write(dir.join("a.jar"), b"x").unwrap();
        std::fs::write(dir.join(MODS_MANIFEST), "{ 这不是 json").unwrap();

        let pruned = prune_stale_mods(&dir, &[], &[]).removed;

        assert_eq!(pruned, 0);
        assert!(dir.join("a.jar").is_file());

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 文件名大小写不影响判断（Windows 习惯）。
    #[test]
    fn 大小写不同的同名文件不算残留() {
        let dir = 临时目录("case");
        std::fs::write(dir.join("A.jar"), b"x").unwrap();
        std::fs::write(
            dir.join(MODS_MANIFEST),
            serde_json::to_string(&vec!["a.jar"]).unwrap(),
        )
        .unwrap();

        let pruned = prune_stale_mods(&dir, &[dir.join("A.jar")], &[]).removed;
        assert_eq!(pruned, 0, "同一文件换个大小写不该被当成残留");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 清单文件名不允许路径或非模组文件() {
        for name in [
            "",
            ".",
            "..",
            "../外部.jar",
            "..\\外部.jar",
            "/外部.jar",
            "C:\\外部.jar",
            "子目录/模组.jar",
            "子目录\\模组.jar",
            "a:数据.jar",
            "配置.json",
            "a\0.jar",
        ] {
            assert!(!managed_mod_name(name), "不应接受：{name:?}");
        }
        for name in ["中文模组.jar", "模组-1.0.JAR", ".隐藏.jar"] {
            assert!(managed_mod_name(name), "普通 jar 文件名应接受：{name}");
        }
    }

    #[test]
    fn 清单越界条目不能删除目录外文件() {
        let root = 临时目录("prune_traversal");
        let mods = root.join("mods");
        std::fs::create_dir(&mods).unwrap();
        let outside = root.join("外部.jar");
        std::fs::write(&outside, "原始文件").unwrap();
        std::fs::write(mods.join("old.jar"), "旧模组").unwrap();
        std::fs::write(mods.join("keep.jar"), "保留模组").unwrap();
        std::fs::write(mods.join("配置.json"), "用户配置").unwrap();
        let names = vec![
            "../外部.jar".to_string(),
            "..\\外部.jar".to_string(),
            outside.to_string_lossy().into_owned(),
            "配置.json".to_string(),
            "old.jar".to_string(),
            "keep.jar".to_string(),
        ];
        std::fs::write(
            mods.join(MODS_MANIFEST),
            serde_json::to_vec(&names).unwrap(),
        )
        .unwrap();

        let result = prune_stale_mods(&mods, &[mods.join("keep.jar")], &[]);

        assert_eq!(result.removed, 1, "只清理目录内的旧模组");
        assert_eq!(std::fs::read(&outside).unwrap(), "原始文件".as_bytes());
        assert!(mods.join("配置.json").is_file(), "非模组文件不能被清理");
        assert!(!mods.join("old.jar").exists());
        assert!(!result.warnings.is_empty(), "无效条目必须可见");
        let current: Vec<String> =
            serde_json::from_slice(&std::fs::read(mods.join(MODS_MANIFEST)).unwrap()).unwrap();
        assert_eq!(current, ["keep.jar"]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn 跳过的用户模组不领所有权而新复制的模组仍可清理() {
        let dir = 临时目录("prune_ownership");
        let user_mod = dir.join("用户自放.jar");
        let copied_mod = dir.join("程序复制.jar");
        std::fs::write(&user_mod, "用户文件").unwrap();
        std::fs::write(&copied_mod, "程序文件").unwrap();
        let keep = [user_mod.clone(), copied_mod.clone()];
        let result = prune_stale_mods(&dir, &keep, std::slice::from_ref(&copied_mod));
        assert_eq!(result.removed, 0);
        assert!(result.warnings.is_empty());
        let current: Vec<String> =
            serde_json::from_slice(&std::fs::read(dir.join(MODS_MANIFEST)).unwrap()).unwrap();
        assert_eq!(current, ["程序复制.jar"], "跳过的同名文件不属于程序");

        let next = prune_stale_mods(&dir, &[dir.join("下一轮.jar")], &[]);
        assert_eq!(next.removed, 1, "程序确实复制过的旧模组仍应清理");
        assert!(!copied_mod.exists());
        assert_eq!(std::fs::read(&user_mod).unwrap(), "用户文件".as_bytes());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn 目录和目录外的文件不能领为模组() {
        let root = 临时目录("prune_nonfile");
        let mods = root.join("mods");
        let fake = mods.join("目录.jar");
        std::fs::create_dir_all(&fake).unwrap();
        let outside = root.join("外部.jar");
        std::fs::write(&outside, "外部").unwrap();
        std::fs::write(mods.join(MODS_MANIFEST), "[\"目录.jar\"]").unwrap();
        let result = prune_stale_mods(
            &mods,
            std::slice::from_ref(&fake),
            &[fake.clone(), outside.clone()],
        );
        assert_eq!(result.removed, 0);
        let current: Vec<String> =
            serde_json::from_slice(&std::fs::read(mods.join(MODS_MANIFEST)).unwrap()).unwrap();
        assert!(current.is_empty());
        assert!(outside.is_file());
        assert!(mods.join("目录.jar").is_dir());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn 清单被目录占用时警告且不清理模组() {
        let dir = 临时目录("prune_manifest_dir");
        std::fs::create_dir(dir.join(MODS_MANIFEST)).unwrap();
        std::fs::write(dir.join("old.jar"), "旧模组").unwrap();
        let result = prune_stale_mods(&dir, &[dir.join("keep.jar")], &[]);
        assert_eq!(result.removed, 0);
        assert!(!result.warnings.is_empty());
        assert!(dir.join("old.jar").is_file());
        assert!(dir.join(MODS_MANIFEST).is_dir());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn 清理被占用的模组时警告并保留清单以便重试() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = 临时目录("prune_locked");
        let old = dir.join("old.jar");
        std::fs::write(&old, "旧模组").unwrap();
        std::fs::write(dir.join(MODS_MANIFEST), "[\"old.jar\"]").unwrap();
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&old)
            .unwrap();

        let result = prune_stale_mods(&dir, &[dir.join("keep.jar")], &[]);
        assert_eq!(result.removed, 0);
        assert!(!result.warnings.is_empty(), "占用失败必须告知用户");
        let current: Vec<String> =
            serde_json::from_slice(&std::fs::read(dir.join(MODS_MANIFEST)).unwrap()).unwrap();
        assert_eq!(current, ["old.jar"], "失败条目要保留，以便重试");
        drop(lock);
        assert_eq!(
            prune_stale_mods(&dir, &[dir.join("keep.jar")], &[]).removed,
            1
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn 符号链接不领所有权也不跟随链接清单() {
        let root = 临时目录("prune_symlink");
        let mods = root.join("mods");
        std::fs::create_dir(&mods).unwrap();
        let outside = root.join("外部.jar");
        std::fs::write(&outside, "外部").unwrap();
        let link = mods.join("链接.jar");
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        std::fs::write(mods.join(MODS_MANIFEST), "[\"链接.jar\"]").unwrap();
        let result = prune_stale_mods(
            &mods,
            std::slice::from_ref(&link),
            std::slice::from_ref(&link),
        );
        assert_eq!(result.removed, 0);
        assert_eq!(std::fs::read(mods.join(MODS_MANIFEST)).unwrap(), b"[]");
        std::fs::remove_file(mods.join(MODS_MANIFEST)).unwrap();
        let external_manifest = root.join("外部清单.json");
        std::fs::write(&external_manifest, "[\"外部.jar\"]".as_bytes()).unwrap();
        std::os::unix::fs::symlink(&external_manifest, mods.join(MODS_MANIFEST)).unwrap();
        let result = prune_stale_mods(&mods, &[mods.join("其他.jar")], &[]);
        assert_eq!(result.removed, 0);
        assert!(!result.warnings.is_empty());
        assert_eq!(
            std::fs::read(&external_manifest).unwrap(),
            "[\"外部.jar\"]".as_bytes()
        );
        assert!(outside.is_file());
        std::fs::remove_dir_all(root).unwrap();
    }

    /* ─────────── C：不支持的加载器必须阻断 ─────────── */

    #[test]
    fn fabric_forge_neoforge_允许构建() {
        for loader in [
            triage_core::Loader::Fabric,
            triage_core::Loader::Forge,
            triage_core::Loader::NeoForge,
        ] {
            assert!(
                check_loader_supported(loader).is_ok(),
                "{} 是支持的服务端加载器",
                loader.label()
            );
        }
    }

    #[test]
    fn quilt_被阻断且文案给出下一步() {
        let err = check_loader_supported(triage_core::Loader::Quilt).unwrap_err();
        assert_eq!(
            err, "本程序不支持 Quilt 服务端，只能复制模组，需要你自己安装 Quilt 服务端。",
            "文案要与文档第 11 节 P2 逐字一致，前端置灰提示写的是同一句"
        );
    }

    #[test]
    fn unknown_加载器被阻断且文案给出下一步() {
        let err = check_loader_supported(triage_core::Loader::Unknown).unwrap_err();
        assert_eq!(
            err,
            "没能识别出加载器，无法自动生成正确的服务端。请先确认这个整合包的加载器。"
        );
    }

    /* ─────────── B：Java 版本阻断与逃生舱 ─────────── */

    #[test]
    fn java_低于要求时阻断() {
        // 1.20.6 要 21，实际 17
        let got = judge_java_major("1.20.6", Some(21), Some(17), false);
        let JavaCheck::Blocked(msg) = got else {
            panic!("低版本必须阻断，实际是 {got:?}");
        };

        // 错误文案必须能照做：说清版本、给出装 Java 的路径、提供手动指定
        assert!(msg.contains("Minecraft 1.20.6 需要 Java 21"), "实际：{msg}");
        assert!(msg.contains("当前选择的是 Java 17"), "实际：{msg}");
        assert!(msg.contains("请重新选择 Java 21 或更高版本"), "实际：{msg}");
        assert!(msg.contains("64 位 JDK"), "缺少可执行的安装路径：{msg}");
        assert!(msg.contains("重新扫描"), "缺少可执行的下一步：{msg}");
        assert!(msg.contains("手动指定 java.exe"), "缺少逃生路径：{msg}");
    }

    #[test]
    fn java_版本恰好够用时不提示() {
        assert_eq!(
            judge_java_major("1.20.6", Some(21), Some(21), false),
            JavaCheck::Ok
        );
    }

    #[test]
    fn java_偏高时只警告不阻断() {
        let got = judge_java_major("1.20.1", Some(17), Some(21), false);
        let JavaCheck::Warn(msg) = got else {
            panic!("高版本应当只警告，实际是 {got:?}");
        };
        assert!(msg.contains("高于"), "实际：{msg}");
        assert!(msg.contains("Java 17"), "要提示该换成哪个版本：{msg}");
    }

    /// **逃生舱**：用户勾了「我确认要用这个 Java 继续」时不能阻断，
    /// 但风险提示必须原样留下——否则就成了静默放宽。
    #[test]
    fn 接受风险后低版本改为警告() {
        let got = judge_java_major("1.20.6", Some(21), Some(17), true);
        let JavaCheck::Warn(msg) = got else {
            panic!("勾选风险确认后应放行并给警告，实际是 {got:?}");
        };
        assert!(msg.contains("UnsupportedClassVersionError"), "实际：{msg}");
        assert!(msg.contains("你已确认要承担风险"), "实际：{msg}");
    }

    /// 取不到要求版本时**既不猜也不阻断**。
    #[test]
    fn 取不到要求版本时不阻断() {
        assert_eq!(
            judge_java_major("这是个奇怪版本号", None, Some(8), false),
            JavaCheck::Ok
        );
    }

    /// 读不出实际版本时同理：判断不了就交给启动验证去暴露。
    #[test]
    fn 读不出实际版本时不阻断() {
        assert_eq!(
            judge_java_major("1.20.6", Some(21), None, false),
            JavaCheck::Ok
        );
    }

    #[test]
    fn 游戏版本到_java_要求的换算符合硬事实() {
        // 这张表是 Minecraft 的硬事实，写错会让用户拿 17 开 1.20.6 的服
        for (game, want) in [
            ("1.16.5", 8),
            ("1.17.1", 16),
            ("1.18.2", 17),
            ("1.20.1", 17),
            ("1.20.4", 17),
            ("1.20.5", 21),
            ("1.20.6", 21),
            ("1.21", 21),
        ] {
            assert_eq!(
                crate::builder::required_java_for(game),
                Some(want),
                "Minecraft {game} 应当要 Java {want}"
            );
        }
    }

    /* ─────────── E：缓存 TTL 夹取 ─────────── */

    /// TTL 必须夹到 [1, 90] 天。
    ///
    /// 不夹的话，前端传 0 会让缓存立刻全过期（等于每次扫描都重新联网），
    /// 传 10000 天则让过时数据永远不被刷新。配置里 `cache_ttl_secs` 是 `u64`，
    /// 0 与极大值都不会报错，只会在很久以后表现为「怎么每次都慢」。
    #[test]
    fn 缓存_ttl_夹到合法区间() {
        let day = 24 * 3600;

        // 下界：0 天夹到 1 天
        assert_eq!(ttl_days_to_secs(0), day, "0 天要夹到 1 天");
        assert_eq!(ttl_days_to_secs(1), day);
        // 区间内原样
        assert_eq!(ttl_days_to_secs(7), 7 * day);
        assert_eq!(ttl_days_to_secs(30), 30 * day);
        assert_eq!(ttl_days_to_secs(90), 90 * day);
        // 上界：91 天夹到 90 天
        assert_eq!(ttl_days_to_secs(91), 90 * day, "91 天要夹到 90 天");
    }

    /// 极大天数不能溢出。
    ///
    /// 这是「先夹再乘」与「先乘再夹」的分水岭：先乘的话
    /// `u64::MAX * 86400` 在 debug 下 panic、release 下回绕成一个很小的数，
    /// 用户以为自己设了永久缓存，实际是「立刻全过期」。
    #[test]
    fn 极大天数不溢出() {
        let day = 24 * 3600;
        assert_eq!(
            ttl_days_to_secs(u64::MAX),
            90 * day,
            "先夹再乘，不能先乘——否则溢出"
        );
    }

    /// 缓存目录统计：不存在时是 (0,0)，不是错误。
    #[test]
    fn 空缓存目录统计为零() {
        let dir = 临时目录("cacheempty");
        assert_eq!(measure_dir(&dir), (0, 0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 不存在的缓存目录统计为零而不是报错() {
        let dir = std::env::temp_dir().join("modtriage_不存在的缓存目录_xyz");
        assert_eq!(measure_dir(&dir), (0, 0), "还没扫过就没有缓存，不是错误");
    }

    #[test]
    fn 缓存统计数与字节() {
        let dir = 临时目录("cachebytes");
        std::fs::write(dir.join("a.json"), vec![b'x'; 100]).unwrap();
        std::fs::write(dir.join("b.json"), vec![b'y'; 50]).unwrap();
        // 子目录不该被算进条目数（缓存目录是平铺的）
        std::fs::create_dir_all(dir.join("sub")).unwrap();

        let (bytes, count) = measure_dir(&dir);
        assert_eq!(count, 2, "只数文件，不数子目录");
        assert_eq!(bytes, 150);

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 清缓存只删文件、不删子目录、不碰别的目录。
    #[test]
    fn 清缓存只删文件不删子目录() {
        let dir = 临时目录("cacheclear");
        std::fs::write(dir.join("a.json"), b"x").unwrap();
        std::fs::write(dir.join("b.json"), b"y").unwrap();
        std::fs::create_dir_all(dir.join("sub")).unwrap();

        let removed = clear_dir_files(&dir).unwrap();
        assert_eq!(removed, 2);
        assert!(
            dir.join("sub").is_dir(),
            "子目录里有程序不认识的东西，保守起见不动它"
        );
        assert!(!dir.join("a.json").exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 清空不存在的缓存目录返回零() {
        let dir = std::env::temp_dir().join("modtriage_不存在的清缓存目录_xyz");
        assert_eq!(clear_dir_files(&dir).unwrap(), 0);
    }

    /* ─────────── E2：输出目录与客户端实例重叠必须被拒绝 ─────────── */

    /// 重叠的三种形态都要拒绝。
    ///
    /// 这条守的是项目第一条硬约束「只复制，不动原文件」：
    /// 重叠时服务端 `mods/` 就是客户端 `mods/`，第二次构建会按清单
    /// 删掉原整合包的 jar。
    #[test]
    fn 输出目录与客户端实例重叠时拒绝() {
        let client = PathBuf::from(r"D:\整合包\1.20.1-Forge");

        // ① 完全相同
        assert!(
            out_dir_overlaps_client(&client, &client).is_some(),
            "输出目录 = 客户端实例时必须拒绝"
        );

        // ② 输出目录在客户端实例内部（含最常见的 client/mods）
        assert!(
            out_dir_overlaps_client(&client.join("mods"), &client).is_some(),
            "输出目录在客户端实例内部时必须拒绝"
        );
        assert!(
            out_dir_overlaps_client(&client.join("服务端"), &client).is_some(),
            "输出目录在客户端实例内部时必须拒绝"
        );

        // ③ 输出目录是客户端实例的父级
        assert!(
            out_dir_overlaps_client(&PathBuf::from(r"D:\整合包"), &client).is_some(),
            "输出目录是客户端实例的父级时必须拒绝"
        );
    }

    /// 不重叠的必须放行——否则这个拦截会变成「什么都不让建」。
    #[test]
    fn 输出目录与客户端实例无关时放行() {
        let client = PathBuf::from(r"D:\整合包\1.20.1-Forge");

        for out in [
            r"D:\服务端\1.20.1-Forge",
            r"E:\build\out",
            r"D:\整合包B\1.20.1-Forge",
        ] {
            assert!(
                out_dir_overlaps_client(&PathBuf::from(out), &client).is_none(),
                "{out} 与客户端实例无关，不该被拒绝"
            );
        }
    }

    /// ⚠ 关键反例：`mods2` 不是 `mods` 的子目录。
    ///
    /// 如果判据写成字符串前缀比较，`D:\a\mods2` 会被误判成
    /// `D:\a\mods` 的子路径，于是把一批合法目录拒掉。
    /// `Path::starts_with` 按路径段比较，不会犯这个错。
    #[test]
    fn 名字相近但不同层级的目录不算重叠() {
        let client = PathBuf::from(r"D:\整合包\mods");
        assert!(
            out_dir_overlaps_client(&PathBuf::from(r"D:\整合包\mods2"), &client).is_none(),
            "mods2 与 mods 是兄弟目录，不是父子关系"
        );
        assert!(
            out_dir_overlaps_client(&PathBuf::from(r"D:\整合包\mods-old"), &client).is_none(),
            "mods-old 与 mods 是兄弟目录"
        );
    }

    /* ─────────── E3：prune_stale_mods 的空名单保护 ─────────── */

    /// 上一轮有清单、这一轮 `keep` 为空时**一个都不能删**。
    ///
    /// 这条对应真实事故：用户换了整合包但忘了重扫，`wanted` 非空而
    /// `selected` 为空，旧实现把上一轮全部 jar 删光，构建却返回成功。
    #[test]
    fn 空名单不清空上一轮的服务端模组() {
        let dir = std::env::temp_dir().join("modtriage_空名单保护_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // 造两个「上一轮写过」的 jar + 清单
        for n in ["a.jar", "b.jar"] {
            std::fs::write(dir.join(n), b"x").unwrap();
        }
        std::fs::write(
            dir.join(MODS_MANIFEST),
            serde_json::to_string(&vec!["a.jar", "b.jar"]).unwrap(),
        )
        .unwrap();

        // 这一轮什么都没保留
        let pruned = prune_stale_mods(&dir, &[], &[]).removed;

        assert_eq!(pruned, 0, "空名单不该删任何东西");
        assert!(dir.join("a.jar").is_file(), "a.jar 必须还在");
        assert!(dir.join("b.jar").is_file(), "b.jar 必须还在");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `keep` 非空时照常清理——这是常规路径，改判后旧 jar 必须被清掉。
    #[test]
    fn 名单非空时仍然清理残留() {
        let dir = std::env::temp_dir().join("modtriage_正常清理_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        for n in ["a.jar", "b.jar"] {
            std::fs::write(dir.join(n), b"x").unwrap();
        }
        std::fs::write(
            dir.join(MODS_MANIFEST),
            serde_json::to_string(&vec!["a.jar", "b.jar"]).unwrap(),
        )
        .unwrap();

        // 这一轮只要 a.jar → b.jar 应被清掉
        let pruned = prune_stale_mods(&dir, &[PathBuf::from("a.jar")], &[]).removed;

        assert_eq!(pruned, 1);
        assert!(dir.join("a.jar").is_file(), "保留的不能删");
        assert!(!dir.join("b.jar").exists(), "不再需要的应被清掉");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 用户手工放进 `mods/` 的 jar 永远不在清单里，因此永远不会被删。
    #[test]
    fn 清单外的文件不受影响() {
        let dir = std::env::temp_dir().join("modtriage_清单外保护_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        std::fs::write(dir.join("mine.jar"), b"x").unwrap();
        std::fs::write(dir.join("old.jar"), b"x").unwrap();
        std::fs::write(
            dir.join(MODS_MANIFEST),
            serde_json::to_string(&vec!["old.jar"]).unwrap(),
        )
        .unwrap();

        prune_stale_mods(&dir, &[PathBuf::from("new.jar")], &[]);

        assert!(dir.join("mine.jar").is_file(), "用户自己放的文件不能被删");
        assert!(!dir.join("old.jar").exists(), "清单里的残留应被清掉");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /* ─────────── F：规则渲染不 panic 且与默认表一致 ─────────── */

    /// 规则数量必须与 `RuleSet::default()` 一致。
    ///
    /// 这条守的是「前端不得硬编码这 10 条」这个约定：后端加一条规则，
    /// 这一页必须自动多一行。数量对不上就说明渲染过程中漏了某条。
    #[test]
    fn 规则视图条数与默认规则表一致() {
        let view = rule_set_view();
        let rules = RuleSet::default();
        assert_eq!(
            view.rows.len(),
            rules.rules.len(),
            "渲染出来的行数必须等于规则表条数"
        );
        assert_eq!(view.client_entrypoint_hints, rules.client_entrypoint_hints);
    }

    #[test]
    fn 规则序号从_1_开始且连续() {
        let view = rule_set_view();
        for (i, row) in view.rows.iter().enumerate() {
            assert_eq!(row.order, i + 1, "序号必须从 1 起连续递增");
        }
    }

    /// 每一条真实规则的条件都要渲染成**非空且不等于 id** 的中文短语。
    ///
    /// 「不等于 id」是关键：兜底分支返回 id 本身，那是给未知条件用的。
    /// 如果某条真实规则也渲染出了 id，说明 `render_condition` 漏了一个分支。
    #[test]
    fn 每条默认规则的条件都被渲染成中文短语() {
        let view = rule_set_view();
        for row in &view.rows {
            assert!(!row.condition.is_empty(), "规则 {} 的条件是空的", row.id);
            assert_ne!(
                row.condition, row.id,
                "规则 {} 落到了「显示 id」的兜底分支，说明 render_condition 漏了它的条件类型",
                row.id
            );
        }
    }

    /// 三条结论文案逐字对应三分类，不许出现第四类。
    #[test]
    fn 结论文案与三分类一致() {
        assert_eq!(verdict_label(SideRequirement::BothSides), "两端都需要");
        assert_eq!(verdict_label(SideRequirement::DisplayOnly), "仅客户端");
        assert_eq!(verdict_label(SideRequirement::Unresolved), "待确认");
    }

    /// 文档第 20.2.2 节给了这张表的期望内容，逐条核对。
    ///
    /// 用户看到的必须是这份映射，不是「差不多」。
    #[test]
    fn 关键规则的条件文案符合文档() {
        use triage_core::rules::{EntrypointShape, Trigger};

        assert_eq!(
            render_condition(&Trigger::FlagSet {
                field: "clientSideOnly".into()
            }),
            "元数据声明 clientSideOnly"
        );
        assert_eq!(
            render_condition(&Trigger::DependencySide {
                side: "CLIENT".into()
            }),
            "依赖块 side=CLIENT"
        );
        assert_eq!(
            render_condition(&Trigger::DependencySidesAll {
                side: "CLIENT".into()
            }),
            "全部平台依赖 side=CLIENT"
        );
        assert_eq!(
            render_condition(&Trigger::DisplayTestEquals {
                value: "IGNORE_SERVER_VERSION".into()
            }),
            "元数据声明 displayTest=IGNORE_SERVER_VERSION"
        );
        assert_eq!(
            render_condition(&Trigger::EnvironmentEquals {
                value: "client".into()
            }),
            "environment 声明 client"
        );
        assert_eq!(
            render_condition(&Trigger::EntrypointShape {
                shape: EntrypointShape::HasServerEntry
            }),
            "入口点含 server"
        );
        assert_eq!(
            render_condition(&Trigger::EntrypointShape {
                shape: EntrypointShape::HasMainEntry
            }),
            "只有 main 入口"
        );
        assert_eq!(
            render_condition(&Trigger::LoaderIs {
                loader: triage_core::Loader::Unknown
            }),
            "加载器识别为 未知"
        );
        assert_eq!(render_condition(&Trigger::Always), "以上都不匹配");
    }

    /// **兜底不 panic**：未知条件必须显示成一句话，而不是让规则页打不开。
    ///
    /// 这条不是理论问题：`when` 来自 config.json，用户可以手改。
    /// 手改之后最需要看规则页，而渲染函数若 panic，页面直接白屏。
    #[test]
    fn 未知条件走兜底不_panic() {
        use triage_core::rules::{EntrypointShape, Trigger};

        // 穷举所有 EntrypointShape 变体，确保每个都有文案而不是 panic
        for shape in [
            EntrypointShape::ClientOnly,
            EntrypointShape::HasServerEntry,
            EntrypointShape::HasMainEntry,
            EntrypointShape::Ambiguous,
            EntrypointShape::Absent,
        ] {
            let text = render_condition(&Trigger::EntrypointShape { shape });
            assert!(!text.is_empty(), "{shape:?} 渲染出空串");
        }

        // 所有 Loader 变体
        for loader in [
            triage_core::Loader::Fabric,
            triage_core::Loader::Quilt,
            triage_core::Loader::Forge,
            triage_core::Loader::NeoForge,
            triage_core::Loader::Unknown,
        ] {
            let text = render_condition(&Trigger::LoaderIs { loader });
            assert!(
                text.starts_with("加载器识别为"),
                "{loader:?} 文案异常：{text}"
            );
        }

        // 任意字段名（含空串、含特殊字符）都不能炸
        for field in ["", "非常奇怪的字段名", "a\"b"] {
            let text = render_condition(&Trigger::FlagSet {
                field: field.into(),
            });
            assert!(text.contains(field), "字段名应原样出现在文案里");
        }
    }
}
