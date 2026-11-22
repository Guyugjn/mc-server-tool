//! 核对当前实例的服务端候选依赖。

use std::path::PathBuf;
use tauri::State;

use crate::AppState;

use super::build_snapshot::{
    DependencyPreflightReport, report_for_selection, saved_digests, select_profiles,
    validate_scanned_mods, validate_snapshot, validate_source,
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
    let saved = state
        .store()
        .load_effective_result(&overrides)
        .map_err(|error| format!("读取完整分类结果失败：{error}。请重新完整分类。"))?
        .ok_or("没有可用的完整分类结果，请先完成当前实例的模组分类。")?;
    let latest = super::scan::current_scan_run_id();
    if latest != 0 && latest != saved.run_id {
        return Err("当前分类结果已失效，请完成本轮分类后再核对依赖。".into());
    }
    tokio::task::spawn_blocking(move || {
        let client = PathBuf::from(client_root);
        let canonical_root = validate_source(
            &client,
            &saved,
            "分类目录与当前实例不一致，请重新分类后再核对依赖。",
        )?;
        let expected = saved_digests(&saved)?;
        let mods_dir = client.join("mods");
        validate_scanned_mods(&mods_dir, &saved.profiles)?;
        validate_snapshot(&mods_dir, &expected, &|| false)?;
        let selection =
            select_profiles(&saved, include_unresolved, include_optional.unwrap_or(true));
        report_for_selection(&canonical_root, &saved, &overrides, &selection)
    })
    .await
    .map_err(|error| format!("依赖预检任务失败：{error}"))?
}
