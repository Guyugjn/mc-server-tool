//! Minecraft 服务端加载器的官方安装。
//!
//! 三种加载器走三条不同的路：
//!
//! - **Fabric**：从官方元数据取得安装器地址与 SHA-256，校验后运行服务端安装。
//! - **Forge / NeoForge**：必须运行官方 Java 安装器。安装器自己去 maven 拉依赖、
//!   生成 `libraries/` 与 `run.bat`，所以这一步既慢又完全依赖网络。
//!
//! 共同的底线：
//!
//! 1. **版本串先校验再拼 URL**。版本号来自用户输入，也可能来自远端 JSON，
//!    两者都不可信；拼进 URL 或路径之前必须是白名单里的字符。
//! 2. **下载流式落盘**。先写 `<目标>.part`，成功才改名；中途取消、失败、
//!    超限都会删掉半成品，目录里不会出现「看起来像成品」的残缺 jar。
//! 3. **摘要匹配才运行**。官方摘要缺失、格式无效或不匹配时拒绝发布安装器。
//!    同站点摘要用于校验工件一致性，不替代数字签名，也不验证安装器内部下载的依赖。
//! 4. **装完要验**。安装器退出码为 0 不等于装好了，必须看到它承诺产出的文件。
//!
//! 这一层只负责「把加载器装进某个目录」，不碰模组、不写启动脚本、
//! 不改 `eula.txt`——那些属于上层流水线。

use std::io::SeekFrom;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use sha2::Digest;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::sync::Mutex;
use triage_core::Loader;

/* ───────────────────────── 常量 ───────────────────────── */

/// 单个文件下载上限。加载器安装包都在几十 MB 量级，
/// 512 MB 之上几乎只可能是下错了东西（比如错误页面被当成文件）。
const MAX_DOWNLOAD_BYTES: u64 = 512 * 1024 * 1024;
const MAX_METADATA_BYTES: usize = 4 * 1024 * 1024;

/// 安装日志上限。日志是用来看「最后出了什么事」的，留全量没有意义。
const MAX_LOG_BYTES: u64 = 8 * 1024 * 1024;

/// Java 安装器整体超时。Forge 首次安装要拉几百个依赖，给足时间。
const INSTALL_TIMEOUT: Duration = Duration::from_mins(15);

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const REQUEST_TIMEOUT: Duration = Duration::from_mins(10);

/// 版本号长度上限，防止把路径或整段说明文字当成版本号塞进来。
const MAX_VERSION_LEN: usize = 64;

/// 等待子进程时的轮询间隔。取消与超时都靠这轮询来发现。
const POLL_INTERVAL: Duration = Duration::from_millis(250);

/// 下载进度每涨这么多字节报一次，避免回调被刷爆。
const PROGRESS_STEP_BYTES: u64 = 8 * 1024 * 1024;

const LOG_TAIL_BYTES: u64 = 32 * 1024;
const LOG_TAIL_LINES: usize = 12;

/// 安装日志文件名。用户报问题时最常被要求提供的就是它。
const INSTALL_LOG_NAME: &str = "加载器安装日志.txt";

const FABRIC_META: &str = "https://meta.fabricmc.net/v2/versions";
const FORGE_PROMOTIONS_URL: &str =
    "https://files.minecraftforge.net/net/minecraftforge/forge/promotions_slim.json";
const FORGE_MAVEN: &str = "https://maven.minecraftforge.net/net/minecraftforge/forge";
const NEOFORGE_MAVEN: &str = "https://maven.neoforged.net/releases/net/neoforged/neoforge";
const NEOFORGE_METADATA_URL: &str =
    "https://maven.neoforged.net/releases/net/neoforged/neoforge/maven-metadata.xml";

/// 取消判据。上层传进来的是它自己的取消标志，这里只读不写。
type CancelFn<'a> = &'a (dyn Fn() -> bool + Send + Sync);
/// 进度回调。参数是一句给用户看的中文，不需要结构化。
type ProgressFn<'a> = &'a (dyn Fn(&str) + Send + Sync);

/* ───────────────────────── 对外入口 ───────────────────────── */

/// 安装指定加载器的官方服务端。
///
/// 参数收进 [`InstallRequest`] 而不是平铺成 8 个位置参数：调用点原本是
/// 一长串 `(&game_version, req.loader_version.as_deref(), &java, &out_dir, ...)`，
/// 其中 `&java` 与 `&out_dir` 都是 `&Path`、两个回调都是 `&dyn Fn`，
/// 位置写反了编译器一样能过。收成具名字段后，每个参数在调用点都自解释。
///
/// 成功只代表「加载器产物已经在 `out_dir` 里了」，不保证已经能开服。
///
/// 下载字节进度回调。`total` 为 0 表示服务器没给 Content-Length。
type BytesFn<'a> = &'a (dyn Fn(u64, u64) + Send + Sync);

/// 安装加载器所需的一整套输入。
pub struct InstallRequest<'a> {
    /// 目标加载器
    pub loader: Loader,
    /// Minecraft 版本，如 `1.21.1`
    pub game_version: &'a str,
    /// 加载器版本；`None` 表示让各加载器自己的发布渠道去解析
    pub loader_version: Option<&'a str>,
    /// 用来运行官方安装器的 Java 可执行文件
    pub java: &'a Path,
    /// 服务端目录。不存在会被创建
    pub out_dir: &'a Path,
    /// 返回 true 表示用户要求中止；下载与等待进程时都会检查
    pub cancel: &'a (dyn Fn() -> bool + Send + Sync),
    /// 进度文案回调，直接显示给用户
    pub progress: &'a (dyn Fn(&str) + Send + Sync),
    /// 下载字节进度回调
    pub on_bytes: BytesFn<'a>,
}

pub async fn install(req: InstallRequest<'_>) -> Result<(), String> {
    let InstallRequest {
        loader,
        game_version,
        loader_version,
        java,
        out_dir,
        cancel,
        progress,
        on_bytes,
    } = req;

    // 版本串是外部输入，先过白名单。trim 只是去掉用户手输时带的空白，
    // 去完仍然要过同一套校验。
    let game_version = game_version.trim();
    validate_version(game_version, "Minecraft 版本")?;

    let loader_version = match loader_version {
        Some(v) => {
            let v = v.trim();
            validate_version(v, "加载器版本")?;
            Some(v)
        }
        None => None,
    };

    // 不支持的加载器先挡掉：不该为它建目录，也不该播报「准备安装」。
    if let Some(msg) = unsupported_loader_error(loader) {
        return Err(msg.to_string());
    }

    ensure_out_dir(out_dir)?;

    // 所有支持的加载器都运行经过官方摘要校验的 Java 安装器。
    if matches!(loader, Loader::Fabric | Loader::Forge | Loader::NeoForge) {
        check_java(java)?;
    }

    progress(&format!(
        "准备安装 {}（Minecraft {game_version}）",
        loader.label()
    ));

    match loader {
        Loader::Fabric => {
            install_fabric(
                game_version,
                loader_version,
                java,
                out_dir,
                cancel,
                progress,
                on_bytes,
            )
            .await
        }
        Loader::Forge => {
            install_forge(
                game_version,
                loader_version,
                java,
                out_dir,
                cancel,
                progress,
                on_bytes,
            )
            .await
        }
        Loader::NeoForge => {
            install_neoforge(
                game_version,
                loader_version,
                java,
                out_dir,
                cancel,
                progress,
                on_bytes,
            )
            .await
        }
        // 入口处已经返回，这里再兜一次；走不到，但也不 panic。
        other => Err(unsupported_loader_error(other)
            .unwrap_or("这个加载器没有可用的安装方式")
            .to_string()),
    }
}

/// 本工具装不了的加载器，返回给用户看的原因。
fn unsupported_loader_error(loader: Loader) -> Option<&'static str> {
    match loader {
        Loader::Quilt => Some(
            "Quilt 没有本工具支持的官方服务端安装方式，这一步做不了。下一步：到 Quilt 官网下载安装器手动装一次服务端，或者把加载器换成 Fabric 后重试。",
        ),
        Loader::Unknown => Some(
            "没有识别出这个整合包用的是哪个加载器，无法安装服务端。下一步：回到上一步手动指定加载器；如果整合包里确实缺加载器信息，只能手动装服务端。",
        ),
        _ => None,
    }
}

/* ───────────────────────── Fabric ───────────────────────── */

/// Fabric：解析 loader 与可信安装器，校验摘要后安装服务端。
async fn install_fabric(
    game_version: &str,
    loader_version: Option<&str>,
    java: &Path,
    out_dir: &Path,
    cancel: CancelFn<'_>,
    progress: ProgressFn<'_>,
    on_bytes: BytesFn<'_>,
) -> Result<(), String> {
    let client = build_client()?;

    let loader = if let Some(v) = loader_version {
        v.to_string()
    } else {
        progress(&format!(
            "正在查询 Fabric 为 Minecraft {game_version} 提供的稳定加载器…"
        ));
        resolve_fabric_loader(&client, game_version, cancel).await?
    };

    progress("正在查询 Fabric 安装器版本…");
    let artifact = resolve_fabric_installer(&client, cancel).await?;
    let url = artifact.url;
    let dest = out_dir.join(format!("fabric-installer-{}.jar", artifact.version));

    progress(&format!("正在下载 Fabric 官方安装器（加载器 {loader}）…"));
    let bytes = download_to(
        &client,
        &Download {
            url: &url,
            expected: &artifact.digest,
            max_bytes: MAX_DOWNLOAD_BYTES,
            label: "Fabric 官方安装器",
            cancel,
            progress,
            on_bytes,
        },
        &dest,
    )
    .await?;

    tracing::info!(
        url = %url,
        bytes,
        jar = %dest.display(),
        "Fabric 官方安装器下载完成"
    );

    let args = fabric_install_args(game_version, &loader, out_dir);
    run_installer_args(
        java,
        &dest,
        out_dir,
        Loader::Fabric,
        cancel,
        progress,
        &args,
    )
    .await?;
    verify_installed(out_dir, Loader::Fabric)?;
    drop_installer(&dest).await;
    progress("Fabric 加载器安装完成");
    Ok(())
}

/// 解析 Fabric 的最新稳定 loader 版本。
async fn resolve_fabric_loader(
    client: &reqwest::Client,
    game_version: &str,
    cancel: CancelFn<'_>,
) -> Result<String, String> {
    let url = fabric_loader_list_url(game_version);
    let text = get_text(client, &url, cancel, "Fabric 加载器版本列表").await?;
    let json: serde_json::Value = serde_json::from_str(&text).map_err(|e| {
        format!(
            "解析 Fabric 加载器版本列表失败：{e}。地址：{url}。下一步：确认网络没有被登录页或代理提示页劫持（返回的不是 JSON 就会在这里失败），然后重试。"
        )
    })?;

    let picked = pick_fabric_loader(&json).ok_or_else(|| {
        format!(
            "Fabric 没有为 Minecraft {game_version} 提供可用加载器。地址：{url}。下一步：确认这个游戏版本已经发布（快照版本往往还没有 Fabric），或者手动填写 Fabric 加载器版本后重试。"
        )
    })?;

    // 远端 JSON 里的版本号同样要校验：它马上就要被拼进下载地址。
    validate_version(&picked, "Fabric 加载器版本")?;
    Ok(picked)
}

/// 解析 Fabric 的稳定 installer 版本。
async fn resolve_fabric_installer(
    client: &reqwest::Client,
    cancel: CancelFn<'_>,
) -> Result<FabricArtifact, String> {
    let url = fabric_installer_list_url();
    let text = get_text(client, &url, cancel, "Fabric 安装器版本列表").await?;
    let json: serde_json::Value = serde_json::from_str(&text).map_err(|e| {
        format!(
            "解析 Fabric 安装器版本列表失败：{e}。地址：{url}。下一步：确认网络没有被中间页劫持后重试。"
        )
    })?;

    let (version, url, checksum) = parse_fabric_location(&json)?;
    let digest = resolve_fabric_digest(client, &url, checksum, cancel).await?;
    Ok(FabricArtifact {
        version,
        url,
        digest,
    })
}

/* ───────────────────────── Forge ───────────────────────── */

/// Forge：解析版本 → 下载安装器 → 跑 `--installServer`。
async fn install_forge(
    game_version: &str,
    loader_version: Option<&str>,
    java: &Path,
    out_dir: &Path,
    cancel: CancelFn<'_>,
    progress: ProgressFn<'_>,
    on_bytes: BytesFn<'_>,
) -> Result<(), String> {
    let client = build_client()?;

    let loader = if let Some(v) = loader_version {
        v.to_string()
    } else {
        progress(&format!(
            "正在查询 Forge 为 Minecraft {game_version} 推荐的版本…"
        ));
        resolve_forge_version(&client, game_version, cancel).await?
    };

    warn_if_reinstall(out_dir, progress);

    let url = forge_installer_url(game_version, &loader);
    let installer = out_dir.join(format!("forge-{game_version}-{loader}-installer.jar"));

    let digest = resolve_maven_digest(&client, &url, cancel).await?;
    progress(&format!("正在下载 Forge {loader} 安装器…"));
    let bytes = download_to(
        &client,
        &Download {
            url: &url,
            expected: &digest,
            max_bytes: MAX_DOWNLOAD_BYTES,
            label: "Forge 安装器",
            cancel,
            progress,
            on_bytes,
        },
        &installer,
    )
    .await?;

    tracing::info!(
        url = %url,
        bytes,
        file = %installer.display(),
        "Forge 安装器下载完成"
    );

    run_installer(java, &installer, out_dir, Loader::Forge, cancel, progress).await?;
    verify_installed(out_dir, Loader::Forge)?;

    drop_installer(&installer).await;
    progress(&format!("Forge {loader} 安装完成"));
    Ok(())
}

/// 解析 Forge 版本：先看推荐的，没有再退到最新的。
async fn resolve_forge_version(
    client: &reqwest::Client,
    game_version: &str,
    cancel: CancelFn<'_>,
) -> Result<String, String> {
    let url = FORGE_PROMOTIONS_URL;
    let text = get_text(client, url, cancel, "Forge 版本清单").await?;
    let json: serde_json::Value = serde_json::from_str(&text).map_err(|e| {
        format!(
            "解析 Forge 版本清单失败：{e}。地址：{url}。下一步：确认网络没有被中间页劫持后重试；也可以手动填写 Forge 版本（形如 47.2.0）跳过这一步。"
        )
    })?;

    let picked = pick_forge_version(&json, game_version).ok_or_else(|| {
        format!(
            "Forge 没有公布 Minecraft {game_version} 的推荐或最新版本。地址：{url}。下一步：确认这个游戏版本有 Forge 支持（很老的版本或很新的快照可能没有），或者手动填写 Forge 版本后重试。"
        )
    })?;

    validate_version(&picked, "Forge 版本")?;
    Ok(picked)
}

/* ───────────────────────── NeoForge ───────────────────────── */

/// NeoForge：解析版本 → 下载安装器 → 跑 `--installServer`。
async fn install_neoforge(
    game_version: &str,
    loader_version: Option<&str>,
    java: &Path,
    out_dir: &Path,
    cancel: CancelFn<'_>,
    progress: ProgressFn<'_>,
    on_bytes: BytesFn<'_>,
) -> Result<(), String> {
    let client = build_client()?;

    // 先算前缀。1.20.1 及更早走的是 Forge 的分支版本线，无论用户是否
    // 手填了版本号，这里都不该继续——拼出来的地址必然 404。
    let prefix = neoforge_prefix(game_version)?;

    let loader = if let Some(v) = loader_version {
        v.to_string()
    } else {
        progress(&format!(
            "正在查询 NeoForge 为 Minecraft {game_version} 发布的版本…"
        ));
        resolve_neoforge_version(&client, game_version, &prefix, cancel).await?
    };

    warn_if_reinstall(out_dir, progress);

    let url = neoforge_installer_url(&loader);
    let installer = out_dir.join(format!("neoforge-{loader}-installer.jar"));

    let digest = resolve_maven_digest(&client, &url, cancel).await?;
    progress(&format!("正在下载 NeoForge {loader} 安装器…"));
    let bytes = download_to(
        &client,
        &Download {
            url: &url,
            expected: &digest,
            max_bytes: MAX_DOWNLOAD_BYTES,
            label: "NeoForge 安装器",
            cancel,
            progress,
            on_bytes,
        },
        &installer,
    )
    .await?;

    tracing::info!(
        url = %url,
        bytes,
        file = %installer.display(),
        "NeoForge 安装器下载完成"
    );

    run_installer(
        java,
        &installer,
        out_dir,
        Loader::NeoForge,
        cancel,
        progress,
    )
    .await?;
    verify_installed(out_dir, Loader::NeoForge)?;

    drop_installer(&installer).await;
    progress(&format!("NeoForge {loader} 安装完成"));
    Ok(())
}

/// 解析 NeoForge 版本：在 maven 元数据里找匹配 Minecraft 版本的最大发布版。
async fn resolve_neoforge_version(
    client: &reqwest::Client,
    game_version: &str,
    prefix: &str,
    cancel: CancelFn<'_>,
) -> Result<String, String> {
    let url = NEOFORGE_METADATA_URL;
    let xml = get_text(client, url, cancel, "NeoForge 版本清单").await?;

    let versions = extract_xml_versions(&xml);
    let picked = pick_neoforge_version(&versions, prefix).ok_or_else(|| {
        format!(
            "NeoForge 的版本清单里没有以 {prefix} 开头的版本，也就是还没为 Minecraft {game_version} 发布。地址：{url}。下一步：换用 Forge，或者等 NeoForge 发布后再试。"
        )
    })?;

    validate_version(&picked, "NeoForge 版本")?;
    Ok(picked)
}

struct FabricArtifact {
    version: String,
    url: String,
    digest: ExpectedDigest,
}

enum ExpectedDigest {
    Sha256(String),
    Sha1(String),
}

impl ExpectedDigest {
    fn parse(text: &str, sha256: bool) -> Result<Self, String> {
        let value = text.trim();
        let length = if sha256 { 64 } else { 40 };
        if value.len() != length || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("官方文件摘要缺失或格式无效，已拒绝安装。".to_string());
        }
        let value = value.to_ascii_lowercase();
        Ok(if sha256 {
            Self::Sha256(value)
        } else {
            Self::Sha1(value)
        })
    }
}

fn parse_fabric_location(
    json: &serde_json::Value,
) -> Result<(String, String, Option<&str>), String> {
    let item = json
        .as_array()
        .and_then(|items| {
            items
                .iter()
                .find(|item| item.get("stable").and_then(serde_json::Value::as_bool) == Some(true))
        })
        .ok_or_else(|| "Fabric 官方没有可用的稳定安装器。".to_string())?;
    let version = item
        .get("version")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    validate_version(version, "Fabric 安装器版本")?;
    let url = item
        .get("url")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let expected_url = format!(
        "https://maven.fabricmc.net/net/fabricmc/fabric-installer/{version}/fabric-installer-{version}.jar"
    );
    if url != expected_url {
        return Err("Fabric 安装器地址不是预期的官方 Maven 构件，已拒绝安装。".to_string());
    }
    let checksum = match item.get("sha256") {
        None => None,
        Some(value) => Some(
            value
                .as_str()
                .ok_or_else(|| "Fabric 官方摘要格式无效。".to_string())?,
        ),
    };
    Ok((version.to_string(), url.to_string(), checksum))
}

async fn resolve_fabric_digest(
    client: &reqwest::Client,
    url: &str,
    checksum: Option<&str>,
    cancel: CancelFn<'_>,
) -> Result<ExpectedDigest, String> {
    if let Some(value) = checksum {
        return ExpectedDigest::parse(value, true);
    }
    let text = get_text(
        client,
        &format!("{url}.sha256"),
        cancel,
        "Fabric 官方 SHA-256",
    )
    .await?;
    ExpectedDigest::parse(&text, true)
}

async fn resolve_maven_digest(
    client: &reqwest::Client,
    url: &str,
    cancel: CancelFn<'_>,
) -> Result<ExpectedDigest, String> {
    for sha256 in [true, false] {
        let suffix = if sha256 { "sha256" } else { "sha1" };
        let checksum_url = format!("{url}.{suffix}");
        let response = tokio::select! {
            result = client.get(&checksum_url).send() => result.map_err(|e| format!("获取官方文件摘要失败：{e}"))?,
            () = wait_for_cancel(cancel) => return Err("已取消获取官方文件摘要。".to_string()),
        };
        if sha256 && response.status() == reqwest::StatusCode::NOT_FOUND {
            continue;
        }
        if !response.status().is_success() {
            return Err(format!(
                "官方文件摘要不可用（HTTP {}），已拒绝安装。",
                response.status()
            ));
        }
        let mut response = response;
        let mut bytes = Vec::new();
        while let Some(chunk) = tokio::select! {
            result = response.chunk() => result.map_err(|e| format!("读取官方文件摘要失败：{e}"))?,
            () = wait_for_cancel(cancel) => return Err("已取消获取官方文件摘要。".to_string()),
        } {
            if chunk.len() > 256usize.saturating_sub(bytes.len()) {
                return Err("官方文件摘要响应超限，已拒绝安装。".to_string());
            }
            bytes.extend_from_slice(&chunk);
        }
        let text = std::str::from_utf8(&bytes).map_err(|_| "官方文件摘要编码无效。".to_string())?;
        return ExpectedDigest::parse(text, sha256);
    }
    Err("官方文件摘要缺失，已拒绝安装。".to_string())
}

async fn verify_digest(
    path: &Path,
    expected: &ExpectedDigest,
    cancel: CancelFn<'_>,
) -> Result<(), String> {
    let mut file = tokio::fs::File::open(path)
        .await
        .map_err(|e| format!("读取摘要待校验文件失败：{e}"))?;
    let mut sha256 = sha2::Sha256::new();
    let mut sha1 = sha1::Sha1::new();
    let mut buffer = vec![0; 64 * 1024];
    loop {
        if cancel() {
            return Err("已取消安装器摘要校验。".to_string());
        }
        let size = file
            .read(&mut buffer)
            .await
            .map_err(|e| format!("读取摘要待校验文件失败：{e}"))?;
        if size == 0 {
            break;
        }
        match expected {
            ExpectedDigest::Sha256(_) => sha256.update(&buffer[..size]),
            ExpectedDigest::Sha1(_) => sha1.update(&buffer[..size]),
        }
    }
    let (actual, expected) = match expected {
        ExpectedDigest::Sha256(value) => (digest_hex(&sha256.finalize()), value),
        ExpectedDigest::Sha1(value) => (digest_hex(&sha1.finalize()), value),
    };
    if &actual != expected {
        return Err("安装器与官方文件摘要不一致，已拒绝安装。".to_string());
    }
    Ok(())
}

fn digest_hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut text = String::with_capacity(bytes.len().saturating_mul(2));
    for byte in bytes {
        let _ = write!(&mut text, "{byte:02x}");
    }
    text
}

fn fabric_install_args(
    game_version: &str,
    loader: &str,
    out_dir: &Path,
) -> Vec<std::ffi::OsString> {
    [
        std::ffi::OsString::from("server"),
        "-dir".into(),
        out_dir.as_os_str().to_owned(),
        "-mcversion".into(),
        game_version.into(),
        "-loader".into(),
        loader.into(),
        "-downloadMinecraft".into(),
    ]
    .into()
}

/* ───────────────────────── HTTP ───────────────────────── */

/// 构造 HTTP 客户端。
///
/// 证书校验保持默认（不关），整体超时 600 秒、连接超时 15 秒：
/// 加载器安装包不大，卡住超过十分钟基本可以判定网络已经死了。
fn build_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(REQUEST_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(concat!("modtriage/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| {
            format!(
                "创建 HTTP 客户端失败：{e}。下一步：这通常是系统证书库或网络代理配置有问题，处理后重试。"
            )
        })
}

/// 校验文件头是不是 zip/jar 的魔数。
///
/// jar 就是 zip，前四字节固定是 `PK\x03\x04`（空归档是 `PK\x05\x06`）。
/// 只读四个字节，代价可以忽略。
async fn verify_zip_magic(path: &Path) -> Result<(), String> {
    use tokio::io::AsyncReadExt;

    let mut file = tokio::fs::File::open(path)
        .await
        .map_err(|e| format!("无法读取刚下载的文件：{e}"))?;

    let mut magic = [0u8; 4];
    if let Err(e) = file.read_exact(&mut magic).await {
        return Err(format!("文件太小，读不出文件头：{e}"));
    }

    const ZIP_LOCAL: [u8; 4] = [0x50, 0x4B, 0x03, 0x04];
    const ZIP_EMPTY: [u8; 4] = [0x50, 0x4B, 0x05, 0x06];
    if magic == ZIP_LOCAL || magic == ZIP_EMPTY {
        Ok(())
    } else {
        Err(format!("文件头是 {magic:02X?}，不是 zip 格式"))
    }
}

/// 检查归档目录是否完整且包含文件，不替代来源认证或文件摘要校验。
async fn verify_jar_structure(path: &Path) -> Result<(), String> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let file = std::fs::File::open(&path).map_err(|e| format!("无法读取安装包：{e}"))?;
        let mut archive =
            triage_archive::open_limited_archive(file).map_err(|e| format!("归档目录无效：{e}"))?;
        if archive.is_empty() {
            return Err("安装包不含文件".to_string());
        }
        for index in 0..archive.len() {
            archive
                .by_index(index)
                .map_err(|e| format!("归档条目无效：{e}"))?;
        }
        Ok(())
    })
    .await
    .map_err(|e| format!("检查安装包失败：{e}"))?
}

async fn wait_for_cancel(cancel: CancelFn<'_>) {
    while !cancel() {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// 取一段文本响应（版本清单之类的小文件）。
async fn get_text(
    client: &reqwest::Client,
    url: &str,
    cancel: CancelFn<'_>,
    label: &str,
) -> Result<String, String> {
    if cancel() {
        return Err(format!(
            "已取消：在获取{label}之前中止。下一步：重新执行安装即可。"
        ));
    }

    let mut resp = tokio::select! {
        result = client.get(url).send() => result.map_err(|e| {
            format!("获取{label}失败：请求没有成功（{e}）。地址：{url}。下一步：检查网络、代理与系统时间后重试。")
        })?,
        () = wait_for_cancel(cancel) => return Err(format!("已取消获取{label}。")),
    };

    let status = resp.status();
    if !status.is_success() {
        return Err(format!(
            "获取{label}失败：服务器返回 HTTP {}。地址：{url}。下一步：确认网络能访问该站点；若是 404，多半是这个游戏版本没有对应的加载器发布。",
            status.as_u16()
        ));
    }

    if resp
        .content_length()
        .is_some_and(|length| length > MAX_METADATA_BYTES as u64)
    {
        return Err(format!("{label}响应超过大小上限。地址：{url}。"));
    }
    let mut body = Vec::new();
    loop {
        if cancel() {
            return Err(format!("已取消获取{label}。"));
        }
        let chunk = tokio::select! {
            result = resp.chunk() => result.map_err(|e| format!("读取{label}的响应内容失败：{e}。地址：{url}。"))?,
            () = wait_for_cancel(cancel) => return Err(format!("已取消获取{label}。")),
        };
        let Some(chunk) = chunk else { break };
        append_metadata_chunk(&mut body, &chunk)
            .map_err(|()| format!("{label}响应超过大小上限。地址：{url}。"))?;
    }
    if cancel() {
        return Err(format!("已取消获取{label}。"));
    }
    Ok(String::from_utf8_lossy(&body).into_owned())
}

fn append_metadata_chunk(body: &mut Vec<u8>, chunk: &[u8]) -> Result<(), ()> {
    if chunk.len() > MAX_METADATA_BYTES.saturating_sub(body.len()) {
        return Err(());
    }
    body.extend_from_slice(chunk);
    Ok(())
}

/// 一次下载要用到的上下文。
///
/// 成组传递而不是摊成长参数列表：`url` 与 `label` 都是字符串，
/// 分开传很容易写反，而写反的后果是错误信息里带着一个误导人的地址。
struct Download<'a> {
    url: &'a str,
    expected: &'a ExpectedDigest,
    max_bytes: u64,
    label: &'a str,
    cancel: CancelFn<'a>,
    progress: ProgressFn<'a>,
    /// 结构化下载进度回调。参数是 (已下载字节, 总字节, 0 表示未知)。
    ///
    /// 与 `progress` 分开是因为用途不同：`progress` 是给人看的一句话，
    /// `on_bytes` 是给进度条用的数字。之前只有前者，界面只能显示一行
    /// 不断变化的文字，进度条本身没有数据可画。
    on_bytes: &'a (dyn Fn(u64, u64) + Send + Sync),
}

/// 流式下载到 `dest`，返回字节数。
///
/// 先写 `<dest>.part`，全部写完才 rename。任何一步失败都会删掉 `.part`，
/// 所以目录里要么是完整的成品，要么什么都没有。
async fn download_to(
    client: &reqwest::Client,
    dl: &Download<'_>,
    dest: &Path,
) -> Result<u64, String> {
    if (dl.cancel)() {
        return Err(format!(
            "已取消{}下载。下一步：重新执行安装即可。",
            dl.label
        ));
    }

    let mut resp = tokio::select! {
        result = client.get(dl.url).send() => result.map_err(|e| {
            format!("{}下载失败：请求没有发出去或没有收到响应（{e}）。地址：{}。下一步：检查网络与代理设置后重试。", dl.label, dl.url)
        })?,
        () = wait_for_cancel(dl.cancel) => return Err(format!("已取消{}下载。", dl.label)),
    };

    let status = resp.status();
    if !status.is_success() {
        return Err(format!(
            "{}下载失败：服务器返回 HTTP {}。地址：{}。下一步：确认版本号是否正确（换一个版本试试），以及下载站是否被网络拦截。",
            dl.label,
            status.as_u16(),
            dl.url
        ));
    }

    let total = resp.content_length().unwrap_or(0);
    if total > dl.max_bytes {
        return Err(format!("{}超过下载大小上限，已中止。", dl.label));
    }
    let part = with_part_suffix(dest);

    // 上一次留下的半成品不该参与这次校验
    let _ = tokio::fs::remove_file(&part).await;

    let mut file = tokio::fs::File::create(&part).await.map_err(|e| {
        format!(
            "无法创建临时文件「{}」：{e}。下一步：确认输出目录可写、磁盘还有空间。",
            part.display()
        )
    })?;

    let result = pump_body(&mut resp, &mut file, dl, total).await;

    let written = match result {
        Ok(n) => n,
        Err(e) => {
            drop(file);
            let _ = tokio::fs::remove_file(&part).await;
            return Err(e);
        }
    };

    // 声明了长度就必须下满。
    //
    // 之前 `total` 只用来拼进度文案，从不参与校验：代理返回 200 + 错误页、
    // 或连接中途被切断时，一个残缺/错误文件会被 rename 成正式名字，
    // 界面还播报「下载完成（0.1 MB）」——一个 300 MB 的安装包显示 0.1 MB
    // 却没有任何告警。随后拿它去跑 `java -jar`，报的是
    // `Invalid or corrupted jarfile`，而错误建议把用户引向
    // 「Java 版本不对 / maven 不通 / libraries 残留」，全是错的。
    if total > 0 && written != total {
        drop(file);
        let _ = tokio::fs::remove_file(&part).await;
        return Err(format!(
            "{}下载不完整：只收到 {written} / {total} 字节。地址：{}。下一步：多半是网络中断或被代理劫持，重试一次；若反复如此，换个网络环境。",
            dl.label, dl.url
        ));
    }

    if let Err(e) = file.flush().await {
        drop(file);
        let _ = tokio::fs::remove_file(&part).await;
        return Err(format!(
            "写入临时文件「{}」失败：{e}。下一步：检查磁盘空间与输出目录权限后重试。",
            part.display()
        ));
    }
    drop(file);

    let validation = async {
        verify_digest(&part, dl.expected, dl.cancel).await?;
        verify_zip_magic(&part).await?;
        verify_jar_structure(&part).await
    }
    .await;
    if let Err(e) = validation {
        let _ = tokio::fs::remove_file(&part).await;
        return Err(format!(
            "{}下载到的不是有效的 jar 包：{e}。地址：{}。下一步：确认下载地址没有被网络中间设备替换成提示页，然后重试。",
            dl.label, dl.url
        ));
    }

    if (dl.cancel)() {
        let _ = tokio::fs::remove_file(&part).await;
        return Err(format!("已取消{}下载。", dl.label));
    }

    if let Err(e) = tokio::fs::rename(&part, dest).await {
        let _ = tokio::fs::remove_file(&part).await;
        return Err(format!(
            "下载完成但无法保存为「{}」：{e}。下一步：确认目标文件没有被其它程序（解压软件、杀毒软件、上一次的安装进程）占用后重试。",
            dest.display()
        ));
    }

    (dl.progress)(&format!(
        "{}下载完成（{:.1} MB）",
        dl.label,
        written as f64 / (1024.0 * 1024.0)
    ));

    Ok(written)
}

/// 逐块读响应体并写盘，边写边看取消标志与体积上限。
///
/// 用 `chunk()` 而不是 `bytes()`：后者会把整个安装包读进内存，
/// 几十 MB 的包在低配机器上足以把界面卡住。
async fn pump_body(
    resp: &mut reqwest::Response,
    file: &mut tokio::fs::File,
    dl: &Download<'_>,
    total: u64,
) -> Result<u64, String> {
    let mut written: u64 = 0;
    let mut reported: u64 = 0;

    loop {
        if (dl.cancel)() {
            return Err(format!(
                "已取消{}下载。下一步：重新执行安装即可。",
                dl.label
            ));
        }

        let chunk = tokio::select! {
            result = resp.chunk() => result.map_err(|e| {
                format!("{}下载中断：{e}。地址：{}。下一步：检查网络稳定性后重试（已经下载的部分会被丢弃）。", dl.label, dl.url)
            })?,
            () = wait_for_cancel(dl.cancel) => return Err(format!("已取消{}下载。", dl.label)),
        };

        let Some(chunk) = chunk else { break };

        if written.saturating_add(chunk.len() as u64) > dl.max_bytes {
            return Err(format!(
                "{}超过下载大小上限，已中止。地址：{}。下一步：确认下载地址指向的确实是安装包；这通常意味着服务器返回了错误页面或者选错了版本。",
                dl.label, dl.url
            ));
        }

        file.write_all(&chunk).await.map_err(|e| {
            format!(
                "写入{}到磁盘失败：{e}。下一步：检查磁盘空间与输出目录权限后重试。",
                dl.label
            )
        })?;

        written += chunk.len() as u64;

        let step = written / PROGRESS_STEP_BYTES;
        if step > reported {
            reported = step;
            let total_text = if total > 0 {
                format!(" / {:.1} MB", total as f64 / (1024.0 * 1024.0))
            } else {
                String::new()
            };
            (dl.progress)(&format!(
                "正在下载{}：{:.1} MB{total_text}",
                dl.label,
                written as f64 / (1024.0 * 1024.0)
            ));
            // 给进度条用的结构化数字，与上面那句人话同步发
            (dl.on_bytes)(written, total);
        }
    }

    // 收尾时补一次，保证进度条能走到 100%——
    // 最后一段不足 PROGRESS_STEP_BYTES 时上面那个分支不会触发
    (dl.on_bytes)(written, total.max(written));
    if (dl.cancel)() {
        return Err(format!("已取消{}下载。", dl.label));
    }

    Ok(written)
}

/* ───────────────────────── 运行安装器 ───────────────────────── */

/// 跑 Java 安装器，把 stdout/stderr 落到日志，并处理超时与取消。
///
/// 参数用数组逐个传，不拼 shell 字符串：输出目录里出现空格、中文、
/// 甚至引号时，拼出来的命令行一定会出问题。
async fn run_installer(
    java: &Path,
    installer: &Path,
    out_dir: &Path,
    loader: Loader,
    cancel: CancelFn<'_>,
    progress: ProgressFn<'_>,
) -> Result<(), String> {
    let args = vec![
        std::ffi::OsString::from("--installServer"),
        out_dir.as_os_str().to_owned(),
    ];
    run_installer_args(java, installer, out_dir, loader, cancel, progress, &args).await
}

async fn run_installer_args(
    java: &Path,
    installer: &Path,
    out_dir: &Path,
    loader: Loader,
    cancel: CancelFn<'_>,
    progress: ProgressFn<'_>,
    args: &[std::ffi::OsString],
) -> Result<(), String> {
    if cancel() {
        return Err("已取消加载器安装。".to_string());
    }
    let log_path = out_dir.join(INSTALL_LOG_NAME);
    let log_file = tokio::fs::File::create(&log_path).await.map_err(|e| {
        format!(
            "无法创建安装日志「{}」：{e}。下一步：确认输出目录可写，或换一个输出目录。",
            log_path.display()
        )
    })?;

    let sink = Arc::new(Mutex::new(LogSink {
        file: log_file,
        written: 0,
        truncated: false,
    }));

    let mut cmd = crate::proc::hidden_tokio(java);
    cmd.arg("-jar")
        .arg(installer)
        .args(args)
        .current_dir(out_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    progress("正在启动 Java 安装器（首次安装要下载依赖，可能需要几分钟）…");
    if cancel() {
        return Err("已取消加载器安装。".to_string());
    }

    let mut child = cmd.spawn().map_err(|e| {
        format!(
            "无法启动 Java 安装器（{}）：{e}。下一步：确认「{}」是可执行的 Java（版本要对得上这个 Minecraft 版本），或换一个 Java 后重试。",
            java.display(),
            java.display()
        )
    })?;

    // stdout 与 stderr 都往同一个日志里写，否则安装器的报错会漏掉一半。
    let mut handles = Vec::new();
    if let Some(stdout) = child.stdout.take() {
        handles.push(spawn_pipe_logger(stdout, Arc::clone(&sink)));
    }
    if let Some(stderr) = child.stderr.take() {
        handles.push(spawn_pipe_logger(stderr, Arc::clone(&sink)));
    }

    let deadline = tokio::time::Instant::now() + INSTALL_TIMEOUT;
    let mut last_report = tokio::time::Instant::now();
    let mut status: Option<std::process::ExitStatus> = None;
    let mut interrupted: Option<String> = None;

    loop {
        match child.try_wait() {
            Ok(Some(done)) => {
                status = Some(done);
                break;
            }
            Ok(None) => {}
            Err(e) => {
                interrupted = Some(format!(
                    "无法获取 Java 安装器进程状态：{e}。日志：{}。下一步：到输出目录看一眼日志末尾，再重试安装。",
                    log_path.display()
                ));
                break;
            }
        }

        if cancel() {
            interrupted = Some(format!(
                "安装已取消，Java 安装器进程已被终止。日志：{}。下一步：输出目录里可能留下未完成的文件，重新执行安装会覆盖它们。",
                log_path.display()
            ));
            break;
        }

        let now = tokio::time::Instant::now();
        if now >= deadline {
            interrupted = Some(format!(
                "Java 安装器运行超过 15 分钟仍未结束，已终止。日志：{}。下一步：确认网络能访问 maven 仓库（Forge 要拉几百个依赖），网络慢时先关掉其它下载任务再重试。",
                log_path.display()
            ));
            break;
        }

        // 长时间没动静时给一句进度，避免界面看起来卡死
        if now.duration_since(last_report) >= Duration::from_secs(30) {
            last_report = now;
            progress("Java 安装器仍在运行，正在下载依赖…");
        }

        tokio::time::sleep(POLL_INTERVAL).await;
    }

    if interrupted.is_some() {
        kill_and_wait(&mut child).await;
    }

    // 进程退出（或被杀）之后管道读到 EOF，两个写日志的任务会自己收尾。
    // 这里给个上限，避免某个任务卡住把整个安装拖住。
    for handle in handles {
        let _ = tokio::time::timeout(Duration::from_secs(10), handle).await;
    }

    {
        let mut guard = sink.lock().await;
        if guard.truncated {
            let note = format!("\n[日志超过 {MAX_LOG_BYTES} 字节上限，后面的内容已省略]\n");
            let _ = guard.file.write_all(note.as_bytes()).await;
        }
        let _ = guard.file.flush().await;
    }

    if let Some(reason) = interrupted {
        return Err(reason);
    }

    let Some(status) = status else {
        return Err(format!(
            "Java 安装器没有给出退出状态，无法判断是否装好。日志：{}。下一步：把日志末尾的内容提供给维护者排查。",
            log_path.display()
        ));
    };

    if status.success() {
        return Ok(());
    }

    let code = status
        .code()
        .map_or_else(|| "未知（进程被强制终止）".to_string(), |c| c.to_string());
    let tail = read_log_tail(&log_path).await;

    tracing::warn!(
        code = %code,
        log = %log_path.display(),
        loader = loader.label(),
        "加载器安装器执行失败"
    );

    Err(format!(
        "{} 安装器执行失败：Java 进程退出码 {code}。日志：{}\n—— 日志末尾 ——\n{tail}\n—— 下一步 ——\n{}",
        loader.label(),
        log_path.display(),
        installer_failure_advice(loader)
    ))
}

/// 杀掉子进程并等它真的退出。
///
/// 只 `kill` 不 `wait` 会留下僵尸进程，Windows 上也一样占句柄。
async fn kill_and_wait(child: &mut tokio::process::Child) {
    if let Err(e) = child.start_kill() {
        tracing::warn!(error = %e, "终止 Java 安装器进程失败");
    }
    if tokio::time::timeout(Duration::from_secs(15), child.wait())
        .await
        .is_err()
    {
        tracing::warn!("等待 Java 安装器进程退出超时");
    }
}

/// 安装器失败时给用户的操作建议。退出码本身信息量很低，提示要具体。
fn installer_failure_advice(loader: Loader) -> &'static str {
    match loader {
        Loader::Forge => {
            "先看日志末尾的报错行。常见原因有三类：Java 版本不对（1.20.1 要 Java 17，1.20.5 以后要 Java 21）；网络到 maven.minecraftforge.net 不通或被限速；输出目录里残留了上一次失败的 libraries。对应处理：换更高的 Java、换网络环境、清空输出目录后重试。"
        }
        Loader::NeoForge => {
            "先看日志末尾的报错行。常见原因有三类：Java 版本不对（NeoForge 1.20.2 起要 Java 17，1.21 起要 Java 21）；网络到 maven.neoforged.net 不通；输出目录里残留了上一次失败的 libraries。对应处理：换更高的 Java、换网络环境、清空输出目录后重试。"
        }
        _ => {
            "先看日志末尾的报错行。多数情况是 Java 版本不符或依赖下载被网络中断，换一个 Java 版本或换网络后清空输出目录重试。"
        }
    }
}

/* ───────────────────────── 日志 ───────────────────────── */

/// 安装日志的写入口。
///
/// stdout 与 stderr 两个任务并发写同一个文件，所以整体套一层 `Mutex`；
/// 同时记账已写字节数，超过上限之后只丢不写。
struct LogSink {
    file: tokio::fs::File,
    written: u64,
    truncated: bool,
}

impl LogSink {
    async fn push(&mut self, bytes: &[u8]) {
        if self.written >= MAX_LOG_BYTES {
            self.truncated = true;
            return;
        }

        let room = (MAX_LOG_BYTES - self.written) as usize;
        let slice = if bytes.len() > room {
            &bytes[..room]
        } else {
            bytes
        };

        if self.file.write_all(slice).await.is_ok() {
            self.written += slice.len() as u64;
        }
        if slice.len() < bytes.len() {
            self.truncated = true;
        }
    }
}

/// 把一个管道读完并写进日志。管道关闭（进程退出）时任务自然结束。
fn spawn_pipe_logger<R>(mut reader: R, sink: Arc<Mutex<LogSink>>) -> tokio::task::JoinHandle<()>
where
    R: tokio::io::AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let mut buf = vec![0u8; 16 * 1024];
        loop {
            match reader.read(&mut buf).await {
                // 读到 0 字节表示管道对端关闭（进程退出），任务自然结束；
                // 读出错（句柄失效等）同样结束。两种情况都是静默终止，
                // 不需要区分——真实成败由进程退出码决定，不在这里判断。
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let mut guard = sink.lock().await;
                    guard.push(&buf[..n]).await;
                }
            }
        }
    })
}

/// 取日志末尾若干行，只读文件尾部，不把整份日志读进内存。
async fn read_log_tail(path: &Path) -> String {
    // let-else：打不开就直接给一个用户能看懂的说明，
    // 不需要为「打不开」这件事单独走一个 match 分支。
    let Ok(mut file) = tokio::fs::File::open(path).await else {
        return "（无法读取安装日志）".to_string();
    };

    let len = match file.metadata().await {
        Ok(m) => m.len(),
        Err(_) => 0,
    };
    let start = len.saturating_sub(LOG_TAIL_BYTES);
    if start > 0 && file.seek(SeekFrom::Start(start)).await.is_err() {
        return "（无法读取安装日志）".to_string();
    }

    let mut buf = Vec::new();
    if file.read_to_end(&mut buf).await.is_err() {
        return "（无法读取安装日志）".to_string();
    }

    let text = String::from_utf8_lossy(&buf);
    let mut lines: Vec<&str> = text
        .lines()
        .map(str::trim_end)
        .filter(|l| !l.is_empty())
        .collect();

    // 从中间开始读时第一行多半是半截的，丢掉
    if start > 0 && !lines.is_empty() {
        lines.remove(0);
    }

    let tail = &lines[lines.len().saturating_sub(LOG_TAIL_LINES)..];
    let joined = tail.join("\n").trim().to_string();
    if joined.is_empty() {
        "（安装器没有向控制台输出任何内容）".to_string()
    } else {
        joined
    }
}

/// 安装成功后清掉安装器本体。
///
/// 安装器只在这一次有用；留着会让服务端目录里混进一个和开服无关的 jar，
/// 用户分不清该双击哪个。失败时故意保留——重试就不用再下一次。
async fn drop_installer(installer: &Path) {
    if let Err(e) = tokio::fs::remove_file(installer).await {
        tracing::warn!(error = %e, file = %installer.display(), "清理安装器临时文件失败");
    }
}

/* ───────────────────────── 校验 ───────────────────────── */

/// 版本白名单校验。
///
/// 版本号最终会被拼进 URL 和文件名，所以只放行数字、字母与 `. - _ +`。
/// 这条规则同时挡掉空串、以点开头的相对路径（`..`、`.ssh`）、
/// 带斜杠或空格的注入尝试，以及超长输入。
fn validate_version(raw: &str, what: &str) -> Result<(), String> {
    if raw.trim().is_empty() {
        return Err(format!(
            "{what}为空。下一步：回到上一步选一个具体版本，或者让它自动解析版本后重试。"
        ));
    }

    if let Some(bad) = raw.chars().find(|c| !is_version_char(*c)) {
        return Err(format!(
            "{what}「{raw}」含有不允许的字符「{bad}」。版本号只允许数字、字母和 . - _ + 五种符号。下一步：手动填写一个形如 1.21.1 或 47.2.0 的版本号。"
        ));
    }

    if raw.starts_with('.') {
        return Err(format!(
            "{what}「{raw}」不能以点开头。下一步：填写一个正常的版本号，例如 1.21.1。"
        ));
    }

    if raw.len() > MAX_VERSION_LEN {
        return Err(format!(
            "{what}「{raw}」太长了（{} 个字符，上限 {MAX_VERSION_LEN}）。下一步：检查是不是把一整段说明文字或一个路径填进了版本号。",
            raw.len()
        ));
    }

    Ok(())
}

fn is_version_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+')
}

/// 输出目录必须存在且确实是目录。
fn ensure_out_dir(out_dir: &Path) -> Result<(), String> {
    if out_dir.is_dir() {
        return Ok(());
    }
    if out_dir.exists() {
        return Err(format!(
            "输出路径「{}」已经被一个文件占着，没法当服务端目录用。下一步：在设置里换一个输出目录。",
            out_dir.display()
        ));
    }
    std::fs::create_dir_all(out_dir).map_err(|e| {
        format!(
            "无法创建输出目录「{}」：{e}。下一步：换一个可写的位置（避开 C:\\Program Files 这类需要管理员权限的目录），并确认磁盘没满。",
            out_dir.display()
        )
    })
}

/// Java 可执行文件的存在性检查。
///
/// 只有用户明确写了路径（带分隔符）时才检查文件是否存在；
/// 裸名字（`java`）交给 `Command` 走 PATH 解析，在这里判它会误伤。
fn check_java(java: &Path) -> Result<(), String> {
    let looks_like_path = java.is_absolute() || java.components().count() > 1;
    if looks_like_path && !java.is_file() {
        return Err(format!(
            "找不到 Java 可执行文件「{}」。下一步：在设置里重新选一次 Java，或者确认那个目录下确实有 java.exe。",
            java.display()
        ));
    }
    Ok(())
}

/// 装完之后的保守校验：安装器说成功不算数，得看到它承诺产出的东西。
fn verify_installed(out_dir: &Path, loader: Loader) -> Result<(), String> {
    if installed_artifacts_present(out_dir, loader) {
        return Ok(());
    }

    let expect = match loader {
        Loader::Fabric => "fabric-server-launch.jar",
        Loader::Forge | Loader::NeoForge => "run.bat 或 run.sh",
        _ => "加载器产物",
    };

    Err(format!(
        "加载器安装未完成：安装器没有报错，但输出目录「{}」里找不到 {expect}。下一步：打开同目录下的「{INSTALL_LOG_NAME}」，看安装器最后停在哪一步；最常见的原因是依赖下载被网络中断，清空该目录后重试一次。",
        out_dir.display()
    ))
}

/// 判断加载器产物是否已经出现在目录里。
///
/// Forge/NeoForge 只认 `run.bat` / `run.sh`：`libraries` 目录在安装器
/// **中途**就会建出来，拿它当判据会在依赖还没下完时误判成功。
fn installed_artifacts_present(out_dir: &Path, loader: Loader) -> bool {
    match loader {
        Loader::Fabric => out_dir.join("fabric-server-launch.jar").is_file(),
        Loader::Forge | Loader::NeoForge => {
            out_dir.join("run.bat").is_file() || out_dir.join("run.sh").is_file()
        }
        _ => false,
    }
}

/// 目录里已经有加载器文件时提醒一句：这次安装会覆盖它们。
fn warn_if_reinstall(out_dir: &Path, progress: ProgressFn<'_>) {
    let present = out_dir.join("run.bat").is_file()
        || out_dir.join("run.sh").is_file()
        || out_dir.join("libraries").is_dir()
        || out_dir.join("fabric-server-launch.jar").is_file();
    if present {
        progress("输出目录里已经有加载器文件，本次安装会覆盖加载器自身的文件");
    }
}

/* ───────────────────────── 纯逻辑：版本与地址 ───────────────────────── */

/// Fabric 加载器版本列表的地址。
///
/// ⚠ **不要用 `/loader/{game_version}/stable`。** 那条路由实测稳定返回
/// HTTP 400（同主机其它端点全是 200，`/stable/extra` 返回 404 而不是 400，
/// 说明 `/stable` 段被当成版本号去解析了）。用它的话，任何「探测不出
/// 加载器版本」的 Fabric 整合包都装不上服务端，而报错信息只会说
/// 「服务器返回 HTTP 400」，把用户引向网络问题。
///
/// 列表端点返回 255 项、约 590 KB，比那条单点路由重——但它是可用的那条。
/// 版本号在每一项的 `loader.version`，稳定标记在 `loader.stable`。
fn fabric_loader_list_url(game_version: &str) -> String {
    format!("{FABRIC_META}/loader/{game_version}")
}

fn fabric_installer_list_url() -> String {
    format!("{FABRIC_META}/installer")
}

fn forge_installer_url(game_version: &str, loader: &str) -> String {
    format!("{FORGE_MAVEN}/{game_version}-{loader}/forge-{game_version}-{loader}-installer.jar")
}

fn neoforge_installer_url(loader: &str) -> String {
    format!("{NEOFORGE_MAVEN}/{loader}/neoforge-{loader}-installer.jar")
}

/// 从 Fabric 的加载器列表里取第一个稳定版本号。
///
/// ⚠ **版本号在 `loader.version`，不在元素的顶层。**
/// 真实响应里每个元素长这样：
///
/// ```json
/// { "loader": { "separator": "...", "build": 16, "maven": "...",
///               "version": "0.20.1", "stable": true },
///   "intermediary": { ... },
///   "launcherMeta": { ... } }
/// ```
///
/// 顶层只有 `loader` / `intermediary` / `launcherMeta` 三个键。读顶层
/// `version` 永远拿不到值，于是「Fabric 没有提供稳定版」这条错误文案
/// 会在明明有版本的情况下报出来——排查方向完全错。
///
/// 优先取 `stable == true` 的第一项；一个都没有时退回第一项（总比
/// 直接失败好：能装上一个版本，用户至少能开服）。两项都要求版本号非空。
fn pick_fabric_loader(json: &serde_json::Value) -> Option<String> {
    let arr = json.as_array()?;

    let read_version = |item: &serde_json::Value| -> Option<String> {
        item.get("loader")?
            .get("version")?
            .as_str()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };

    arr.iter()
        .find(|item| {
            item.get("loader")
                .and_then(|l| l.get("stable"))
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false)
        })
        .and_then(read_version)
        // 没有任何一项标 stable：退回第一项，别让整条路断掉
        .or_else(|| arr.first().and_then(read_version))
}

/// 从 Forge 的 promotions 清单里挑版本：推荐优先，没有再退到最新。
fn pick_forge_version(json: &serde_json::Value, game_version: &str) -> Option<String> {
    // 这份清单历史上两个键名都用过，两种都认，免得哪天换了键就整条路断掉。
    let promos = json
        .get("promotions")
        .or_else(|| json.get("promos"))?
        .as_object()?;

    let read = |key: &str| -> Option<String> {
        promos
            .get(key)
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    };

    read(&format!("{game_version}-recommended")).or_else(|| read(&format!("{game_version}-latest")))
}

/// 把 Minecraft 版本换算成 NeoForge 的版本前缀。
///
/// NeoForge 从 1.20.2 起才另立版本线，编号直接跟着游戏版本走：
/// `1.21.1` → `21.1.`，`1.20.4` → `20.4.`，`1.21` → `21.0.`。
/// 1.20.1 及更早的 NeoForge 还是 Forge 的分支，编号是 47.x，
/// 换算不出来，只能让用户改用 Forge。
fn neoforge_prefix(game_version: &str) -> Result<String, String> {
    let mut parts = game_version.split('.');

    let major: u32 = parts
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| {
            format!(
                "无法从 Minecraft 版本「{game_version}」推断 NeoForge 版本：版本号应形如 1.21.1。下一步：手动填写 NeoForge 版本（形如 21.1.72）后重试。"
            )
        })?;

    let minor: u32 = parts
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| {
            format!(
                "无法从 Minecraft 版本「{game_version}」推断 NeoForge 版本：缺少副版本号。下一步：手动填写 NeoForge 版本后重试。"
            )
        })?;

    // 第三段可能带后缀（1.21.1-pre1），只取开头的数字
    let patch = parts.next().and_then(leading_number).unwrap_or(0);

    if major != 1 {
        return Err(format!(
            "NeoForge 的版本编号规则只对 Minecraft 1.x 成立，无法为「{game_version}」推断版本。下一步：手动填写 NeoForge 版本后重试。"
        ));
    }

    if minor < 20 || (minor == 20 && patch <= 1) {
        return Err(format!(
            "该版本请使用 Forge：Minecraft {game_version} 的 NeoForge 仍是 Forge 的分支（编号 47.x），没有独立的版本线。下一步：将加载器改为 Forge 后重新安装。"
        ));
    }

    Ok(format!("{minor}.{patch}."))
}

/// 取开头的连续数字，`1-pre1` → `1`。
fn leading_number(s: &str) -> Option<u32> {
    let digits: String = s.chars().take_while(char::is_ascii_digit).collect();
    if digits.is_empty() {
        None
    } else {
        digits.parse().ok()
    }
}

/// 把 maven-metadata.xml 里的 `<version>` 全抓出来。
///
/// 只认 `<version>` 标签：同一份文件里还有 `<latest>`、`<release>`、
/// `<lastUpdated>`，它们不是可选的构件版本。
fn extract_xml_versions(xml: &str) -> Vec<String> {
    const OPEN: &str = "<version>";
    const CLOSE: &str = "</version>";

    let mut out = Vec::new();
    let mut rest = xml;

    while let Some(start) = rest.find(OPEN) {
        let after = &rest[start + OPEN.len()..];
        let Some(end) = after.find(CLOSE) else {
            break;
        };
        let value = after[..end].trim();
        if !value.is_empty() {
            out.push(value.to_string());
        }
        rest = &after[end + CLOSE.len()..];
    }

    out
}

/// 把版本号切成数字段，用于按数值比较。
///
/// 直接比字符串会把 `21.1.9` 判成比 `21.1.72` 大（字典序里 '9' > '7'），
/// 挑出来的就会是个旧版本。
fn version_segments(v: &str) -> Vec<u64> {
    v.split('.')
        .map(|part| {
            let digits: String = part.chars().take_while(char::is_ascii_digit).collect();
            digits.parse().unwrap_or(0)
        })
        .collect()
}

/// 在前缀匹配的版本里挑最大的一个。
///
/// 优先要正式版：前缀匹配到的可能是 `21.1.100-beta`，
/// 给用户装 beta 版不在这个工具的决定范围内。只有全是预发布时才退而求其次。
fn pick_neoforge_version(versions: &[String], prefix: &str) -> Option<String> {
    let mut stable: Option<&String> = None;
    let mut any: Option<&String> = None;

    for v in versions {
        if !v.starts_with(prefix) {
            continue;
        }

        let key = version_segments(v);
        if any.is_none_or(|cur| key > version_segments(cur)) {
            any = Some(v);
        }

        if v.contains('-') {
            continue;
        }
        if stable.is_none_or(|cur| key > version_segments(cur)) {
            stable = Some(v);
        }
    }

    stable.or(any).cloned()
}

/// 下载中的文件先落在 `<目标>.part`，写完再改名。
fn with_part_suffix(dest: &Path) -> PathBuf {
    let mut p = dest.as_os_str().to_os_string();
    p.push(".part");
    PathBuf::from(p)
}

/* ───────────────────────── 测试 ───────────────────────── */

#[cfg(test)]
mod tests {
    use super::*;

    struct TestDirectory(PathBuf);

    impl TestDirectory {
        fn new() -> Self {
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let dir = std::env::temp_dir().join(format!(
                "modtriage_installer_sim_{}_{}",
                std::process::id(),
                NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
            std::fs::create_dir(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn simulate_http(responses: Vec<Vec<u8>>) -> (String, std::thread::JoinHandle<()>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}/artifact.jar", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            for response in responses {
                let mut socket = loop {
                    match listener.accept() {
                        Ok((socket, _)) => break socket,
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            assert!(
                                std::time::Instant::now() < deadline,
                                "模拟HTTP服务等待请求超时"
                            );
                            std::thread::park_timeout(Duration::from_millis(5));
                        }
                        Err(error) => panic!("模拟HTTP服务接收请求失败：{error}"),
                    }
                };
                socket.set_nonblocking(false).unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                socket
                    .set_write_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut request = [0; 4096];
                let _ = socket.read(&mut request);
                let _ = socket.write_all(&response);
            }
        });
        (url, server)
    }

    fn http_response(status: &str, body: &[u8]) -> Vec<u8> {
        let mut response = format!("HTTP/1.0 {status}\r\nConnection: close\r\n\r\n").into_bytes();
        response.extend_from_slice(body);
        response
    }

    fn simulated_jar() -> Vec<u8> {
        use std::io::Write;
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        zip.start_file(
            "META-INF/MANIFEST.MF",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        zip.write_all(b"Manifest-Version: 1.0\n").unwrap();
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn fabric_官方地址与元数据摘要严格校验() {
        let good = serde_json::json!([{"stable":true,"version":"1.1.2","url":"https://maven.fabricmc.net/net/fabricmc/fabric-installer/1.1.2/fabric-installer-1.1.2.jar"}]);
        let (version, url, digest) = parse_fabric_location(&good).unwrap();
        assert_eq!(version, "1.1.2");
        assert!(url.starts_with("https://maven.fabricmc.net/net/fabricmc/fabric-installer/"));
        assert!(
            digest.is_none(),
            "官方无内联摘要时必须再取sidecar，不代表允许无校验安装"
        );
        for bad in [
            "http://maven.fabricmc.net/net/fabricmc/fabric-installer/1.1.2/fabric-installer-1.1.2.jar",
            "https://maven.fabricmc.net.evil.test/a.jar",
            "https://maven.fabricmc.net/other/a.jar",
            "https://user@maven.fabricmc.net/net/fabricmc/fabric-installer/1.1.2/fabric-installer-1.1.2.jar",
        ] {
            let mut json = good.clone();
            json[0]["url"] = bad.into();
            assert!(
                parse_fabric_location(&json)
                    .unwrap_err()
                    .contains("不是预期的官方")
            );
        }
        for malformed in ["", "ab", "g", "00 00"] {
            assert!(
                ExpectedDigest::parse(malformed, true)
                    .err()
                    .unwrap()
                    .contains("缺失或格式无效")
            );
        }
    }

    #[test]
    fn fabric_安装参数保留版本与中文空格路径() {
        let args = fabric_install_args("1.21.1", "0.16.9", Path::new("D:/中文 服务端"));
        assert_eq!(
            args,
            [
                "server",
                "-dir",
                "D:/中文 服务端",
                "-mcversion",
                "1.21.1",
                "-loader",
                "0.16.9",
                "-downloadMinecraft"
            ]
            .map(std::ffi::OsString::from)
        );
    }

    #[tokio::test]
    async fn fabric_无内联摘要必须取得有效官方sidecar() {
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        for (status, body, accepted) in [
            ("200 OK", "a".repeat(64), true),
            ("200 OK", String::new(), false),
            ("200 OK", "malformed".to_string(), false),
            ("404 Not Found", String::new(), false),
        ] {
            let (url, server) = simulate_http(vec![http_response(status, body.as_bytes())]);
            let result = resolve_fabric_digest(&client, &url, None, &|| false).await;
            server.join().unwrap();
            if accepted {
                assert!(
                    matches!(result.unwrap(), ExpectedDigest::Sha256(value) if value == "a".repeat(64))
                );
            } else {
                let error = result.err().unwrap();
                assert!(error.contains("失败") || error.contains("无效"), "{error}");
            }
        }
        let error =
            resolve_fabric_digest(&client, "http://127.0.0.1:1", Some("invalid"), &|| false)
                .await
                .err()
                .unwrap();
        assert!(error.contains("格式无效"), "内联摘要无效不允许回退或跳过");
    }

    #[tokio::test]
    async fn sha1_兼容摘要仍校验实际工件且支持取消() {
        let dir = TestDirectory::new();
        let path = dir.0.join("artifact.jar");
        let bytes = simulated_jar();
        std::fs::write(&path, &bytes).unwrap();
        let correct = ExpectedDigest::Sha1(digest_hex(&sha1::Sha1::digest(&bytes)));
        verify_digest(&path, &correct, &|| false).await.unwrap();
        let incorrect = ExpectedDigest::Sha1("0".repeat(40));
        assert!(
            verify_digest(&path, &incorrect, &|| false)
                .await
                .unwrap_err()
                .contains("摘要不一致")
        );
        assert!(
            verify_digest(&path, &correct, &|| true)
                .await
                .unwrap_err()
                .contains("取消")
        );
    }

    #[tokio::test]
    async fn 官方摘要缺失与畸形均失败且仅404兼容sha1() {
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();
        for (responses, expected) in [
            (
                vec![
                    http_response("404 Not Found", b""),
                    http_response("404 Not Found", b""),
                ],
                "不可用",
            ),
            (vec![http_response("200 OK", b"not-a-checksum")], "格式无效"),
            (vec![http_response("503 Unavailable", b"")], "不可用"),
        ] {
            let (url, server) = simulate_http(responses);
            let error = resolve_maven_digest(&client, &url, &|| false)
                .await
                .err()
                .unwrap();
            server.join().unwrap();
            assert!(error.contains(expected), "{error}");
        }
        let (url, server) = simulate_http(vec![
            http_response("404 Not Found", b""),
            http_response("200 OK", "a".repeat(40).as_bytes()),
        ]);
        assert!(
            matches!(resolve_maven_digest(&client, &url, &|| false).await.unwrap(), ExpectedDigest::Sha1(value) if value == "a".repeat(40))
        );
        server.join().unwrap();
    }

    #[tokio::test]
    async fn 无长度下载成功与摘要错误超限均不遗留半成品() {
        let body = simulated_jar();
        let correct = ExpectedDigest::Sha256(digest_hex(&sha2::Sha256::digest(&body)));
        let wrong = ExpectedDigest::Sha256("0".repeat(64));
        for (digest, limit, expected) in [
            (&correct, body.len() as u64, None),
            (&wrong, body.len() as u64, Some("摘要不一致")),
            (&correct, body.len() as u64 - 1, Some("超过下载大小上限")),
        ] {
            let dir = TestDirectory::new();
            let dest = dir.0.join("installer.jar");
            if expected.is_some() {
                std::fs::write(&dest, b"previous-file").unwrap();
            }
            let (url, server) = simulate_http(vec![http_response("200 OK", &body)]);
            let dl = Download {
                url: &url,
                expected: digest,
                max_bytes: limit,
                label: "测试安装器",
                cancel: &|| false,
                progress: &|_| {},
                on_bytes: &|_, _| {},
            };
            let client = reqwest::Client::builder().no_proxy().build().unwrap();
            let result = download_to(&client, &dl, &dest).await;
            server.join().unwrap();
            match expected {
                None => {
                    assert_eq!(result.unwrap(), body.len() as u64);
                    assert_eq!(std::fs::read(&dest).unwrap(), body);
                }
                Some(text) => {
                    assert!(result.unwrap_err().contains(text));
                    assert_eq!(std::fs::read(&dest).unwrap(), b"previous-file");
                }
            }
            assert!(!with_part_suffix(&dest).exists());
        }
    }

    #[tokio::test]
    async fn 安装下载客户端不跟随非官方重定向() {
        let (url, server) = simulate_http(vec![b"HTTP/1.0 302 Found\r\nLocation: http://127.0.0.1:1/not-official\r\nConnection: close\r\n\r\n".to_vec()]);
        let response = build_client().unwrap().get(&url).send().await.unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::FOUND);
        server.join().unwrap();
    }

    #[tokio::test]
    async fn 等待版本清单响应时可以取消() {
        use std::io::{Read, Write};
        use std::sync::atomic::{AtomicBool, Ordering};
        for send_headers in [false, true] {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let server = std::thread::spawn(move || {
                let (mut socket, _) = listener.accept().unwrap();
                let mut request = [0; 1024];
                let _ = socket.read(&mut request);
                if send_headers {
                    let _ = socket.write_all(b"HTTP/1.0 200 OK\r\nConnection: close\r\n\r\n");
                    let _ = socket.flush();
                }
                std::thread::sleep(Duration::from_millis(500));
            });
            let cancelled = Arc::new(AtomicBool::new(false));
            let toggle = Arc::clone(&cancelled);
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(100)).await;
                toggle.store(true, Ordering::SeqCst);
            });
            let client = reqwest::Client::builder().no_proxy().build().unwrap();
            let cancel = || cancelled.load(Ordering::SeqCst);
            let result = tokio::time::timeout(
                Duration::from_millis(400),
                get_text(
                    &client,
                    &format!("http://{address}/metadata"),
                    &cancel,
                    "版本清单",
                ),
            )
            .await;
            assert!(
                result
                    .expect("取消应及时响应")
                    .unwrap_err()
                    .contains("取消")
            );
            server.join().unwrap();
        }
    }

    #[tokio::test]
    async fn 版本清单无长度响应仍限制实际大小() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut request = [0; 1024];
            let _ = socket.read(&mut request);
            let _ = socket.write_all(b"HTTP/1.0 200 OK\r\nConnection: close\r\n\r\n");
            let _ = socket.write_all(&vec![b'x'; MAX_METADATA_BYTES + 1]);
        });
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let result = get_text(
            &client,
            &format!("http://{address}/metadata"),
            &|| false,
            "版本清单",
        )
        .await;
        server.join().unwrap();
        assert!(result.unwrap_err().contains("超过大小上限"));
    }

    #[tokio::test]
    async fn 最终进度回调取消后不发布安装包() {
        use std::io::{Read, Write};
        use std::sync::atomic::{AtomicBool, Ordering};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut request = [0; 1024];
            let _ = socket.read(&mut request);
            socket
                .write_all(b"HTTP/1.0 200 OK\r\nContent-Length: 4\r\n\r\nPK\x03\x04")
                .unwrap();
        });
        let dir =
            std::env::temp_dir().join(format!("modtriage_cancel_last_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dest = dir.join("installer.jar");
        let cancelled = AtomicBool::new(false);
        let cancel = || cancelled.load(Ordering::SeqCst);
        let on_bytes = |_: u64, _: u64| cancelled.store(true, Ordering::SeqCst);
        let progress = |_: &str| {};
        let url = format!("http://{address}/installer");
        let digest = ExpectedDigest::parse(&"0".repeat(64), true).unwrap();
        let dl = Download {
            url: &url,
            expected: &digest,
            max_bytes: MAX_DOWNLOAD_BYTES,
            label: "安装包",
            cancel: &cancel,
            progress: &progress,
            on_bytes: &on_bytes,
        };
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let result = download_to(&client, &dl, &dest).await;
        server.join().unwrap();
        assert!(result.unwrap_err().contains("取消"));
        assert!(!dest.exists());
        assert!(!with_part_suffix(&dest).exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn 版本清单大小限制按实际读取字节检查() {
        let mut body = vec![b'a'; MAX_METADATA_BYTES - 1];
        assert!(append_metadata_chunk(&mut body, b"b").is_ok());
        assert_eq!(body.len(), MAX_METADATA_BYTES);
        assert!(append_metadata_chunk(&mut body, b"c").is_err());
        assert_eq!(body.len(), MAX_METADATA_BYTES);
    }

    /* 下载完整性校验 */

    /// 真 zip/jar 的文件头必须通过校验。
    #[tokio::test]
    async fn zip_魔数校验接受真_jar() {
        let dir =
            std::env::temp_dir().join(format!("modtriage_zipmagic_ok_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();

        let jar = dir.join("good.jar");
        // PK\x03\x04 是 zip 本地文件头
        std::fs::write(&jar, [0x50, 0x4B, 0x03, 0x04, 0, 0, 0, 0]).unwrap();
        assert!(verify_zip_magic(&jar).await.is_ok(), "真 jar 应当通过");

        // 空归档（只有 EOCD）也算合法 zip
        let empty = dir.join("empty.jar");
        std::fs::write(&empty, [0x50, 0x4B, 0x05, 0x06, 0, 0]).unwrap();
        assert!(verify_zip_magic(&empty).await.is_ok(), "空 zip 也应当通过");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 代理返回的 HTML 错误页必须被拦住。
    ///
    /// 这是「下载完成但内容是错误页」这条路径的唯一防线：
    /// 长度校验挡不住它（服务器会老实报 Content-Length），
    /// 只有文件头能识别。
    #[tokio::test]
    async fn zip_魔数校验拒绝_html_错误页() {
        let dir =
            std::env::temp_dir().join(format!("modtriage_zipmagic_bad_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();

        let html = dir.join("page.jar");
        std::fs::write(&html, b"<!doctype html><html>502 Bad Gateway</html>").unwrap();
        let err = verify_zip_magic(&html).await.unwrap_err();
        assert!(err.contains("不是 zip 格式"), "实际：{err}");

        // 太小的文件读不出文件头，也要报错而不是当成通过
        let tiny = dir.join("tiny.jar");
        std::fs::write(&tiny, b"PK").unwrap();
        assert!(verify_zip_magic(&tiny).await.is_err(), "过短的文件不该通过");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn 安装包结构校验拒绝伪造与空归档() {
        use std::io::Write;

        let dir =
            std::env::temp_dir().join(format!("modtriage_jar_structure_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let valid = dir.join("valid.jar");
        let file = std::fs::File::create(&valid).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        writer
            .start_file(
                "META-INF/MANIFEST.MF",
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
        writer.write_all(b"Manifest-Version: 1.0\n").unwrap();
        writer.finish().unwrap();
        assert!(verify_jar_structure(&valid).await.is_ok());

        let fake = dir.join("fake.jar");
        std::fs::write(&fake, b"PK\x03\x04\0\0\0\0").unwrap();
        assert!(verify_zip_magic(&fake).await.is_ok());
        assert!(verify_jar_structure(&fake).await.is_err());

        let empty = dir.join("empty.jar");
        zip::ZipWriter::new(std::fs::File::create(&empty).unwrap())
            .finish()
            .unwrap();
        assert!(verify_jar_structure(&empty).await.is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn 安装包结构校验兼容尾随换行与二进制注释() {
        use std::io::Write;
        let dir = std::env::temp_dir().join(format!(
            "modtriage_jar_compat_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        zip.start_file(
            "META-INF/MANIFEST.MF",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        zip.write_all(b"Manifest-Version: 1.0\n").unwrap();
        let mut bytes = zip.finish().unwrap().into_inner();
        let end = bytes.len() - 22;
        let mut comment = b"PK\x05\x06".to_vec();
        comment.resize(22, 0);
        comment[10..12].copy_from_slice(&32_769_u16.to_le_bytes());
        bytes[end + 20..end + 22].copy_from_slice(&22_u16.to_le_bytes());
        bytes.extend_from_slice(&comment);
        bytes.extend_from_slice(b"\r\n");
        let path = dir.join("compat.jar");
        std::fs::write(&path, bytes).unwrap();
        assert!(verify_jar_structure(&path).await.is_ok());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /* 版本白名单 */

    #[test]
    fn 版本白名单接受常见版本号() {
        for v in [
            "1.21.1",
            "1.20.1",
            "47.2.0",
            "21.1.72",
            "0.16.9",
            "1.0.0-rc1",
            "1.21.1_pre",
            "1.20.4+build.7",
            "a1",
        ] {
            assert!(validate_version(v, "版本").is_ok(), "应当接受：{v}");
        }
    }

    #[test]
    fn 版本白名单拒绝空串与纯空白() {
        for v in ["", " ", "   ", "\t", "\n"] {
            let err = validate_version(v, "版本").unwrap_err();
            assert!(err.contains("为空"), "空版本应给出明确提示：{err}");
        }
    }

    #[test]
    fn 版本白名单拒绝注入与路径穿越() {
        for v in [
            "../etc/passwd",
            "1.0/../../x",
            "1.0\\x",
            "1.0 2.0",
            "1.0;rm -rf /",
            "1.0?x=1",
            "1.0#frag",
            "1.0%2e",
            "1.0\n1.0",
            "版本",
        ] {
            assert!(validate_version(v, "版本").is_err(), "应当拒绝：{v}");
        }
    }

    #[test]
    fn 版本白名单拒绝以点开头() {
        let err = validate_version(".ssh", "版本").unwrap_err();
        assert!(err.contains("不能以点开头"), "实际提示：{err}");
        assert!(validate_version("..", "版本").is_err());
        assert!(validate_version(".1", "版本").is_err());
    }

    #[test]
    fn 版本白名单拒绝超长版本号() {
        let long = "1".repeat(MAX_VERSION_LEN + 1);
        let err = validate_version(&long, "版本").unwrap_err();
        assert!(err.contains("太长"), "实际提示：{err}");

        let ok = "1".repeat(MAX_VERSION_LEN);
        assert!(validate_version(&ok, "版本").is_ok(), "刚好到上限应当接受");
    }

    /* Fabric 地址拼接 */

    #[test]
    fn fabric_加载器列表地址拼接() {
        assert_eq!(
            fabric_loader_list_url("1.21.1"),
            "https://meta.fabricmc.net/v2/versions/loader/1.21.1"
        );
        // ⚠ 明确断言**不再**用 /stable 后缀：那条路由实测 400
        assert!(
            !fabric_loader_list_url("1.21.1").ends_with("/stable"),
            "不要再拼 /stable 后缀，那条路由返回 400"
        );
    }

    #[test]
    fn fabric_安装器列表地址拼接() {
        assert_eq!(
            fabric_installer_list_url(),
            "https://meta.fabricmc.net/v2/versions/installer"
        );
    }

    /// 加载器列表的解析：版本号在 `loader.version`，不在顶层。
    ///
    /// 这条测试喂的是**真实响应形状**（顶层只有 loader / intermediary /
    /// launcherMeta）。曾经的测试喂 `[{"version":"0.16.9","stable":true}]`——
    /// 那个形状与真实响应不一致，于是测试绿着而功能是坏的。
    #[test]
    fn fabric_从真实响应形状里取加载器版本() {
        let json: serde_json::Value = serde_json::from_str(
            r#"[
              {"loader":{"version":"0.20.1","stable":true,"build":16},
               "intermediary":{"version":"1.21.1","maven":"x"},
               "launcherMeta":{"version":1}},
              {"loader":{"version":"0.19.2","stable":true,"build":15},
               "intermediary":{"version":"1.21.1","maven":"x"},
               "launcherMeta":{"version":1}}
            ]"#,
        )
        .expect("测试用 JSON 应当能解析");
        assert_eq!(
            pick_fabric_loader(&json).as_deref(),
            Some("0.20.1"),
            "版本号在 loader.version，取第一个 stable"
        );

        // 没有 stable 标记时退回第一项，别让整条路断掉
        let no_stable: serde_json::Value = serde_json::from_str(
            r#"[{"loader":{"version":"0.21.0-beta.1","stable":false},"intermediary":{},"launcherMeta":{}}]"#,
        )
        .expect("测试用 JSON 应当能解析");
        assert_eq!(
            pick_fabric_loader(&no_stable).as_deref(),
            Some("0.21.0-beta.1"),
            "一个 stable 都没有时退回第一项"
        );

        let empty: serde_json::Value = serde_json::from_str("[]").expect("空数组应当能解析");
        assert!(pick_fabric_loader(&empty).is_none());
        assert!(pick_fabric_loader(&serde_json::json!({"not":"an array"})).is_none());
        // 顶层有 version 但 loader 里没有：不该被误读
        let decoy: serde_json::Value =
            serde_json::from_str(r#"[{"version":"9.9.9","intermediary":{}}]"#)
                .expect("测试用 JSON 应当能解析");
        assert!(
            pick_fabric_loader(&decoy).is_none(),
            "顶层 version 不是加载器版本，不能当它用"
        );
    }

    #[test]
    fn fabric_取第一个稳定安装器() {
        let json = serde_json::json!([
            {"version":"2.0.0","stable":false},
            {"version":"1.0.1","stable":true,"url":"https://maven.fabricmc.net/net/fabricmc/fabric-installer/1.0.1/fabric-installer-1.0.1.jar"},
            {"version":"1.0.0","stable":true}
        ]);
        assert_eq!(parse_fabric_location(&json).unwrap().0, "1.0.1");
        let no_stable = serde_json::json!([{"version":"2.0.0","stable":false}]);
        assert!(
            parse_fabric_location(&no_stable)
                .unwrap_err()
                .contains("没有可用的稳定安装器")
        );
    }

    /* Forge 地址与版本 */

    #[test]
    fn forge_安装器地址拼接() {
        assert_eq!(
            forge_installer_url("1.20.1", "47.2.0"),
            "https://maven.minecraftforge.net/net/minecraftforge/forge/1.20.1-47.2.0/forge-1.20.1-47.2.0-installer.jar"
        );
    }

    #[test]
    fn forge_推荐版优先于最新版() {
        let json = serde_json::json!({
            "promotions": {
                "1.20.1-latest": "47.3.0",
                "1.20.1-recommended": "47.2.0"
            }
        });
        assert_eq!(
            pick_forge_version(&json, "1.20.1").as_deref(),
            Some("47.2.0")
        );
    }

    #[test]
    fn forge_没有推荐版时回退到最新版() {
        let json = serde_json::json!({ "promotions": { "1.20.1-latest": "47.3.0" } });
        assert_eq!(
            pick_forge_version(&json, "1.20.1").as_deref(),
            Some("47.3.0")
        );
    }

    #[test]
    fn forge_也认旧的_promos_键() {
        let json = serde_json::json!({ "promos": { "1.16.5-latest": "36.2.39" } });
        assert_eq!(
            pick_forge_version(&json, "1.16.5").as_deref(),
            Some("36.2.39")
        );
    }

    #[test]
    fn forge_没有这个游戏版本时返回_none() {
        let json = serde_json::json!({ "promotions": { "1.20.1-latest": "47.3.0" } });
        assert!(pick_forge_version(&json, "1.99").is_none());
        assert!(pick_forge_version(&serde_json::json!({}), "1.20.1").is_none());
    }

    /* NeoForge 前缀与版本选择 */

    #[test]
    fn neoforge_版本前缀换算() {
        assert_eq!(neoforge_prefix("1.21.1").unwrap(), "21.1.");
        assert_eq!(neoforge_prefix("1.20.4").unwrap(), "20.4.");
        assert_eq!(neoforge_prefix("1.20.2").unwrap(), "20.2.");
        assert_eq!(
            neoforge_prefix("1.21").unwrap(),
            "21.0.",
            "没有补丁号时按 0 处理"
        );
        assert_eq!(
            neoforge_prefix("1.21.1-pre1").unwrap(),
            "21.1.",
            "带后缀的版本只取开头的数字"
        );
    }

    #[test]
    fn neoforge_旧版本提示改用_forge() {
        let err = neoforge_prefix("1.20.1").unwrap_err();
        assert!(err.contains("请使用 Forge"), "实际提示：{err}");
        assert!(neoforge_prefix("1.19.2").is_err());
        assert!(neoforge_prefix("1.16.5").is_err());
    }

    #[test]
    fn neoforge_无法解析的版本给出明确错误() {
        assert!(neoforge_prefix("不知道").is_err());
        assert!(neoforge_prefix("").is_err());
        assert!(neoforge_prefix("1").is_err(), "只有一段时无法推断");
        assert!(neoforge_prefix("2.0.0").is_err(), "只认 1.x 的编号规则");
    }

    #[test]
    fn neoforge_安装器地址拼接() {
        assert_eq!(
            neoforge_installer_url("21.1.72"),
            "https://maven.neoforged.net/releases/net/neoforged/neoforge/21.1.72/neoforge-21.1.72-installer.jar"
        );
    }

    #[test]
    fn neoforge_版本选择取前缀匹配的最大稳定版() {
        let versions: Vec<String> = [
            "21.0.167",
            "21.1.9",
            "21.1.72",
            "21.1.100-beta",
            "21.2.0",
            "20.4.237",
        ]
        .iter()
        .map(std::string::ToString::to_string)
        .collect();

        assert_eq!(
            pick_neoforge_version(&versions, "21.1.").as_deref(),
            Some("21.1.72"),
            "21.1.9 与 21.1.72 要按数值比，且跳过 beta"
        );
        assert_eq!(
            pick_neoforge_version(&versions, "21.0.").as_deref(),
            Some("21.0.167")
        );
    }

    #[test]
    fn neoforge_只有预发布时也能挑出一个() {
        let versions: Vec<String> = ["21.1.5-beta", "21.1.6-beta"]
            .iter()
            .map(std::string::ToString::to_string)
            .collect();
        assert_eq!(
            pick_neoforge_version(&versions, "21.1.").as_deref(),
            Some("21.1.6-beta")
        );
    }

    #[test]
    fn neoforge_没有前缀匹配时返回_none() {
        let versions: Vec<String> = ["21.0.1", "20.4.2"]
            .iter()
            .map(std::string::ToString::to_string)
            .collect();
        assert!(pick_neoforge_version(&versions, "21.1.").is_none());
        assert!(pick_neoforge_version(&[], "21.1.").is_none());
    }

    /* XML 与版本比较 */

    #[test]
    fn 从_maven_元数据里提取版本列表() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<metadata>
  <groupId>net.neoforged</groupId>
  <versioning>
    <latest>21.1.72</latest>
    <release>21.1.72</release>
    <versions>
      <version>21.1.9</version>
      <version>21.1.72</version>
    </versions>
    <lastUpdated>20250101000000</lastUpdated>
  </versioning>
</metadata>"#;

        let versions = extract_xml_versions(xml);
        assert_eq!(versions, vec!["21.1.9".to_string(), "21.1.72".to_string()]);
        assert!(
            !versions.iter().any(|v| v.contains("20250101000000")),
            "只认 <version> 标签"
        );
    }

    #[test]
    fn 提取_xml_遇到残缺标签不panic() {
        assert_eq!(
            extract_xml_versions("<version>21.1.0").len(),
            0,
            "未闭合标签不该抽出条目"
        );
        assert_eq!(extract_xml_versions("").len(), 0, "空文档不该抽出条目");
    }

    #[test]
    fn 版本比较按数值而不是字典序() {
        assert!(version_segments("21.1.72") > version_segments("21.1.9"));
        assert!(version_segments("21.2.0") > version_segments("21.1.72"));
        assert_eq!(version_segments("21.1"), vec![21, 1]);
        assert_eq!(version_segments("21.1.0"), vec![21, 1, 0]);
    }

    /* 产物校验 */

    #[test]
    fn 下载临时文件名加_part_后缀() {
        let part = with_part_suffix(Path::new("D:/srv/fabric-server-launch.jar"));
        assert_eq!(part, PathBuf::from("D:/srv/fabric-server-launch.jar.part"));
    }

    #[test]
    fn 空目录里校验产物必定失败() {
        let dir = std::env::temp_dir().join(format!("modtriage_installer_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("应当能创建临时目录");

        for loader in [Loader::Fabric, Loader::Forge, Loader::NeoForge] {
            let err = verify_installed(&dir, loader).unwrap_err();
            assert!(err.contains("加载器安装未完成"), "实际提示：{err}");
        }

        // Fabric 只认自己的 jar
        std::fs::write(dir.join("fabric-server-launch.jar"), b"x").expect("写文件应当成功");
        assert!(verify_installed(&dir, Loader::Fabric).is_ok());
        assert!(!installed_artifacts_present(&dir, Loader::Forge));

        // Forge/NeoForge 只认 run.bat / run.sh。
        // libraries 在安装器中途就会建出来，不能当成功判据。
        std::fs::create_dir_all(dir.join("libraries")).expect("建目录应当成功");
        assert!(
            !installed_artifacts_present(&dir, Loader::Forge),
            "只有 libraries 目录时不该算安装完成"
        );

        std::fs::write(dir.join("run.bat"), b"@echo off").expect("写文件应当成功");
        assert!(installed_artifacts_present(&dir, Loader::Forge));
        assert!(installed_artifacts_present(&dir, Loader::NeoForge));
        assert!(verify_installed(&dir, Loader::NeoForge).is_ok());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
