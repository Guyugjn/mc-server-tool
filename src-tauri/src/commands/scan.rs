//! 扫描入口与结果持久化。

use super::{RUN_SEQ, app::known_source_ids};
use crate::{AppState, scanner::ScanRequest, store::SavedResult};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use tauri::{Emitter, State};
use triage_core::{ScanStage, ScanSummary, SideRequirement};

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
    /// 实际是否只扫描指定子集，前端据此决定合并或完整替换。
    pub partial: bool,
    pub finished_at: String,
    pub directory: String,
    /// 扫描结论可用，但结果保存等后续步骤未完成。
    pub warnings: Vec<String>,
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
        match unresolved_targets(&state, &params.directory, &config.overrides) {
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

    let partial = only_files.is_some();
    let task_concurrency = scan_task_concurrency(&config, &source_ids);

    let request = ScanRequest {
        directory: PathBuf::from(&params.directory),
        source_ids,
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
        partial,
        finished_at: finished_at.clone(),
        directory: directory.clone(),
        warnings: Vec::new(),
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
            record_scan_save_failure(&mut result, &e);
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
            record_scan_save_failure(&mut result, &e);
        }
    }

    // 记住这个目录，下次打开自动填上
    state.mutate_config(|c| {
        c.paths.last_mods_dir = Some(directory);
    });

    Ok(result)
}

/// 保存失败不丢弃已完成的分类，但必须让用户知道结果只在本次会话可用。
pub(super) fn record_scan_save_failure(result: &mut ScanResult, error: &impl std::fmt::Display) {
    tracing::warn!(%error, "扫描结果保存失败");
    result.warnings.push(format!(
        "扫描已完成，但结果保存失败：{error}。本次结果仅在当前窗口中可用，关闭前请导出报告；下次启动可能仍显示旧结果。"
    ));
}

/// 收集上次结果里仍待确认的文件名，供局部重扫过滤。
///
/// 返回 `Err` 表示条件不满足（没有上次结果 / 目录对不上 / 上次被取消），
/// 调用方据此退化为全量重扫。**返回空 `Ok(Vec::new())` 也不等于没问题**：
/// 那意味着上次结果里确实没有待确认项，此时只该扫 0 个，
/// 而不是把几百个重扫一遍。
pub(super) fn unresolved_targets(
    state: &AppState,
    directory: &str,
    overrides: &triage_config::OverrideTable,
) -> Result<Vec<String>, String> {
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
        .filter(|p| needs_pending_scan(p, overrides))
        .map(|p| p.file_name.clone())
        .collect())
}

/// 当前已撤销的人工快照没有可信自动结论，同样需要重新查询。
fn needs_pending_scan(
    profile: &triage_core::ModProfile,
    overrides: &triage_config::OverrideTable,
) -> bool {
    profile.verdict.requirement == SideRequirement::Unresolved
        || (overrides.get(&profile.mod_id).is_none()
            && (profile.overridden
                || profile
                    .verdict
                    .supporting
                    .iter()
                    .chain(&profile.verdict.dissenting)
                    .chain(&profile.verdict.inconclusive)
                    .any(|evidence| evidence.provider == "manual")))
}

/// 把局部重扫的结果按 id 合并进上次结果。
pub(super) fn merge_into_saved(state: &AppState, result: &ScanResult) -> SavedResult {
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
pub(super) fn record_override_usage(state: &AppState, profiles: &[triage_core::ModProfile]) {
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
    fn 撤销人工记录后的旧快照必须进入待确认重扫() {
        let mut table = triage_config::OverrideTable::default();
        for (flag, evidence) in [(true, false), (false, true), (true, true)] {
            let profile = 快照档案(SideRequirement::DisplayOnly, flag, evidence);
            assert!(needs_pending_scan(&profile, &table));
            table.insert(triage_config::OverrideEntry {
                mod_id: "sample".into(),
                requirement: SideRequirement::DisplayOnly,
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
