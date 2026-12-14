//! Minecraft 服务端加载器的官方安装。
//!
//! 三种加载器走三条不同的路：
//!
//! - **Fabric**：从官方元数据取得安装器地址与 SHA-256，校验后运行服务端安装。
//! - **Forge / NeoForge**：必须运行官方 Java 安装器。安装器自己去 maven 拉依赖、
//!   生成 `libraries/` 与 `run.bat`。Windows 可提前下载有官方摘要、可复用的工件。
//!
//! 共同的底线：
//!
//! 1. **版本串先校验再拼 URL**。版本号来自用户输入，也可能来自远端 JSON，
//!    两者都不可信；拼进 URL 或路径之前必须是白名单里的字符。
//! 2. **下载流式落盘**。先写同目录专属临时文件，校验后才发布；中途取消、失败、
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

mod download;
mod runtime_prefetch;
use download::{Download, download_to};

use crate::builder::{AutoInstallCapability, LoaderCapabilities};
use crate::diagnostic_names::{
    FABRIC_LAUNCHER_PROPERTIES_NAME, INSTALL_LOG_NAME, LOADER_BAT_NAME, LOADER_SH_NAME,
    OFFICIAL_LOG_NAME, UNIX_ARGS_NAME, WIN_ARGS_NAME,
};
use sha2::Digest;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::sync::Mutex;
use triage_core::{Loader, digest_hex};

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
const INSTALL_CHECK_TIMEOUT: Duration = Duration::from_secs(50);
const CHECKSUM_REQUEST_TIMEOUT: Duration = Duration::from_secs(20);

/// 版本号长度上限，防止把路径或整段说明文字当成版本号塞进来。
const MAX_VERSION_LEN: usize = 64;

/// 等待子进程时的轮询间隔。取消与超时都靠这轮询来发现。
const POLL_INTERVAL: Duration = Duration::from_millis(250);

/// 下载进度每涨这么多字节报一次，避免回调被刷爆。
const PROGRESS_STEP_BYTES: u64 = 8 * 1024 * 1024;

const LOG_TAIL_BYTES: u64 = 32 * 1024;
const LOG_TAIL_LINES: usize = 12;

// 只约束安装器的控制台流，不改变 Java 的默认文件编码。旧版 Windows JDK
// 读取 sun.*，新版 JDK 支持标准属性；两组同值不会产生歧义。
#[cfg(windows)]
const WINDOWS_INSTALL_CONSOLE_ENCODING: [&str; 4] = [
    "-Dstdout.encoding=UTF-8",
    "-Dstderr.encoding=UTF-8",
    "-Dsun.stdout.encoding=UTF-8",
    "-Dsun.stderr.encoding=UTF-8",
];

fn ordinary_log(path: &Path) -> bool {
    crate::path_safety::reject_link_ancestors(path).is_ok()
        && std::fs::symlink_metadata(path)
            .is_ok_and(|meta| meta.is_file() && !crate::path_safety::is_link_or_reparse(&meta))
}

pub(crate) fn install_log_path(directory: &Path) -> Option<String> {
    [OFFICIAL_LOG_NAME, INSTALL_LOG_NAME]
        .into_iter()
        .map(|name| directory.join(name))
        .find(|path| ordinary_log(path))
        .map(|path| path.display().to_string())
}

pub(crate) async fn record_install_failure(directory: &Path, error: &InstallError) {
    if install_log_path(directory).is_some() {
        return;
    }
    let path = directory.join(INSTALL_LOG_NAME);
    if let Err(error) = crate::path_safety::reject_link_ancestors(&path) {
        tracing::warn!(%error, "无法安全地保存安装失败信息");
        return;
    }
    let result = async {
        let mut file = tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .await?;
        file.write_all(error.to_string().as_bytes()).await?;
        file.flush().await
    }
    .await;
    if let Err(error) = result {
        tracing::warn!(%error, "保存安装失败日志失败");
    }
}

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

#[derive(Clone, Copy)]
struct DownloadFeedback<'a> {
    progress: ProgressFn<'a>,
    on_bytes: BytesFn<'a>,
    installer_mirror: bool,
}

/// 安装加载器所需的一整套输入。
pub struct InstallRequest<'a> {
    /// 优先从固定镜像下载有官方摘要且能被安装器复用的工件。元数据和摘要仍仅走官方。
    pub installer_mirror: bool,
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
    pub cancel: crate::scanner::CancelFn,
    /// 进度文案回调，直接显示给用户
    pub progress: &'a (dyn Fn(&str) + Send + Sync),
    /// 下载字节进度回调
    pub on_bytes: BytesFn<'a>,
}

/// 安装失败类别；中文详情不参与取消判定。
#[derive(Debug, thiserror::Error)]
pub enum InstallError {
    #[error("{0}")]
    Cancelled(String),
    #[error("{0}")]
    Failed(String),
}

impl InstallError {
    pub fn is_cancelled(&self) -> bool {
        matches!(self, Self::Cancelled(_))
    }
}

impl From<String> for InstallError {
    fn from(detail: String) -> Self {
        Self::Failed(detail)
    }
}

pub async fn install(req: InstallRequest<'_>) -> Result<InstalledRuntime, InstallError> {
    let InstallRequest {
        loader,
        game_version,
        loader_version,
        java,
        out_dir,
        cancel,
        progress,
        on_bytes,
        installer_mirror,
    } = req;
    let feedback = DownloadFeedback {
        progress,
        on_bytes,
        installer_mirror,
    };

    let (game_version, loader_version) =
        validate_install_versions(loader, game_version, loader_version)?;

    // 不支持的加载器先挡掉：不该为它建目录，也不该播报「准备安装」。
    if let Some(msg) = unsupported_loader_error(loader) {
        return Err(InstallError::Failed(msg.to_string()));
    }

    ensure_out_dir(out_dir)?;

    // 所有支持的加载器都运行经过官方摘要校验的 Java 安装器。
    check_java(java)?;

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
                feedback,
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
                feedback,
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
                feedback,
            )
            .await
        }
        // 入口处已经返回，这里再兜一次；走不到，但也不 panic。
        other => Err((unsupported_loader_error(other)
            .unwrap_or("这个加载器没有可用的安装方式")
            .to_string())
        .into()),
    }
}

#[derive(serde::Serialize)]
pub(crate) struct InstallNetworkCheck {
    loader_version: String,
    artifact_url: String,
}

/// 仅检查所选加载器的版本及安装器校验信息，不下载或执行安装包。
pub(crate) async fn check_network(
    loader: Loader,
    game_version: &str,
    explicit: Option<&str>,
) -> Result<InstallNetworkCheck, InstallError> {
    let (game_version, explicit) = validate_install_versions(loader, game_version, explicit)?;
    if let Some(message) = unsupported_loader_error(loader) {
        return Err(message.to_owned().into());
    }

    let client = build_client()?;
    let check = async {
        let cancel = &|| false;
        let loader_version =
            resolve_install_loader(&client, loader, game_version, explicit, cancel).await?;
        let artifact_url = match loader {
            Loader::Fabric => resolve_fabric_installer(&client, cancel).await?.url,
            Loader::NeoForge => {
                let url = maven_installer_url(loader, game_version, &loader_version);
                require_neoforge_official_digest(
                    resolve_maven_digest(&client, &url, cancel).await,
                )?;
                url
            }
            Loader::Forge => {
                let url = maven_installer_url(loader, game_version, &loader_version);
                resolve_maven_digest(&client, &url, cancel).await?;
                url
            }
            _ => return Err("没有可检查的官方安装器。".to_owned().into()),
        };
        Ok(InstallNetworkCheck {
            loader_version,
            artifact_url,
        })
    };
    tokio::time::timeout(INSTALL_CHECK_TIMEOUT, check).await.map_err(|_| {
        format!("检查 {} 官方版本及安装器摘要超时（{} 秒）。请检查到官方源的网络或代理后重试；镜像不能替代官方校验。", loader.label(), INSTALL_CHECK_TIMEOUT.as_secs())
    })?
}

async fn resolve_install_loader(
    client: &reqwest::Client,
    loader: Loader,
    game_version: &str,
    explicit: Option<&str>,
    cancel: CancelFn<'_>,
) -> Result<String, InstallError> {
    // 即使手填 NeoForge 版本，也不允许跨进旧 Forge 游戏版本线。
    let neo_prefix = if loader == Loader::NeoForge {
        Some(neoforge_prefix(game_version)?)
    } else {
        None
    };
    if let Some(version) = explicit {
        return Ok(version.to_owned());
    }
    match loader {
        Loader::Fabric => resolve_fabric_loader(client, game_version, cancel).await,
        Loader::Forge => resolve_forge_version(client, game_version, cancel).await,
        Loader::NeoForge => {
            let prefix = neo_prefix.ok_or_else(|| "无法确定 NeoForge 游戏版本分支。".to_owned())?;
            resolve_neoforge_version(client, game_version, &prefix, cancel).await
        }
        _ => Err("没有可安装的加载器。".to_owned().into()),
    }
}

fn maven_installer_url(loader: Loader, game_version: &str, version: &str) -> String {
    if loader == Loader::NeoForge {
        neoforge_installer_url(version)
    } else {
        forge_installer_url(game_version, version)
    }
}

fn require_neoforge_official_digest(
    official: Result<ExpectedDigest, InstallError>,
) -> Result<ExpectedDigest, InstallError> {
    official.map_err(|error| match error {
        InstallError::Cancelled(_) => error,
        InstallError::Failed(detail) => InstallError::Failed(format!(
            "{detail} 未取得独立于镜像的 NeoForge 官方发布摘要，未下载安装器，也未启动 Java。可访问 https://neoforged.net/ 获取官方安装器并手动安装。"
        )),
    })
}

/// 本工具装不了的加载器，返回给用户看的原因。
fn unsupported_loader_error(loader: Loader) -> Option<&'static str> {
    match LoaderCapabilities::for_loader(loader).auto_install {
        AutoInstallCapability::UnsupportedQuilt => Some(
            "Quilt 没有本工具支持的官方服务端安装方式，这一步做不了。下一步：到 Quilt 官网下载安装器手动装一次服务端，或者把加载器换成 Fabric 后重试。",
        ),
        AutoInstallCapability::UnknownLoader => Some(
            "没有识别出这个整合包用的是哪个加载器，无法安装服务端。下一步：回到上一步手动指定加载器；如果整合包里确实缺加载器信息，只能手动装服务端。",
        ),
        AutoInstallCapability::Supported => None,
    }
}

/* ───────────────────────── Fabric ───────────────────────── */

/// Fabric：解析 loader 与可信安装器，校验摘要后安装服务端。
async fn install_fabric(
    game_version: &str,
    loader_version: Option<&str>,
    java: &Path,
    out_dir: &Path,
    cancellation: crate::scanner::CancelFn,
    feedback: DownloadFeedback<'_>,
) -> Result<InstalledRuntime, InstallError> {
    let DownloadFeedback {
        progress,
        on_bytes,
        installer_mirror,
    } = feedback;
    let cancel = cancellation.as_ref();
    let client = build_client()?;

    if loader_version.is_none() {
        progress(&format!(
            "正在查询 Fabric 为 Minecraft {game_version} 提供的稳定加载器…"
        ));
    }
    let loader = resolve_install_loader(
        &client,
        Loader::Fabric,
        game_version,
        loader_version,
        cancel,
    )
    .await?;

    progress("正在查询 Fabric 安装器版本…");
    let artifact = resolve_fabric_installer(&client, cancel).await?;
    let url = artifact.url;
    let dest = out_dir.join(format!("fabric-installer-{}.jar", artifact.version));

    progress(&format!("正在下载 Fabric 官方安装器（加载器 {loader}）…"));
    let bytes = download_to(
        &client,
        &Download {
            url: &url,
            installer_mirror,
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

    runtime_prefetch::prepare(runtime_prefetch::PrepareRequest {
        client: &client,
        installer: &dest,
        root: out_dir,
        target: runtime_prefetch::Target::Fabric {
            installer_version: &artifact.version,
        },
        game: game_version,
        cancel,
        feedback,
    })
    .await?;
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
    drop_installer(&dest).await;
    let properties = out_dir.join(FABRIC_LAUNCHER_PROPERTIES_NAME);
    match tokio::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&properties)
        .await
    {
        Ok(mut file) => file
            .write_all(b"serverJar=server.jar\n")
            .await
            .map_err(|error| format!("写入 Fabric 官方启动属性失败：{error}"))?,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(format!("创建 Fabric 官方启动属性失败：{error}").into()),
    }
    let runtime = InstalledRuntime::capture_on_worker(
        out_dir,
        Loader::Fabric,
        game_version,
        &loader,
        cancellation,
    )
    .await?;
    progress("Fabric 加载器安装完成");
    Ok(runtime)
}

/// 解析 Fabric 的最新稳定 loader 版本。
async fn resolve_fabric_loader(
    client: &reqwest::Client,
    game_version: &str,
    cancel: CancelFn<'_>,
) -> Result<String, InstallError> {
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
) -> Result<FabricArtifact, InstallError> {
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
    cancellation: crate::scanner::CancelFn,
    feedback: DownloadFeedback<'_>,
) -> Result<InstalledRuntime, InstallError> {
    let DownloadFeedback {
        progress,
        on_bytes,
        installer_mirror,
    } = feedback;
    let cancel = cancellation.as_ref();
    let client = build_client()?;

    if loader_version.is_none() {
        progress(&format!(
            "正在查询 Forge 为 Minecraft {game_version} 推荐的版本…"
        ));
    }
    let loader =
        resolve_install_loader(&client, Loader::Forge, game_version, loader_version, cancel)
            .await?;

    warn_if_reinstall(out_dir, progress);

    let url = maven_installer_url(Loader::Forge, game_version, &loader);
    let installer = out_dir.join(format!("forge-{game_version}-{loader}-installer.jar"));

    progress("正在校验 Forge 官方安装器摘要…");
    let digest = resolve_maven_digest(&client, &url, cancel).await?;
    progress(&format!("正在下载 Forge {loader} 安装器…"));
    let bytes = download_to(
        &client,
        &Download {
            url: &url,
            installer_mirror,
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

    runtime_prefetch::prepare(runtime_prefetch::PrepareRequest {
        client: &client,
        installer: &installer,
        root: out_dir,
        target: runtime_prefetch::Target::Forge {
            loader_version: &loader,
        },
        game: game_version,
        cancel,
        feedback,
    })
    .await?;
    run_installer(java, &installer, out_dir, Loader::Forge, cancel, progress).await?;
    let runtime = prefer_installer_cause(
        InstalledRuntime::capture_on_worker(
            out_dir,
            Loader::Forge,
            game_version,
            &loader,
            cancellation,
        )
        .await,
        out_dir,
    )
    .await?;
    drop_installer(&installer).await;
    progress(&format!("Forge {loader} 安装完成"));
    Ok(runtime)
}

/// 解析 Forge 版本：先看推荐的，没有再退到最新的。
async fn resolve_forge_version(
    client: &reqwest::Client,
    game_version: &str,
    cancel: CancelFn<'_>,
) -> Result<String, InstallError> {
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
    cancellation: crate::scanner::CancelFn,
    feedback: DownloadFeedback<'_>,
) -> Result<InstalledRuntime, InstallError> {
    let DownloadFeedback {
        progress,
        on_bytes,
        installer_mirror,
    } = feedback;
    let cancel = cancellation.as_ref();
    let client = build_client()?;

    if loader_version.is_none() {
        progress(&format!(
            "正在查询 NeoForge 为 Minecraft {game_version} 发布的版本…"
        ));
    }
    let loader = resolve_install_loader(
        &client,
        Loader::NeoForge,
        game_version,
        loader_version,
        cancel,
    )
    .await?;

    warn_if_reinstall(out_dir, progress);

    let url = maven_installer_url(Loader::NeoForge, game_version, &loader);
    let installer = out_dir.join(format!("neoforge-{loader}-installer.jar"));

    progress("正在校验 NeoForge 官方安装器摘要…");
    let digest =
        require_neoforge_official_digest(resolve_maven_digest(&client, &url, cancel).await)?;
    progress(&format!("正在下载 NeoForge {loader} 安装器…"));
    let bytes = download_to(
        &client,
        &Download {
            url: &url,
            installer_mirror,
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

    runtime_prefetch::prepare(runtime_prefetch::PrepareRequest {
        client: &client,
        installer: &installer,
        root: out_dir,
        target: runtime_prefetch::Target::NeoForge {
            loader_version: &loader,
        },
        game: game_version,
        cancel,
        feedback,
    })
    .await?;
    run_installer(
        java,
        &installer,
        out_dir,
        Loader::NeoForge,
        cancel,
        progress,
    )
    .await?;
    let runtime = prefer_installer_cause(
        InstalledRuntime::capture_on_worker(
            out_dir,
            Loader::NeoForge,
            game_version,
            &loader,
            cancellation,
        )
        .await,
        out_dir,
    )
    .await?;
    drop_installer(&installer).await;
    progress(&format!("NeoForge {loader} 安装完成"));
    Ok(runtime)
}

/// 解析 NeoForge 版本：在 maven 元数据里找匹配 Minecraft 版本的最大发布版。
async fn resolve_neoforge_version(
    client: &reqwest::Client,
    game_version: &str,
    prefix: &str,
    cancel: CancelFn<'_>,
) -> Result<String, InstallError> {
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
) -> Result<ExpectedDigest, InstallError> {
    if let Some(value) = checksum {
        return ExpectedDigest::parse(value, true).map_err(InstallError::from);
    }
    let text = get_text(
        client,
        &format!("{url}.sha256"),
        cancel,
        "Fabric 官方 SHA-256",
    )
    .await?;
    ExpectedDigest::parse(&text, true).map_err(InstallError::from)
}

async fn resolve_maven_digest(
    client: &reqwest::Client,
    url: &str,
    cancel: CancelFn<'_>,
) -> Result<ExpectedDigest, InstallError> {
    if let Some(digest) = get_maven_checksum(client, url, true, true, cancel).await? {
        return Ok(digest);
    }
    // 主站只有 SHA-256 明确返回 404 时才使用旧版 SHA-1。
    get_maven_checksum(client, url, false, false, cancel)
        .await?
        .ok_or_else(|| "官方文件摘要缺失，已拒绝安装。".to_owned().into())
}

async fn get_maven_checksum(
    client: &reqwest::Client,
    url: &str,
    sha256: bool,
    allow_not_found: bool,
    cancel: CancelFn<'_>,
) -> Result<Option<ExpectedDigest>, InstallError> {
    let cancelled = || InstallError::Cancelled("已取消获取官方文件摘要。".to_owned());
    let policy = InstallError::Failed;
    if cancel() {
        return Err(cancelled());
    }
    let suffix = if sha256 { "sha256" } else { "sha1" };
    let checksum_url = format!("{url}.{suffix}");
    let transport = |error: reqwest::Error| policy(checksum_transport_error(&checksum_url, &error));
    let mut response = tokio::select! {
        biased;
        () = wait_for_cancel(cancel) => return Err(cancelled()),
        result = client.get(&checksum_url).timeout(CHECKSUM_REQUEST_TIMEOUT).send() => result.map_err(transport)?,
    };
    let status = response.status();
    if allow_not_found && status == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !status.is_success() {
        return Err(policy(format!(
            "官方文件摘要不可用（HTTP {}），已拒绝安装。地址：{checksum_url}。请核对所选版本及官方仓库状态；镜像不能替代官方校验。",
            status.as_u16()
        )));
    }
    let limit = || {
        policy(format!(
            "官方文件摘要响应超限，已拒绝安装。地址：{checksum_url}。"
        ))
    };
    if response.content_length().is_some_and(|length| length > 256) {
        return Err(limit());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = tokio::select! {
        biased;
        () = wait_for_cancel(cancel) => return Err(cancelled()),
        result = response.chunk() => result.map_err(transport)?,
    } {
        if chunk.len() > 256usize.saturating_sub(bytes.len()) {
            return Err(limit());
        }
        bytes.extend_from_slice(&chunk);
    }
    if cancel() {
        return Err(cancelled());
    }
    let text = std::str::from_utf8(&bytes)
        .map_err(|_| policy(format!("官方文件摘要编码无效。地址：{checksum_url}。")))?;
    ExpectedDigest::parse(text, sha256)
        .map(Some)
        .map_err(|error| policy(format!("{error} 地址：{checksum_url}。")))
}

fn checksum_transport_error(url: &str, error: &reqwest::Error) -> String {
    // 仅在底层确实提供相应证据时细分；不把所有连接错误都当作 DNS 或代理问题。
    let mut cause: Option<&(dyn std::error::Error + 'static)> = Some(error);
    let mut reset = false;
    while let Some(current) = cause {
        if current
            .downcast_ref::<std::io::Error>()
            .is_some_and(|io| io.kind() == std::io::ErrorKind::ConnectionReset)
        {
            reset = true;
        }
        cause = current.source();
    }
    let reason = if error.is_timeout() {
        "请求超时"
    } else if checksum_tls_error(error) {
        "证书或 TLS 握手失败"
    } else if reset {
        "连接被重置"
    } else if error.is_connect() {
        "无法建立连接"
    } else if error.is_body() {
        "响应未完整收到"
    } else {
        "网络请求未完成"
    };
    format!(
        "获取官方文件摘要失败：{reason}。地址：{url}。请检查到该官方域名的网络、代理或系统时间后重试；镜像不能替代官方校验。"
    )
}

fn checksum_tls_error(error: &reqwest::Error) -> bool {
    let mut cause: Option<&(dyn std::error::Error + 'static)> = Some(error);
    while let Some(current) = cause {
        let detail = current.to_string().to_ascii_lowercase();
        if [
            "certificate",
            "certvalid",
            "tls alert",
            "invalid peer",
            "invalidcertificate",
            "unknownissuer",
        ]
        .iter()
        .any(|hint| detail.contains(hint))
        {
            return true;
        }
        cause = current.source();
    }
    false
}

async fn digest_matches(
    path: &Path,
    expected: &ExpectedDigest,
    cancel: CancelFn<'_>,
) -> Result<bool, InstallError> {
    let mut file = tokio::fs::File::open(path)
        .await
        .map_err(|e| format!("读取摘要待校验文件失败：{e}"))?;
    let mut sha256 = sha2::Sha256::new();
    let mut sha1 = sha1::Sha1::new();
    let mut buffer = vec![0; 64 * 1024];
    loop {
        if cancel() {
            return Err(InstallError::Cancelled(
                "已取消安装器摘要校验。".to_string(),
            ));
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
    Ok(&actual == expected)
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
    installer_client_builder()
        .https_only(true)
        .build()
        .map_err(|e| {
            format!(
                "创建 HTTP 客户端失败：{e}。下一步：这通常是系统证书库或网络代理配置有问题，处理后重试。"
            )
        })
}

fn installer_client_builder() -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .no_gzip()
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(REQUEST_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(concat!("modtriage/", env!("CARGO_PKG_VERSION")))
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
) -> Result<String, InstallError> {
    let bytes = get_metadata_bytes(client, url, cancel, label).await?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

async fn get_metadata_bytes(
    client: &reqwest::Client,
    url: &str,
    cancel: CancelFn<'_>,
    label: &str,
) -> Result<Vec<u8>, InstallError> {
    if cancel() {
        return Err(InstallError::Cancelled(format!(
            "已取消：在获取{label}之前中止。下一步：重新执行安装即可。"
        )));
    }

    let mut resp = tokio::select! {
        result = client.get(url).send() => result.map_err(|e| {
            format!("获取{label}失败：请求没有成功（{e}）。地址：{url}。下一步：检查网络、代理与系统时间后重试。")
        })?,
        () = wait_for_cancel(cancel) => return Err(InstallError::Cancelled(format!("已取消获取{label}。"))),
    };

    let status = resp.status();
    if !status.is_success() {
        return Err((format!(
            "获取{label}失败：服务器返回 HTTP {}。地址：{url}。下一步：确认网络能访问该站点；若是 404，多半是这个游戏版本没有对应的加载器发布。",
            status.as_u16()
        )).into());
    }

    if resp
        .content_length()
        .is_some_and(|length| length > MAX_METADATA_BYTES as u64)
    {
        return Err((format!("{label}响应超过大小上限。地址：{url}。")).into());
    }
    let mut body = Vec::new();
    loop {
        if cancel() {
            return Err(InstallError::Cancelled(format!("已取消获取{label}。")));
        }
        let chunk = tokio::select! {
            result = resp.chunk() => result.map_err(|e| format!("读取{label}的响应内容失败：{e}。地址：{url}。"))?,
            () = wait_for_cancel(cancel) => return Err(InstallError::Cancelled(format!("已取消获取{label}。"))),
        };
        let Some(chunk) = chunk else { break };
        append_metadata_chunk(&mut body, &chunk)
            .map_err(|()| format!("{label}响应超过大小上限。地址：{url}。"))?;
    }
    if cancel() {
        return Err(InstallError::Cancelled(format!("已取消获取{label}。")));
    }
    Ok(body)
}

fn append_metadata_chunk(body: &mut Vec<u8>, chunk: &[u8]) -> Result<(), ()> {
    if chunk.len() > MAX_METADATA_BYTES.saturating_sub(body.len()) {
        return Err(());
    }
    body.extend_from_slice(chunk);
    Ok(())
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
) -> Result<(), InstallError> {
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
) -> Result<(), InstallError> {
    if cancel() {
        return Err(InstallError::Cancelled("已取消加载器安装。".to_string()));
    }
    let log_path = out_dir.join(INSTALL_LOG_NAME);
    let log_file = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&log_path)
        .await
        .map_err(|e| {
            format!(
                "无法创建安装日志「{}」：{e}。下一步：确认程序数据目录可写后重试。",
                log_path.display()
            )
        })?;

    let sink = Arc::new(Mutex::new(LogSink {
        file: log_file,
        written: 0,
        truncated: false,
        error: None,
        write_failed: false,
    }));

    let mut cmd = crate::proc::hidden_tokio(java);
    #[cfg(windows)]
    cmd.args(WINDOWS_INSTALL_CONSOLE_ENCODING);
    cmd.arg("-jar")
        .arg(installer)
        .args(args)
        .current_dir(out_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    progress("正在启动 Java 安装器（首次安装要下载依赖，可能需要几分钟）…");
    if cancel() {
        return Err(InstallError::Cancelled("已取消加载器安装。".to_string()));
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

    let _logger_guard = PipeLoggerGuard(
        handles
            .iter()
            .map(tokio::task::JoinHandle::abort_handle)
            .collect(),
    );
    let deadline = tokio::time::Instant::now() + INSTALL_TIMEOUT;
    let mut last_report = tokio::time::Instant::now();
    let mut status: Option<std::process::ExitStatus> = None;
    let mut interrupted: Option<InstallError> = None;

    loop {
        match child.try_wait() {
            Ok(Some(done)) => {
                status = Some(done);
                break;
            }
            Ok(None) => {}
            Err(e) => {
                interrupted = Some(InstallError::Failed(format!(
                    "无法获取 Java 安装器进程状态：{e}。日志：{}。下一步：到输出目录看一眼日志末尾，再重试安装。",
                    log_path.display()
                )));
                break;
            }
        }

        if cancel() {
            interrupted = Some(InstallError::Cancelled(format!(
                "安装已取消，正在回收 Java 安装器进程。日志：{}。下一步：本轮可能留下未完成的文件，重新生成时会另建批次。",
                log_path.display()
            )));
            break;
        }

        let now = tokio::time::Instant::now();
        if now >= deadline {
            interrupted = Some(InstallError::Failed(format!(
                "Java 安装器运行超过 15 分钟仍未结束，已终止。日志：{}。下一步：确认网络能访问 maven 仓库（Forge 要拉几百个依赖），网络慢时先关掉其它下载任务再重试。",
                log_path.display()
            )));
            break;
        }

        // 长时间没动静时给一句进度，避免界面看起来卡死
        if now.duration_since(last_report) >= Duration::from_secs(30) {
            last_report = now;
            progress("Java 安装器仍在运行，正在下载依赖…");
        }

        tokio::time::sleep(POLL_INTERVAL).await;
    }

    let mut cleanup_errors = if interrupted.is_some() {
        kill_and_wait(&mut child).await
    } else {
        Vec::new()
    };

    let mut log_errors = finish_pipe_loggers(handles, Duration::from_secs(10)).await;
    log_errors.append(&mut cleanup_errors);
    {
        let mut guard = sink.lock().await;
        if guard.truncated {
            let note = format!("\n[日志超过 {MAX_LOG_BYTES} 字节上限，后面的内容已省略]\n");
            if let Err(error) = guard.file.write_all(note.as_bytes()).await {
                log_errors.push(format!("写入日志截断说明失败：{error}"));
            }
        }
        guard.finish().await;
        if let Some(error) = &guard.error {
            log_errors.push(error.clone());
        }
    }
    let log_detail = if log_errors.is_empty() {
        String::new()
    } else {
        let detail = format!("安装日志不完整：{}", log_errors.join("；"));
        tracing::warn!(log = %log_path.display(), detail = %detail, "安装日志记录失败");
        progress(&detail);
        format!("\n{detail}")
    };

    retain_official_log(installer, out_dir).await;
    if let Some(reason) = interrupted {
        if !log_detail.is_empty() {
            return Err(InstallError::Failed(format!("{reason}{log_detail}")));
        }
        return Err(match reason {
            InstallError::Cancelled(detail) => {
                InstallError::Cancelled(format!("{detail}{log_detail}"))
            }
            InstallError::Failed(detail) => InstallError::Failed(format!("{detail}{log_detail}")),
        });
    }

    let Some(status) = status else {
        return Err((format!(
            "Java 安装器没有给出退出状态，无法判断是否装好。日志：{}。下一步：把日志末尾的内容提供给维护者排查。",
            log_path.display()
        )).into());
    };

    if status.success() {
        if !log_detail.is_empty() {
            return Err((format!(
                "加载器安装器退出码为0，但诊断记录未完整保存，不能确认本轮安装记录完整。日志：{}{log_detail}",
                log_path.display()
            )).into());
        }
        return Ok(());
    }

    let code = status
        .code()
        .map_or_else(|| "未知（进程被强制终止）".to_string(), |c| c.to_string());
    let primary_log = install_log_path(out_dir).map_or_else(|| log_path.clone(), PathBuf::from);
    let tail = install_log_excerpt(&primary_log, &log_path).await;
    let diagnosis = certificate_failure(&primary_log).await.unwrap_or_default();

    tracing::warn!(
        code = %code,
        log = %primary_log.display(),
        loader = loader.label(),
        "加载器安装器执行失败"
    );

    Err((format!(
        "{} 安装器执行失败：Java 进程退出码 {code}。{diagnosis}日志：{}{log_detail}\n—— 日志末尾 ——\n{tail}\n—— 下一步 ——\n{}",
        loader.label(),
        primary_log.display(),
        installer_failure_advice(loader)
    )).into())
}

/// 杀掉子进程并等它真的退出。
///
/// 只 `kill` 不 `wait` 会留下僵尸进程，Windows 上也一样占句柄。
async fn kill_and_wait(child: &mut tokio::process::Child) -> Vec<String> {
    let mut errors = Vec::new();
    if let Err(error) = child.start_kill() {
        errors.push(format!("终止 Java 安装器进程失败：{error}"));
    }
    match tokio::time::timeout(Duration::from_secs(15), child.wait()).await {
        Ok(Ok(_)) => {}
        Ok(Err(error)) => errors.push(format!("等待 Java 安装器进程退出失败：{error}")),
        Err(_) => errors.push("等待 Java 安装器进程退出超时，无法确认已回收".into()),
    }
    errors
}

/// 安装器失败时给用户的操作建议。退出码本身信息量很低，提示要具体。
fn installer_failure_advice(loader: Loader) -> &'static str {
    match loader {
        Loader::Forge => {
            "先看日志末尾的报错行。常见原因有三类：Java 版本不对（1.20.1 要 Java 17，1.20.5 以后要 Java 21）；官方依赖站点不可达、网络证书或 Java 信任配置异常；安装器自身运行异常。请按日志核对后重试。"
        }
        Loader::NeoForge => {
            "先看日志末尾的报错行。常见原因有三类：Java 版本不对（NeoForge 1.20.2 起要 Java 17，1.21 起要 Java 21）；官方依赖站点不可达、网络证书或 Java 信任配置异常；安装器自身运行异常。请按日志核对后重试。"
        }
        _ => {
            "先看日志末尾的报错行。多数情况是 Java 版本不符或依赖下载被网络中断，请按日志核对 Java 和网络后重试。"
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
    error: Option<String>,
    write_failed: bool,
}

impl LogSink {
    async fn finish(&mut self) {
        // Tokio文件写入可能先进入缓冲，flush时才返回底层错误。
        if let Err(error) = self.file.flush().await {
            self.write_failed = true;
            self.error
                .get_or_insert_with(|| format!("写入安装日志失败（刷新）：{error}"));
        }
    }

    async fn push(&mut self, bytes: &[u8]) {
        if self.write_failed {
            return;
        }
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

        match self.file.write_all(slice).await {
            Ok(()) => self.written += slice.len() as u64,
            Err(error) => {
                self.write_failed = true;
                self.error
                    .get_or_insert_with(|| format!("写入安装日志失败：{error}"));
            }
        }
        if slice.len() < bytes.len() {
            self.truncated = true;
        }
    }
}

/// 安装 future 被丢弃时停止日志任务；正常路径仍显式等待任务收尾。
struct PipeLoggerGuard(Vec<tokio::task::AbortHandle>);

impl Drop for PipeLoggerGuard {
    fn drop(&mut self) {
        for handle in &self.0 {
            handle.abort();
        }
    }
}

/// 超时后中止并等待日志任务，避免迟到写入脱离本轮。
async fn finish_pipe_loggers(
    handles: Vec<tokio::task::JoinHandle<()>>,
    timeout: Duration,
) -> Vec<String> {
    let mut errors = Vec::new();
    for mut handle in handles {
        match tokio::time::timeout(timeout, &mut handle).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => errors.push(format!("安装日志任务失败：{error}")),
            Err(_) => {
                handle.abort();
                match handle.await {
                    Err(error) if error.is_cancelled() => {}
                    Err(error) => errors.push(format!("安装日志任务收尾失败：{error}")),
                    Ok(()) => {}
                }
                errors.push("等待安装日志任务结束超时，已中止并回收".into());
            }
        }
    }
    errors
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
                Ok(0) => break,
                Err(error) => {
                    sink.lock()
                        .await
                        .error
                        .get_or_insert_with(|| format!("读取安装器输出失败：{error}"));
                    break;
                }
                Ok(n) => {
                    let mut guard = sink.lock().await;
                    guard.push(&buf[..n]).await;
                }
            }
        }
    })
}

async fn install_log_excerpt(primary: &Path, console: &Path) -> String {
    let result = read_log_tail(primary).await;
    if primary != console
        && (result.is_err() || result.as_ref().is_ok_and(|tail| tail.incomplete))
        && let Ok(console_tail) = read_log_tail(console).await
        && (result.is_err() || !console_tail.incomplete)
    {
        let reason = match result {
            Ok(_) => "首选安装日志含有非 UTF-8 内容",
            Err(reason) => reason,
        };
        return format!(
            "（{reason}；以下为控制台安装日志：{}）\n{}",
            console.display(),
            console_tail.text
        );
    }
    result.map_or_else(|reason| format!("（{reason}）"), |tail| tail.text)
}

struct InstallLogTail {
    text: String,
    incomplete: bool,
}

/// 只读有界的尾部，用完整行解码；原始日志不改写。
async fn read_log_tail(path: &Path) -> Result<InstallLogTail, &'static str> {
    const READ_ERROR: &str = "无法读取安装日志";
    if !ordinary_log(path) {
        return Err(READ_ERROR);
    }
    let mut file = tokio::fs::File::open(path).await.map_err(|_| READ_ERROR)?;
    let len = file.metadata().await.map_err(|_| READ_ERROR)?.len();
    let start = len.saturating_sub(LOG_TAIL_BYTES);
    if start > 0 {
        file.seek(SeekFrom::Start(start))
            .await
            .map_err(|_| READ_ERROR)?;
    }

    let mut buf = Vec::new();
    file.take(LOG_TAIL_BYTES)
        .read_to_end(&mut buf)
        .await
        .map_err(|_| READ_ERROR)?;

    let complete = if start > 0 {
        let first_end = buf
            .iter()
            .position(|&byte| byte == b'\n')
            .ok_or("安装日志尾部超出摘录长度，未找到可读取的完整行")?;
        &buf[first_end + 1..]
    } else {
        buf.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&buf)
    };
    let lines: Vec<_> = complete
        .rsplit(|&byte| byte == b'\n')
        .filter_map(|line| match std::str::from_utf8(line).map(str::trim_end) {
            Ok("") => None,
            Ok(line) => Some(Ok(line)),
            Err(error) => Some(Err(error)),
        })
        .take(LOG_TAIL_LINES)
        .collect();
    if lines.is_empty() {
        return Err("安装日志尾部没有可摘录的内容");
    }
    let incomplete = lines.iter().any(Result::is_err);
    let text = lines
        .into_iter()
        .rev()
        .map(|line| line.unwrap_or("（本行不是有效的 UTF-8，请用原编码查看日志文件）"))
        .collect::<Vec<_>>()
        .join("\n");
    Ok(InstallLogTail { text, incomplete })
}

async fn retain_official_log(installer: &Path, out_dir: &Path) {
    let original = installer.with_extension("jar.log");
    if !ordinary_log(&original) {
        return;
    }
    let retained = out_dir.join(OFFICIAL_LOG_NAME);
    let result = async {
        let mut source = tokio::fs::File::open(&original).await?.take(MAX_LOG_BYTES);
        let mut target = tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&retained)
            .await?;
        if tokio::io::copy(&mut source, &mut target).await? == MAX_LOG_BYTES {
            target
                .write_all("\n[官方安装日志摘录限 8 MiB]\n".as_bytes())
                .await?;
        }
        target.flush().await
    }
    .await;
    if let Err(error) = result {
        tracing::warn!(%error, "无法完整保存官方安装日志副本");
    }
}

async fn certificate_failure(path: &Path) -> Option<&'static str> {
    if !ordinary_log(path) {
        return None;
    }
    let file = tokio::fs::File::open(path).await.ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_LOG_BYTES)
        .read_to_end(&mut bytes)
        .await
        .ok()?;
    certificate_failure_detail(&String::from_utf8_lossy(&bytes))
}

const MOJANG_INSTALL_HOSTS: [&str; 4] = [
    "libraries.minecraft.net",
    "launchermeta.mojang.com",
    "piston-meta.mojang.com",
    "sessionserver.mojang.com",
];
const MOJANG_LOOPBACK_HINT: &str = "四个 Mojang 依赖域名均指向本机回环地址。请检查 hosts；如果使用了代理、加速器或 HTTPS 拦截，请先暂停对这些域名的重定向或流量检查，或让这些域名正常直连，再重试。";

fn certificate_failure_detail(body: &str) -> Option<&'static str> {
    if !body.contains("PKIX path building failed")
        && !body.contains("unable to find valid certification path")
    {
        return None;
    }
    if MOJANG_INSTALL_HOSTS.iter().all(|host| {
        let mut entries = body
            .lines()
            .filter_map(|line| {
                let line = line.trim().strip_prefix(host)?.strip_prefix(" [")?;
                line.strip_suffix(']')
            })
            .peekable();
        entries.peek().is_some()
            && entries.all(|addresses| {
                addresses.split(',').all(|address| {
                    address
                        .trim()
                        .parse::<std::net::IpAddr>()
                        .is_ok_and(is_loopback)
                })
            })
    }) {
        return Some(
            "Java 无法验证依赖服务器的 TLS 证书链（PKIX），且安装器日志显示四个 Mojang 依赖域名均指向本机回环地址。请检查 hosts；如果使用了代理、加速器或 HTTPS 拦截，请先暂停对这些域名的重定向或流量检查，或让这些域名正常直连，再重试。",
        );
    }
    Some(
        "Java 无法验证依赖服务器的 TLS 证书链（PKIX）。请检查系统时间及 Java 的证书信任配置；如果使用代理、加速器或 HTTPS 拦截，请检查其证书及重定向配置后重试。",
    )
}

fn is_loopback(address: std::net::IpAddr) -> bool {
    address.is_loopback()
        || matches!(address, std::net::IpAddr::V6(ip) if ip.to_ipv4_mapped().is_some_and(|ip| ip.is_loopback()))
}

pub(crate) async fn mojang_resolution_warning(loader: Loader) -> Option<&'static str> {
    if !matches!(loader, Loader::Forge | Loader::NeoForge) {
        return None;
    }
    let all_loopback = tokio::time::timeout(Duration::from_millis(1200), async {
        async fn only_loopback(host: &str) -> bool {
            let Ok(mut addresses) = tokio::net::lookup_host((host, 443)).await else {
                return false;
            };
            addresses
                .next()
                .is_some_and(|first| is_loopback(first.ip()))
                && addresses.all(|address| is_loopback(address.ip()))
        }
        let [a, b, c, d] = MOJANG_INSTALL_HOSTS;
        let (a, b, c, d) = tokio::join!(
            only_loopback(a),
            only_loopback(b),
            only_loopback(c),
            only_loopback(d)
        );
        a && b && c && d
    })
    .await
    .unwrap_or(false);
    all_loopback.then_some(MOJANG_LOOPBACK_HINT)
}

async fn prefer_installer_cause<T>(
    result: Result<T, InstallError>,
    out_dir: &Path,
) -> Result<T, InstallError> {
    let Err(InstallError::Failed(detail)) = result else {
        return result;
    };
    let Some(log) = install_log_path(out_dir) else {
        return Err(detail.into());
    };
    match certificate_failure(Path::new(&log)).await {
        Some(cause) => Err(format!("{cause}\n{detail}\n安装日志：{log}").into()),
        None => Err(format!("{detail}\n安装日志：{log}").into()),
    }
}

/// 安装成功后清掉安装器本体。
///
/// 安装器只在这一次有用；留着会让服务端目录里混进一个和开服无关的 jar，
/// 用户分不清该双击哪个。失败时保留文件供本轮排查。
async fn drop_installer(installer: &Path) {
    if let Err(e) = tokio::fs::remove_file(installer).await {
        tracing::warn!(error = %e, file = %installer.display(), "清理安装器临时文件失败");
    }
}

/* ───────────────────────── 校验 ───────────────────────── */

/// 只校验本地版本输入，不创建目录，也不查询官方版本。
pub(crate) fn validate_install_versions<'a>(
    loader: Loader,
    game_version: &'a str,
    loader_version: Option<&'a str>,
) -> Result<(&'a str, Option<&'a str>), String> {
    let game_version = game_version.trim();
    let loader_version = loader_version.map(str::trim);
    validate_version(game_version, "Minecraft 版本")?;
    if let Some(version) = loader_version {
        validate_version(version, "加载器版本")?;
    }
    // 手填加载器版本也不能跨进旧 Forge 游戏版本线。
    if loader == Loader::NeoForge {
        neoforge_prefix(game_version)?;
    }
    Ok((game_version, loader_version))
}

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

/// 下载落盘拒绝经过符号链接及重解析点。
fn supervise_destination(path: &Path) -> Result<(), String> {
    crate::path_safety::reject_link_ancestors(path)
}

/// 输出目录必须存在且确实是目录。
fn ensure_out_dir(out_dir: &Path) -> Result<(), String> {
    supervise_destination(out_dir)?;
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
    })?;
    supervise_destination(out_dir)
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

/// 安装完成后绑定的启动入口。三个脚本和验证共用此处确认的相对路径。
#[derive(Debug, Clone)]
pub(crate) enum RuntimeLaunch {
    FabricJar(PathBuf),
    ArgFiles {
        loader: Loader,
        windows: PathBuf,
        unix: Option<PathBuf>,
    },
}

impl RuntimeLaunch {
    pub(crate) fn loader(&self) -> Loader {
        match self {
            Self::FabricJar(_) => Loader::Fabric,
            Self::ArgFiles { loader, .. } => *loader,
        }
    }
    pub(crate) fn arg_file(&self, unix_target: bool) -> Option<&Path> {
        match self {
            Self::ArgFiles { unix, .. } if unix_target => unix.as_deref(),
            Self::ArgFiles { windows, .. } => Some(windows),
            Self::FabricJar(_) => None,
        }
    }
}

pub(crate) const FABRIC_LAUNCH_JAR: &str = "fabric-server-launch.jar";

/// 不扫描其它版本；仅接受本次官方安装的 Maven 坐标和入口工件。
#[derive(Debug, Clone)]
pub struct InstalledRuntime {
    loader_version: String,
    launch: RuntimeLaunch,
    fingerprints: Vec<(PathBuf, Option<[u8; 32]>)>,
}

impl InstalledRuntime {
    async fn capture_on_worker(
        out_dir: &Path,
        loader: Loader,
        game_version: &str,
        loader_version: &str,
        cancel: crate::scanner::CancelFn,
    ) -> Result<Self, InstallError> {
        if cancel() {
            return Err(InstallError::Cancelled("安装已取消。".into()));
        }
        let out_dir = out_dir.to_path_buf();
        let game_version = game_version.to_owned();
        let loader_version = loader_version.to_owned();
        tokio::task::spawn_blocking(move || {
            Self::capture(
                &out_dir,
                loader,
                &game_version,
                &loader_version,
                cancel.as_ref(),
            )
        })
        .await
        .map_err(|error| InstallError::Failed(format!("加载器工件检查任务失败：{error}")))?
    }

    pub(crate) fn capture(
        out_dir: &Path,
        loader: Loader,
        game_version: &str,
        loader_version: &str,
        cancel: &dyn Fn() -> bool,
    ) -> Result<Self, InstallError> {
        validate_version(game_version, "Minecraft 版本")?;
        validate_version(loader_version, "加载器版本")?;
        let mut fingerprints = Vec::new();
        let mut record = |relative: PathBuf, required: bool| -> Result<bool, InstallError> {
            let content = runtime_fingerprint(&out_dir.join(&relative), cancel)?;
            if required && content.is_none() {
                return Err(InstallError::Failed(format!(
                    "加载器安装未完成：缺少本次安装的工件 {}。请检查「{INSTALL_LOG_NAME}」并重新生成。",
                    relative.display()
                )));
            }
            let present = content.is_some();
            fingerprints.push((relative, content));
            Ok(present)
        };
        let launch = match loader {
            Loader::Fabric => {
                let jar = PathBuf::from(FABRIC_LAUNCH_JAR);
                record(jar.clone(), true)?;
                record(PathBuf::from("server.jar"), true)?;
                record(PathBuf::from(FABRIC_LAUNCHER_PROPERTIES_NAME), false)?;
                RuntimeLaunch::FabricJar(jar)
            }
            Loader::Forge | Loader::NeoForge => {
                let base = if loader == Loader::Forge {
                    Path::new("libraries/net/minecraftforge/forge")
                        .join(format!("{game_version}-{loader_version}"))
                } else {
                    Path::new("libraries/net/neoforged/neoforge").join(loader_version)
                };
                let windows = base.join(WIN_ARGS_NAME);
                let unix = base.join(UNIX_ARGS_NAME);
                record(windows.clone(), true)?;
                let has_unix = record(unix.clone(), false)?;
                let has_bat = record(PathBuf::from(LOADER_BAT_NAME), false)?;
                let has_sh = record(PathBuf::from(LOADER_SH_NAME), false)?;
                if !has_bat && !has_sh {
                    return Err(InstallError::Failed(format!(
                        "加载器安装未完成：缺少 {LOADER_BAT_NAME} 或 {LOADER_SH_NAME}。请检查「{INSTALL_LOG_NAME}」并重新生成。"
                    )));
                }
                RuntimeLaunch::ArgFiles {
                    loader,
                    windows,
                    unix: has_unix.then_some(unix),
                }
            }
            _ => return Err(InstallError::Failed("不支持的加载器。".into())),
        };
        Ok(Self {
            loader_version: loader_version.to_owned(),
            launch,
            fingerprints,
        })
    }

    pub(crate) fn launch(&self) -> &RuntimeLaunch {
        &self.launch
    }

    pub(crate) fn loader_version(&self) -> &str {
        &self.loader_version
    }

    pub(crate) fn verify(
        &self,
        out_dir: &Path,
        cancel: &dyn Fn() -> bool,
    ) -> Result<(), InstallError> {
        for (relative, expected) in &self.fingerprints {
            if runtime_fingerprint(&out_dir.join(relative), cancel)? != *expected {
                return Err(InstallError::Failed(format!(
                    "加载器启动工件在官方安装后发生变化：{}。已停止，请选择空目录重新生成。",
                    relative.display()
                )));
            }
        }
        Ok(())
    }
}

fn runtime_fingerprint(
    path: &Path,
    cancel: &dyn Fn() -> bool,
) -> Result<Option<[u8; 32]>, InstallError> {
    use std::io::Read;
    let cancelled = || InstallError::Cancelled("加载器工件检查已取消。".into());
    if cancel() {
        return Err(cancelled());
    }
    crate::path_safety::reject_link_ancestors(path)?;
    let io_error =
        |error| InstallError::Failed(format!("读取加载器工件 {} 失败：{error}", path.display()));
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(io_error(error)),
    };
    let invalid = || {
        InstallError::Failed(format!(
            "加载器工件不是允许大小的普通文件：{}",
            path.display()
        ))
    };
    let is_regular = |metadata: &std::fs::Metadata| {
        metadata.is_file()
            && !crate::path_safety::is_link_or_reparse(metadata)
            && metadata.len() <= MAX_DOWNLOAD_BYTES
    };
    if !is_regular(&metadata) {
        return Err(invalid());
    }
    let file = std::fs::File::open(path).map_err(io_error)?;
    if !is_regular(&file.metadata().map_err(io_error)?) {
        return Err(invalid());
    }
    let mut file = file.take(MAX_DOWNLOAD_BYTES + 1);
    let mut digest = sha2::Sha256::new();
    let mut bytes = 0;
    let mut buffer = vec![0_u8; 32 * 1024];
    loop {
        if cancel() {
            return Err(cancelled());
        }
        let count = file.read(&mut buffer).map_err(io_error)?;
        if count == 0 {
            break;
        }
        bytes += count as u64;
        if bytes > MAX_DOWNLOAD_BYTES {
            return Err(invalid());
        }
        digest.update(&buffer[..count]);
    }
    Ok(Some(digest.finalize().into()))
}

/// 目录里已经有加载器文件时提醒一句：这次安装会覆盖它们。
fn warn_if_reinstall(out_dir: &Path, progress: ProgressFn<'_>) {
    let present = out_dir.join(LOADER_BAT_NAME).is_file()
        || out_dir.join(LOADER_SH_NAME).is_file()
        || out_dir.join("libraries").is_dir()
        || out_dir.join(FABRIC_LAUNCH_JAR).is_file();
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
/// Minecraft 26.1 起改为 `year.release.patch`，NeoForge 对应使用四段版本：
/// `26.1` → `26.1.0.`，`26.1.1` → `26.1.1.`，`26.2` → `26.2.0.`。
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

    if major == 1 {
        if minor < 20 || (minor == 20 && patch <= 1) {
            return Err(format!(
                "该版本请使用 Forge：Minecraft {game_version} 的 NeoForge 仍是 Forge 的分支（编号 47.x），没有独立的版本线。下一步：将加载器改为 Forge 后重新安装。"
            ));
        }
        return Ok(format!("{minor}.{patch}."));
    }
    // Minecraft 26.1 起改用 year.release.patch，NeoForge 也改为四段版本：
    // 26.1 → 26.1.0.x，26.1.1 → 26.1.1.x，26.2 → 26.2.0.x。
    if major >= 26 {
        return Ok(format!("{major}.{minor}.{patch}."));
    }
    Err(format!(
        "NeoForge 的版本编号规则只适用于 Minecraft 1.20.2+ 与 26.x，无法为「{game_version}」推断版本。下一步：确认游戏版本，或手动填写 NeoForge 版本后重试。"
    ))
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

/* ───────────────────────── 测试 ───────────────────────── */

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn 摘要读取失败不因取消标志为真改判取消() {
        let dir = TestDirectory::new();
        let expected = ExpectedDigest::Sha256("0".repeat(64));
        let error = digest_matches(&dir.0.join("不存在.jar"), &expected, &|| true)
            .await
            .unwrap_err();
        assert!(!error.is_cancelled());
        let path = dir.0.join("存在.jar");
        std::fs::write(&path, b"content").unwrap();
        let error = digest_matches(&path, &expected, &|| true)
            .await
            .unwrap_err();
        assert!(error.is_cancelled());
    }

    #[test]
    fn 安装错误不依据中文详情判定类别() {
        assert!(!InstallError::Failed("取消目录读取失败".into()).is_cancelled());
        assert!(InstallError::Cancelled("用户停止".into()).is_cancelled());
    }

    #[tokio::test]
    async fn 日志任务守卫丢弃会停止读取任务() {
        let handle = tokio::spawn(std::future::pending::<()>());
        let guard = PipeLoggerGuard(vec![handle.abort_handle()]);
        drop(guard);
        assert!(handle.await.unwrap_err().is_cancelled());
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn 安装器正常取消会回收直接子进程并刷新日志() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let dir = TestDirectory::new();
        let source = dir.0.join("受控安装器.rs");
        let java = dir.0.join("受控安装器.exe");
        std::fs::write(
            &source,
            r#"
fn main() {
    use std::io::Write;
    let args: Vec<String> = std::env::args().skip(1).collect();
    assert_eq!(&args[..5], &[
        "-Dstdout.encoding=UTF-8", "-Dstderr.encoding=UTF-8",
        "-Dsun.stdout.encoding=UTF-8", "-Dsun.stderr.encoding=UTF-8", "-jar",
    ]);
    std::fs::write("pid", std::process::id().to_string()).unwrap();
    println!("受控安装器已启动");
    std::io::stdout().flush().unwrap();
    loop { std::thread::sleep(std::time::Duration::from_millis(20)); }
}
"#,
        )
        .unwrap();
        assert!(
            crate::proc::hidden("rustc")
                .arg("--crate-name")
                .arg("controlled_installer")
                .arg(&source)
                .arg("-o")
                .arg(&java)
                .status()
                .unwrap()
                .success()
        );
        let flag = Arc::new(AtomicBool::new(false));
        let cancel = flag.clone();
        let output = dir.0.clone();
        let task = tokio::spawn(async move {
            run_installer_args(
                &java,
                &output.join("installer.jar"),
                &output,
                Loader::Fabric,
                &|| cancel.load(Ordering::SeqCst),
                &|_| {},
                &[],
            )
            .await
        });
        let ready = dir.0.join("pid");
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while !ready.is_file() {
            assert!(!task.is_finished(), "受控安装器未启动");
            assert!(tokio::time::Instant::now() < deadline, "受控安装器启动超时");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        flag.store(true, Ordering::SeqCst);
        let error = tokio::time::timeout(Duration::from_secs(15), task)
            .await
            .unwrap()
            .unwrap()
            .unwrap_err();
        assert!(error.is_cancelled());
        assert!(
            std::fs::read_to_string(dir.0.join(INSTALL_LOG_NAME))
                .unwrap()
                .contains("受控安装器已启动")
        );
        let pid: u32 = std::fs::read_to_string(ready).unwrap().parse().unwrap();
        assert!(crate::proc::hidden("powershell.exe").args(["-NoProfile", "-NonInteractive", "-Command", &format!("if (Get-Process -Id {pid} -ErrorAction SilentlyContinue) {{ exit 1 }}; exit 0")]).status().unwrap().success(), "直接子进程未回收");
    }

    #[tokio::test]
    async fn 安装日志摘录优先使用可读内容并保留原始字节() {
        let dir = TestDirectory::new();
        let primary = dir.0.join(OFFICIAL_LOG_NAME);
        let console = dir.0.join(INSTALL_LOG_NAME);
        let legacy = b"PKIX path building failed\r\n\xb0\xb2\xd7\xb0\xb4\xed\xce\xf3\r\n";
        std::fs::write(&primary, legacy).unwrap();
        std::fs::write(&console, "安装错误：依赖缺失\r\n").unwrap();
        let excerpt = install_log_excerpt(&primary, &console).await;
        assert!(excerpt.contains("首选安装日志含有非 UTF-8 内容"));
        assert!(excerpt.contains(&console.display().to_string()));
        assert!(excerpt.contains("安装错误：依赖缺失"));
        assert!(!excerpt.contains('\u{fffd}'));

        let excerpt = install_log_excerpt(&primary, &primary).await;
        assert!(excerpt.contains("PKIX path building failed"));
        assert!(excerpt.contains("请用原编码查看日志文件"));
        assert!(!excerpt.contains('\u{fffd}'));
        assert_eq!(std::fs::read(&primary).unwrap(), legacy);

        std::fs::write(&primary, "\u{feff}安装器官方日志\r\n").unwrap();
        assert_eq!(
            install_log_excerpt(&primary, &console).await,
            "安装器官方日志"
        );
    }

    #[tokio::test]
    async fn 安装日志摘录不解码切断的字符且只保留最后十二行() {
        let dir = TestDirectory::new();
        let console = dir.0.join(INSTALL_LOG_NAME);
        use std::fmt::Write as _;
        let mut lines = String::new();
        for i in 0..13 {
            write!(lines, "中文第 {i:02} 行\r\n\r\n").unwrap();
        }
        // 摘录起点恰好在中文字符的最后一个字节上，不能因此误判后续完整行的编码。
        let mut body = vec![b'x'; (LOG_TAIL_BYTES as usize) - 1 - "\n".len() - lines.len()];
        body.extend_from_slice("段\n".as_bytes());
        body.extend_from_slice(lines.as_bytes());
        std::fs::write(&console, body).unwrap();
        let excerpt = install_log_excerpt(&console, &console).await;
        let kept: Vec<_> = excerpt.lines().collect();
        assert_eq!(kept.len(), 12);
        assert_eq!(kept.first(), Some(&"中文第 01 行"));
        assert_eq!(kept.last(), Some(&"中文第 12 行"));
    }

    #[tokio::test]
    async fn 官方文件日志保留并解释零码缺工件后的真实证书错误() {
        let dir = TestDirectory::new();
        let jar = dir.0.join("forge-1.20.1-47.4.12-installer.jar");
        let mut body = MOJANG_INSTALL_HOSTS
            .map(|host| format!("{host} [127.0.0.1, ::1]\n"))
            .join("");
        body.push_str("authserver.mojang.com [Unknown]\njavax.net.ssl.SSLHandshakeException: PKIX path building failed\n");
        std::fs::write(jar.with_extension("jar.log"), &body).unwrap();
        retain_official_log(&jar, &dir.0).await;
        let path = install_log_path(&dir.0).unwrap();
        assert!(path.ends_with(OFFICIAL_LOG_NAME));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), body);
        let error =
            prefer_installer_cause::<()>(Err("缺少 win_args.txt".to_owned().into()), &dir.0)
                .await
                .unwrap_err()
                .to_string();
        assert!(error.starts_with("Java 无法验证"), "{error}");
        for evidence in ["PKIX", "回环", "hosts", "代理", "win_args.txt", &path] {
            assert!(error.contains(evidence), "未体现 {evidence}：{error}");
        }
        let mixed = body.replace(
            "sessionserver.mojang.com [127.0.0.1, ::1]",
            "sessionserver.mojang.com [127.0.0.1, 192.0.2.2]",
        );
        assert!(!certificate_failure_detail(&mixed).unwrap().contains("回环"));
        assert!(certificate_failure_detail("四域均回环不等于证书故障").is_none());
    }

    #[tokio::test]
    async fn 日志写入失败保留首错并继续消费输出() {
        let dir = TestDirectory::new();
        let path = dir.0.join("只读安装日志.txt");
        std::fs::write(&path, "原日志").unwrap();
        let file = tokio::fs::File::open(&path).await.unwrap();
        let sink = Arc::new(Mutex::new(LogSink {
            file,
            written: 0,
            truncated: false,
            error: None,
            write_failed: false,
        }));
        let (mut writer, reader) = tokio::io::duplex(64);
        let handle = spawn_pipe_logger(reader, Arc::clone(&sink));
        writer.write_all("中文输出".as_bytes()).await.unwrap();
        drop(writer);
        let errors = finish_pipe_loggers(vec![handle], Duration::from_secs(1)).await;
        assert_eq!(errors.len(), 0);
        let mut guard = sink.lock().await;
        guard.finish().await;
        assert!(guard.error.as_ref().unwrap().contains("写入安装日志失败"));
        assert_eq!(std::fs::read_to_string(path).unwrap(), "原日志");
    }

    struct FailedReader;
    impl tokio::io::AsyncRead for FailedReader {
        fn poll_read(
            self: std::pin::Pin<&mut Self>,
            _: &mut std::task::Context<'_>,
            _: &mut tokio::io::ReadBuf<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            std::task::Poll::Ready(Err(std::io::Error::other("模拟输出管道失败")))
        }
    }

    #[tokio::test]
    async fn 日志管道读错显式保留诊断() {
        let dir = TestDirectory::new();
        let sink = Arc::new(Mutex::new(LogSink {
            file: tokio::fs::File::create(dir.0.join("日志.txt"))
                .await
                .unwrap(),
            written: 0,
            truncated: false,
            error: None,
            write_failed: false,
        }));
        spawn_pipe_logger(FailedReader, Arc::clone(&sink))
            .await
            .unwrap();
        assert!(
            sink.lock()
                .await
                .error
                .as_ref()
                .unwrap()
                .contains("模拟输出管道失败")
        );
    }

    #[tokio::test]
    async fn 一个输出管道读错不丢弃另一个健康流() {
        let dir = TestDirectory::new();
        let path = dir.0.join("双流日志.txt");
        let sink = Arc::new(Mutex::new(LogSink {
            file: tokio::fs::File::create(&path).await.unwrap(),
            written: 0,
            truncated: false,
            error: None,
            write_failed: false,
        }));
        spawn_pipe_logger(FailedReader, Arc::clone(&sink))
            .await
            .unwrap();
        let (mut writer, reader) = tokio::io::duplex(64);
        let handle = spawn_pipe_logger(reader, Arc::clone(&sink));
        writer
            .write_all("仍然可用的中文输出".as_bytes())
            .await
            .unwrap();
        drop(writer);
        assert_eq!(
            finish_pipe_loggers(vec![handle], Duration::from_secs(1))
                .await
                .len(),
            0
        );
        let mut guard = sink.lock().await;
        guard.finish().await;
        assert!(guard.error.as_ref().unwrap().contains("读取安装器输出失败"));
        assert!(!guard.write_failed);
        assert_eq!(std::fs::read_to_string(path).unwrap(), "仍然可用的中文输出");
    }

    #[tokio::test]
    async fn 日志收尾超时会回收任务且报告异常() {
        struct DropMark(Arc<std::sync::atomic::AtomicBool>);
        impl Drop for DropMark {
            fn drop(&mut self) {
                self.0.store(true, std::sync::atomic::Ordering::SeqCst);
            }
        }
        let dropped = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mark = DropMark(Arc::clone(&dropped));
        let handle = tokio::spawn(async move {
            let _mark = mark;
            std::future::pending::<()>().await;
        });
        let errors = finish_pipe_loggers(vec![handle], Duration::from_millis(1)).await;
        assert!(errors.iter().any(|error| error.contains("超时")));
        assert!(dropped.load(std::sync::atomic::Ordering::SeqCst));
    }

    pub(super) struct TestDirectory(pub(super) PathBuf);

    impl TestDirectory {
        pub(super) fn new() -> Self {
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

    pub(super) fn simulate_http(responses: Vec<Vec<u8>>) -> (String, std::thread::JoinHandle<()>) {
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

    pub(super) fn http_response(status: &str, body: &[u8]) -> Vec<u8> {
        let mut response = format!("HTTP/1.0 {status}\r\nConnection: close\r\n\r\n").into_bytes();
        response.extend_from_slice(body);
        response
    }

    pub(super) fn simulated_jar() -> Vec<u8> {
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
                assert!(
                    error.to_string().contains("失败") || error.to_string().contains("无效"),
                    "{error}"
                );
            }
        }
        let error =
            resolve_fabric_digest(&client, "http://127.0.0.1:1", Some("invalid"), &|| false)
                .await
                .err()
                .unwrap();
        assert!(
            error.to_string().contains("格式无效"),
            "内联摘要无效不允许回退或跳过"
        );
    }

    #[tokio::test]
    async fn sha1_兼容摘要仍校验实际工件且支持取消() {
        let dir = TestDirectory::new();
        let path = dir.0.join("artifact.jar");
        let bytes = simulated_jar();
        std::fs::write(&path, &bytes).unwrap();
        let correct = ExpectedDigest::Sha1(digest_hex(&sha1::Sha1::digest(&bytes)));
        assert!(digest_matches(&path, &correct, &|| false).await.unwrap());
        let incorrect = ExpectedDigest::Sha1("0".repeat(40));
        assert!(!digest_matches(&path, &incorrect, &|| false).await.unwrap());
        assert!(
            digest_matches(&path, &correct, &|| true)
                .await
                .unwrap_err()
                .to_string()
                .contains("取消")
        );
    }

    #[tokio::test]
    async fn neoforge仅在取得官方证据后允许校验普通工件() {
        let unavailable =
            require_neoforge_official_digest(Err(InstallError::Failed("官方服务不可达".into())));
        assert!(
            matches!(unavailable, Err(InstallError::Failed(message)) if message.contains("未下载安装器") && message.contains("手动安装"))
        );
        assert!(matches!(
            require_neoforge_official_digest(Err(InstallError::Cancelled("取消".into()))),
            Err(InstallError::Cancelled(_))
        ));
        let directory = TestDirectory::new();
        let path = directory.0.join("静态字节.bin");
        let bytes = b"ordinary bytes for digest verification";
        std::fs::write(&path, bytes).unwrap();
        let digest = ExpectedDigest::parse(&digest_hex(&sha2::Sha256::digest(bytes)), true)
            .map_err(Into::into);
        let digest = require_neoforge_official_digest(digest).ok().unwrap();
        assert!(digest_matches(&path, &digest, &|| false).await.unwrap());
        std::fs::write(&path, b"different ordinary bytes").unwrap();
        assert!(!digest_matches(&path, &digest, &|| false).await.unwrap());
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
            assert!(error.to_string().contains(expected), "{error}");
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
                installer_mirror: false,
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
                    assert!(result.unwrap_err().to_string().contains(text));
                    assert_eq!(std::fs::read(&dest).unwrap(), b"previous-file");
                }
            }
            assert!(
                !std::fs::read_dir(dest.parent().unwrap())
                    .unwrap()
                    .flatten()
                    .any(|entry| entry.file_name().to_string_lossy().ends_with(".part"))
            );
        }
    }

    #[tokio::test]
    async fn 安装下载客户端只允许_https且不跟随重定向() {
        let (url, server) = simulate_http(vec![b"HTTP/1.0 302 Found\r\nLocation: http://127.0.0.1:1/not-official\r\nConnection: close\r\n\r\n".to_vec()]);
        let error = build_client().unwrap().get(&url).send().await.unwrap_err();
        assert!(error.is_builder());
        // 本地夹具不使用 TLS；只放开测试客户端的协议限制，沿用生产的跳转策略。
        let response = installer_client_builder()
            .no_proxy()
            .build()
            .unwrap()
            .get(&url)
            .send()
            .await
            .unwrap();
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
                    .to_string()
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
        assert!(result.unwrap_err().to_string().contains("超过大小上限"));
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
            installer_mirror: false,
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
        assert!(result.unwrap_err().to_string().contains("取消"));
        assert!(!dest.exists());
        assert!(
            !std::fs::read_dir(dest.parent().unwrap())
                .unwrap()
                .flatten()
                .any(|entry| entry.file_name().to_string_lossy().ends_with(".part"))
        );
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
        assert_eq!(neoforge_prefix("26.1").unwrap(), "26.1.0.");
        assert_eq!(neoforge_prefix("26.1.1").unwrap(), "26.1.1.");
        assert_eq!(neoforge_prefix("26.2").unwrap(), "26.2.0.");
    }

    #[test]
    fn neoforge_旧版本提示改用_forge() {
        let err = neoforge_prefix("1.20.1").unwrap_err();
        assert!(err.contains("请使用 Forge"), "实际提示：{err}");
        assert!(neoforge_prefix("1.19.2").is_err());
        assert!(neoforge_prefix("1.16.5").is_err());
        assert_eq!(
            validate_install_versions(Loader::NeoForge, " 1.20.1 ", Some(" 47.2.0 ")).unwrap_err(),
            err
        );
        assert_eq!(
            validate_install_versions(Loader::NeoForge, " 1.20.2 ", Some(" 20.2.82 ")).unwrap(),
            ("1.20.2", Some("20.2.82"))
        );
        assert_eq!(
            validate_install_versions(Loader::NeoForge, " 26.1 ", Some(" 26.1.0.19-beta "))
                .unwrap(),
            ("26.1", Some("26.1.0.19-beta"))
        );
    }

    #[test]
    fn neoforge_无法解析的版本给出明确错误() {
        assert!(neoforge_prefix("不知道").is_err());
        assert!(neoforge_prefix("").is_err());
        assert!(neoforge_prefix("1").is_err(), "只有一段时无法推断");
        assert!(
            neoforge_prefix("2.0.0").is_err(),
            "只认 1.x 与 26.x 的编号规则"
        );
    }

    #[test]
    fn neoforge_安装器地址拼接() {
        assert_eq!(
            neoforge_installer_url("21.1.72"),
            "https://maven.neoforged.net/releases/net/neoforged/neoforge/21.1.72/neoforge-21.1.72-installer.jar"
        );
        assert_eq!(
            neoforge_installer_url("26.1.0.19-beta"),
            "https://maven.neoforged.net/releases/net/neoforged/neoforge/26.1.0.19-beta/neoforge-26.1.0.19-beta-installer.jar"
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
    fn 加载器能力与安装器的拒绝原因一致() {
        for (loader, capability) in [
            (Loader::Fabric, AutoInstallCapability::Supported),
            (Loader::Forge, AutoInstallCapability::Supported),
            (Loader::NeoForge, AutoInstallCapability::Supported),
            (Loader::Quilt, AutoInstallCapability::UnsupportedQuilt),
            (Loader::Unknown, AutoInstallCapability::UnknownLoader),
        ] {
            let actual = LoaderCapabilities::for_loader(loader);
            assert_eq!(actual.auto_install, capability);
            assert_eq!(
                unsupported_loader_error(loader).is_none(),
                capability == AutoInstallCapability::Supported
            );
        }
    }

    #[test]
    fn 安装工件必须完整且绑定所选版本() {
        let dir = TestDirectory::new();
        let root = dir.0.as_path();
        for (loader, version) in [
            (Loader::Fabric, "0.16.0"),
            (Loader::Forge, "47.2.0"),
            (Loader::NeoForge, "21.1.72"),
        ] {
            let error =
                InstalledRuntime::capture(root, loader, "1.20.1", version, &|| false).unwrap_err();
            assert!(error.to_string().contains("加载器安装未完成"), "{error}");
        }
        std::fs::write(root.join(FABRIC_LAUNCH_JAR), "受控加载器").unwrap();
        assert!(
            InstalledRuntime::capture(root, Loader::Fabric, "1.20.1", "0.16.0", &|| false).is_err()
        );
        std::fs::write(root.join("server.jar"), "受控服务端").unwrap();
        let fabric =
            InstalledRuntime::capture(root, Loader::Fabric, "1.20.1", "0.16.0", &|| false).unwrap();
        fabric.verify(root, &|| false).unwrap();
        std::fs::write(root.join("server.jar"), "变更服务端").unwrap();
        assert!(
            fabric
                .verify(root, &|| false)
                .unwrap_err()
                .to_string()
                .contains("发生变化")
        );
        assert!(fabric.verify(root, &|| true).unwrap_err().is_cancelled());

        std::fs::write(root.join("run.bat"), "受控安装工件").unwrap();
        for (loader, version, relative, other) in [
            (
                Loader::Forge,
                "47.2.0",
                "libraries/net/minecraftforge/forge/1.20.1-47.2.0",
                "libraries/net/minecraftforge/forge/1.20.1-47.4.0",
            ),
            (
                Loader::NeoForge,
                "21.1.72",
                "libraries/net/neoforged/neoforge/21.1.72",
                "libraries/net/neoforged/neoforge/21.1.99",
            ),
        ] {
            std::fs::create_dir_all(root.join(other)).unwrap();
            std::fs::write(root.join(other).join("win_args.txt"), "另一合法版本").unwrap();
            assert!(InstalledRuntime::capture(root, loader, "1.20.1", version, &|| false).is_err());
            std::fs::create_dir_all(root.join(relative)).unwrap();
            let windows = Path::new(relative).join("win_args.txt");
            let unix = Path::new(relative).join("unix_args.txt");
            std::fs::write(root.join(&windows), "Windows 参数夹具").unwrap();
            std::fs::write(root.join(&unix), "Unix 参数夹具").unwrap();
            let runtime =
                InstalledRuntime::capture(root, loader, "1.20.1", version, &|| false).unwrap();
            assert_eq!(runtime.loader_version(), version);
            assert_eq!(runtime.launch().arg_file(false), Some(windows.as_path()));
            assert_eq!(runtime.launch().arg_file(true), Some(unix.as_path()));
            runtime.verify(root, &|| false).unwrap();
        }
    }
}
