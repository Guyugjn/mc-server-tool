//! 扫描入口与结果持久化。

use super::{RUN_SEQ, app::known_source_ids};
use crate::{
    AppState,
    output::{AutomaticOutput, OutputReport},
    scan_files,
    scanner::ScanRequest,
    store::{EffectiveSavedResult, PartialBaseline, SavedResult},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::future::Future;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use triage_config::BUILTIN_CLIENT_LIST_SOURCE_ID;

#[derive(Default)]
pub(crate) struct ScanCancellation(AtomicU8);

impl ScanCancellation {
    const ACTIVE: u8 = 0;
    const CANCELLED: u8 = 1;
    const COMMITTED: u8 = 2;

    fn reset(&self) {
        self.0.store(Self::ACTIVE, Ordering::SeqCst);
    }

    fn cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst) == Self::CANCELLED
    }

    fn request(&self) -> bool {
        self.transition(Self::CANCELLED)
    }

    fn commit(&self) -> bool {
        self.transition(Self::COMMITTED)
    }

    fn transition(&self, next: u8) -> bool {
        self.0
            .compare_exchange(Self::ACTIVE, next, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }
}

/// 只记录实际启动的扫描；构建递增公共序号不会使本轮确认失效。
static LAST_STARTED_SCAN: AtomicU64 = AtomicU64::new(0);

pub(super) fn current_scan_run_id() -> u64 {
    LAST_STARTED_SCAN.load(Ordering::SeqCst)
}
use tauri::{AppHandle, Emitter, Manager, State};
use triage_core::{ScanStage, ScanSummary, SideRequirement};

/* ───────────────────────── 扫描 ───────────────────────── */

#[derive(Deserialize)]
pub struct ScanParams {
    pub directory: String,
    #[serde(default)]
    pub source_ids: Option<Vec<String>>,
    /// 旧调用可借此排除名单，不能绕过设置启用它。
    #[serde(default, alias = "useClientList")]
    pub use_client_list: Option<bool>,
    #[serde(default)]
    pub recheck: Option<bool>,
    /// 只重扫上次结果里仍待确认的那些 jar。
    ///
    /// 筛选由后端从同目录完整历史推导。目录或完整基线不匹配时要求显式完整分类。
    #[serde(default)]
    pub only_unresolved: bool,
    /// 仅独立分类完整扫描开启本轮自动复制。
    #[serde(default)]
    pub auto_output: bool,
}

/// 扫描结果。
#[derive(Serialize)]
pub struct ScanResult {
    pub run_id: u64,
    pub profiles: Vec<triage_core::ModProfile>,
    /// 本轮实际读取的文件数，不包括局部重扫后合并回来的旧档案。
    pub processed: usize,
    pub summary: ScanSummary,
    pub cancelled: bool,
    /// 实际是否只扫描指定子集，前端据此决定合并或完整替换。
    pub partial: bool,
    pub finished_at: String,
    pub directory: String,
    /// 扫描结论可用，但结果保存等后续步骤未完成。
    pub warnings: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_report: Option<OutputReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_directory: Option<String>,
}

/// 进度事件载荷。
#[derive(Serialize, Clone)]
pub struct ProgressPayload {
    pub run_id: u64,
    pub stage: ScanStage,
}

/// 批量结果事件中的单条档案。
#[derive(Serialize, Clone)]
pub struct ScanRow {
    pub run_id: u64,
    pub index: usize,
    pub total: usize,
    pub profile: triage_core::ModProfile,
}

const SCAN_ROWS_LIMIT: usize = 32;
const SCAN_ROWS_INTERVAL: Duration = Duration::from_millis(50);

/// 只有扫描编排 future 调用 `push`：本地阻塞池与联网 worker 返回结果，不执行回调。
/// 同一 future 的 `drive` 与阶段回调负责 `flush`，因此解锁后同步发出的批次不会互相越过。
struct LiveScanRows {
    run_id: u64,
    pending: Mutex<BTreeMap<usize, ScanRow>>,
    emit: Box<dyn Fn(Vec<ScanRow>) + Send + Sync>,
}

impl LiveScanRows {
    fn new(run_id: u64, emit: impl Fn(Vec<ScanRow>) + Send + Sync + 'static) -> Self {
        Self {
            run_id,
            pending: Mutex::default(),
            emit: Box::new(emit),
        }
    }

    fn push(&self, index: usize, total: usize, profile: triage_core::ModProfile) {
        let Ok(mut pending) = self.pending.lock() else {
            return;
        };
        pending.insert(
            index,
            ScanRow {
                run_id: self.run_id,
                index,
                total,
                profile,
            },
        );
        if pending.len() >= SCAN_ROWS_LIMIT {
            let batch = std::mem::take(&mut *pending);
            drop(pending);
            self.publish(batch);
        }
    }

    fn flush(&self) {
        let Ok(mut pending) = self.pending.lock() else {
            return;
        };
        let batch = std::mem::take(&mut *pending);
        drop(pending);
        self.publish(batch);
    }

    fn publish(&self, batch: BTreeMap<usize, ScanRow>) {
        if !batch.is_empty() {
            (self.emit)(batch.into_values().collect());
        }
    }

    /// 扫描回调和定时刷批都随本命令同步轮询，不另起任务，返回或丢弃命令后不会迟发。
    async fn drive<T>(&self, scan: impl Future<Output = T>) -> T {
        let mut scan = std::pin::pin!(scan);
        let mut timer = tokio::time::interval_at(
            tokio::time::Instant::now() + SCAN_ROWS_INTERVAL,
            SCAN_ROWS_INTERVAL,
        );
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                biased;
                _ = timer.tick() => self.flush(),
                outcome = &mut scan => {
                    self.flush();
                    return outcome;
                }
            }
        }
    }
}

/// 启动扫描。
///
/// 这是唯一耗时较长的命令。用 `async` 让 Tauri 把它放到自己的运行时里，
/// 不阻塞 UI 线程；前端监听 `scan-progress` 与批量结果 `scan-rows`。
pub(super) fn scan_task_concurrency(
    config: &triage_config::Config,
    source_ids: &[String],
) -> usize {
    source_ids
        .iter()
        .map(|id| {
            config.sources.iter().find(|s| &s.id == id).map_or_else(
                || triage_config::default_source_concurrency(id),
                triage_config::SourceConfig::effective_concurrency,
            )
        })
        .max()
        .unwrap_or(1)
        .max(config.effective_concurrency())
        .clamp(1, 12)
}

fn acquire_scan_config(
    flag: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    read_config: impl FnOnce() -> triage_config::Config,
) -> Option<(crate::ScanRunningGuard, triage_config::Config)> {
    let guard = crate::ScanRunningGuard::try_acquire(flag)?;
    Some((guard, read_config()))
}

fn scan_source_ids(
    state: &AppState,
    config: &triage_config::Config,
    explicit: Option<Vec<String>>,
) -> Result<Vec<String>, String> {
    state.ensure_config_ready()?;
    let enabled = config.enabled_sources();
    let Some(requested) = explicit else {
        return Ok(enabled);
    };
    let mut seen = std::collections::HashSet::new();
    Ok(requested
        .into_iter()
        .filter(|id| {
            if !enabled.contains(id) {
                tracing::warn!(source = %id, "显式来源未启用，不参与分类");
                return false;
            }
            seen.insert(id.clone())
        })
        .collect())
}

/// `selected` 已与启用来源取交集；未选用时连本机凭据文件都不打开。
async fn selected_scan_key(
    directory: &std::path::Path,
    selected: &[String],
) -> Result<Option<String>, String> {
    if !selected.iter().any(|id| id == "curseforge") {
        return Ok(None);
    }
    let directory = directory.to_path_buf();
    tokio::task::spawn_blocking(move || crate::credentials::load_scan_key(&directory))
        .await
        .map_err(|_| "读取本机凭据状态未完成。".to_owned())?
}

fn client_list_selected(
    config: &triage_config::Config,
    sources: &[String],
    legacy: Option<bool>,
) -> bool {
    config.client_list_enabled()
        && legacy.unwrap_or_else(|| sources.iter().any(|id| id == BUILTIN_CLIENT_LIST_SOURCE_ID))
}

#[tauri::command]
pub async fn start_scan(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    params: ScanParams,
) -> Result<ScanResult, String> {
    state.ensure_config_ready()?;
    let run_id = RUN_SEQ.fetch_add(1, Ordering::SeqCst) + 1;

    let (scan_running, config) = acquire_scan_config(state.scan_running(), || state.config())
        .ok_or("上一次扫描还没有结束，请等待完成或取消后重试。")?;
    LAST_STARTED_SCAN.store(run_id, Ordering::SeqCst);
    state.scan_cancel().reset();
    // 先告知本轮已就绪，使前端能在目录身份哈希期间发出取消。
    let _ = app.emit(
        "scan-progress",
        ProgressPayload {
            run_id,
            stage: ScanStage::Preparing,
        },
    );

    let source_ids = scan_source_ids(&state, &config, params.source_ids)?;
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
    let client_list_enabled = client_list_selected(&config, &valid, params.use_client_list);
    let source_ids: Vec<_> = valid
        .into_iter()
        .filter(|id| id != BUILTIN_CLIENT_LIST_SOURCE_ID)
        .collect();
    let offline = source_ids.is_empty();

    let overrides = config.overrides.clone();

    // ── 局部重扫：只扫上次结果里仍待确认的那些 ──
    //
    // 筛什么由后端决定，前端只传 `only_unresolved`。「上次结果 + 目录一致性」
    // 这套判断已经存在于 `start_build`，这里复用同一套思路：
    // 拿整合包 A 的待确认名单去筛整合包 B 的 mods，只会筛出 0 个 jar，
    // 然后静默生成一份「扫了 0 个」的结果。
    let baseline = if params.only_unresolved {
        let baseline = state
            .store()
            .capture_partial_baseline(&config.overrides)
            .map_err(partial_retry)?
            .ok_or("没有可用的上次分类，请重新完整分类。")?;
        let want = PathBuf::from(&params.directory);
        let saved_dir = PathBuf::from(&baseline.result.directory);
        if saved_dir != want {
            return Err("上次分类与当前目录不一致，请重新完整分类。".into());
        }
        Some(baseline)
    } else {
        None
    };
    let only_files = baseline.as_ref().map(|baseline| {
        baseline
            .result
            .profiles
            .iter()
            .filter(|profile| needs_pending_scan(profile, &config.overrides))
            .map(|profile| profile.file_name.clone())
            .collect::<Vec<_>>()
    });

    let (client_list, client_list_warning) = if client_list_enabled {
        let mut effective = crate::clientlist::ClientModList::load_effective(state.data_dir());
        effective.list.enabled = true;
        (Some(effective.list), effective.warning)
    } else {
        (None, None)
    };

    let partial = baseline.is_some();
    let identity_targets = only_files.clone();
    let task_concurrency = scan_task_concurrency(&config, &source_ids);

    let request = ScanRequest {
        directory: PathBuf::from(&params.directory),
        source_ids,
        scan_mode: config.scan_mode,
        rules: config.rules.clone(),
        client_list,
        recheck,
        only_files,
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
    // 从 AppState 读取当前 TTL 视图，连接池、限流器及缓存状态始终共享。
    //
    // 取不到时如实返回错误，不能 expect：release 是 panic = "abort"，
    // 一旦触发就是进程直接消失、没有任何提示。
    let http = state.http()?;
    for id in &request.source_ids {
        let concurrency = config.sources.iter().find(|s| &s.id == id).map_or_else(
            || triage_config::default_source_concurrency(id),
            triage_config::SourceConfig::effective_concurrency,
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

    let app_row = app.clone();
    let live_rows = Arc::new(LiveScanRows::new(run_id, move |batch| {
        let _ = app_row.emit("scan-rows", batch);
    }));
    let app_progress = app.clone();
    let rows_before_progress = Arc::clone(&live_rows);
    let progress: crate::scanner::ProgressFn = Arc::new(move |stage: ScanStage| {
        if matches!(stage, ScanStage::Finished { .. }) {
            rows_before_progress.flush();
        }
        let _ = app_progress.emit("scan-progress", ProgressPayload { run_id, stage });
    });
    let rows_from_scan = Arc::clone(&live_rows);
    let on_row: crate::scanner::RowFn =
        Arc::new(move |index, total, profile| rows_from_scan.push(index, total, profile));

    let cancel_flag = std::sync::Arc::clone(state.scan_cancel());
    let cancel: crate::scanner::CancelFn = std::sync::Arc::new(move || cancel_flag.cancelled());

    // ── 分类过程日志 ──
    //
    // 每轮扫描清空重来：这份日志回答的是「这一轮为什么这么判」，
    // 混入上一轮的内容会让用户对着一份跨越两次扫描的记录排查。
    //
    // 日志通过 Tauri 事件实时推给界面，同时留在 AppState 里供导出。
    // 事件推送失败（窗口已关）不影响扫描，故忽略返回值。
    state.classify_log().reset(run_id);
    let log_sink = state.classify_log().clone();
    let app_log = app.clone();
    let on_log: crate::scanner::LogFn =
        std::sync::Arc::new(move |level, category, mod_id, file_name, source, message| {
            // push 返回的就是落库的那一条，直接推出去，
            // 保证界面看到的与导出文件里的逐字一致。
            if let Some(entry) =
                log_sink.push(run_id, level, category, mod_id, file_name, source, message)
            {
                let _ = app_log.emit("classify-log", entry);
            }
        });

    let snapshot_dir = request.directory.clone();
    let before_dir = snapshot_dir.clone();
    let digest_context = triage_sources::ProbeContext::new(&http, cancel.clone());
    let digest_context = match selected_scan_key(state.data_dir(), &request.source_ids).await {
        Ok(Some(key)) => digest_context.with_curseforge_key(key),
        Ok(None) => digest_context,
        Err(_) => {
            on_log(
                crate::classify_log::LogLevel::Warn,
                crate::classify_log::LogCategory::Scan,
                "",
                "",
                "curseforge",
                "本轮未能读取扫描授权，已跳过 CurseForge 官方文件指纹查询。可在设置中检查本机凭据。".into(),
            );
            digest_context
        }
    };
    let before_context = digest_context.clone();
    let include_sha512 = request.source_ids.iter().any(|id| id == "modrinth");
    let before_targets = identity_targets.clone();
    let expected_names = baseline.as_ref().map(baseline_file_names).transpose()?;
    let before_names = expected_names.clone();
    if offline {
        on_log(
            crate::classify_log::LogLevel::Info,
            crate::classify_log::LogCategory::Scan,
            "",
            "",
            "",
            "本轮未使用网络来源，只按本地证据分类。".into(),
        );
    }
    if let Some(warning) = &client_list_warning {
        on_log(
            crate::classify_log::LogLevel::Warn,
            crate::classify_log::LogCategory::Scan,
            "",
            "",
            "",
            warning.clone(),
        );
    }
    let before = tokio::task::spawn_blocking(move || {
        if let Some(targets) = before_targets.as_deref() {
            check_partial_names(&before_dir, before_names.as_ref())?;
            scan_files::target_jar_snapshot(&before_dir, targets, |path| {
                crate::scanner::snapshot_context_digest(path, &before_context, include_sha512)
            })
        } else {
            crate::scanner::jar_snapshot_with_context(&before_dir, &before_context, include_sha512)
        }
    })
    .await
    .map_err(|e| format!("扫描身份检查失败：{e}"))
    .and_then(|snapshot| snapshot);
    if let (Some(baseline), Some(targets)) = (&baseline, &identity_targets)
        && !cancel()
    {
        let expected = target_identity(baseline, targets)?;
        if before.as_ref().map_err(partial_retry)? != &expected {
            return Err("待确认模组内容已变化，请重新完整分类。".into());
        }
    }
    let mut memory_warning = None;
    let memory = if let Ok(before) = &before
        && !cancel()
    {
        let scope = crate::scanner::decision_memory::scope(&request);
        let dir = state.cache_dir();
        let hashes = before.clone();
        let ttl = config.cache_ttl_secs;
        match tokio::task::spawn_blocking(move || {
            crate::scanner::decision_memory::Session::open(&dir, scope?, &hashes, ttl)
        })
        .await
        .map_err(std::io::Error::other)
        .and_then(|result| result)
        {
            Ok(session) => Some(std::sync::Arc::new(session)),
            Err(error) => {
                memory_warning = Some(format!(
                    "本地判定记忆不可用，已重新读取模组：{error}。可在设置中清空查询缓存。"
                ));
                None
            }
        }
    } else {
        None
    };
    let scanner = crate::scanner::Scanner::new((*http).clone())
        .with_digest_context(digest_context)
        .with_decision_memory(memory.clone());
    let outcome = live_rows
        .drive(scanner.run(request, progress.clone(), on_row, cancel.clone(), on_log))
        .await
        .map_err(|e| e.to_string())?;
    if !outcome.cancelled && !cancel() {
        progress(ScanStage::Finalizing {
            total: outcome.profiles.len(),
        });
    }

    let mut identity_warning = None;
    let mut identity = if outcome.cancelled || cancel() {
        None
    } else if let Ok(before) = before {
        let after_cancel = cancel.clone();
        let after = tokio::task::spawn_blocking(move || {
            let Some(targets) = identity_targets.as_deref() else {
                return scan_files::jar_snapshot(&snapshot_dir, after_cancel.as_ref());
            };
            let targets = scan_files::target_jar_snapshot(&snapshot_dir, targets, |path| {
                let size = std::fs::symlink_metadata(path)
                    .map_err(|error| error.to_string())?
                    .len();
                scan_files::checked_file_digest(path, size, after_cancel.as_ref())
            })?;
            check_partial_names(&snapshot_dir, expected_names.as_ref())?;
            Ok(targets)
        })
        .await
        .map_err(|e| format!("扫描身份检查失败：{e}"))
        .and_then(|snapshot| snapshot);
        match after {
            Ok(after) if before == after => Some(after),
            Ok(_) => {
                identity_warning =
                    Some("扫描期间模组文件发生变化，请重新完整分类后再生成。".to_owned());
                None
            }
            Err(e) => {
                if !cancel() {
                    identity_warning =
                        Some(format!("无法校验模组身份：{e}。请重新完整分类后再生成。"));
                }
                None
            }
        }
    } else {
        if !cancel() {
            identity_warning =
                Some("无法校验扫描前的模组身份，请重新完整分类后再生成。".to_owned());
        }
        None
    };

    if !outcome.cancelled && !cancel() {
        if let Some(observed) = &identity
            && (observed.len() != outcome.automatic_profiles.len()
                || outcome.automatic_profiles.iter().any(|profile| {
                    !observed.get(&profile.file_name).is_some_and(|digest| {
                        Some(digest.as_str()) == profile.file_sha256.as_deref()
                    })
                }))
        {
            identity = None;
            identity_warning = Some("分类档案无法与本轮内容摘要对应，请重新完整分类。".into());
        }
        if partial && identity.is_none() {
            return Err(partial_retry(
                identity_warning
                    .take()
                    .as_deref()
                    .unwrap_or("缺少局部模组摘要"),
            ));
        }
    }
    let finished_at = triage_config::now_iso8601();
    let directory = params.directory.clone();

    let result = ScanResult {
        run_id,
        processed: outcome.profiles.len(),
        profiles: outcome.profiles,
        summary: outcome.summary,
        cancelled: false,
        partial,
        finished_at: finished_at.clone(),
        directory: directory.clone(),
        warnings: identity_warning
            .into_iter()
            .chain(client_list_warning)
            .chain(memory_warning)
            .chain(outcome.warnings)
            .collect(),
        output_report: None,
        output_error: None,
        output_directory: None,
    };

    let memory = memory.filter(|_| identity.is_some() && !outcome.fresh_local_facts.is_empty());
    let (mut result, automatic_snapshot, output_at, scan_running) =
        tokio::task::spawn_blocking(move || {
            let state = app.state::<AppState>();
            let mut result = result;
            // 改判使用时间仍在确认取消/提交前批量记录，取消也保留实际命中记录。
            if let Err(error) = record_override_usage(&state, &result.profiles) {
                tracing::warn!(%error, "改判最近使用时刻保存失败");
                result
                    .warnings
                    .push(format!("本轮命中改判的最近使用时间未能保存：{error}"));
            }
            let (cancelled, output_at) = finish_scan(
                state.scan_cancel(),
                outcome.cancelled,
                params.auto_output,
                partial,
                result.processed,
            );
            result.cancelled = cancelled;
            // 已取消的行仅用于当前界面，不得覆盖上一次有效结果。
            let automatic_snapshot = if cancelled {
                tracing::info!("扫描被取消，本次结果不写入上次结果文件");
                None
            } else {
                let saved = SavedResult {
                    run_id,
                    profiles: result.profiles.clone(),
                    summary: result.summary.clone(),
                    cancelled: false,
                    finished_at,
                    directory: result.directory.clone(),
                    jar_digests: identity,
                };
                if let Some(baseline) = baseline {
                    let merged = state
                        .store()
                        .commit_partial(
                            baseline,
                            saved,
                            outcome.automatic_profiles,
                            &config.overrides,
                        )
                        .map_err(partial_retry)?;
                    result.summary = merged.summary;
                    result.profiles = merged.profiles;
                    None
                } else {
                    let automatic_snapshot = output_at.is_some().then(|| saved.clone());
                    if let Err(error) = state.store().save_scan(saved, outcome.automatic_profiles) {
                        record_scan_save_failure(&mut result, &error);
                    }
                    automatic_snapshot
                }
            };

            if !cancelled
                && let Some(memory) = memory
                && !cancel()
                && let Err(error) = memory.commit(&state.cache_dir(), outcome.fresh_local_facts)
            {
                result
                    .warnings
                    .push(format!("本轮分类已完成，但本地判定记忆未更新：{error}"));
            }

            record_last_mods_dir(&state, &directory, &mut result.warnings);
            // 阻塞任务始终持有整轮守卫；成功后交还给副本阶段继续持有。
            Ok::<_, String>((result, automatic_snapshot, output_at, scan_running))
        })
        .await
        .map_err(|error| format!("保存分类结果的后台任务未完成：{error}"))??;

    if let (Some(snapshot), Some(output_at)) = (automatic_snapshot, output_at) {
        let data = state.data_dir().to_path_buf();
        progress(ScanStage::CopyingOutput);
        let output = tokio::task::spawn_blocking(move || {
            let _scan_running = scan_running;
            crate::output::copy_automatically(
                &data,
                super::output::copy_snapshot(&snapshot),
                current_scan_run_id(),
                output_at,
            )
        })
        .await
        .map_err(|error| format!("副本任务异常结束：{error}"))
        .and_then(|output| output);
        record_automatic_output(&mut result, output);
    }

    Ok(result)
}

fn finish_scan(
    cancellation: &ScanCancellation,
    scanner_cancelled: bool,
    requested: bool,
    partial: bool,
    processed: usize,
) -> (bool, Option<std::time::SystemTime>) {
    if scanner_cancelled || cancellation.cancelled() {
        // 扫描已经终止：无论原因是外部取消还是扫描器自身中止，
        // 都不能再让迟到的取消请求关闭共享在途信号量。
        cancellation.commit();
        return (true, None);
    }
    if !requested || partial || processed == 0 {
        // 即使本轮不创建自动副本，扫描已经正常结束，也必须封口，
        // 否则迟到的取消请求会关闭共享在途信号量。
        cancellation.commit();
        return (false, None);
    }
    // 取消请求与完整分类的提交只允许一个成功；防止已取消的分类创建输出目录。
    if cancellation.commit() {
        (false, Some(std::time::SystemTime::now()))
    } else {
        (true, None)
    }
}

fn record_automatic_output(result: &mut ScanResult, output: Result<AutomaticOutput, String>) {
    match output {
        Ok(output) => {
            let report = output.report;
            if !report.failed.is_empty() || !report.skipped.is_empty() {
                result.output_error = Some(format!(
                    "已复制 {} 件，跳过 {} 件，失败 {} 件。",
                    report.copied.len(),
                    report.skipped.len(),
                    report.failed.len()
                ));
            }
            match output.directory {
                Ok(path) => result.output_directory = Some(path),
                Err(error) => {
                    let message = result.output_error.get_or_insert_with(String::new);
                    use std::fmt::Write as _;
                    let _ = write!(message, "无法确认副本目录：{error}");
                }
            }
            result.output_report = Some(report);
        }
        Err(error) => result.output_error = Some(error),
    }
}

/// 保存失败不丢弃已完成的分类，但必须让用户知道结果只在本次会话可用。
pub(super) fn record_scan_save_failure(result: &mut ScanResult, error: &impl std::fmt::Display) {
    tracing::warn!(%error, "扫描结果保存失败");
    result.warnings.push(format!(
        "扫描已完成，但结果保存失败：{error}。本次结果仅在当前窗口中可用，关闭前请导出报告；下次启动可能仍显示旧结果。"
    ));
}

fn partial_retry(error: impl std::fmt::Display) -> String {
    format!("未保存本次局部分类：{error}。请重新完整分类。")
}

fn check_partial_names(
    dir: &std::path::Path,
    expected: Option<&std::collections::BTreeSet<String>>,
) -> Result<(), String> {
    if expected != Some(&scan_files::jar_file_names(dir)?) {
        return Err("模组目录新增或移除了 JAR 文件".into());
    }
    Ok(())
}

fn baseline_file_names(
    baseline: &PartialBaseline,
) -> Result<std::collections::BTreeSet<String>, String> {
    let Some(expected) = &baseline.result.jar_digests else {
        return Err("上次分类缺少完整模组摘要，请重新完整分类。".into());
    };
    let mut names = std::collections::BTreeSet::new();
    if expected.len() != baseline.result.profiles.len()
        || baseline.result.profiles.iter().any(|profile| {
            !names.insert(profile.file_name.clone())
                || expected
                    .get(&profile.file_name)
                    .is_none_or(|digest| Some(digest.as_str()) != profile.file_sha256.as_deref())
        })
    {
        return Err("上次分类档案与完整摘要无法对应，请重新完整分类。".into());
    }
    Ok(names)
}

fn target_identity(
    baseline: &PartialBaseline,
    targets: &[String],
) -> Result<BTreeMap<String, String>, String> {
    let Some(expected) = &baseline.result.jar_digests else {
        return Err("上次分类缺少完整模组摘要，请重新完整分类。".into());
    };
    targets
        .iter()
        .map(|name| {
            expected
                .get(name)
                .map(|digest| (name.clone(), digest.clone()))
                .ok_or_else(|| "上次分类缺少目标模组的摘要，请重新完整分类。".into())
        })
        .collect()
}

/// 当前已撤销的人工快照没有可信自动结论，同样需要重新查询。
fn needs_pending_scan(
    profile: &triage_core::ModProfile,
    overrides: &triage_config::OverrideTable,
) -> bool {
    profile.verdict.requirement == SideRequirement::Unresolved
        || (overrides
            .resolve(
                &profile.mod_id,
                &profile.version,
                profile.loader,
                profile.file_sha256.as_deref(),
            )
            .is_none()
            && (profile.overridden
                || profile
                    .verdict
                    .supporting
                    .iter()
                    .chain(&profile.verdict.dissenting)
                    .chain(&profile.verdict.inconclusive)
                    .any(|evidence| evidence.provider == "manual")))
}

/// 把本轮真正命中的改判记录的 `last_used_at` 更新为现在。
///
/// 「命中」的定义是：某个模组的 `mod_id` 在覆写表里，且它的结论确实来自改判
/// （`overridden == true`）。只更新有变化的条目，**一次 `mutate_config` 写完**。
pub(super) fn record_override_usage(
    state: &AppState,
    profiles: &[triage_core::ModProfile],
) -> Result<(), String> {
    let config = state.config();
    let keys: std::collections::HashSet<String> = profiles
        .iter()
        .filter(|p| p.overridden && !p.mod_id.is_empty())
        .filter_map(|p| {
            config
                .overrides
                .resolve(&p.mod_id, &p.version, p.loader, p.file_sha256.as_deref())
        })
        .map(triage_config::OverrideEntry::record_key)
        .collect();
    let used: std::collections::HashSet<&str> = keys.iter().map(String::as_str).collect();

    if used.is_empty() {
        return Ok(());
    }

    let now = triage_config::now_iso8601();
    let touched = std::sync::atomic::AtomicUsize::new(0);

    state.try_mutate_config(|c| {
        c.overrides.touch_records(&used, &now, &touched);
    })?;

    tracing::info!(
        count = touched.load(Ordering::SeqCst),
        "已更新命中改判的最近使用时刻"
    );
    Ok(())
}

fn record_last_mods_dir(state: &AppState, directory: &str, warnings: &mut Vec<String>) {
    if let Err(error) = state.try_mutate_config(|config| {
        config.paths.last_mods_dir = Some(directory.to_owned());
    }) {
        tracing::warn!(%error, "上次分类目录保存失败");
        warnings.push(format!("本轮分类已完成，但上次分类目录未能记住：{error}"));
    }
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
/// 拿不到客户端时只设标志。完整分类结论已提交自动复制后不再接受扫描取消。
#[tauri::command]
pub fn cancel_scan(state: State<'_, AppState>) -> bool {
    cancel_scan_state(&state)
}

fn cancel_scan_state(state: &AppState) -> bool {
    if !state.scan_running().load(Ordering::SeqCst) {
        return false;
    }
    if !state.scan_cancel().request() {
        return false;
    }
    if let Ok(http) = state.http() {
        http.inflight().close();
    }
    true
}

#[tauri::command]
pub async fn load_last_result(app: AppHandle) -> Result<Option<EffectiveSavedResult>, String> {
    tokio::task::spawn_blocking(move || {
        let state = app.state::<AppState>();
        state.store().load_effective_view(&state.config().overrides)
    })
    .await
    .map_err(|error| format!("恢复历史任务未完成：{error}。可重新完整分类。"))?
    .map_err(|error| format!("无法读取上次分类：{error}。可重新完整分类。"))
}

#[tauri::command]
pub fn clear_last_result(state: State<'_, AppState>) -> Result<(), String> {
    let _scan_guard = crate::ScanRunningGuard::try_acquire(state.scan_running())
        .ok_or("正在分类、复制或生成，请等待完成后再清除分类记录。")?;
    state.store().clear_result().map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use triage_core::{Confidence, Evidence, Loader, ModProfile, Verdict};

    fn 快照档案(requirement: SideRequirement, overridden: bool, manual: bool) -> ModProfile {
        ModProfile {
            id: "snapshot".into(),
            file_name: "模组.jar".into(),
            file_path: "D:/mods/模组.jar".into(),
            file_size: 1,
            loader: Loader::Fabric,
            metadata_origin: Some("fabric.mod.json".into()),
            descriptor_read: true,
            warnings: vec![],
            mod_id: "sample".into(),
            display_name: "模组".into(),
            description: String::new(),
            version: "1".into(),
            declared_environment: None,
            entrypoints: vec![],
            dependency_sides: vec![],
            depends_on: vec![],
            provides: vec![],
            dependency_details: Vec::new(),
            bundled_mods: Vec::new(),
            file_sha256: None,
            nested_jars: 0,
            readable: true,
            read_error: None,
            overridden,
            verdict: Verdict {
                requirement,
                supporting: if manual {
                    vec![Evidence::new(
                        "manual",
                        "手动判定",
                        Some(requirement),
                        Confidence::Certain,
                        "用户指定",
                    )]
                } else {
                    vec![]
                },
                dissenting: vec![],
                inconclusive: vec![],
            },
        }
    }

    #[test]
    fn 千五档案按固定上限批量发送且同下标只保留最新() {
        const TOTAL: usize = 1500;
        let batches = Arc::new(Mutex::new(Vec::new()));
        let received = Arc::clone(&batches);
        let rows = LiveScanRows::new(42, move |batch| received.lock().unwrap().push(batch));
        let profile = 快照档案(SideRequirement::BothSides, false, false);
        let mut old = profile.clone();
        old.version = "旧档案".into();

        let chunks = (0..TOTAL).step_by(SCAN_ROWS_LIMIT);
        for start in chunks {
            let end = (start + SCAN_ROWS_LIMIT).min(TOTAL);
            // 倒序到达，且同一个下标在达到批量上限前收到多份更新。
            for index in (start..end).rev() {
                // 满批即发：为达到容量的最后一项只生成最终版本。
                if index != start {
                    for _ in 0..4 {
                        rows.push(index, TOTAL, old.clone());
                    }
                }
                rows.push(index, TOTAL, profile.clone());
            }
        }
        rows.flush();
        rows.flush();

        let batches = batches.lock().unwrap();
        assert_eq!(batches.len(), TOTAL.div_ceil(SCAN_ROWS_LIMIT));
        assert!(batches.iter().all(|batch| batch.len() <= SCAN_ROWS_LIMIT));
        let output: Vec<_> = batches.iter().flatten().collect();
        assert_eq!(output.len(), TOTAL);
        assert!(output.iter().enumerate().all(|(index, row)| {
            row.run_id == 42
                && row.total == TOTAL
                && row.index == index
                && row.profile.version == profile.version
        }));
        let legacy_bytes: usize = (0..TOTAL)
            .map(|index| {
                let sizes = [&old, &profile].map(|profile| {
                    serde_json::to_vec(&ScanRow {
                        run_id: 42,
                        index,
                        total: TOTAL,
                        profile: profile.clone(),
                    })
                    .unwrap()
                    .len()
                });
                sizes[0]
                    * if index.is_multiple_of(SCAN_ROWS_LIMIT) {
                        0
                    } else {
                        4
                    }
                    + sizes[1]
            })
            .sum();
        let batch_bytes: usize = batches
            .iter()
            .map(|batch| serde_json::to_vec(batch).unwrap().len())
            .sum();
        assert!(
            batch_bytes < legacy_bytes / 4,
            "批量 JSON：{batch_bytes}，逐行 JSON：{legacy_bytes}"
        );
        println!(
            "合成更新 {} 次；事件 {} 条，批量 JSON {} 字节，逐行 JSON {} 字节",
            TOTAL + (TOTAL - batches.len()) * 4,
            batches.len(),
            batch_bytes,
            legacy_bytes
        );
    }

    #[tokio::test]
    async fn 行事件空闲到时发送且失败或取消在命令返回前刷尾() {
        let (sent, mut received) = tokio::sync::mpsc::unbounded_channel();
        let rows = LiveScanRows::new(77, move |batch| sent.send(batch).unwrap());
        let profile = 快照档案(SideRequirement::BothSides, false, false);
        let failed = tokio::time::timeout(
            Duration::from_secs(10),
            rows.drive(async {
                rows.push(4, 8, profile.clone());
                // 扫描暂停，没有 on_row 或进度消息；定时器必须独立刷新这一条。
                let batch = received.recv().await.unwrap();
                assert_eq!((batch[0].run_id, batch[0].index), (77, 4));
                rows.push(7, 8, profile.clone());
                rows.push(6, 8, profile.clone());
                Err::<(), _>("读取任务失败")
            }),
        )
        .await
        .unwrap();
        assert_eq!(failed, Err("读取任务失败"));
        let batch = received.try_recv().unwrap();
        assert_eq!(
            batch.iter().map(|row| row.index).collect::<Vec<_>>(),
            [6, 7]
        );

        let cancelled = rows
            .drive(async {
                rows.push(1, 8, profile);
                true
            })
            .await;
        assert!(cancelled);
        assert_eq!(received.try_recv().unwrap()[0].index, 1);
        rows.flush();
        assert!(received.try_recv().is_err());
    }

    #[test]
    fn 仅显式开启的完整非空扫描提交自动副本() {
        let 默认: ScanParams =
            serde_json::from_value(serde_json::json!({"directory":"模组"})).unwrap();
        let 独立: ScanParams =
            serde_json::from_value(serde_json::json!({"directory":"模组", "auto_output":true}))
                .unwrap();
        assert!(!默认.auto_output);
        assert!(独立.auto_output);
        for (requested, partial, processed, scanner_cancelled, expected) in [
            (默认.auto_output, false, 3, false, (false, false)),
            (独立.auto_output, true, 3, false, (false, false)),
            (独立.auto_output, false, 0, false, (false, false)),
            (独立.auto_output, false, 3, true, (true, false)),
            (独立.auto_output, false, 3, false, (false, true)),
        ] {
            let cancellation = ScanCancellation::default();
            let (cancelled, output_at) = finish_scan(
                &cancellation,
                scanner_cancelled,
                requested,
                partial,
                processed,
            );
            assert_eq!((cancelled, output_at.is_some()), expected);
            assert!(
                !cancellation.request(),
                "扫描收尾后不允许迟到的取消请求再成功（requested={requested}, partial={partial}, processed={processed}）"
            );
        }
    }

    #[test]
    fn 取消和自动复制提交不能同时成功() {
        let cancellation = ScanCancellation::default();
        assert!(cancellation.request());
        assert_eq!(
            finish_scan(&cancellation, false, true, false, 1),
            (true, None)
        );
        cancellation.reset();
        let (cancelled, output_at) = finish_scan(&cancellation, false, true, false, 1);
        assert!(!cancelled);
        assert!(output_at.is_some());
        assert!(!cancellation.request());
        assert!(!cancellation.cancelled());
    }

    #[test]
    fn 没有扫描任务时取消请求不生效() {
        let root = tempfile::Builder::new()
            .prefix("无扫描取消-")
            .tempdir()
            .unwrap();
        let state = crate::config_test_state(root.path());
        assert!(!cancel_scan_state(&state));
        assert!(
            state.scan_cancel().request(),
            "未在扫描时不应把取消状态封口"
        );
    }

    #[test]
    fn 命中改判时写回最近使用时刻() {
        use triage_config::{Config, OverrideEntry, OverrideScope};
        let root = tempfile::Builder::new()
            .prefix("改判使用时刻-")
            .tempdir()
            .unwrap();
        let state = crate::config_test_state(root.path());
        let mut config = Config::default();
        config.overrides.insert(OverrideEntry {
            mod_id: "sample".into(),
            requirement: SideRequirement::BothSides,
            scope: OverrideScope::All,
            mod_version: None,
            loader: None,
            file_sha256: None,
            note: String::new(),
            created_at: String::new(),
            last_used_at: None,
        });
        state.update_config(config);
        let profile = 快照档案(SideRequirement::BothSides, true, false);
        record_override_usage(&state, &[profile]).unwrap();
        let saved = state.config.try_load().unwrap();
        assert!(
            saved
                .overrides
                .get("sample")
                .unwrap()
                .last_used_at
                .is_some()
        );
    }

    #[test]
    fn 改判使用时刻写盘失败时返回可见错误且不改磁盘() {
        use triage_config::{Config, OverrideEntry, OverrideScope};
        let root = tempfile::Builder::new()
            .prefix("改判使用时刻失败-")
            .tempdir()
            .unwrap();
        let state = crate::config_test_state(root.path());
        let mut config = Config::default();
        config.overrides.insert(OverrideEntry {
            mod_id: "sample".into(),
            requirement: SideRequirement::BothSides,
            scope: OverrideScope::All,
            mod_version: None,
            loader: None,
            file_sha256: None,
            note: String::new(),
            created_at: String::new(),
            last_used_at: None,
        });
        state.update_config(config);
        let before = std::fs::read(state.config.path()).unwrap();
        let lock_path = state.config.path().with_extension("json.write-lock");
        let occupied = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&lock_path)
            .unwrap();
        occupied.try_lock().unwrap();
        let profile = 快照档案(SideRequirement::BothSides, true, false);
        let error = record_override_usage(&state, &[profile]).unwrap_err();
        assert!(error.contains("保存配置失败"), "实际错误：{error}");
        assert_eq!(std::fs::read(state.config.path()).unwrap(), before);
    }

    #[test]
    fn 上次分类目录写盘失败时返回可见警告() {
        let root = tempfile::Builder::new()
            .prefix("上次目录保存失败-")
            .tempdir()
            .unwrap();
        let state = crate::config_test_state(root.path());
        state.config.save(&state.config()).unwrap();
        let before = std::fs::read(state.config.path()).unwrap();
        let lock_path = state.config.path().with_extension("json.write-lock");
        let occupied = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&lock_path)
            .unwrap();
        occupied.try_lock().unwrap();
        let mut warnings = Vec::new();
        record_last_mods_dir(&state, "D:/模组目录", &mut warnings);
        assert!(
            warnings
                .iter()
                .any(|warning| warning.contains("上次分类目录未能记住")),
            "警告不可见：{warnings:?}"
        );
        assert_eq!(std::fs::read(state.config.path()).unwrap(), before);
    }

    #[test]
    fn 副本失败和部分成功不丢分类且缺省字段不发送() {
        let profile = 快照档案(SideRequirement::BothSides, false, false);
        let mut result = ScanResult {
            run_id: 9,
            processed: 1,
            summary: ScanSummary::tally(std::slice::from_ref(&profile), 1),
            profiles: vec![profile],
            cancelled: false,
            partial: false,
            finished_at: "现在".into(),
            directory: "模组".into(),
            warnings: vec![],
            output_report: None,
            output_error: None,
            output_directory: None,
        };
        let raw = serde_json::to_value(&result).unwrap();
        for field in ["output_report", "output_error", "output_directory"] {
            assert!(raw.get(field).is_none());
        }
        record_automatic_output(&mut result, Err("数据目录不可写".into()));
        let failed = serde_json::to_value(&result).unwrap();
        assert_eq!(failed["profiles"], raw["profiles"]);
        assert_eq!(failed["summary"], raw["summary"]);
        assert_eq!(failed["cancelled"], false);
        assert!(
            failed["output_error"]
                .as_str()
                .unwrap()
                .contains("数据目录不可写")
        );
        assert!(failed.get("output_report").is_none());
        assert!(failed.get("output_directory").is_none());

        let mut report = OutputReport::default();
        report.failed.push(crate::output::CopyFailure {
            file_name: "模组.jar".into(),
            reason: "源模组内容与分类时不一致".into(),
        });
        record_automatic_output(
            &mut result,
            Ok(AutomaticOutput {
                report,
                directory: Ok("C:/批次".into()),
            }),
        );
        let partial = serde_json::to_value(&result).unwrap();
        assert_eq!(partial["profiles"], raw["profiles"]);
        assert_eq!(partial["summary"], raw["summary"]);
        assert_eq!(
            partial["output_report"]["failed"][0]["file_name"],
            "模组.jar"
        );
        assert_eq!(partial["output_directory"], "C:/批次");
        assert!(
            partial["output_error"]
                .as_str()
                .unwrap()
                .contains("已复制 0 件，跳过 0 件，失败 1 件。")
        );
    }

    #[tokio::test]
    async fn 扫描仅在来源启用且入选后打开凭据文件() {
        let dir = std::env::temp_dir().join(format!(
            "指纹授权单测-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&dir).unwrap();
        let state = crate::config_test_state(&dir);
        let mut config = state.config();
        std::fs::write(dir.join(crate::credentials::FILE_NAME), b"{broken").unwrap();
        for (enabled, selected) in [(false, true), (true, false), (true, true)] {
            config.set_source_enabled("curseforge", enabled);
            let requested = selected
                .then(|| "curseforge".to_owned())
                .into_iter()
                .collect();
            let effective = scan_source_ids(&state, &config, Some(requested)).unwrap();
            let result = selected_scan_key(&dir, &effective).await;
            if enabled && selected {
                assert!(result.is_err(), "应读取损坏的测试凭据并拒绝使用");
            } else {
                assert!(result.unwrap().is_none(), "未选来源不能打开凭据文件");
            }
        }
        drop(state);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn 名单扫描只接受已启用的来源或旧版扫描开关() {
        let mut config = triage_config::Config::default();
        let listed = vec![BUILTIN_CLIENT_LIST_SOURCE_ID.into()];
        assert!(client_list_selected(&config, &listed, None));
        assert!(!client_list_selected(&config, &[], None));
        assert!(client_list_selected(&config, &[], Some(true)));
        assert!(!client_list_selected(&config, &listed, Some(false)));
        config.set_source_enabled(BUILTIN_CLIENT_LIST_SOURCE_ID, false);
        assert!(!client_list_selected(&config, &listed, Some(true)));
        let legacy: ScanParams = serde_json::from_value(
            serde_json::json!({"directory":"中文目录", "use_client_list":false}),
        )
        .unwrap();
        assert_eq!(legacy.use_client_list, Some(false));
    }

    #[test]
    fn 扫描准备事件必须在守卫和取消重置之后且在全目录哈希之前() {
        let source = include_str!("scan.rs");
        let command = source
            .split("pub async fn start_scan(")
            .nth(1)
            .unwrap()
            .split("/// 保存失败")
            .next()
            .unwrap();
        let steps = [
            "acquire_scan_config(state.scan_running()",
            "LAST_STARTED_SCAN.store(run_id",
            "state.scan_cancel().reset()",
            "let _ = app.emit(",
            "stage: ScanStage::Preparing",
            "crate::scanner::jar_snapshot_with_context(&before_dir",
        ];
        let mut cursor = 0;
        for step in steps {
            let offset = command[cursor..]
                .find(step)
                .unwrap_or_else(|| panic!("扫描准备顺序缺失或提前：{step}"));
            cursor += offset + step.len();
        }
        let ready = &command[command.find("let _ = app.emit(").unwrap()..];
        let payload = ready.split(");").next().unwrap();
        assert!(payload.contains("\"scan-progress\""));
        assert!(payload.contains("run_id,"), "准备事件必须沿用本轮标识");
        assert!(!payload.contains("Finished"), "准备事件不能伪装完成");
    }

    #[test]
    fn 准备事件沿用现有枚举协议() {
        let payload = ProgressPayload {
            run_id: 42,
            stage: ScanStage::Preparing,
        };
        assert_eq!(
            serde_json::to_value(payload).unwrap(),
            serde_json::json!({ "run_id": 42, "stage": { "kind": "preparing" } })
        );
    }

    #[test]
    fn 自动复制事件与收尾区分且仅携带阶段标识() {
        let payload = ProgressPayload {
            run_id: 42,
            stage: ScanStage::CopyingOutput,
        };
        assert_eq!(
            serde_json::to_value(payload).unwrap(),
            serde_json::json!({ "run_id": 42, "stage": { "kind": "copying-output" } })
        );
    }

    #[test]
    fn 临时大jar在哈希读取中收到取消即中止() {
        use std::io::Write;
        use std::sync::{Arc, atomic::AtomicBool, atomic::AtomicUsize, mpsc};
        use std::time::Duration;

        let dir = std::env::temp_dir().join(format!(
            "modtriage-scan-ready-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("大模组.jar");
        let mut jar = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        jar.start_file("fabric.mod.json", options).unwrap();
        jar.write_all(br#"{"id":"cancel_test","version":"1"}"#)
            .unwrap();
        jar.start_file("payload.bin", options).unwrap();
        let chunk = vec![0u8; 1024 * 1024];
        for _ in 0..32 {
            jar.write_all(&chunk).unwrap();
        }
        jar.finish().unwrap();
        assert!(std::fs::metadata(&path).unwrap().len() > 32 * 1024 * 1024);

        let cancel = Arc::new(AtomicBool::new(false));
        let checks = AtomicUsize::new(0);
        let (reading_tx, reading_rx) = mpsc::channel();
        let (cancelled_tx, cancelled_rx) = mpsc::channel();
        let cancelled_rx = std::sync::Mutex::new(cancelled_rx);
        std::thread::scope(|scope| {
            let flag = Arc::clone(&cancel);
            scope.spawn(move || {
                reading_rx.recv_timeout(Duration::from_secs(5)).unwrap();
                flag.store(true, Ordering::SeqCst);
                cancelled_tx.send(()).unwrap();
            });
            let outcome = scan_files::jar_snapshot(&dir, &|| {
                let check = checks.fetch_add(1, Ordering::SeqCst) + 1;
                if check == 3 {
                    reading_tx.send(()).unwrap();
                    cancelled_rx
                        .lock()
                        .unwrap()
                        .recv_timeout(Duration::from_secs(5))
                        .unwrap();
                }
                cancel.load(Ordering::SeqCst)
            });
            assert_eq!(outcome.unwrap_err(), "操作已取消");
        });
        assert_eq!(
            checks.load(Ordering::SeqCst),
            3,
            "应在第三次读取前检查处停止"
        );
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn 局部摘要只读取目标且识别同长度替换与目录增删() {
        let dir = std::env::temp_dir().join(format!(
            "分类目标摘要-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&dir).unwrap();
        let target = dir.join("待确认.jar");
        let other = dir.join("其他.jar");
        std::fs::write(&target, b"abc").unwrap();
        std::fs::write(&other, b"xyz").unwrap();
        let all = scan_files::jar_snapshot(&dir, &|| false).unwrap();
        let names = scan_files::jar_file_names(&dir).unwrap();
        let selected = vec!["待确认.jar".to_owned()];
        let reads = std::sync::atomic::AtomicUsize::new(0);
        let before = scan_files::target_jar_snapshot(&dir, &selected, |path| {
            reads.fetch_add(1, Ordering::SeqCst);
            assert_eq!(path, target);
            scan_files::digest_file(path, &|| false)
        })
        .unwrap();
        assert_eq!(before.len(), 1);
        assert_eq!(reads.load(Ordering::SeqCst), 1);
        std::fs::write(&other, b"123").unwrap();
        assert_eq!(scan_files::jar_file_names(&dir).unwrap(), names);
        assert_ne!(scan_files::jar_snapshot(&dir, &|| false).unwrap(), all);
        std::fs::write(&target, b"def").unwrap();
        let after = scan_files::target_jar_snapshot(&dir, &selected, |path| {
            scan_files::digest_file(path, &|| false)
        })
        .unwrap();
        assert_ne!(before, after);
        std::fs::remove_file(&other).unwrap();
        assert_ne!(scan_files::jar_file_names(&dir).unwrap(), names);
        std::fs::write(dir.join("新文件.jar"), b"xyz").unwrap();
        assert_ne!(scan_files::jar_file_names(&dir).unwrap(), names);
        assert!(
            scan_files::target_jar_snapshot(&dir, &selected, |path| {
                scan_files::digest_file(path, &|| true)
            })
            .is_err()
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn 显式来源只可收窄已启用集合且故障配置拒绝来源() {
        let root = tempfile::Builder::new()
            .prefix("故障显式扫描-")
            .tempdir()
            .unwrap();
        let state = crate::config_test_state(root.path());
        let mut config = state.config();
        for source in &mut config.sources {
            source.enabled = false;
        }
        assert!(
            state.ensure_config_ready().is_ok(),
            "首次缺失配置不属于故障"
        );
        assert_eq!(
            scan_source_ids(&state, &config, Some(vec!["modrinth".into()])).unwrap(),
            Vec::<String>::new()
        );
        assert_eq!(
            scan_source_ids(&state, &config, None).unwrap(),
            Vec::<String>::new()
        );
        config
            .sources
            .iter_mut()
            .find(|source| source.id == "modrinth")
            .unwrap()
            .enabled = true;
        assert_eq!(
            scan_source_ids(&state, &config, Some(Vec::new())).unwrap(),
            Vec::<String>::new()
        );
        assert_eq!(
            scan_source_ids(
                &state,
                &config,
                Some(vec!["mcmod".into(), "modrinth".into(), "modrinth".into()])
            )
            .unwrap(),
            ["modrinth"]
        );
        let path = root.path().join("config.json");
        std::fs::write(&path, b"{broken").unwrap();
        assert!(state.config.try_load().is_err());
        let snapshot = state.config();
        for explicit in [Some(vec!["modrinth".into()]), Some(Vec::new()), None] {
            let error = scan_source_ids(&state, &snapshot, explicit).unwrap_err();
            assert!(error.contains("配置尚未恢复"));
            assert!(error.contains("重试初始化"));
        }
        assert_eq!(std::fs::read(&path).unwrap(), b"{broken");
        std::fs::write(&path, serde_json::to_vec(&config).unwrap()).unwrap();
        state.retry_config_load().unwrap();
        assert_eq!(
            scan_source_ids(&state, &state.config(), Some(vec!["modrinth".into()])).unwrap(),
            vec!["modrinth"]
        );
    }

    #[test]
    fn 扫描取得守卫后读取刚完成的改判() {
        use std::sync::{Arc, Mutex, atomic::AtomicBool, mpsc};
        let running = Arc::new(AtomicBool::new(false));
        let config = Mutex::new(triage_config::Config::default());
        let (held_tx, held_rx) = mpsc::channel();
        let (continue_tx, continue_rx) = mpsc::channel();
        std::thread::scope(|scope| {
            let running_ref = &running;
            let config_ref = &config;
            scope.spawn(move || {
                let _guard = crate::ScanRunningGuard::try_acquire(running_ref).unwrap();
                held_tx.send(()).unwrap();
                continue_rx.recv().unwrap();
                config_ref
                    .lock()
                    .unwrap()
                    .overrides
                    .insert(triage_config::OverrideEntry {
                        mod_id: "sample".into(),
                        requirement: SideRequirement::BothSides,
                        scope: triage_config::OverrideScope::All,
                        mod_version: None,
                        loader: None,
                        file_sha256: None,
                        note: String::new(),
                        created_at: String::new(),
                        last_used_at: None,
                    });
            });
            held_rx.recv().unwrap();
            assert!(acquire_scan_config(&running, || panic!("守卫未取得时不能读配置")).is_none());
            continue_tx.send(()).unwrap();
        });
        let (guard, snapshot) = acquire_scan_config(&running, || {
            assert!(running.load(Ordering::SeqCst));
            config.lock().unwrap().clone()
        })
        .unwrap();
        assert_eq!(
            snapshot.overrides.get("sample").unwrap().requirement,
            SideRequirement::BothSides
        );
        drop(guard);
    }

    #[test]
    fn 撤销人工记录后的旧快照必须进入待确认重扫() {
        let mut table = triage_config::OverrideTable::default();
        for (flag, evidence) in [(true, false), (false, true), (true, true)] {
            let profile = 快照档案(SideRequirement::DisplayOnly, flag, evidence);
            assert!(needs_pending_scan(&profile, &table));
            table.insert(triage_config::OverrideEntry {
                mod_id: "sample".into(),
                requirement: SideRequirement::DisplayOnly,
                scope: triage_config::OverrideScope::All,
                mod_version: None,
                loader: None,
                file_sha256: None,
                note: String::new(),
                created_at: String::new(),
                last_used_at: None,
            });
            assert!(!needs_pending_scan(&profile, &table));
            table.clear();
            assert!(needs_pending_scan(&profile, &table));
        }
    }

    #[test]
    fn 局部待定选择按版本加载器和文件作用域匹配() {
        let mut profile = 快照档案(SideRequirement::DisplayOnly, true, true);
        let mut table: triage_config::OverrideTable = vec![triage_config::OverrideEntry {
            mod_id: profile.mod_id.clone(),
            requirement: SideRequirement::DisplayOnly,
            scope: triage_config::OverrideScope::VersionLoader,
            mod_version: Some("另一个版本".into()),
            loader: Some(profile.loader),
            file_sha256: None,
            note: String::new(),
            created_at: String::new(),
            last_used_at: None,
        }]
        .into();
        assert!(needs_pending_scan(&profile, &table));
        let mut file = table.list()[0].clone();
        file.scope = triage_config::OverrideScope::File;
        file.file_sha256 = Some("a".repeat(64));
        table.insert(file);
        assert!(needs_pending_scan(&profile, &table));
        profile.file_sha256 = Some("a".repeat(64));
        assert!(!needs_pending_scan(&profile, &table));
        profile.file_sha256 = Some("b".repeat(64));
        assert!(needs_pending_scan(&profile, &table));
    }

    #[test]
    fn 待确认保持重扫而已确定自动结论不扩大范围() {
        let table = triage_config::OverrideTable::default();
        assert!(needs_pending_scan(
            &快照档案(SideRequirement::Unresolved, false, false),
            &table
        ));
        for requirement in [SideRequirement::BothSides, SideRequirement::DisplayOnly] {
            assert!(!needs_pending_scan(
                &快照档案(requirement, false, false),
                &table
            ));
        }
    }
}
