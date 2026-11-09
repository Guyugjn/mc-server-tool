//! 分类日志读取与导出。

use crate::AppState;
use std::path::PathBuf;
use tauri::State;

/* ───────────────────────── 分类过程日志 ───────────────────────── */

/// 读取分类过程日志。
///
/// `after` 是已有记录的最后一个序号；不传取全部，传入时只取严格大于该序号的记录。
/// 前端首屏拉全量、之后每次只拉增量，避免几百条日志反复全量传输。
#[tauri::command]
pub fn read_classify_log(
    state: State<'_, AppState>,
    after: Option<u64>,
) -> crate::classify_log::LogSnapshot {
    let log = state.classify_log();
    match after {
        Some(seq) => {
            let entries = log.since(seq);
            crate::classify_log::LogSnapshot {
                total: entries.len() as u64,
                entries,
                dropped: 0,
            }
        }
        _ => log.snapshot(),
    }
}

/// 导出分类过程日志到指定目录，返回写出的文件路径。
///
/// 同时产出人读的 `.txt` 与机器可读的 `.jsonl`：
/// 前者直接发给别人或贴进工单，后者便于脚本按模组、来源统计。
/// 目标目录沿用与报告导出同一套形状校验。
#[tauri::command]
pub fn export_classify_log(
    state: State<'_, AppState>,
    directory: String,
) -> Result<Vec<String>, String> {
    crate::validate::openable_path(&directory).map_err(|e| format!("导出目录：{}", e.message()))?;

    let snapshot = state.classify_log().snapshot();
    if snapshot.entries.is_empty() {
        return Err("这一轮还没有分类日志。下一步：先运行一次分类，再导出。".to_string());
    }

    let dir = PathBuf::from(&directory);
    std::fs::create_dir_all(&dir).map_err(|e| format!("无法创建导出目录：{e}"))?;

    let stamp = crate::report::timestamp_for_filename();
    let text_path = dir.join(format!("分类日志_{stamp}.txt"));
    let jsonl_path = dir.join(format!("分类日志_{stamp}.jsonl"));

    std::fs::write(&text_path, snapshot.to_text())
        .map_err(|e| format!("写入分类日志失败（{}）：{e}", text_path.display()))?;
    std::fs::write(&jsonl_path, snapshot.to_jsonl())
        .map_err(|e| format!("写入分类日志 JSONL 失败（{}）：{e}", jsonl_path.display()))?;

    Ok(vec![
        text_path.display().to_string(),
        jsonl_path.display().to_string(),
    ])
}
