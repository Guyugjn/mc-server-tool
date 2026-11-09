//! 分类结果复制。

use crate::{
    AppState,
    output::{OutputPlan, OutputPreview, OutputReport},
};
use std::sync::atomic::Ordering;
use tauri::State;

/* ───────────────────────── 分类落地 ───────────────────────── */

pub(super) fn remember_output_paths(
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
