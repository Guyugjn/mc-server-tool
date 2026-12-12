//! 已有官方摘要的 JAR 有界下载。不接受前端指定下载地址。

use super::{
    BytesFn, CancelFn, ExpectedDigest, InstallError, ProgressFn, digest_matches, is_version_char,
    verify_jar_structure, verify_zip_magic, wait_for_cancel,
};
use reqwest::{Client, Response, StatusCode, header};
use std::path::Path;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::time::Instant;

mod pinned;
pub(super) use pinned::PinnedDirectory;

#[cfg(test)]
mod tests;

const MIRROR: &str = "https://mirrors.qlu.edu.cn/bmclapi";
const BLOCK: u64 = 1024 * 1024;
const PARALLEL_THRESHOLD: u64 = 2 * BLOCK;

pub(super) struct Download<'a> {
    pub url: &'a str,
    pub installer_mirror: bool,
    pub expected: &'a ExpectedDigest,
    pub max_bytes: u64,
    pub label: &'a str,
    pub cancel: CancelFn<'a>,
    pub progress: ProgressFn<'a>,
    pub on_bytes: BytesFn<'a>,
}

/// 从已核验的官方元数据派生；网络失败时才允许继续交由官方安装器。
pub(super) struct RuntimeDownload<'a> {
    pub url: &'a str,
    pub expected: &'a ExpectedDigest,
    pub size: u64,
    pub label: &'a str,
    pub cancel: CancelFn<'a>,
    pub progress: ProgressFn<'a>,
    pub deadline: Instant,
}

/// 只认与上层构造器逐字相同的安装器坐标；不镜像元数据、摘要及其他 Maven 工件。
fn mirror_url(enabled: bool, url: &str) -> Option<String> {
    if !enabled {
        return None;
    }
    for (official, coordinate, name) in [
        (super::FORGE_MAVEN, "net/minecraftforge/forge", "forge"),
        (super::NEOFORGE_MAVEN, "net/neoforged/neoforge", "neoforge"),
    ] {
        let Some(rest) = url.strip_prefix(official).and_then(|s| s.strip_prefix('/')) else {
            continue;
        };
        let (v, file) = rest.split_once('/')?;
        if !v.is_empty()
            && v.len() <= 2 * super::MAX_VERSION_LEN + 1
            && !v.starts_with('.')
            && v.chars().all(is_version_char)
            && file == format!("{name}-{v}-installer.jar")
        {
            return Some(format!("{MIRROR}/{coordinate}/{rest}"));
        }
    }
    None
}

#[derive(Debug)]
enum Failure {
    /// 仅网络超时、中断和暂时性 HTTP 状态可在同源重试一次。
    Transient(String),
    /// 来源拒绝、重定向、坏数据等：不在同源重试，可回到独立官方来源。
    Source(String),
    /// 磁盘、取消或可信工件自身无效：换源无益。
    Stop(InstallError),
    RangeIgnored,
}

impl Failure {
    fn detail(&self) -> &str {
        match self {
            Self::RangeIgnored => "不支持分片下载",
            Self::Transient(s)
            | Self::Source(s)
            | Self::Stop(InstallError::Cancelled(s) | InstallError::Failed(s)) => s,
        }
    }
    fn install_error(self) -> InstallError {
        match self {
            Self::Stop(e) => e,
            other => InstallError::Failed(other.detail().to_owned()),
        }
    }
}

type Result<T> = std::result::Result<T, Failure>;
fn local(e: std::io::Error) -> Failure {
    Failure::Stop(format!("保存安装器临时文件失败：{e}").into())
}
fn cancelled() -> Failure {
    Failure::Stop(InstallError::Cancelled("已取消安装器下载。".into()))
}
fn active(cancel: CancelFn<'_>) -> Result<()> {
    if cancel() { Err(cancelled()) } else { Ok(()) }
}

/// 临时文件与目标同一目录。临时路径守卫只清理自己创建的文件。
async fn create_part(dest: &Path) -> Result<(tempfile::TempPath, tokio::fs::File)> {
    let dir = dest
        .parent()
        .ok_or_else(|| Failure::Stop("目标缺少父目录。".to_owned().into()))?
        .to_owned();
    let (file, part) = tokio::task::spawn_blocking(move || {
        tempfile::Builder::new()
            .prefix(".installer-")
            .suffix(".part")
            .tempfile_in(dir)
            .map(tempfile::NamedTempFile::into_parts)
            .map_err(local)
    })
    .await
    .map_err(|e| Failure::Stop(format!("创建临时文件任务失败：{e}").into()))??;
    Ok((part, tokio::fs::File::from_std(file)))
}

pub(super) async fn download_to(
    client: &Client,
    dl: &Download<'_>,
    dest: &Path,
) -> std::result::Result<u64, InstallError> {
    let mirror = mirror_url(dl.installer_mirror, dl.url);
    download_sources(client, dl, dest, mirror.as_deref()).await
}

pub(super) async fn download_runtime(
    client: &Client,
    asset: &RuntimeDownload<'_>,
    dest: &Path,
) -> std::result::Result<bool, InstallError> {
    let dl = Download {
        url: asset.url,
        installer_mirror: false,
        expected: asset.expected,
        max_bytes: asset.size,
        label: asset.label,
        cancel: asset.cancel,
        progress: asset.progress,
        on_bytes: &|_, _| {},
    };
    let transport = Transport {
        exact_size: Some(asset.size),
        deadline: Some(asset.deadline),
    };
    match transfer_sources(client, &dl, dest, None, transport).await {
        Ok(_) => Ok(true),
        Err(Failure::Stop(error)) => Err(error),
        Err(error) => {
            (asset.progress)(&format!(
                "{}未能提前下载，将由官方安装器处理：{}",
                asset.label,
                error.detail()
            ));
            Ok(false)
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Transport {
    exact_size: Option<u64>,
    deadline: Option<Instant>,
}

async fn download_sources(
    client: &Client,
    dl: &Download<'_>,
    dest: &Path,
    mirror: Option<&str>,
) -> std::result::Result<u64, InstallError> {
    transfer_sources(client, dl, dest, mirror, Transport::default())
        .await
        .map_err(Failure::install_error)
}

async fn transfer_sources(
    client: &Client,
    dl: &Download<'_>,
    dest: &Path,
    mirror: Option<&str>,
    transport: Transport,
) -> Result<u64> {
    active(dl.cancel)?;
    let mirror = match dl.expected {
        ExpectedDigest::Sha256(_) => mirror,
        ExpectedDigest::Sha1(_) => {
            (dl.progress)(&format!(
                "{}仅有官方 SHA-1，只从官方 HTTPS 下载；SHA-1 仅核对传输一致性，不能独立证明文件真实性。",
                dl.label,
            ));
            None
        }
    };
    let dest = dest.to_owned();
    let (_fixed_parent, dest) = tokio::task::spawn_blocking(move || {
        let parent = dest.parent().ok_or("目标缺少父目录。")?;
        let dir = PinnedDirectory::existing(parent)?;
        let name = dest.file_name().ok_or("缺少有效文件名。")?;
        let dest = dir.path().join(name);
        super::supervise_destination(&dest)?;
        Ok::<_, String>((dir, dest))
    })
    .await
    .map_err(|error| Failure::Stop(format!("固定下载目录任务失败：{error}").into()))?
    .map_err(|error| Failure::Stop(error.into()))?;
    for (source, url) in mirror
        .map(|u| ("镜像", u))
        .into_iter()
        .chain(std::iter::once(("官方", dl.url)))
    {
        for attempt in 0..2 {
            active(dl.cancel)?;
            if transport
                .deadline
                .is_some_and(|until| Instant::now() >= until)
            {
                return Err(Failure::Source("运行资源预取时间已用尽。".into()));
            }
            (dl.progress)(&format!("正在从{source}下载{}…", dl.label));
            let file_timeout = if let Some(until) = transport.deadline {
                Duration::from_secs(35).min(until.saturating_duration_since(Instant::now()))
            } else {
                super::REQUEST_TIMEOUT
            };
            let (part, file) = create_part(&dest).await?;
            let path: &Path = part.as_ref();
            let result = tokio::time::timeout(
                file_timeout,
                fetch(client, dl, url, file, transport.exact_size),
            )
            .await
            .unwrap_or_else(|_| Err(Failure::Transient("文件传输超时。".into())));
            let error = match result {
                Ok(written) => {
                    #[cfg(windows)]
                    let locked = if transport.exact_size.is_some() {
                        let path = path.to_owned();
                        Some(
                            tokio::task::spawn_blocking(move || pinned::read_staged(&path))
                                .await
                                .map_err(|error| {
                                    Failure::Stop(format!("固定临时文件任务失败：{error}").into())
                                })?
                                .map_err(|error| Failure::Stop(error.into()))?,
                        )
                    } else {
                        None
                    };
                    if digest_matches(path, dl.expected, dl.cancel)
                        .await
                        .map_err(Failure::Stop)?
                    {
                        if let Err(error) = verify_zip_magic(path).await {
                            return Err(Failure::Stop(error.into()));
                        }
                        verify_jar_structure(path)
                            .await
                            .map_err(|error| Failure::Stop(error.into()))?;
                        active(dl.cancel)?;
                        // 即使下载期间出现同名文件，也不覆盖。
                        tokio::task::spawn_blocking(move || {
                            super::supervise_destination(&dest)?;
                            let publication_error = |error| format!("无法保存文件，目标已存在或输出目录不可写；未覆盖已有文件：{error}");
                            #[cfg(windows)]
                            if let Some(locked) = locked {
                                let source: &Path = part.as_ref();
                                let published = std::fs::hard_link(source, dest);
                                // 先停止保护暂存文件的句柄，再由 TempPath 清理临时目录项。
                                drop(locked);
                                return published.map_err(publication_error);
                            }
                            part.persist_noclobber(dest).map_err(|error| publication_error(error.error))
                        })
                        .await
                        .map_err(|e| Failure::Stop(format!("发布下载文件任务失败：{e}").into()))?
                        .map_err(|error| Failure::Stop(error.into()))?;
                        let algorithm = match dl.expected {
                            ExpectedDigest::Sha256(_) => "SHA-256",
                            ExpectedDigest::Sha1(_) => "SHA-1",
                        };
                        (dl.progress)(&format!(
                            "{}下载完成，已通过官方 {algorithm} 校验。",
                            dl.label
                        ));
                        return Ok(written);
                    }
                    Failure::Source("下载内容与官方文件摘要不一致，已拒绝保存。".into())
                }
                Err(e) => e,
            };
            drop(part);
            match error {
                Failure::Stop(e) => return Err(Failure::Stop(e)),
                Failure::Transient(_) if attempt == 0 && transport.deadline.is_none() => {
                    (dl.progress)(&format!(
                        "{source}暂时不可用，将重试一次：{}",
                        error.detail()
                    ));
                    tokio::select! {
                        () = wait_for_cancel(dl.cancel) => return Err(cancelled()),
                        () = tokio::time::sleep(Duration::from_millis(300)) => (),
                    }
                }
                _ if Some(url) == mirror => {
                    (dl.progress)(&format!("镜像下载未通过，将回到官方：{}", error.detail()));
                    break;
                }
                _ => return Err(error),
            }
        }
    }
    Err(Failure::Source("没有可用下载来源。".into()))
}

async fn request(
    client: &Client,
    url: &str,
    range: Option<(u64, u64)>,
    cancel: CancelFn<'_>,
) -> Result<Response> {
    active(cancel)?;
    let mut req = client.get(url).header(header::ACCEPT_ENCODING, "identity");
    // 这里只消费文件响应，不发送账户凭据，也不解析登录页或人机验证页。
    if let Some((start, end)) = range {
        req = req.header(header::RANGE, format!("bytes={start}-{end}"));
    }
    let response = tokio::select! {
        r = req.send() => r.map_err(|e| Failure::Transient(format!("安装器请求失败：{}", e.without_url())))?,
        () = wait_for_cancel(cancel) => return Err(cancelled()),
    };
    let status = response.status();
    if status == StatusCode::TOO_MANY_REQUESTS {
        return Err(Failure::Source(
            "下载站限流（HTTP 429），本次不再请求该来源。".into(),
        ));
    }
    if matches!(status.as_u16(), 408 | 500 | 502 | 503 | 504) {
        return Err(Failure::Transient(format!("下载站返回 HTTP {status}。")));
    }
    if range.is_some() && matches!(status.as_u16(), 405 | 416) {
        return Err(Failure::RangeIgnored);
    }
    if !matches!(status, StatusCode::OK | StatusCode::PARTIAL_CONTENT) {
        return Err(Failure::Source(format!(
            "下载站返回 HTTP {status}，不跟随跳转或处理验证页。"
        )));
    }
    if response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| {
            v.split(';')
                .next()
                .is_some_and(|m| m.trim().eq_ignore_ascii_case("text/html"))
        })
    {
        return Err(Failure::Source(
            "下载站返回网页而非安装器，不处理验证页。".into(),
        ));
    }
    if response
        .headers()
        .get(header::CONTENT_ENCODING)
        .is_some_and(|v| !v.as_bytes().eq_ignore_ascii_case(b"identity"))
    {
        return Err(Failure::Source("下载站返回未请求的内容编码。".into()));
    }
    Ok(response)
}

fn range_total(resp: &Response, start: u64, end: u64, limit: u64) -> Result<u64> {
    let invalid = || Failure::Source("下载站提供的分片范围或长度不匹配。".into());
    let v = resp
        .headers()
        .get(header::CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        .ok_or_else(invalid)?;
    let (bounds, size) = v
        .strip_prefix("bytes ")
        .and_then(|v| v.split_once('/'))
        .ok_or_else(invalid)?;
    if !size.bytes().all(|b| b.is_ascii_digit())
        || resp.headers().get_all(header::CONTENT_RANGE).iter().count() != 1
    {
        return Err(invalid());
    }
    let total = size.parse::<u64>().map_err(|_| invalid())?;
    if bounds != format!("{start}-{end}")
        || total <= end
        || total > limit
        || resp.content_length().is_some_and(|v| v != end - start + 1)
    {
        return Err(invalid());
    }
    Ok(total)
}

async fn next_chunk(
    resp: &mut Response,
    cancel: CancelFn<'_>,
) -> Result<Option<impl AsRef<[u8]> + use<>>> {
    active(cancel)?;
    tokio::select! {
        r = resp.chunk() => r.map_err(|e| Failure::Transient(format!("安装器下载中断：{}",e.without_url()))),
        () = wait_for_cancel(cancel) => Err(cancelled()),
    }
}

async fn range_bytes(mut resp: Response, length: u64, cancel: CancelFn<'_>) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    while let Some(chunk) = next_chunk(&mut resp, cancel).await? {
        let chunk = chunk.as_ref();
        if chunk.len() as u64 > length.saturating_sub(bytes.len() as u64) {
            return Err(Failure::Source("分片内容超出所请求范围。".into()));
        }
        bytes.extend_from_slice(chunk);
    }
    if bytes.len() as u64 != length {
        return Err(Failure::Source("分片内容不完整。".into()));
    }
    Ok(bytes)
}

async fn segment(
    client: &Client,
    url: &str,
    start: u64,
    end: u64,
    total: u64,
    cancel: CancelFn<'_>,
) -> Result<Vec<u8>> {
    if start >= total {
        return Ok(Vec::new());
    }
    let r = request(client, url, Some((start, end)), cancel).await?;
    if r.status() == StatusCode::OK {
        return Err(Failure::RangeIgnored);
    }
    if range_total(&r, start, end, total)? != total {
        return Err(Failure::Source("下载期间安装器总长度发生变化。".into()));
    }
    range_bytes(r, end - start + 1, cancel).await
}

async fn sequential(
    mut resp: Response,
    dl: &Download<'_>,
    file: &mut tokio::fs::File,
    exact_size: Option<u64>,
) -> Result<u64> {
    if resp.status() != StatusCode::OK || resp.headers().contains_key(header::CONTENT_RANGE) {
        return Err(Failure::Source("整包请求未得到完整响应。".into()));
    }
    let length = resp.content_length();
    let too_large = || Failure::Source("安装器超过下载大小上限。".into());
    if length.is_some_and(|v| v > dl.max_bytes) {
        return Err(too_large());
    }
    if let (Some(actual), Some(expected)) = (length, exact_size)
        && actual != expected
    {
        return Err(Failure::Source("整包长度与官方元数据不一致。".into()));
    }
    let mut n: u64 = 0;
    while let Some(chunk) = next_chunk(&mut resp, dl.cancel).await? {
        let chunk = chunk.as_ref();
        let end = n.checked_add(chunk.len() as u64).ok_or_else(too_large)?;
        if end > dl.max_bytes {
            return Err(too_large());
        }
        file.write_all(chunk).await.map_err(local)?;
        if end / super::PROGRESS_STEP_BYTES > n / super::PROGRESS_STEP_BYTES {
            (dl.on_bytes)(end, length.unwrap_or(0));
        }
        n = end;
    }
    if length.is_some_and(|v| v != n) {
        return Err(Failure::Source("整包下载长度不完整。".into()));
    }
    Ok(n)
}

async fn fetch(
    client: &Client,
    dl: &Download<'_>,
    url: &str,
    mut file: tokio::fs::File,
    exact_size: Option<u64>,
) -> Result<u64> {
    use tokio::io::AsyncSeekExt;
    let written = if exact_size.is_some_and(|size| size < PARALLEL_THRESHOLD) {
        let response = request(client, url, None, dl.cancel).await?;
        sequential(response, dl, &mut file, exact_size).await?
    } else {
        let probe = request(client, url, Some((0, 0)), dl.cancel).await;
        match probe {
            Ok(resp) if resp.status() == StatusCode::OK => {
                sequential(resp, dl, &mut file, exact_size).await?
            }
            response => {
                let total = match response {
                    Ok(r) => {
                        let total = range_total(&r, 0, 0, dl.max_bytes)?;
                        if exact_size.is_some_and(|size| size != total) {
                            return Err(Failure::Source("分片总长与官方元数据不一致。".into()));
                        }
                        range_bytes(r, 1, dl.cancel).await?;
                        total
                    }
                    Err(Failure::RangeIgnored) => 0,
                    Err(error) => return Err(error),
                };
                let mut n = 0;
                if total >= PARALLEL_THRESHOLD {
                    // 每批最多两个 1 MiB 请求；所有 future 在本作用域内，失败或取消即释放同批请求。
                    while n < total {
                        let next = (n + BLOCK).min(total);
                        let end = (next + BLOCK).min(total);
                        match tokio::try_join!(
                            segment(client, url, n, next - 1, total, dl.cancel),
                            segment(client, url, next, end - 1, total, dl.cancel)
                        ) {
                            Ok((first, second)) => {
                                active(dl.cancel)?;
                                file.write_all(&first).await.map_err(local)?;
                                file.write_all(&second).await.map_err(local)?;
                                n = end;
                                (dl.on_bytes)(n, total);
                            }
                            Err(Failure::RangeIgnored) => break,
                            Err(error) => return Err(error),
                        }
                    }
                }
                if total != 0 && n == total {
                    n
                } else {
                    if n != 0 {
                        file.rewind().await.map_err(local)?;
                        file.set_len(0).await.map_err(local)?;
                    }
                    let resp = request(client, url, None, dl.cancel).await?;
                    if total != 0 && resp.content_length().is_some_and(|v| v != total) {
                        return Err(Failure::Source("回退整包的长度与分片探测不一致。".into()));
                    }
                    let written = sequential(resp, dl, &mut file, exact_size).await?;
                    if total != 0 && written != total {
                        return Err(Failure::Source(
                            "回退整包的实际字节数与分片探测不一致。".into(),
                        ));
                    }
                    written
                }
            }
        }
    };
    if exact_size.is_some_and(|size| written != size) {
        return Err(Failure::Source("实际文件大小与官方元数据不一致。".into()));
    }
    file.flush().await.map_err(local)?;
    (dl.on_bytes)(written, written);
    active(dl.cancel)?;
    Ok(written)
}
