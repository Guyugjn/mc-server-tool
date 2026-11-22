//! 本机凭据命令；只返回是否配置和是否授权扫描，不回传任何密钥片段。

use crate::AppState;
use crate::credentials::{self, CredentialStatus};
use tauri::State;

#[tauri::command]
pub async fn curseforge_credential_status(
    state: State<'_, AppState>,
) -> Result<CredentialStatus, String> {
    let directory = state.data_dir().to_path_buf();
    tokio::task::spawn_blocking(move || credentials::curseforge_credential_status(&directory))
        .await
        .map_err(|_| "读取本机凭据状态未完成，请重试。".to_string())?
}

#[tauri::command(rename_all = "snake_case")]
pub async fn set_curseforge_credential(
    state: State<'_, AppState>,
    api_key: String,
) -> Result<CredentialStatus, String> {
    let directory = state.data_dir().to_path_buf();
    tokio::task::spawn_blocking(move || credentials::set_curseforge_credential(&directory, api_key))
        .await
        .map_err(|_| "保存本机凭据未完成，请重试。".to_string())?
}

#[tauri::command]
pub async fn set_curseforge_scan_consent(
    state: State<'_, AppState>,
    allowed: bool,
) -> Result<CredentialStatus, String> {
    let directory = state.data_dir().to_path_buf();
    tokio::task::spawn_blocking(move || {
        credentials::set_curseforge_scan_consent(&directory, allowed)
    })
    .await
    .map_err(|_| "保存扫描授权未完成，请重试。".to_string())?
}

#[tauri::command]
pub async fn clear_curseforge_credential(
    state: State<'_, AppState>,
) -> Result<CredentialStatus, String> {
    let directory = state.data_dir().to_path_buf();
    tokio::task::spawn_blocking(move || credentials::clear_curseforge_credential(&directory))
        .await
        .map_err(|_| "移除本机凭据未完成，请重试。".to_string())?
}
