//! 固定来源接口与逐跳白名单下载；凭据仅发送到官方固定 API。

use std::future::Future;
use std::path::Path;
use std::time::Duration;

use reqwest::{Client, Response, Url};
use serde::Deserialize;
use tokio::io::AsyncWriteExt;

use super::archive::{DownloadFile, PendingFile};
use super::model::{ImportCallbacks, ImportCredentials, ImportFormat};
use super::safety::{self, ExpectedHash, MAX_FILE};

const OFFICIAL: &str = "https://api.curseforge.com/v1";
const CURSEFORGE_MINECRAFT_GAME_ID: u64 = 432;
const METADATA_LIMIT: usize = 2 * 1024 * 1024;
const MANUAL_IMPORT: &str =
    "未跳过该必需文件；已完成进度保留。可使用 CurseForge 官方客户端安装后，从本地实例继续。";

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
        .timeout(Duration::from_secs(180))
        .user_agent("MCServerTool/pack-import")
        .build()
        .map_err(|_| "无法创建导入下载连接".into())
}

pub(super) async fn resolve(
    client: &Client,
    pending: &PendingFile,
    credentials: &ImportCredentials,
    callbacks: &ImportCallbacks,
) -> Result<DownloadFile, String> {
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
                    format!("CurseForge 自动导入需要本机密钥，以核实官方文件身份。{MANUAL_IMPORT}")
                })?;
            cf_resolve(client, *project_id, *file_id, key, callbacks)
                .await
                .map_err(|error| {
                    add_context(error, |error| {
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
) -> Result<DownloadFile, String> {
    let bytes = official_api_bytes(
        client,
        &format!("{OFFICIAL}/mods/{project}/files/{file}"),
        key,
        callbacks,
    )
    .await?;
    let project_bytes = official_api_bytes(
        client,
        &format!("{OFFICIAL}/mods/{project}"),
        key,
        callbacks,
    )
    .await?;
    parse_official_file(&bytes, &project_bytes, project, file)
}

pub(super) fn parse_official_file(
    bytes: &[u8],
    project_bytes: &[u8],
    project: u64,
    file: u64,
) -> Result<DownloadFile, String> {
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
    if value.file_length > MAX_FILE {
        return Err("平台文件超过 512 MiB 上限".into());
    }
    let url = value
        .download_url
        .ok_or("平台未提供可下载地址，可能限制第三方下载；不会推导绕过地址")?;
    source_url(&url, ImportFormat::Curseforge)?;
    // 官方 API 的 SHA-1 仅作官方 HTTPS 工件传输校验，不用于信任镜像或旧的本地副本。
    let mut hashes = value.hashes.iter().filter(|hash| hash.algo == 1);
    let hash = hashes.next().ok_or("平台未提供受支持的 SHA-1 文件摘要")?;
    if hashes.next().is_some() {
        return Err("平台返回了不唯一的 SHA-1 文件摘要".into());
    }
    let hash = ExpectedHash::parse("sha1", &hash.value)?;
    let response: Envelope<CfProject> =
        serde_json::from_slice(project_bytes).map_err(|_| "平台项目信息不完整或格式异常")?;
    if response.data.id != project || response.data.game_id != CURSEFORGE_MINECRAFT_GAME_ID {
        return Err("平台项目身份不符".into());
    }
    if response.data.allow_mod_distribution != Some(true) {
        return Err("平台未确认允许第三方分发，无法自动导入该必需文件".into());
    }
    let directory = match response.data.class_id {
        Some(6) => "mods",
        Some(12) => "resourcepacks",
        Some(6552) => "shaderpacks",
        _ => return Err("平台项目类型缺失或暂不支持，未将文件错误放入模组目录".into()),
    };
    let name = safety::relative(&value.file_name)?;
    if name.components().count() != 1 {
        return Err("平台文件名包含目录，已拒绝".into());
    }
    Ok(DownloadFile {
        source: ImportFormat::Curseforge,
        path: format!("{directory}/{}", value.file_name),
        size: value.file_length,
        hash,
        urls: vec![url],
    })
}

async fn official_api_bytes(
    client: &Client,
    raw: &str,
    key: &str,
    callbacks: &ImportCallbacks,
) -> Result<Vec<u8>, String> {
    let url = trusted_url(raw, UrlRole::OfficialApi)?;
    let mut value = reqwest::header::HeaderValue::from_str(key)
        .map_err(|_| "本机平台密钥格式无效".to_string())?;
    value.set_sensitive(true);
    let request = client.get(url).header("x-api-key", value);
    // API 不接受重定向，避免凭据随跳转传播；错误中不输出 reqwest URL 或请求头。
    let mut response = cancellable(request.send(), callbacks)
        .await?
        .map_err(|_| "平台接口连接失败".to_string())?;
    if response.status().is_redirection() {
        return Err("平台接口返回重定向，已拒绝转发凭据".into());
    }
    if !response.status().is_success() {
        return Err(match response.status().as_u16() {
            401 | 403 => "平台拒绝访问或限制第三方下载",
            404 => "平台未找到指定文件",
            429 => "平台限流，请稍后重试",
            _ => "平台接口暂时不可用",
        }
        .into());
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
        match transfer(client, url, &target, staging, file, callbacks).await {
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
) -> Result<(), String> {
    let mut response = response(client, url, expected.source, callbacks).await?;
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
        while let Some(chunk) = cancellable(response.chunk(), callbacks)
            .await?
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
            move || safety::commit(&temporary, &target)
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
