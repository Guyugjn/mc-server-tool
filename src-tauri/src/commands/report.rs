//! 扫描报告导出。

use crate::AppState;
use serde::Deserialize;
use std::path::PathBuf;
use tauri::State;
use triage_core::ScanSummary;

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
pub(super) fn override_notes(cfg: &triage_config::Config) -> crate::report::OverrideNotes {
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
