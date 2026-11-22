//! 扫描报告导出。

use crate::AppState;
use crate::report::{ExportFormats, ExportMode, ExportResult};
use serde::Deserialize;
use tauri::State;
use triage_core::ScanSummary;

#[derive(Deserialize)]
pub struct ExportParams {
    pub profiles: Vec<triage_core::ModProfile>,
    pub summary: ScanSummary,
    pub formats: ExportFormats,
    #[serde(default)]
    pub prefix: Option<String>,
    #[serde(default)]
    pub mode: ExportMode,
}

/// 保留作用域记录，在完整诊断时按具体档案解析生效备注。
pub(super) fn override_notes(cfg: &triage_config::Config) -> crate::report::OverrideNotes {
    cfg.overrides.clone()
}

#[tauri::command]
pub async fn export_report(
    state: State<'_, AppState>,
    params: ExportParams,
) -> Result<ExportResult, String> {
    let data = state.data_dir().to_path_buf();
    let notes = (params.mode == ExportMode::Diagnostic).then(|| override_notes(&state.config()));
    tokio::task::spawn_blocking(move || {
        let dir = crate::data_dir::output_parent(&data, crate::data_dir::OutputCategory::Reports)?;
        crate::report::export_all(
            &dir,
            &params.profiles,
            &params.summary,
            &params.formats,
            params.prefix.as_deref(),
            &crate::report::timestamp_for_filename(),
            notes.as_ref(),
        )
        .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("导出过程出错：{e}"))?
}

/// 剪贴板使用与分享版 Markdown 文件相同的内容。
#[tauri::command]
pub fn build_summary_markdown(
    profiles: Vec<triage_core::ModProfile>,
    summary: ScanSummary,
) -> String {
    crate::report::build_markdown(&profiles, &summary, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 未指定模式时默认分享版() {
        let mut input = serde_json::json!({
            "directory": "C:/素材/分类报告",
            "profiles": [],
            "summary": ScanSummary::default(),
            "formats": ExportFormats::default(),
        });
        let defaults: ExportParams = serde_json::from_value(input.clone()).unwrap();
        assert_eq!(defaults.mode, ExportMode::Share);
        input["mode"] = serde_json::json!("diagnostic");
        let selected: ExportParams = serde_json::from_value(input).unwrap();
        assert_eq!(selected.mode, ExportMode::Diagnostic);
    }
}
