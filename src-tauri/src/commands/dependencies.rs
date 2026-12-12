//! 核对当前实例的服务端候选依赖。

use std::path::PathBuf;
use tauri::{Manager, State};
use triage_core::{Loader, preflight::PlatformVersions};

use crate::AppState;

use super::build_snapshot::{
    DependencyPreflightReport, SnapshotUse, load_effective, report_for_selected_platform,
    select_profiles, validate_preview, validate_source,
};

#[tauri::command]
#[expect(
    clippy::too_many_arguments,
    reason = "保持已发布 IPC 参数契约；AppHandle 用于阻塞任务内取得状态"
)]
pub async fn preflight_dependencies(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    client_root: String,
    include_unresolved: bool,
    include_optional: Option<bool>,
    loader: Option<Loader>,
    game_version: Option<String>,
    loader_version: Option<String>,
) -> Result<DependencyPreflightReport, String> {
    let scan = crate::ScanRunningGuard::try_acquire(state.scan_running())
        .ok_or("正在分类或生成，请等待结束后再核对依赖。")?;
    let overrides = state.config().overrides;
    let latest = super::scan::current_scan_run_id();
    tokio::task::spawn_blocking(move || {
        let _scan = scan;
        let state = app.state::<AppState>();
        let saved = load_effective(state.store(), &overrides)?;
        let client = PathBuf::from(client_root);
        let canonical_root = validate_source(&client, &saved, latest, SnapshotUse::Dependencies)?;
        let started = std::time::Instant::now();
        validate_preview(&client.join("mods"), &saved)?;
        tracing::debug!(
            archives = saved.profiles.len(),
            content_bytes = 0,
            elapsed_ms = %started.elapsed().as_millis(),
            "依赖预览已核对文件清单和大小；内容摘要留待正式生成核验"
        );
        let selection =
            select_profiles(&saved, include_unresolved, include_optional.unwrap_or(true));
        let platform = PlatformVersions {
            game_version: game_version.as_deref(),
            loader,
            loader_version: loader_version.as_deref(),
        };
        report_for_selected_platform(&canonical_root, &saved, &overrides, &selection, platform)
    })
    .await
    .map_err(|error| format!("依赖预检任务失败：{error}"))?
}
