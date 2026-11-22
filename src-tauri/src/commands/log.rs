//! 分类日志读取与导出。

use crate::AppState;
use crate::report::{ExportBatch, ExportFormat, ExportMode, ExportResult};
use tauri::State;

/// 返回当前轮次的保留区间，正文只返回所请求区间的交集。
#[tauri::command]
pub fn read_classify_log(
    state: State<'_, AppState>,
    run_id: Option<u64>,
    from_seq: Option<u64>,
    to_seq: Option<u64>,
    metadata_only: Option<bool>,
) -> crate::classify_log::LogSnapshot {
    state
        .classify_log()
        .read(run_id, from_seq, to_seq, metadata_only.unwrap_or_default())
}

/// 在独立的批次内导出 TXT 和 JSONL，返回每项格式的结果。
#[tauri::command]
pub async fn export_classify_log(
    state: State<'_, AppState>,
    mode: Option<ExportMode>,
    run_id: Option<u64>,
) -> Result<ExportResult, String> {
    let data = state.data_dir().to_path_buf();
    let log = state.classify_log().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let snapshot = log.read(run_id, None, None, false);
        if !snapshot.complete {
            return Err("无法读取所选轮次的分类日志。请确认当前日志后重新导出。".to_owned());
        }
        if snapshot.entries.is_empty() {
            return Err("这一轮还没有分类日志。下一步：先运行一次分类，再导出。".to_owned());
        }
        let dir = crate::data_dir::output_parent(&data, crate::data_dir::OutputCategory::Logs)?;
        let stamp = crate::report::timestamp_for_filename();
        let mode = mode.unwrap_or_default();
        let prefix = match mode {
            ExportMode::Share => "分类日志",
            ExportMode::Diagnostic => "分类日志-本机诊断",
        };
        let mut batch = ExportBatch::create(&dir, prefix, &stamp).map_err(|e| e.to_string())?;
        batch.write(ExportFormat::Text, Ok(snapshot.to_text(mode)));
        batch.write(
            ExportFormat::Jsonl,
            snapshot.to_jsonl(mode).map_err(Into::into),
        );
        Ok(batch.finish())
    })
    .await
    .map_err(|e| format!("导出过程出错：{e}"))?
}
