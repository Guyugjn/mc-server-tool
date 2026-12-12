//! 分类结果复制。

use crate::{
    AppState,
    output::{
        CopySnapshot, OutputPlan, OutputPreview, OutputReport, PreparedCopy, RequestedProfile,
    },
};
use serde::Deserialize;
use std::sync::atomic::Ordering;
use tauri::{Manager, State};

#[derive(Deserialize)]
pub struct OutputRequest {
    pub mods_dir: String,
    pub overwrite: bool,
}

static PREVIEW_SLOT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);

pub(super) fn copy_snapshot(saved: &crate::store::SavedResult) -> CopySnapshot<'_> {
    CopySnapshot {
        directory: &saved.directory,
        run_id: saved.run_id,
        cancelled: saved.cancelled,
        profiles: &saved.profiles,
        jar_digests: saved.jar_digests.as_ref(),
    }
}

/* ───────────────────────── 分类落地 ───────────────────────── */

fn prepare_batch(
    state: &AppState,
    request: OutputRequest,
    requested: &[RequestedProfile],
    dry_run: bool,
) -> Result<(OutputPlan, Vec<PreparedCopy>), String> {
    crate::validate::openable_path(&request.mods_dir)
        .map_err(|e| format!("扫描目录：{}", e.message()))?;
    let saved = state
        .store()
        .load_effective_result(&state.config().overrides)
        .map_err(|error| format!("读取完整分类结果失败：{error}。请重新完整分类后再复制。"))?
        .ok_or("没有可用的完整分类结果，请重新完整分类后再复制。")?;
    let snapshot = copy_snapshot(&saved);
    let plan = OutputPlan::managed(
        state.data_dir(),
        snapshot,
        request.mods_dir,
        request.overwrite,
        dry_run,
    )?;
    let batch = crate::output::prepare_requested(
        &plan,
        snapshot,
        requested,
        super::scan::current_scan_run_id(),
    )?;
    Ok((plan, batch))
}

#[tauri::command]
pub async fn preview_output(
    app: tauri::AppHandle,
    request: OutputRequest,
    profiles: Vec<RequestedProfile>,
) -> Result<OutputPreview, String> {
    let slot = PREVIEW_SLOT
        .try_acquire()
        .map_err(|_| "上一次预览尚未结束，请稍后重试。")?;
    tokio::task::spawn_blocking(move || {
        let _slot = slot;
        let state = app.state::<AppState>();
        if state.scan_running().load(Ordering::SeqCst) {
            return Err("正在分类或更新分类结果，请稍后重新预览。".into());
        }
        let (plan, batch) = prepare_batch(&state, request, &profiles, true)?;
        Ok(crate::output::preview(&plan, batch))
    })
    .await
    .map_err(|error| format!("预览过程出错：{error}"))?
}

/// 执行落地复制，持有应用复制与分类结果写入守卫直到后台任务收尾。
#[tauri::command]
pub async fn apply_output(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    request: OutputRequest,
    profiles: Vec<RequestedProfile>,
) -> Result<OutputReport, String> {
    let resources = crate::acquire_operation([
        (
            state.apply_running(),
            "上一次复制还没结束，请等它完成或先点「停止」。",
        ),
        (
            state.scan_running(),
            "正在分类或执行其他任务，请稍后重新预览并复制。",
        ),
    ])?;
    state.apply_cancel().store(false, Ordering::SeqCst);
    let cancel = std::sync::Arc::clone(state.apply_cancel());

    tokio::task::spawn_blocking(move || {
        let _resources = resources;
        let state = app.state::<AppState>();
        let (plan, batch) = prepare_batch(&state, request, &profiles, false)?;
        let report = crate::output::apply(
            &plan,
            batch,
            &|| cancel.load(Ordering::SeqCst),
            |_, _, _| {},
        );
        Ok(report)
    })
    .await
    .map_err(|error| format!("复制过程出错：{error}"))?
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
