//! 固定来源接口与逐跳白名单下载；凭据仅发送到官方固定 API。

use std::collections::HashMap;
use std::future::Future;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use reqwest::{Client, Response, Url};
use serde::Deserialize;
use tokio::io::AsyncWriteExt;

use super::archive::{DownloadFile, PendingFile};
use super::model::{ImportCallbacks, ImportCredentials, ImportError, ImportFormat};
use super::safety::{self, ExpectedHash, MAX_FILE};

const OFFICIAL: &str = "https://api.curseforge.com/v1";
const CURSEFORGE_MINECRAFT_GAME_ID: u64 = 432;
// 官方 REST API 的 HashAlgo 仅定义 1（SHA-1）与 2（MD5）。
const CURSEFORGE_SHA1: u32 = 1;
pub(super) const CURSEFORGE_INTEGRITY_NOTICE: &str = "CurseForge 文件仅从官方 HTTPS 下载，按官方长度和 SHA-1 校验传输一致性。SHA-1 不能独立证明文件真实性，不用于复用旧副本。";
const METADATA_LIMIT: usize = 2 * 1024 * 1024;
const MANUAL_IMPORT: &str =
    "未跳过该必需文件；已完成进度保留。可使用 CurseForge 官方客户端安装后，从本地实例继续。";
pub(super) const MAX_METADATA_REQUESTS: usize = 1024;
pub(super) const METADATA_BUDGET: Duration = Duration::from_mins(2);
pub(super) const DOWNLOAD_BUDGET: Duration = Duration::from_hours(1);

type ProjectSlot = Arc<tokio::sync::OnceCell<CfProject>>;

pub(super) struct MetadataBudget {
    deadline: tokio::time::Instant,
    requests: std::sync::atomic::AtomicUsize,
    projects: tokio::sync::Mutex<HashMap<u64, ProjectSlot>>,
}

impl MetadataBudget {
    pub(super) fn new() -> Self {
        Self {
            deadline: tokio::time::Instant::now() + METADATA_BUDGET,
            requests: std::sync::atomic::AtomicUsize::new(0),
            projects: tokio::sync::Mutex::default(),
        }
    }

    pub(super) fn reserve(&self) -> Result<(), ImportError> {
        if tokio::time::Instant::now() >= self.deadline {
            return Err(Self::timeout());
        }
        let count = self
            .requests
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if count >= MAX_METADATA_REQUESTS {
            return Err(ImportError::action_required(
                "CurseForge 元数据查询已达到本次导入的请求预算，请用官方客户端安装，再从本地实例继续",
            ));
        }
        Ok(())
    }

    pub(super) fn timeout() -> ImportError {
        ImportError::Retry(
            "CurseForge 元数据查询已达到本次导入的时间预算，请稍后重试，或改用官方客户端".into(),
        )
    }

    pub(super) fn deadline(&self) -> tokio::time::Instant {
        self.deadline
    }

    async fn project(&self, id: u64) -> ProjectSlot {
        self.projects.lock().await.entry(id).or_default().clone()
    }
}

#[derive(Clone, Copy)]
pub(super) enum UrlRole {
    File,
    OfficialApi,
}

pub(super) fn trusted_url(raw: &str, role: UrlRole) -> Result<Url, String> {
    let url = Url::parse(raw).map_err(|_| "下载地址格式不正确".to_string())?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || url.port_or_known_default() != Some(443)
    {
        return Err("下载仅接受不含身份信息的可信 HTTPS 地址".into());
    }
    let host = url.host_str().ok_or("下载地址缺少主机")?;
    let allowed = match role {
        UrlRole::OfficialApi => host == "api.curseforge.com",
        UrlRole::File => matches!(
            host,
            "cdn.modrinth.com"
                | "edge.forgecdn.net"
                | "media.forgecdn.net"
                | "mediafilez.forgecdn.net"
        ),
    };
    if !allowed || url.query().is_some() {
        return Err("整合包下载地址不在可信来源名单内".into());
    }
    Ok(url)
}

pub(super) fn client() -> Result<Client, String> {
    Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_mins(3))
        .user_agent("MCServerTool/pack-import")
        .build()
        .map_err(|_| "无法创建导入下载连接".into())
}

pub(super) async fn resolve(
    client: &Client,
    pending: &PendingFile,
    credentials: &ImportCredentials,
    callbacks: &ImportCallbacks,
    budget: &MetadataBudget,
) -> Result<DownloadFile, ImportError> {
    match pending {
        PendingFile::Mrpack(file) => Ok(file.clone()),
        PendingFile::Curseforge {
            project_id,
            file_id,
        } => {
            let key = credentials
                .curseforge_api_key
                .as_deref()
                .filter(|key| !key.trim().is_empty())
                .ok_or_else(|| {
                    ImportError::action_required(format!(
                        "CurseForge 自动导入需要本机密钥，以核实官方文件身份。{MANUAL_IMPORT}"
                    ))
                })?;
            cf_resolve(client, *project_id, *file_id, key, callbacks, budget)
                .await
                .map_err(|error| {
                    error.with_context(|error| {
                        format!("未能核实 CurseForge 官方文件信息：{error}。{MANUAL_IMPORT}")
                    })
                })
        }
    }
}
#[derive(Deserialize)]
struct Envelope<T> {
    data: T,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CfFile {
    id: u64,
    game_id: u64,
    mod_id: u64,
    file_name: String,
    file_length: u64,
    download_url: Option<String>,
    hashes: Vec<CfHash>,
    is_available: bool,
}
#[derive(Deserialize)]
struct CfHash {
    value: String,
    algo: u32,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CfProject {
    id: u64,
    game_id: u64,
    class_id: Option<u64>,
    #[serde(default)]
    allow_mod_distribution: Option<bool>,
}

async fn cf_resolve(
    client: &Client,
    project: u64,
    file: u64,
    key: &str,
    callbacks: &ImportCallbacks,
    budget: &MetadataBudget,
) -> Result<DownloadFile, ImportError> {
    let bytes = official_api_bytes(
        client,
        &format!("{OFFICIAL}/mods/{project}/files/{file}"),
        key,
        callbacks,
        budget,
    )
    .await?;
    let file = parse_file(&bytes, project, file).map_err(ImportError::action_required)?;
    let slot = budget.project(project).await;
    let metadata = slot
        .get_or_try_init(|| async {
            let bytes = official_api_bytes(
                client,
                &format!("{OFFICIAL}/mods/{project}"),
                key,
                callbacks,
                budget,
            )
            .await?;
            parse_project(&bytes).map_err(ImportError::action_required)
        })
        .await?;
    target_for_project(file, metadata, project).map_err(ImportError::action_required)
}

#[cfg(test)]
pub(super) fn parse_official_file(
    bytes: &[u8],
    project_bytes: &[u8],
    project: u64,
    file: u64,
) -> Result<DownloadFile, String> {
    target_for_project(
        parse_file(bytes, project, file)?,
        &parse_project(project_bytes)?,
        project,
    )
}

fn parse_project(bytes: &[u8]) -> Result<CfProject, String> {
    let response: Envelope<CfProject> =
        serde_json::from_slice(bytes).map_err(|_| "平台项目信息不完整或格式异常")?;
    Ok(response.data)
}

fn parse_file(bytes: &[u8], project: u64, file: u64) -> Result<DownloadFile, String> {
    let response: Envelope<CfFile> =
        serde_json::from_slice(bytes).map_err(|_| "平台文件信息不完整或格式异常")?;
    let value = response.data;
    if value.id != file || value.mod_id != project || value.game_id != CURSEFORGE_MINECRAFT_GAME_ID
    {
        return Err("平台返回的文件身份与整合包不符".into());
    }
    if !value.is_available {
        return Err("平台声明该文件当前不可用".into());
    }
    if !(1..=MAX_FILE).contains(&value.file_length) {
        return Err("平台文件大小必须大于零且不超过 512 MiB".into());
    }
    let url = value
        .download_url
        .ok_or("平台未提供可下载地址，可能限制第三方下载；不会推导绕过地址")?;
    source_url(&url, ImportFormat::Curseforge)?;
    // 官方 API 的 SHA-1 仅作官方 HTTPS 工件传输校验，不用于信任镜像或旧的本地副本。
    let mut hashes = value
        .hashes
        .iter()
        .filter(|hash| hash.algo == CURSEFORGE_SHA1);
    let hash = hashes.next().ok_or("平台未提供受支持的 SHA-1 文件摘要")?;
    if hashes.next().is_some() {
        return Err("平台返回了不唯一的 SHA-1 文件摘要".into());
    }
    let hash = ExpectedHash::parse("sha1", &hash.value)?;
    let name = safety::relative(&value.file_name)?;
    if name.components().count() != 1 {
        return Err("平台文件名包含目录，已拒绝".into());
    }
    Ok(DownloadFile {
        source: ImportFormat::Curseforge,
        path: value.file_name,
        size: value.file_length,
        hash,
        urls: vec![url],
    })
}

fn target_for_project(
    mut file: DownloadFile,
    info: &CfProject,
    project: u64,
) -> Result<DownloadFile, String> {
    if info.id != project || info.game_id != CURSEFORGE_MINECRAFT_GAME_ID {
        return Err("平台项目身份不符".into());
    }
    if info.allow_mod_distribution != Some(true) {
        return Err("平台未确认允许第三方分发，无法自动导入该必需文件".into());
    }
    let directory = match info.class_id {
        Some(6) => "mods",
        Some(12) => "resourcepacks",
        Some(6552) => "shaderpacks",
        _ => return Err("平台项目类型缺失或暂不支持，未将文件错误放入模组目录".into()),
    };
    file.path = format!("{directory}/{}", file.path);
    Ok(file)
}

async fn official_api_bytes(
    client: &Client,
    raw: &str,
    key: &str,
    callbacks: &ImportCallbacks,
    budget: &MetadataBudget,
) -> Result<Vec<u8>, ImportError> {
    if (callbacks.cancel)() {
        return Err(ImportError::Cancelled);
    }
    budget.reserve()?;
    let url = trusted_url(raw, UrlRole::OfficialApi).map_err(ImportError::action_required)?;
    let mut value = reqwest::header::HeaderValue::from_str(key)
        .map_err(|_| ImportError::action_required("本机平台密钥格式无效"))?;
    value.set_sensitive(true);
    let request = client.get(url).header("x-api-key", value);
    tokio::time::timeout_at(
        budget.deadline(),
        read_official_response(request, callbacks),
    )
    .await
    .map_err(|_| MetadataBudget::timeout())?
}

async fn read_official_response(
    request: reqwest::RequestBuilder,
    callbacks: &ImportCallbacks,
) -> Result<Vec<u8>, ImportError> {
    // API 不接受重定向，避免凭据随跳转传播；错误中不输出 reqwest URL 或请求头。
    let mut response = cancellable(request.send(), callbacks)
        .await?
        .map_err(|_| "平台接口连接失败".to_string())?;
    if response.status().is_redirection() {
        return Err(ImportError::action_required(
            "平台接口返回重定向，已拒绝转发凭据",
        ));
    }
    if !response.status().is_success() {
        return Err(metadata_status(response.status()));
    }
    if response
        .content_length()
        .is_some_and(|size| size > METADATA_LIMIT as u64)
    {
        return Err("平台接口响应超过上限".into());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = cancellable(response.chunk(), callbacks)
        .await?
        .map_err(|_| "读取平台接口失败")?
    {
        if bytes.len().saturating_add(chunk.len()) > METADATA_LIMIT {
            return Err("平台接口响应超过上限".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

fn metadata_status(status: reqwest::StatusCode) -> ImportError {
    match status.as_u16() {
        401 | 403 => {
            ImportError::action_required("平台拒绝访问或限制第三方下载，请检查密钥或改用官方客户端")
        }
        404 => ImportError::action_required("平台未找到指定文件，请核对清单或更换整合包"),
        429 => ImportError::Retry("平台限流，请稍后重试".into()),
        _ => ImportError::Retry("平台接口暂时不可用".into()),
    }
}

pub(super) fn source_url(raw: &str, source: ImportFormat) -> Result<Url, String> {
    let url = trusted_url(raw, UrlRole::File)?;
    let allowed = match source {
        ImportFormat::Mrpack => url.host_str() == Some("cdn.modrinth.com"),
        ImportFormat::Curseforge => matches!(
            url.host_str(),
            Some("edge.forgecdn.net" | "media.forgecdn.net" | "mediafilez.forgecdn.net")
        ),
    };
    if allowed {
        Ok(url)
    } else {
        Err("下载地址属于另一个来源，未跨越来源开关访问".into())
    }
}

async fn response(
    client: &Client,
    raw: &str,
    source: ImportFormat,
    callbacks: &ImportCallbacks,
) -> Result<Response, String> {
    let mut url = source_url(raw, source)?;
    for _ in 0..=5 {
        let response = cancellable(client.get(url.clone()).send(), callbacks)
            .await?
            .map_err(|_| "文件下载连接失败".to_string())?;
        if response.status().is_redirection() {
            let location = response
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|value| value.to_str().ok())
                .ok_or("下载重定向缺少有效目标")?;
            let next = url.join(location).map_err(|_| "下载重定向目标无效")?;
            url = source_url(next.as_str(), source)?;
            continue;
        }
        if !response.status().is_success() {
            return Err("文件下载被平台拒绝或文件不可用；未绕过限制".into());
        }
        return Ok(response);
    }
    Err("文件下载重定向次数超过上限".into())
}

pub(super) async fn obtain(
    client: &Client,
    root: &Path,
    staging: &safety::Staging,
    file: &DownloadFile,
    callbacks: &ImportCallbacks,
    deadline: tokio::time::Instant,
) -> Result<bool, String> {
    let target = super::blocking({
        let root = root.to_path_buf();
        let path = file.path.clone();
        move || safety::target(&root, &path)
    })
    .await?;
    if file.source == ImportFormat::Mrpack {
        let reuse = super::blocking({
            let target = target.clone();
            let expected = file.clone();
            let cancel = callbacks.cancel.clone();
            move || safety::verified(&target, expected.size, &expected.hash, &*cancel)
        })
        .await?;
        if reuse {
            return Ok(true);
        }
    }
    let mut last_error = "文件没有可用的下载地址".to_string();
    for url in &file.urls {
        if (callbacks.cancel)() {
            return Err(super::pipeline::CANCELLED.into());
        }
        if tokio::time::Instant::now() >= deadline {
            return Err("文件下载已达到本次导入的时间预算，已验证文件保留供重试".into());
        }
        match transfer(client, url, &target, staging, file, callbacks, deadline).await {
            Ok(()) => return Ok(false),
            Err(error) if error == super::pipeline::CANCELLED || (callbacks.cancel)() => {
                return Err(error);
            }
            Err(error) => last_error = error,
        }
    }
    if file.source == ImportFormat::Curseforge {
        return Err(add_context(last_error, |error| {
            format!("CurseForge 官方下载未完成：{error}。{MANUAL_IMPORT}")
        }));
    }
    Err(last_error)
}

async fn transfer(
    client: &Client,
    url: &str,
    target: &Path,
    staging: &safety::Staging,
    expected: &DownloadFile,
    callbacks: &ImportCallbacks,
    deadline: tokio::time::Instant,
) -> Result<(), String> {
    let timed_out = || "文件下载已达到本次导入的时间预算，已验证文件保留供重试".to_owned();
    let mut response =
        tokio::time::timeout_at(deadline, response(client, url, expected.source, callbacks))
            .await
            .map_err(|_| timed_out())??;
    if response
        .content_length()
        .is_some_and(|size| size != expected.size)
    {
        return Err("下载响应体积与平台清单不符".into());
    }
    let (temporary, handle) = super::blocking({
        let staging = staging.clone();
        move || staging.new_temp()
    })
    .await?;
    let mut output = tokio::fs::File::from_std(handle);
    let result = async {
        let mut total = 0_u64;
        while let Some(chunk) =
            tokio::time::timeout_at(deadline, cancellable(response.chunk(), callbacks))
                .await
                .map_err(|_| timed_out())??
                .map_err(|_| "读取下载内容失败")?
        {
            total = total
                .checked_add(chunk.len() as u64)
                .ok_or("下载体积溢出")?;
            if total > expected.size || total > MAX_FILE {
                return Err("下载实际体积超过清单或大小上限".into());
            }
            output
                .write_all(&chunk)
                .await
                .map_err(|_| "写入导入临时文件失败")?;
        }
        if total != expected.size {
            return Err("下载提前结束，必需文件未完成".into());
        }
        output.sync_all().await.map_err(|_| "保存下载文件失败")?;
        drop(output);
        let valid = super::blocking({
            let temporary = temporary.clone();
            let expected = expected.clone();
            let cancel = callbacks.cancel.clone();
            move || safety::verified(&temporary, expected.size, &expected.hash, &*cancel)
        })
        .await?;
        if !valid {
            return Err("下载文件摘要校验失败，未导入".into());
        }
        super::blocking({
            let temporary = temporary.clone();
            let target = target.to_path_buf();
            let cancel = callbacks.cancel.clone();
            move || {
                if cancel() {
                    return Err(super::pipeline::CANCELLED.into());
                }
                safety::commit(&temporary, &target)
            }
        })
        .await
    }
    .await;
    if result.is_err() {
        let _ = tokio::fs::remove_file(temporary).await;
    }
    result
}

fn add_context(error: String, context: impl FnOnce(&str) -> String) -> String {
    if error == super::pipeline::CANCELLED {
        error
    } else {
        context(&error)
    }
}

async fn cancellable<T>(
    future: impl Future<Output = T>,
    callbacks: &ImportCallbacks,
) -> Result<T, String> {
    tokio::pin!(future);
    loop {
        if (callbacks.cancel)() {
            return Err(super::pipeline::CANCELLED.into());
        }
        tokio::select! {
            value = &mut future => return Ok(value),
            () = tokio::time::sleep(Duration::from_millis(100)) => {},
        }
    }
}

#[cfg(test)]
mod metadata_tests {
    use super::*;

    #[tokio::test]
    async fn 同一项目共享同轮查询槽且请求数不能超过预算() {
        let budget = MetadataBudget::new();
        let (first, second, other) =
            tokio::join!(budget.project(1), budget.project(1), budget.project(2));
        assert!(Arc::ptr_eq(&first, &second));
        assert!(!Arc::ptr_eq(&first, &other));
        for _ in 0..MAX_METADATA_REQUESTS {
            budget.reserve().unwrap();
        }
        assert!(!budget.reserve().unwrap_err().retryable());
        let expired = MetadataBudget {
            deadline: tokio::time::Instant::now(),
            ..MetadataBudget::new()
        };
        let timeout = expired.reserve().unwrap_err();
        assert!(timeout.retryable());
        assert!(timeout.to_string().contains("时间预算"));
    }

    #[test]
    fn 平台限流和临时异常可重试但授权和缺件需要处理() {
        for (status, retryable) in [
            (401, false),
            (403, false),
            (404, false),
            (429, true),
            (503, true),
        ] {
            assert_eq!(
                metadata_status(reqwest::StatusCode::from_u16(status).unwrap()).retryable(),
                retryable
            );
        }
    }
}
