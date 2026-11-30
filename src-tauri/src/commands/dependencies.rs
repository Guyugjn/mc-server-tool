//! 核对当前实例的服务端候选依赖。

use std::path::PathBuf;
use tauri::State;

use crate::AppState;

use super::build_snapshot::{
    DependencyPreflightReport, SnapshotUse, load_effective, report_for_selection, saved_digests,
    select_profiles, validate_current, validate_source,
};

#[tauri::command]
pub async fn preflight_dependencies(
    state: State<'_, AppState>,
    client_root: String,
    include_unresolved: bool,
    include_optional: Option<bool>,
) -> Result<DependencyPreflightReport, String> {
    let _scan = crate::ScanRunningGuard::try_acquire(state.scan_running())
        .ok_or("正在分类或生成，请等待结束后再核对依赖。")?;
    let overrides = state.config().overrides;
    let saved = load_effective(state.store(), &overrides)?;
    let latest = super::scan::current_scan_run_id();
    tokio::task::spawn_blocking(move || {
        let client = PathBuf::from(client_root);
        let canonical_root = validate_source(&client, &saved, latest, SnapshotUse::Dependencies)?;
        let expected = saved_digests(&saved)?;
        validate_current(&client.join("mods"), &saved.profiles, &expected, &|| false)?;
        let selection =
            select_profiles(&saved, include_unresolved, include_optional.unwrap_or(true));
        report_for_selection(&canonical_root, &saved, &overrides, &selection)
    })
    .await
    .map_err(|error| format!("依赖预检任务失败：{error}"))?
}
