//! 服务端安装前的可选预取。仅处理官方安装器会复用且能独立校验的工件。

use super::download::{PinnedDirectory, RuntimeDownload, download_runtime};
use super::{CancelFn, DownloadFeedback, ExpectedDigest, InstallError, MAX_DOWNLOAD_BYTES};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::time::Instant;

#[cfg(test)]
mod tests;

const MOJANG_MANIFEST: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";
const MINECRAFT_LIBRARIES: &str = "https://libraries.minecraft.net/";
const FORGE_LIBRARIES: &str = "https://maven.minecraftforge.net/";
const NEOFORGE_LIBRARIES: &str = "https://maven.neoforged.net/releases/";
const MODERN_SERVER_PATH: &str =
    "{LIBRARY_DIR}/net/minecraft/server/{MINECRAFT_VERSION}/server-{MINECRAFT_VERSION}.jar";
const LEGACY_SERVER_PATH: &str = "{ROOT}/minecraft_server.{MINECRAFT_VERSION}.jar";
const MAX_LIBRARIES: usize = 512;
const MAX_LIBRARY_PREFETCH: usize = 36;
const MAX_PREFETCH_BYTES: u64 = 512 * 1024 * 1024;
const PREFETCH_TIME: Duration = Duration::from_mins(2);
const METADATA_TIME: Duration = Duration::from_secs(18);

#[derive(Clone, Copy)]
pub(super) enum Target<'a> {
    Fabric { installer_version: &'a str },
    Forge { loader_version: &'a str },
    NeoForge { loader_version: &'a str },
}

impl Target<'_> {
    fn identity(self, game_version: &str) -> Option<(&'static str, String)> {
        match self {
            Self::Forge { loader_version } => {
                Some(("forge", format!("{game_version}-forge-{loader_version}")))
            }
            Self::NeoForge { loader_version } => {
                Some(("NeoForge", format!("neoforge-{loader_version}")))
            }
            Self::Fabric { .. } => None,
        }
    }
}

struct Plan {
    server: PathBuf,
    libraries: Vec<Asset>,
}

#[derive(PartialEq, Eq)]
struct Asset {
    path: PathBuf,
    url: String,
    sha1: String,
    size: u64,
}

#[derive(Clone, Copy)]
struct PrefetchPolicy {
    deadline: Instant,
}

impl PrefetchPolicy {
    fn new() -> Self {
        Self {
            deadline: Instant::now() + PREFETCH_TIME,
        }
    }
}

#[derive(Deserialize)]
struct Manifest {
    versions: Vec<VersionRef>,
}

#[derive(Deserialize)]
struct VersionRef {
    id: String,
    url: String,
    sha1: String,
}

#[derive(Deserialize)]
struct MinecraftVersion {
    id: String,
    downloads: MinecraftDownloads,
}

#[derive(Deserialize)]
struct MinecraftDownloads {
    server: RemoteAsset,
}

#[derive(Deserialize)]
struct RemoteAsset {
    url: String,
    sha1: String,
    size: u64,
    #[serde(default)]
    path: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Profile {
    spec: u8,
    #[serde(rename = "profile")]
    name: String,
    version: String,
    minecraft: String,
    json: String,
    server_jar_path: Option<String>,
    #[serde(default)]
    libraries: Vec<Library>,
    #[serde(default)]
    processors: Vec<Processor>,
}

#[derive(Deserialize)]
struct Processor {
    sides: Option<Vec<String>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LoaderVersion {
    id: String,
    inherits_from: String,
    libraries: Vec<Library>,
}

#[derive(Deserialize)]
struct Library {
    name: String,
    downloads: Option<LibraryDownloads>,
    #[serde(flatten)]
    extra: BTreeMap<String, serde_json::Value>,
}

#[derive(Deserialize)]
struct LibraryDownloads {
    artifact: Option<RemoteAsset>,
    #[serde(default)]
    classifiers: BTreeMap<String, serde_json::Value>,
}

pub(super) struct PrepareRequest<'a> {
    pub client: &'a reqwest::Client,
    pub installer: &'a Path,
    pub root: &'a Path,
    pub target: Target<'a>,
    pub game: &'a str,
    pub cancel: CancelFn<'a>,
    pub feedback: DownloadFeedback<'a>,
}

pub(super) async fn prepare(request: PrepareRequest<'_>) -> Result<(), InstallError> {
    let PrepareRequest {
        client,
        installer,
        root,
        target,
        game,
        cancel,
        feedback,
    } = request;
    // 只有 Windows 能固定所有相关目录，其他平台保留原来的官方安装链路。
    if !feedback.installer_mirror || !cfg!(windows) {
        return Ok(());
    }
    check_cancel(cancel)?;
    let policy = PrefetchPolicy::new();
    let plan = match target {
        // Fabric 1.1.2 的下载器验证并复用 server.jar，运行库则会被覆盖重下。
        Target::Fabric {
            installer_version: "1.1.2",
        } => Plan {
            server: PathBuf::from("server.jar"),
            libraries: Vec::new(),
        },
        Target::Fabric { .. } => return Ok(()),
        Target::Forge { .. } | Target::NeoForge { .. } => {
            let installer = installer.to_path_buf();
            let (profile, identity) = target
                .identity(game)
                .ok_or("未知的安装器清单布局")
                .map_err(str::to_owned)?;
            let game = game.to_owned();
            let parsed = tokio::task::spawn_blocking(move || {
                parse_installer(&installer, &game, profile, &identity)
            })
            .await
            .map_err(|error| format!("读取安装器清单任务失败：{error}"))?;
            match parsed {
                Ok(plan) => plan,
                Err(reason) => {
                    (feedback.progress)(&format!(
                        "跳过运行资源预取：{reason}；继续使用官方安装器。"
                    ));
                    return Ok(());
                }
            }
        }
    };
    check_cancel(cancel)?;
    let path = root.to_owned();
    let (fixed_output, supports_links) = tokio::task::spawn_blocking(move || {
        let fixed = PinnedDirectory::existing(&path)?;
        let supports = fixed.supports_hard_links()?;
        Ok::<_, String>((fixed, supports))
    })
    .await
    .map_err(|error| format!("检查运行资源发布能力失败：{error}"))??;
    check_cancel(cancel)?;
    if !supports_links {
        (feedback.progress)("输出文件系统不支持运行资源的安全预取，继续使用官方安装器。");
        return Ok(());
    }
    let root = fixed_output.path();
    let mut server_ready = false;
    let server = tokio::time::timeout(
        METADATA_TIME,
        resolve_server(client, game, plan.server, cancel),
    )
    .await;
    match server {
        Ok(Ok(asset)) => {
            server_ready = fetch_asset(
                client,
                root,
                &asset,
                "Minecraft 服务端本体",
                cancel,
                feedback,
                policy,
            )
            .await?;
        }
        Ok(Err(error)) if error.is_cancelled() => return Err(error),
        Ok(Err(error)) => (feedback.progress)(&format!(
            "无法核验 Minecraft 本体下载信息，交由官方安装器：{error}"
        )),
        Err(_) => (feedback.progress)("查询 Minecraft 官方本体信息超时，交由官方安装器。"),
    }
    let mut libraries = plan.libraries;
    libraries.truncate(MAX_LIBRARY_PREFETCH);
    let libs_ready = fetch_libraries(client, root, &libraries, cancel, feedback, policy).await?;
    check_cancel(cancel)?;
    (feedback.progress)(&format!(
        "运行资源预取结束：服务端本体{}，已校验运行库 {libs_ready} 项；其余由官方安装器处理。",
        if server_ready {
            "已校验"
        } else {
            "由安装器下载"
        },
    ));
    Ok(())
}

async fn fetch_libraries(
    client: &reqwest::Client,
    root: &Path,
    libraries: &[Asset],
    cancel: CancelFn<'_>,
    feedback: DownloadFeedback<'_>,
    policy: PrefetchPolicy,
) -> Result<usize, InstallError> {
    let fetch = |asset| {
        fetch_asset(
            client,
            root,
            asset,
            "加载器运行库",
            cancel,
            feedback,
            policy,
        )
    };
    let mut ready = 0;
    let mut consecutive_failures = 0;
    for asset in libraries {
        check_cancel(cancel)?;
        if Instant::now() >= policy.deadline || consecutive_failures >= 3 {
            break;
        }
        if fetch(asset).await? {
            ready += 1;
            consecutive_failures = 0;
        } else {
            consecutive_failures += 1;
        }
    }
    Ok(ready)
}

fn check_cancel(cancel: CancelFn<'_>) -> Result<(), InstallError> {
    if cancel() {
        Err(InstallError::Cancelled("已取消运行资源预取。".into()))
    } else {
        Ok(())
    }
}

async fn fetch_asset(
    client: &reqwest::Client,
    root: &Path,
    asset: &Asset,
    label: &str,
    cancel: CancelFn<'_>,
    feedback: DownloadFeedback<'_>,
    policy: PrefetchPolicy,
) -> Result<bool, InstallError> {
    check_cancel(cancel)?;
    let root = root.to_owned();
    let relative = asset.path.clone();
    let (_fixed_root, _fixed_subdirs, destination) =
        tokio::task::spawn_blocking(move || prepare_destination(&root, &relative))
            .await
            .map_err(|error| format!("校验预取目标的任务失败：{error}"))??;
    let digest = ExpectedDigest::Sha1(asset.sha1.clone());
    let label = format!("{label}（{}）", asset.path.display());
    download_runtime(
        client,
        &RuntimeDownload {
            url: &asset.url,
            expected: &digest,
            size: asset.size,
            label: &label,
            cancel,
            progress: feedback.progress,
            deadline: policy.deadline,
        },
        &destination,
    )
    .await
}

fn prepare_destination(
    root: &Path,
    relative: &Path,
) -> Result<(PinnedDirectory, PinnedDirectory, PathBuf), String> {
    if relative
        .components()
        .any(|component| !matches!(component, std::path::Component::Normal(_)))
    {
        return Err("运行资源目标必须在输出目录内。".into());
    }
    let parent = relative.parent().ok_or("运行资源目标缺少父目录")?;
    let name = relative.file_name().ok_or("运行资源目标没有文件名")?;
    let root = PinnedDirectory::existing(root)?;
    let subdirs = root.descendants(parent)?;
    let dest = subdirs.path().join(name);
    super::supervise_destination(&dest)?;
    match std::fs::symlink_metadata(&dest) {
        Ok(_) => Err("运行资源目标已存在，未改写。请查看本轮日志后重新生成。".into()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok((root, subdirs, dest)),
        Err(error) => Err(format!("无法检查运行资源目标：{error}")),
    }
}

async fn resolve_server(
    client: &reqwest::Client,
    game: &str,
    path: PathBuf,
    cancel: CancelFn<'_>,
) -> Result<Asset, InstallError> {
    let body =
        super::get_metadata_bytes(client, MOJANG_MANIFEST, cancel, "Mojang 官方版本列表").await?;
    let manifest: Manifest = serde_json::from_slice(&body)
        .map_err(|error| format!("Mojang 版本列表格式错误：{error}"))?;
    let mut versions = manifest
        .versions
        .into_iter()
        .filter(|version| version.id == game);
    let version = versions
        .next()
        .ok_or("Mojang 未公布该版本的下载信息")
        .map_err(str::to_owned)?;
    if versions.next().is_some() || !official_version_url(&version, game) {
        return Err("Mojang 版本元数据地址或摘要未通过核验。".to_owned().into());
    }
    let body =
        super::get_metadata_bytes(client, &version.url, cancel, "Mojang 官方版本详情").await?;
    server_asset(&body, &version.sha1, game, path).map_err(InstallError::from)
}

fn official_version_url(version: &VersionRef, game: &str) -> bool {
    sha1(&version.sha1)
        && version.url
            == format!(
                "https://piston-meta.mojang.com/v1/packages/{}/{game}.json",
                version.sha1
            )
}

fn server_asset(
    body: &[u8],
    metadata_sha1: &str,
    game: &str,
    path: PathBuf,
) -> Result<Asset, String> {
    use sha1::Digest as _;
    if super::digest_hex(&sha1::Sha1::digest(body)) != metadata_sha1 {
        return Err("Mojang 版本详情与官方列表的 SHA-1 不匹配。".into());
    }
    let version: MinecraftVersion =
        serde_json::from_slice(body).map_err(|_| "缺少有效的 Mojang 服务端下载信息")?;
    let server = version.downloads.server;
    if version.id != game || !sha1(&server.sha1) || !valid_size(server.size) {
        return Err("Mojang 服务端版本、长度或摘要无效。".into());
    }
    let object = format!("/v1/objects/{}/server.jar", server.sha1);
    if ![
        "https://piston-data.mojang.com",
        "https://launcher.mojang.com",
    ]
    .iter()
    .any(|host| server.url == format!("{host}{object}"))
    {
        return Err("Mojang 服务端地址不是固定官方内容路径。".into());
    }
    Ok(Asset {
        path,
        url: server.url,
        sha1: server.sha1,
        size: server.size,
    })
}

fn sha1(value: &str) -> bool {
    value.len() == 40
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn valid_size(size: u64) -> bool {
    (1..=MAX_DOWNLOAD_BYTES).contains(&size)
}

fn metadata_entry<T: serde::de::DeserializeOwned, R: Read + std::io::Seek>(
    archive: &mut zip::ZipArchive<R>,
    name: &str,
) -> Result<T, String> {
    let entry = archive
        .by_name(name)
        .map_err(|_| format!("安装器缺少 {name}"))?;
    let max = super::MAX_METADATA_BYTES as u64;
    if !entry.is_file() || entry.size() > max {
        return Err(format!("安装器的 {name} 不是大小可信的清单文件"));
    }
    let mut content = Vec::new();
    entry
        .take(max + 1)
        .read_to_end(&mut content)
        .map_err(|_| format!("无法完整读取 {name}"))?;
    if content.len() as u64 > max {
        return Err(format!("安装器清单 {name} 解压大小超限"));
    }
    serde_json::from_slice(&content).map_err(|error| format!("安装器清单 {name} 格式无效：{error}"))
}

fn parse_installer(
    installer: &Path,
    game: &str,
    profile_name: &str,
    identity: &str,
) -> Result<Plan, String> {
    super::supervise_destination(installer)?;
    let file = std::fs::File::open(installer)
        .map_err(|error| format!("无法读取已校验的安装器：{error}"))?;
    let mut archive = triage_archive::open_limited_archive(file)
        .map_err(|error| format!("无法识别安装器归档：{error}"))?;
    let profile: Profile = metadata_entry(&mut archive, "install_profile.json")?;
    let version: LoaderVersion = metadata_entry(&mut archive, "version.json")?;
    parse_plan(profile, version, game, profile_name, identity, |path| {
        archive.index_for_name(path).is_some()
    })
}

fn parse_plan(
    profile: Profile,
    version: LoaderVersion,
    game: &str,
    profile_name: &str,
    identity: &str,
    embedded: impl Fn(&str) -> bool,
) -> Result<Plan, String> {
    if !matches!(profile.spec, 0 | 1)
        || profile.name != profile_name
        || profile.version != identity
        || profile.minecraft != game
        || version.id != identity
        || version.inherits_from != game
        || profile.json != "/version.json"
        || !safe_component(game)
    {
        return Err("安装器清单与所选 Minecraft 或加载器版本不匹配".into());
    }
    let server = match (profile.spec, profile.server_jar_path.as_deref()) {
        (1, Some(MODERN_SERVER_PATH)) => PathBuf::from(format!(
            "libraries/net/minecraft/server/{game}/server-{game}.jar"
        )),
        // Forge 的 spec 0 使用默认根目录布局；只有 spec 1 会读取自定义字段。
        (0, None) | (1, None | Some(LEGACY_SERVER_PATH)) => {
            PathBuf::from(format!("minecraft_server.{game}.jar"))
        }
        _ => return Err("安装器使用尚未核实的本体路径模板".into()),
    };
    let mut entries = version.libraries;
    if profile.processors.iter().any(|processor| {
        processor
            .sides
            .as_ref()
            .is_none_or(|sides| sides.iter().any(|side| side == "server"))
    }) {
        entries.extend(profile.libraries);
    }
    if entries.len() > MAX_LIBRARIES {
        return Err("安装器的库条目数超限".into());
    }
    let mut by_path = BTreeMap::new();
    for library in entries {
        let Some(path) = maven_archive(&library.name) else {
            continue;
        };
        let asset = if embedded(&format!("maven/{path}")) {
            None
        } else {
            library_asset(library, &path)
        };
        match by_path.entry(path.to_ascii_lowercase()) {
            std::collections::btree_map::Entry::Vacant(slot) => {
                slot.insert(asset);
            }
            std::collections::btree_map::Entry::Occupied(slot) if slot.get() == &asset => {}
            std::collections::btree_map::Entry::Occupied(_) => {
                return Err("安装器清单含同路径冲突的库，不预取其中任何工件".into());
            }
        }
    }
    let libraries = by_path
        .into_values()
        .flatten()
        .filter(|asset| asset.path != server)
        .collect::<Vec<_>>();
    let mut ordered = libraries;
    ordered.sort_by_key(|asset| !asset.url.ends_with("-universal.jar"));
    let mut remaining = MAX_PREFETCH_BYTES;
    ordered.retain(|asset| {
        if let Some(next) = remaining.checked_sub(asset.size) {
            remaining = next;
            true
        } else {
            false
        }
    });
    Ok(Plan {
        server,
        libraries: ordered,
    })
}

fn library_asset(library: Library, path: &str) -> Option<Asset> {
    if !library.extra.is_empty() {
        return None;
    }
    let downloads = library.downloads?;
    if !downloads.classifiers.is_empty() {
        return None;
    }
    let file = downloads.artifact?;
    if file.path != path || !sha1(&file.sha1) || !valid_size(file.size) {
        return None;
    }
    if ![FORGE_LIBRARIES, NEOFORGE_LIBRARIES, MINECRAFT_LIBRARIES]
        .iter()
        .any(|host| file.url == format!("{host}{path}"))
    {
        return None;
    }
    Some(Asset {
        path: Path::new("libraries").join(path),
        url: file.url,
        sha1: file.sha1,
        size: file.size,
    })
}

fn maven_archive(coordinate: &str) -> Option<String> {
    let (coordinate, extension) = match coordinate.split_once('@') {
        Some((base, extension @ ("jar" | "zip"))) => (base, extension),
        Some(_) => return None,
        None => (coordinate, "jar"),
    };
    let mut parts = coordinate.split(':');
    let (group, name, version) = (parts.next()?, parts.next()?, parts.next()?);
    let classifier = parts.next();
    if parts.next().is_some()
        || group.split('.').count() > 12
        || !group.split('.').all(safe_component)
        || !safe_component(name)
        || !safe_component(version)
        || classifier.is_some_and(|value| !safe_component(value))
    {
        return None;
    }
    let artifact = format!(
        "{name}-{version}{}",
        classifier.map_or_else(String::new, |value| format!("-{value}"))
    );
    let path = format!(
        "{}/{name}/{version}/{artifact}.{extension}",
        group.replace('.', "/")
    );
    (path.len() <= 512 && safe_component(&format!("{artifact}.{extension}"))).then_some(path)
}

fn safe_component(value: &str) -> bool {
    let stem = value
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    !value.is_empty()
        && value.len() <= 240
        && !value.starts_with('.')
        && !value.ends_with('.')
        && value.chars().all(super::is_version_char)
        && !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        && !(stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes().last().is_some_and(u8::is_ascii_digit))
}
