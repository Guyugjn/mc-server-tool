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

const MIRROR: &str = "https://mod.mcimirror.top/curseforge/v1";
const OFFICIAL: &str = "https://api.curseforge.com/v1";
const METADATA_LIMIT: usize = 2 * 1024 * 1024;

#[derive(Clone, Copy)]
pub(super) enum UrlRole {
    File,
    Api,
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
        UrlRole::Api => matches!(host, "api.curseforge.com" | "mod.mcimirror.top"),
        UrlRole::File => matches!(
            host,
            "cdn.modrinth.com"
                | "edge.forgecdn.net"
                | "media.forgecdn.net"
                | "mediafilez.forgecdn.net"
                | "mod.mcimirror.top"
        ),
    };
    if !allowed || url.query().is_some() {
        return Err("整合包下载地址不在可信来源名单内".into());
    }
    Ok(url)
}

pub(super) fn client() -> Result<Client, String> {
    Client::builder()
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
            // 先尝试无密钥镜像；只有官方 API 请求才可能携带凭据。
            match cf_resolve(client, MIRROR, *project_id, *file_id, None, callbacks).await {
                Ok(file) => Ok(file),
                Err(error) if error == super::pipeline::CANCELLED || (callbacks.cancel)() => {
                    Err(error)
                }
                Err(mirror_error) => {
                    let Some(key) = credentials
                        .curseforge_api_key
                        .as_deref()
                        .filter(|key| !key.trim().is_empty())
                    else {
                        return Err(format!(
                            "CurseForge 镜像无法完成文件解析：{mirror_error}。官方备用需要本机密钥设置；未跳过该文件，已完成进度保留。"
                        ));
                    };
                    cf_resolve(client, OFFICIAL, *project_id, *file_id, Some(key), callbacks).await
                        .map_err(|error| add_context(error, |error| format!("CurseForge 镜像与官方均未完成文件解析：{error}。未跳过该文件，已完成进度保留。")))
                }
            }
        }
    }
}

/// 镜像给出元数据但实际下载失败时，仍只通过官方元数据备用，不推导下载链接。
pub(super) async fn official_fallback(
    client: &Client,
    pending: &PendingFile,
    credentials: &ImportCredentials,
    callbacks: &ImportCallbacks,
) -> Result<DownloadFile, String> {
    let PendingFile::Curseforge {
        project_id,
        file_id,
    } = pending
    else {
        return Err("文件下载失败，已保留当前导入进度".into());
    };
    let key = credentials
        .curseforge_api_key
        .as_deref()
        .filter(|key| !key.trim().is_empty())
        .ok_or("镜像文件下载失败，官方备用需要本机密钥；未跳过该必需文件")?;
    cf_resolve(
        client,
        OFFICIAL,
        *project_id,
        *file_id,
        Some(key),
        callbacks,
    )
    .await
}

#[derive(Deserialize)]
struct Envelope<T> {
    data: T,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CfFile {
    id: u64,
    mod_id: u64,
    file_name: String,
    file_length: u64,
    download_url: Option<String>,
    hashes: Vec<CfHash>,
    #[serde(default)]
    is_available: Option<bool>,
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
    class_id: Option<u64>,
    #[serde(default)]
    allow_mod_distribution: Option<bool>,
}

async fn cf_resolve(
    client: &Client,
    base: &str,
    project: u64,
    file: u64,
    key: Option<&str>,
    callbacks: &ImportCallbacks,
) -> Result<DownloadFile, String> {
    let bytes = api_bytes(
        client,
        &format!("{base}/mods/{project}/files/{file}"),
        key,
        callbacks,
    )
    .await?;
    let response: Envelope<CfFile> =
        serde_json::from_slice(&bytes).map_err(|_| "平台文件信息不完整或格式异常")?;
    let value = response.data;
    if value.id != file || value.mod_id != project {
        return Err("平台返回的文件身份与整合包不符".into());
    }
    if value.is_available == Some(false) {
        return Err("平台声明该文件当前不可用".into());
    }
    if value.file_length > MAX_FILE {
        return Err("平台文件超过 512 MiB 上限".into());
    }
    let url = value
        .download_url
        .ok_or("平台未提供可下载地址，可能限制第三方下载；不会推导绕过地址")?;
    source_url(&url, ImportFormat::Curseforge)?;
    let hash = value
        .hashes
        .iter()
        .find(|hash| hash.algo == 1)
        .ok_or("平台未提供受支持的 SHA-1 文件摘要")?;
    let hash = ExpectedHash::parse("sha1", &hash.value)?;
    let bytes = api_bytes(client, &format!("{base}/mods/{project}"), key, callbacks).await?;
    let response: Envelope<CfProject> =
        serde_json::from_slice(&bytes).map_err(|_| "平台项目信息不完整或格式异常")?;
    if response.data.id != project {
        return Err("平台项目身份不符".into());
    }
    if response.data.allow_mod_distribution == Some(false) {
        return Err("平台项目限制第三方分发，无法自动导入该必需文件".into());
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

async fn api_bytes(
    client: &Client,
    raw: &str,
    key: Option<&str>,
    callbacks: &ImportCallbacks,
) -> Result<Vec<u8>, String> {
    let url = trusted_url(raw, UrlRole::Api)?;
    let mut request = client.get(url.clone());
    if let Some(key) = key {
        if url.host_str() != Some("api.curseforge.com") {
            return Err("禁止向镜像发送官方凭据".into());
        }
        let mut value = reqwest::header::HeaderValue::from_str(key)
            .map_err(|_| "本机平台密钥格式无效".to_string())?;
        value.set_sensitive(true);
        request = request.header("x-api-key", value);
    }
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
            Some(
                "edge.forgecdn.net"
                    | "media.forgecdn.net"
                    | "mediafilez.forgecdn.net"
                    | "mod.mcimirror.top"
            )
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

pub(super) async fn obtain_with_fallback(
    client: &Client,
    root: &Path,
    staging: &safety::Staging,
    pending: &PendingFile,
    file: &DownloadFile,
    credentials: &ImportCredentials,
    callbacks: &ImportCallbacks,
) -> Result<bool, String> {
    match obtain(client, root, staging, file, callbacks).await {
        Ok(reused) => Ok(reused),
        Err(original) if original == super::pipeline::CANCELLED || (callbacks.cancel)() => {
            Err(original)
        }
        Err(original) if matches!(pending, PendingFile::Curseforge { .. }) => {
            let fallback = official_fallback(client, pending, credentials, callbacks)
                .await
                .map_err(|error| {
                    add_context(error, |error| {
                        format!("镜像下载未完成：{original}；官方备用未完成：{error}")
                    })
                })?;
            if fallback.path != file.path
                || fallback.size != file.size
                || fallback.hash != file.hash
            {
                return Err("镜像与官方文件身份或内容摘要不一致，未自动替换".into());
            }
            obtain(client, root, staging, &fallback, callbacks).await
        }
        Err(error) => Err(error),
    }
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
