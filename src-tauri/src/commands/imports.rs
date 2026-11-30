//! 整合包导入命令：独立运行标识、取消票据与业务互斥。

use crate::{AppState, pack_import};
use serde::Serialize;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use tauri::{Emitter, State};

#[derive(Clone, Serialize)]
pub struct ImportProgressPayload {
    pub run_id: u64,
    #[serde(flatten)]
    pub progress: pack_import::ImportProgress,
}

#[derive(Serialize)]
pub struct ImportResultPayload {
    pub run_id: u64,
    #[serde(flatten)]
    pub result: pack_import::ImportResult,
}

fn failure(message: impl Into<String>) -> pack_import::ImportFailure {
    pack_import::ImportFailure {
        message: message.into(),
        retryable: true,
        cancelled: false,
        workspace: None,
        completed: 0,
        total: 0,
        reused: 0,
    }
}

fn load_import_credentials(data_dir: &std::path::Path) -> pack_import::ImportCredentials {
    let credential =
        crate::credentials::load_curseforge_credential(data_dir).unwrap_or_else(|_| {
            tracing::warn!("本机凭据不可用，无法核实 CurseForge 官方工件；其他来源的导入不受影响");
            None
        });
    pack_import::ImportCredentials {
        curseforge_api_key: credential.map(|value| value.as_str().to_string()),
    }
}

#[tauri::command(rename_all = "snake_case")]
pub async fn import_pack(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    archive_path: String,
) -> Result<ImportResultPayload, pack_import::ImportFailure> {
    let _resources = crate::acquire_operation([
        (
            state.import_running(),
            "上一次导入尚未结束，请等待完成或停止后重试。",
        ),
        (
            state.build_running(),
            "正在生成服务端，请等待结束后再导入。",
        ),
        (state.scan_running(), "正在分类模组，请等待结束后再导入。"),
        (
            state.apply_running(),
            "正在复制分类结果，请等待结束后再导入。",
        ),
    ])
    .map_err(failure)?;
    let run_id = super::RUN_SEQ.fetch_add(1, Ordering::SeqCst) + 1;
    state.import_cancel().store(false, Ordering::SeqCst);
    let config = state.config();
    let data_dir = state.data_dir().to_path_buf();
    let credential_dir = data_dir.clone();
    let credentials = if config
        .sources
        .iter()
        .any(|source| source.id == "curseforge" && source.enabled)
    {
        tokio::task::spawn_blocking(move || load_import_credentials(&credential_dir))
            .await
            .unwrap_or_else(|_| {
                tracing::warn!("读取本机凭据任务未完成，无法核实 CurseForge 官方工件");
                pack_import::ImportCredentials::default()
            })
    } else {
        pack_import::ImportCredentials::default()
    };
    let cancel_flag = Arc::clone(state.import_cancel());
    let callbacks = pack_import::ImportCallbacks {
        cancel: Arc::new(move || cancel_flag.load(Ordering::SeqCst)),
        progress: Arc::new(move |progress| {
            let _ = app.emit(
                "pack-import-progress",
                ImportProgressPayload { run_id, progress },
            );
        }),
    };
    let result = pack_import::import_pack(
        pack_import::ImportRequest { archive_path },
        data_dir,
        config,
        credentials,
        callbacks,
    )
    .await?;
    Ok(ImportResultPayload { run_id, result })
}

#[tauri::command]
pub fn cancel_pack_import(state: State<'_, AppState>) -> bool {
    if !state.import_running().load(Ordering::SeqCst) {
        return false;
    }
    state.import_cancel().store(true, Ordering::SeqCst);
    true
}

#[cfg(test)]
mod tests {
    use super::load_import_credentials;

    struct TestDirectory(std::path::PathBuf);

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(self.0.join(crate::credentials::FILE_NAME));
            let _ = std::fs::remove_dir(&self.0);
        }
    }

    #[test]
    fn 损坏备用凭据降级为空且不阻断导入准备() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("测试时钟有效")
            .as_nanos();
        let directory =
            std::env::temp_dir().join(format!("导入凭据降级单测-{}-{unique}", std::process::id()));
        std::fs::create_dir(&directory).expect("创建独占测试目录");
        let directory = TestDirectory(directory);
        let path = directory.0.join(crate::credentials::FILE_NAME);
        let corrupted = b"{\"curseforge_api_key\":";
        std::fs::write(&path, corrupted).expect("写入损坏的合成凭据");

        let credentials = load_import_credentials(&directory.0);

        assert!(credentials.curseforge_api_key.is_none());
        assert_eq!(std::fs::read(path).expect("读取合成夹具"), corrupted);
    }
}
