//! 客户端实例探测：读一个整合包目录，弄清它是什么加载器、什么版本、
//! 有哪些目录可以复制到服务端。
//!
//! 探测是只读的，不改动任何文件。用户选错目录时最坏情况是看到一份
//! 「不像 Minecraft 目录」的提示，而不是文件被改坏。

use std::{
    io::Read,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use triage_core::Loader;

use crate::path_safety::{is_link_or_reparse, reject_link_ancestors};

fn world_metadata(path: &Path) -> Result<std::fs::Metadata, String> {
    let meta = std::fs::symlink_metadata(path)
        .map_err(|e| format!("无法读取存档路径 {}：{e}", path.display()))?;
    if is_link_or_reparse(&meta) {
        return Err(format!(
            "存档路径包含符号链接或重解析点：{}",
            path.display()
        ));
    }
    Ok(meta)
}

fn valid_world_name(name: &str) -> bool {
    use std::path::Component;
    !name.is_empty()
        && !name.contains(['/', '\\', ':', '\0'])
        && !name.ends_with([' ', '.'])
        && matches!(
            (
                Path::new(name).components().next(),
                Path::new(name).components().nth(1)
            ),
            (Some(Component::Normal(_)), None)
        )
}

/// 可读取的存档与明确的逐项读取故障。
#[derive(Default, Serialize)]
pub struct WorldListing {
    pub names: Vec<String>,
    pub warnings: Vec<String>,
}

/// 读取客户端实例下可识别的存档名称。
pub fn list_worlds(client: &Path) -> Result<WorldListing, String> {
    reject_link_ancestors(client)?;
    if !world_metadata(client)?.is_dir() {
        return Err("客户端路径不是目录".into());
    }
    let saves = client.join("saves");
    match std::fs::symlink_metadata(&saves) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(WorldListing::default()),
        Err(e) => return Err(format!("无法读取存档目录：{e}")),
        Ok(meta) if is_link_or_reparse(&meta) || !meta.is_dir() => {
            return Err("saves 不是安全的普通目录".into());
        }
        Ok(_) => {}
    }
    let mut listing = WorldListing::default();
    for entry in std::fs::read_dir(&saves).map_err(|e| format!("读取存档列表失败：{e}"))? {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                listing
                    .warnings
                    .push(format!("无法读取一项存档目录：{error}"));
                continue;
            }
        };
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if !valid_world_name(&name) {
            continue;
        }
        let result = (|| -> std::io::Result<bool> {
            let meta = std::fs::symlink_metadata(entry.path())?;
            if is_link_or_reparse(&meta) || !meta.is_dir() {
                return Ok(false);
            }
            let level = entry.path().join("level.dat");
            let meta = match std::fs::symlink_metadata(&level) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
                other => other?,
            };
            if is_link_or_reparse(&meta) || !meta.is_file() {
                return Ok(false);
            }
            std::fs::File::open(&level)?;
            Ok(true)
        })();
        match result {
            Ok(true) => listing.names.push(name),
            Ok(false) => {}
            Err(error) => listing
                .warnings
                .push(format!("无法读取存档「{name}」：{error}")),
        }
    }
    listing.names.sort();
    listing.warnings.sort();
    Ok(listing)
}

/// 校验存档并检查整棵目录树，不跟随符号链接或重解析点。
pub fn validate_world(
    client: &Path,
    name: &str,
    cancel: &dyn Fn() -> bool,
    scan_tree: bool,
) -> Result<PathBuf, String> {
    if cancel() {
        return Err("存档预检查已取消".into());
    }
    reject_link_ancestors(client)?;
    if !valid_world_name(name) {
        return Err("存档名称必须是 saves 下的直接子目录名称".into());
    }
    if !world_metadata(client)?.is_dir() {
        return Err("客户端路径不是目录".into());
    }
    let saves = client.join("saves");
    if !world_metadata(&saves)?.is_dir() {
        return Err("saves 不是目录".into());
    }
    let world = saves.join(name);
    if !world_metadata(&world)?.is_dir() {
        return Err("存档不是目录".into());
    }
    let level = world.join("level.dat");
    if !world_metadata(&level)?.is_file() {
        return Err("存档缺少有效的 level.dat".into());
    }
    std::fs::File::open(&level).map_err(|e| format!("无法读取 level.dat：{e}"))?;
    let mut pending = if scan_tree {
        vec![world.clone()]
    } else {
        Vec::new()
    };
    while let Some(dir) = pending.pop() {
        if cancel() {
            return Err("存档预检查已取消".into());
        }
        for item in std::fs::read_dir(&dir)
            .map_err(|e| format!("无法读取存档目录 {}：{e}", dir.display()))?
        {
            if cancel() {
                return Err("存档预检查已取消".into());
            }
            let path = item.map_err(|e| format!("读取存档条目失败：{e}"))?.path();
            let meta = world_metadata(&path)?;
            if meta.is_dir() {
                pending.push(path);
            } else if !meta.is_file() {
                return Err(format!("存档包含不支持的文件类型：{}", path.display()));
            }
        }
    }
    Ok(world)
}

/// 只创建新目标，绝不覆盖现有存档。
pub fn copy_world(source: &Path, target: &Path, cancel: &dyn Fn() -> bool) -> Result<(), String> {
    std::fs::create_dir(target).map_err(|e| format!("无法创建 World，目标可能已存在：{e}"))?;
    let mut pending = vec![(source.to_path_buf(), target.to_path_buf())];
    while let Some((src, dst)) = pending.pop() {
        if cancel() {
            return Err("复制存档已取消；已复制的 World 保留，请手动检查。".into());
        }
        for item in std::fs::read_dir(&src).map_err(|e| format!("读取存档失败：{e}"))? {
            let item = item.map_err(|e| format!("读取存档条目失败：{e}"))?;
            let from = item.path();
            let meta = world_metadata(&from)?;
            let name = item.file_name();
            if src == source && name.to_string_lossy().eq_ignore_ascii_case("session.lock") {
                continue;
            }
            let to = dst.join(name);
            if meta.is_dir() {
                std::fs::create_dir(&to).map_err(|e| format!("创建存档目录失败：{e}"))?;
                pending.push((from, to));
            } else if meta.is_file() {
                let mut input =
                    std::fs::File::open(&from).map_err(|e| format!("读取存档文件失败：{e}"))?;
                let mut output = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&to)
                    .map_err(|e| format!("创建存档文件失败：{e}"))?;
                use std::io::{Read, Write};
                let mut buffer = vec![0u8; 65_536];
                loop {
                    if cancel() {
                        return Err(
                            "复制存档已取消；部分 World 保留，请重选输出目录或手动检查。".into(),
                        );
                    }
                    let n = input
                        .read(&mut buffer)
                        .map_err(|e| format!("读取存档文件失败：{e}"))?;
                    if n == 0 {
                        break;
                    }
                    output
                        .write_all(&buffer[..n])
                        .map_err(|e| format!("复制存档文件失败：{e}"))?;
                }
            } else {
                return Err(format!("存档包含不支持的文件类型：{}", from.display()));
            }
        }
    }
    Ok(())
}

/// 自动安装能力及相应的用户提示类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AutoInstallCapability {
    Supported,
    UnsupportedQuilt,
    UnknownLoader,
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub struct LoaderCapabilities {
    pub auto_install: AutoInstallCapability,
}

impl Serialize for LoaderCapabilities {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct as _;
        let mut wire = serializer.serialize_struct("LoaderCapabilities", 3)?;
        // 兼容旧界面字段；运行时决策只依赖实际自动安装能力。
        wire.serialize_field(
            "recognized",
            &(self.auto_install != AutoInstallCapability::UnknownLoader),
        )?;
        wire.serialize_field("can_classify", &true)?;
        wire.serialize_field("auto_install", &self.auto_install)?;
        wire.end()
    }
}

impl LoaderCapabilities {
    pub(crate) fn for_loader(loader: Loader) -> Self {
        Self {
            auto_install: match loader {
                Loader::Fabric | Loader::Forge | Loader::NeoForge => {
                    AutoInstallCapability::Supported
                }
                Loader::Quilt => AutoInstallCapability::UnsupportedQuilt,
                Loader::Unknown => AutoInstallCapability::UnknownLoader,
            },
        }
    }
}

pub(crate) const LOADER_RUNTIME_DIRS: &[&str] = &[".fabric", "libraries", "versions", "cache"];

fn is_loader_runtime_dir(name: &str) -> bool {
    LOADER_RUNTIME_DIRS
        .iter()
        .any(|dir| dir.eq_ignore_ascii_case(name))
}

/// 客户端实例里的目录与复制能力。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CopyableDir {
    pub name: String,
    pub path: String,
    pub file_count: usize,
    pub bytes: u64,
    /// 是否默认勾选。整合包的核心配置目录默认勾上，纯客户端资源不勾
    pub recommended: bool,
    pub loader_managed: bool,
}

/// 客户端实例探测结果。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClientInstance {
    pub root: String,
    pub loader: Loader,
    pub loader_capabilities: LoaderCapabilities,
    pub loader_version: Option<String>,
    pub game_version: Option<String>,
    pub warnings: Vec<String>,
    /// 目录无法完整核对时为空；缺失目录则为零。
    pub mods_count: Option<usize>,
    /// 该实例需要的主 Java 版本
    pub required_java: Option<u32>,
    pub dirs: Vec<CopyableDir>,
}

/// 已知目录的默认勾选状态；其他目录也列出，但默认不勾选。
const CANDIDATE_DIRS: &[(&str, bool)] = &[
    ("config", true),
    ("defaultconfigs", true),
    ("kubejs", true),
    ("scripts", true),
    ("datapacks", true),
    ("structures", true),
    ("worldgen", false),
    ("patchouli_books", false),
    ("tconstruct", false),
];

#[derive(Deserialize)]
struct JavaRequirements {
    default_java: u32,
    rules: Vec<JavaRequirement>,
}

#[derive(Deserialize)]
struct JavaRequirement {
    from: [u32; 3],
    major: u32,
}

/// 按游戏版本推断需要的 Java 主版本，解析失败时不猜。
///
/// 与前端推断及中文对照表共用编译时内嵌规则；运行时不读取磁盘或网络。
/// 在同一游戏主版本内匹配阈值；未登记的主版本沿用默认要求。
pub fn required_java_for(game_version: &str) -> Option<u32> {
    static REQUIREMENTS: std::sync::LazyLock<JavaRequirements> = std::sync::LazyLock::new(|| {
        serde_json::from_str(include_str!("../../src/lib/java-requirements.rules.json"))
            .expect("内嵌 Java 生产规则必须符合约定结构")
    });
    let mut parts = game_version.trim().split('.');
    let major: u32 = parts.next()?.parse().ok()?;
    let minor: u32 = parts.next()?.parse().ok()?;
    let patch: u32 = parts
        .next()
        .and_then(|p| p.split(['-', '+', '_']).next())
        .and_then(|p| p.parse().ok())
        .unwrap_or(0);

    Some(
        REQUIREMENTS
            .rules
            .iter()
            .find(|rule| major == rule.from[0] && [major, minor, patch] >= rule.from)
            .map_or(REQUIREMENTS.default_java, |rule| rule.major),
    )
}

/// 从一个实例目录里解析出来的版本信息。
///
/// 三个字段都可以缺：解析不到就是 `None`，不猜。
#[derive(Debug, Default, Clone)]
struct VersionInfo {
    game_version: Option<String>,
    loader: Option<Loader>,
    loader_version: Option<String>,
}

/// 单个元数据文件的大小上限。
///
/// 版本清单通常几十 KB（实测 `抛起来.json` 65 KB）。设上限是为了不让
/// 一个几 GB 的同名 json 把整个探测卡死——探测是同步调用，
/// 卡住就是界面卡住。
const MAX_MANIFEST_BYTES: u64 = 4 * 1024 * 1024;

/// 判断一个字符串像不像 Minecraft 版本号。
///
/// 只认「数字开头」：`1.20.1`、`26.2` 通过，实例名 `抛起来`、
/// 空串、`latest-release` 都不通过。这不是格式校验，
/// 是为了挡住「把实例名当版本号」这类错误——那种错误会让后面
/// 拿着 `抛起来` 去拼下载地址，得到 404 而用户完全看不懂。
fn looks_like_version_number(s: &str) -> bool {
    let s = s.trim();
    !s.is_empty()
        && s.len() <= 32
        && s.starts_with(|c: char| c.is_ascii_digit())
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+'))
}

/// 从 Maven 坐标的版本段里剥出加载器版本。
///
/// Forge 系的坐标版本形如 `1.20.1-47.4.12` 或 `1.8.9-11.15.1.2318-1.8.9`：
/// 第一段是游戏版本，最后一段有时又是游戏版本，真正的加载器版本在中间。
/// 这两种形态在真实实例里都出现过（`愚者` 与 `1.8.9 PVP`），
/// 不处理的话会把 `1.8.9` 当成 Forge 版本号去拼安装器地址。
fn loader_version_from_coordinate(version: &str) -> String {
    let mut parts = version.split('-');
    let first = parts.next().unwrap_or(version);
    parts.next().unwrap_or(first).to_string()
}

/// 从版本清单的 `libraries` 里读加载器。
///
/// 这是**最可靠的一路**：`libraries` 是启动器真正用来拼 classpath 的东西，
/// 它写了哪个加载器，客户端跑的就是哪个。
///
/// 之所以不能再靠 mods 里的文件名（`ForgeConfigAPIPort-v21.10.1+mc1.21.10-Fabric.jar`
/// 含 `forge` 子串就被判成 Forge）或 jar 里的描述符（多加载器模组同时带
/// `fabric.mod.json` 与 `META-INF/neoforge.mods.toml`），是因为这两条都是
/// **间接证据**，而这个函数读的是直接证据。
fn loader_from_libraries(v: &serde_json::Value) -> (Option<Loader>, Option<String>) {
    let Some(libs) = v.get("libraries").and_then(|l| l.as_array()) else {
        return (None, None);
    };

    let mut fabric: Option<String> = None;
    let mut quilt: Option<String> = None;
    let mut neoforge: Option<String> = None;
    let mut forge: Option<String> = None;
    // NeoForge 的 fancymodloader 坐标在，就说明这是 NeoForge 实例。
    // 但它的版本号（`4.0.43` / `47.2.2`）是 FML 自己的版本，**不是** NeoForge 版本，
    // 不能拿来装服务端，所以只用来判定「是 NeoForge」，不用来取版本号。
    let mut has_neoforge_fml = false;

    for lib in libs {
        let Some(name) = lib.get("name").and_then(|n| n.as_str()) else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        let mut parts = lower.split(':');
        let (Some(group), Some(artifact), Some(version)) =
            (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };

        match (group, artifact) {
            ("net.fabricmc", "fabric-loader") => fabric = Some(version.to_string()),
            ("org.quiltmc", "quilt-loader") => quilt = Some(version.to_string()),
            ("net.neoforged", "neoforge") => neoforge = Some(version.to_string()),
            ("net.minecraftforge", "forge") => {
                forge.get_or_insert_with(|| loader_version_from_coordinate(version));
            }
            ("net.minecraftforge", "fmlloader") => {
                forge.get_or_insert_with(|| loader_version_from_coordinate(version));
            }
            ("net.neoforged.fancymodloader", _) => has_neoforge_fml = true,
            _ => {}
        }
    }

    // 顺序表达优先级：NeoForge 是 Forge 的分叉，特异性更高；
    // Quilt 是 Fabric 的分叉，同理。
    if let Some(v) = neoforge {
        (Some(Loader::NeoForge), Some(v))
    } else if has_neoforge_fml {
        (Some(Loader::NeoForge), None)
    } else if let Some(v) = quilt {
        (Some(Loader::Quilt), Some(v))
    } else if let Some(v) = fabric {
        (Some(Loader::Fabric), Some(v))
    } else if let Some(v) = forge {
        (Some(Loader::Forge), Some(v))
    } else {
        (None, None)
    }
}

/// 解析一份版本清单 JSON。
///
/// **不用 `id` 当游戏版本。** PCL / HMCL 生成的实例清单里 `id` 就是实例名
/// （实测 `抛起来.json` 的 `id` 是 `抛起来`），拿它当版本号会让整条
/// 「按版本下加载器」的链路全线错位。真正的游戏版本在 `clientVersion`，
/// 官方启动器风格（只有继承关系）才用 `inheritsFrom`。
fn parse_version_json(v: &serde_json::Value) -> VersionInfo {
    let game = ["clientVersion", "inheritsFrom", "gameVersion"]
        .iter()
        .filter_map(|k| v.get(*k).and_then(|x| x.as_str()))
        .map(str::trim)
        .find(|s| looks_like_version_number(s))
        .map(std::string::ToString::to_string);

    let (mut loader, mut loader_version) = loader_from_libraries(v);

    // CurseForge 的 minecraftinstance.json 走这里：
    // `baseModLoader.name` 是 `forge-47.2.0` 这种完整名，不是裸版本号。
    if loader.is_none()
        && let Some(name) = v
            .get("baseModLoader")
            .and_then(|b| b.get("name"))
            .and_then(|x| x.as_str())
    {
        let lower = name.to_ascii_lowercase();
        if lower.contains("neoforge") {
            loader = Some(Loader::NeoForge);
            loader_version = extract_version(&lower, "neoforge");
        } else if lower.contains("fabric") {
            loader = Some(Loader::Fabric);
            loader_version = extract_version(&lower, "fabric");
        } else if lower.contains("quilt") {
            loader = Some(Loader::Quilt);
            loader_version = extract_version(&lower, "quilt");
        } else if lower.contains("forge") {
            loader = Some(Loader::Forge);
            loader_version = extract_version(&lower, "forge");
        }
    }

    VersionInfo {
        game_version: game,
        loader,
        loader_version,
    }
}

/// 读一个 json 文件并判断它是不是版本清单。
fn read_version_json(path: &Path) -> Option<VersionInfo> {
    let bytes = read_manifest_bytes(path).ok()?;
    let v: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    Some(parse_version_json(&v))
}

/// 这个 json 看起来是不是一份版本清单。
///
/// 只认 `libraries` / `mainClass` / `clientVersion` 三者之一：
/// 实例目录里还散落着 `usercache.json`、`patchouli_data.json`、
/// `TrashSlotSaveState.json` 这类文件，把它们的字段当版本号会一路错到底。
fn is_version_manifest(path: &Path) -> bool {
    let Ok(bytes) = read_manifest_bytes(path) else {
        return false;
    };
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return false;
    };
    v.get("libraries").is_some_and(serde_json::Value::is_array)
        || v.get("mainClass").is_some()
        || v.get("clientVersion").is_some()
}

/// 找这个实例的版本清单文件。
///
/// 按可信度依次尝试三种摆放方式，都是真实存在过的：
///
/// 1. `minecraftinstance.json` —— CurseForge 启动器
/// 2. `<目录名>.json` —— PCL2 / HMCL 的实例目录，版本清单与实例同名
///    （实测 `versions\抛起来\抛起来.json`）
/// 3. 根目录下**唯一一个**像版本清单的 json —— 前两种都不中时的兜底。
///    限定「唯一」是因为多个候选时没有任何依据挑，随便挑一个就是猜。
fn find_version_json(root: &Path) -> Option<PathBuf> {
    let curseforge = root.join("minecraftinstance.json");
    if curseforge.is_file() {
        return Some(curseforge);
    }

    if let Some(name) = root.file_name().and_then(|n| n.to_str()) {
        let same_name = root.join(format!("{name}.json"));
        if same_name.is_file() && is_version_manifest(&same_name) {
            return Some(same_name);
        }
    }

    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(root) {
        for e in entries.flatten() {
            let p = e.path();
            if !p.is_file() {
                continue;
            }
            let is_json = p
                .extension()
                .and_then(|x| x.to_str())
                .is_some_and(|x| x.eq_ignore_ascii_case("json"));
            if !is_json {
                continue;
            }
            if is_version_manifest(&p) {
                candidates.push(p);
            }
        }
    }

    if candidates.len() == 1 {
        candidates.pop()
    } else {
        None
    }
}

/// 解析 PCL2 的实例配置 `PCL/config.v1.yml`。
///
/// 这是**兜底**，不是主路径：它是 PCL 的私有格式，字段名随 PCL 版本
/// 变化，未来可能失效。它的价值在于「实例只剩一个空壳」时仍能报出版本——
/// 实测 21 个实例里有 4 个就是这种（只留下 `PCL\config.v1.yml`，
/// 版本 json 和 jar 都没下完）。
///
/// 只用行级 `键: 值` 解析，不引 YAML 依赖：这里只需要读 5 个固定字段，
/// 引入一个 YAML 解析器为这点需求增加的攻击面和编译时间都不划算。
fn parse_pcl_config_text(text: &str) -> VersionInfo {
    let mut game: Option<String> = None;
    let mut fabric: Option<String> = None;
    let mut quilt: Option<String> = None;
    let mut forge: Option<String> = None;
    let mut neoforge: Option<String> = None;

    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        // PCL 的空值是 `''`（两个单引号），trim 之后要一并当成空
        let value = value.trim().trim_matches('\'').trim();
        if value.is_empty() {
            continue;
        }
        match key.trim() {
            "VersionVanillaName" => game = Some(value.to_string()),
            "VersionFabric" => fabric = Some(value.to_string()),
            "VersionQuilt" => quilt = Some(value.to_string()),
            "VersionForge" => forge = Some(value.to_string()),
            "VersionNeoForge" => neoforge = Some(value.to_string()),
            _ => {}
        }
    }

    let game = game.filter(|s| looks_like_version_number(s));

    let (loader, loader_version) = if let Some(v) = neoforge {
        (Some(Loader::NeoForge), Some(v))
    } else if let Some(v) = quilt {
        (Some(Loader::Quilt), Some(v))
    } else if let Some(v) = fabric {
        (Some(Loader::Fabric), Some(v))
    } else if let Some(v) = forge {
        (Some(Loader::Forge), Some(v))
    } else {
        (None, None)
    };

    VersionInfo {
        game_version: game,
        loader,
        loader_version,
    }
}

fn read_manifest_bytes(path: &Path) -> std::io::Result<Vec<u8>> {
    use std::io::{Error, ErrorKind};
    let not_regular = || Error::new(ErrorKind::InvalidData, "不是普通文件");
    let too_large = || Error::new(ErrorKind::InvalidData, "超过 4 MiB 读取上限");
    let metadata = std::fs::symlink_metadata(path)?;
    if !metadata.is_file() || is_link_or_reparse(&metadata) {
        return Err(not_regular());
    }
    if metadata.len() > MAX_MANIFEST_BYTES {
        return Err(too_large());
    }
    let file = std::fs::File::open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || is_link_or_reparse(&metadata) {
        return Err(not_regular());
    }
    if metadata.len() > MAX_MANIFEST_BYTES {
        return Err(too_large());
    }
    read_manifest_up_to(file).and_then(|(bytes, too_long)| {
        if too_long {
            Err(too_large())
        } else {
            Ok(bytes)
        }
    })
}

fn read_manifest_up_to(reader: impl Read) -> std::io::Result<(Vec<u8>, bool)> {
    let mut bytes = Vec::new();
    reader
        .take(MAX_MANIFEST_BYTES + 1)
        .read_to_end(&mut bytes)?;
    let too_long = bytes.len() as u64 > MAX_MANIFEST_BYTES;
    Ok((bytes, too_long))
}

fn read_pcl_config(root: &Path) -> Result<VersionInfo, String> {
    let path = root.join("PCL").join("config.v1.yml");
    let bytes = match read_manifest_bytes(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(VersionInfo::default());
        }
        Err(error) => return Err(format!("已跳过 PCL/config.v1.yml：{error}。")),
    };
    let text = std::str::from_utf8(&bytes)
        .map_err(|_| "已跳过 PCL/config.v1.yml：文件不是有效的 UTF-8 文本。".to_owned())?;
    Ok(parse_pcl_config_text(text))
}

/// 汇总一个实例目录的版本信息：版本清单优先，PCL 配置补空。
///
/// 补齐规则是**逐字段**的，不是整份覆盖：版本清单能给出游戏版本但
/// 给不出 NeoForge 版本号（libraries 里只有 FML 的版本），这时应该
/// 用 PCL 配置补上加载器版本，而不是因为「清单里没有」就把整个结论丢掉。
fn read_version_info(root: &Path, warnings: &mut Vec<String>) -> VersionInfo {
    let mut info = find_version_json(root)
        .and_then(|p| read_version_json(&p))
        .unwrap_or_default();
    let pcl = match read_pcl_config(root) {
        Ok(info) => info,
        Err(warning) => {
            warnings.push(warning);
            VersionInfo::default()
        }
    };

    if info.game_version.is_none() {
        info.game_version = pcl.game_version;
    }

    match info.loader {
        None => {
            info.loader = pcl.loader;
            info.loader_version = pcl.loader_version;
        }
        // 同一个加载器、但版本号缺失时，用 PCL 记录的补上
        Some(l) if info.loader_version.is_none() && pcl.loader == Some(l) => {
            info.loader_version = pcl.loader_version;
        }
        Some(_) => {}
    }

    info
}

/// 按目录内容判断加载器。
///
/// 看库文件和加载器自身的 jar，这比看配置更可靠。
///
/// **不能「第一个命中就返回」。** `read_dir` 的枚举顺序没有任何保证
/// （NTFS 上通常按目录项哈希），整合包 `versions/` 里残留一个旧版本目录时，
/// 同一台机器两次运行可能判出不同的加载器——判错就会下错安装器，
/// 装出来的服务端必然开不了。所以先把所有候选收集齐，再按
/// 「加载器优先级 + 版本号」挑一个，保证同样的目录结构每次结果一致。
fn detect_loader(root: &Path) -> (Loader, Option<String>) {
    // Fabric：fabric-loader-0.15.0-1.20.1.jar 在 mods 外，
    // 或者 versions/ 下有 fabric 目录
    let versions = root.join("versions");
    if versions.is_dir()
        && let Ok(entries) = std::fs::read_dir(&versions)
    {
        let mut candidates: Vec<(Loader, Option<String>, String)> = Vec::new();

        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_lowercase();

            // 顺序要紧：neoforge 含 forge 子串，必须先判
            let found = if name.contains("neoforge") {
                Some((Loader::NeoForge, extract_version(&name, "neoforge")))
            } else if name.contains("quilt") {
                Some((Loader::Quilt, extract_version(&name, "quilt")))
            } else if name.contains("fabric") {
                Some((Loader::Fabric, extract_version(&name, "fabric")))
            } else if name.contains("forge") {
                Some((Loader::Forge, extract_version(&name, "forge")))
            } else {
                None
            };

            if let Some((loader, ver)) = found {
                candidates.push((loader, ver, name));
            }
        }

        if !candidates.is_empty() {
            // 排序键：有版本号的优先（说明是完整目录），其次名字字典序。
            // 名字里通常带游戏版本（`1.21.1-neoforge-21.1.72`），
            // 字典序在「同一加载器的不同游戏版本」之间也能给出稳定结果。
            candidates.sort_by(|a, b| {
                b.1.is_some()
                    .cmp(&a.1.is_some())
                    .then_with(|| b.2.cmp(&a.2))
            });
            let (loader, ver, _) = candidates.remove(0);
            return (loader, ver);
        }
    }

    // 再看 mods 里有没有加载器 jar
    let mods = root.join("mods");
    if mods.is_dir()
        && let Ok(entries) = std::fs::read_dir(&mods)
    {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_lowercase();
            if loader_jar_in_mods(&name) == Some(Loader::NeoForge) {
                return (Loader::NeoForge, None);
            }
            if loader_jar_in_mods(&name) == Some(Loader::Forge) {
                return (Loader::Forge, None);
            }
            if name.contains("fabric-loader") {
                return (Loader::Fabric, None);
            }
        }
    }

    // 最后看 fabric.mod.json 之类是否需要——单看目录判断不了，
    // 交给上层按 mods 里的 jar 决定
    (Loader::Unknown, None)
}

/// 从 `mods` 里一个**文件名**判断它是不是加载器本体。
///
/// ⚠ **这是最后一道兜底，可信度最低，只在没有版本清单时才会用到。**
///
/// 它曾经把 `ForgeConfigAPIPort-v21.10.1+mc1.21.10-Fabric.jar` 判成 Forge：
/// 那个模组是「在 Fabric 上模拟 Forge 的配置 API」，名字里带 forge，
/// 但它是**模组**，不是加载器。`mods` 目录里的 jar 绝大多数都是模组，
/// 加载器本体几乎从不放在这里——所以这条路径天生就容易错。
///
/// 现在只认「名字里独占一个加载器词」的情况：分隔符切分后整段等于
/// `neoforge` / `forge`（如 `neoforge-21.1.72.jar`）。`ForgeConfigAPIPort`
/// 切出来是 `forgeconfigapiport`，不再命中。
fn loader_jar_in_mods(name: &str) -> Option<Loader> {
    let stem = name.strip_suffix(".jar").unwrap_or(name);
    let has_word = |word: &str| {
        stem.split(['-', '_', '+', '.', ' '])
            .any(|seg| seg.eq_ignore_ascii_case(word))
    };

    // neoforge 含 forge 子串，必须先判
    if has_word("neoforge") {
        Some(Loader::NeoForge)
    } else if has_word("forge") {
        Some(Loader::Forge)
    } else {
        None
    }
}

fn extract_version(haystack: &str, after: &str) -> Option<String> {
    let idx = haystack.find(after)?;
    let rest = &haystack[idx + after.len()..];
    let rest = rest.trim_start_matches(['-', '_', ' ']);

    // 取到第一个分隔符
    let ver: String = rest
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();

    if ver.is_empty() { None } else { Some(ver) }
}

/// 统计目录里的文件数与总大小。
///
/// 递归但有上限：kubejs 这种目录可能有几万个小文件，
/// 统计全部会卡住界面。到上限就停，返回「至少这么多」。
fn dir_stats(dir: &Path, max_files: usize) -> (usize, u64) {
    let mut count = 0usize;
    let mut bytes = 0u64;
    let mut stack = vec![dir.to_path_buf()];

    while let Some(cur) = stack.pop() {
        if count >= max_files {
            break;
        }
        let Ok(entries) = std::fs::read_dir(&cur) else {
            continue;
        };
        for e in entries.flatten() {
            if count >= max_files {
                break;
            }
            let p = e.path();
            let Ok(meta) = std::fs::symlink_metadata(&p) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                stack.push(p);
            } else if meta.is_file() {
                count += 1;
                bytes += meta.len();
            }
        }
    }

    (count, bytes)
}

/// 说明「为了找版本清单，程序查过哪些位置、结果如何」。
///
/// 存在的理由：版本识别失败时，用户看到的必须是**他能在资源管理器里核对**的
/// 具体路径，而不是「请补一个 xxx.json」。老文案要求用户补
/// `minecraftinstance.json`，那是 CurseForge 启动器专有格式，
/// PCL2 / HMCL / 官方启动器**都不会生成**——让用户去补一个他的启动器
/// 根本不会产生的文件，等于让他无从下手。
pub fn manifest_search_hint(root: &Path) -> String {
    let name = root
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("实例名");
    let checks = [
        (
            "minecraftinstance.json",
            root.join("minecraftinstance.json"),
        ),
        (&format!("{name}.json"), root.join(format!("{name}.json"))),
        ("PCL/config.v1.yml", root.join("PCL").join("config.v1.yml")),
    ];

    let lines: Vec<String> = checks
        .iter()
        .map(|(label, p)| {
            let state = if p.is_file() { "有" } else { "没有" };
            format!("  · {label}：{state}")
        })
        .collect();

    format!("{}\n目录：{}", lines.join("\n"), root.display())
}

/// 如果用户选的是**启动器根目录**（`.minecraft`），指出下面有哪些实例。
///
/// 这是一个几乎必然会发生的误操作：PCL2 用户眼里「游戏目录」就是
/// `.minecraft`，而真正的实例其实在 `.minecraft/versions/<实例名>/` 下面。
///
/// ⚠ **只提示，不替用户切换。** 曾经想过「自动跳到 PCL.ini 里记的上次
/// 启动实例」，那是不行的：用户想生成的是**某个特定整合包**的服务端，
/// 而「上次启动的」完全可能是另一个。静默替换目录的后果是复制错 mods，
/// 而且用户看着自己选的路径不会有任何察觉。
///
/// 判据是「有 `versions` 子目录，但这一层没有任何版本清单，且带着
/// 启动器级的东西（`libraries` / `assets` / `launcher_profiles.json` / `PCL.ini`）」。
///
/// ⚠ **不能只用「没有 `mods`」当判据。** 一个还没装模组的实例同样没有
/// `mods` 目录，那样会被误报成「你选的是启动器根目录」，而它其实
/// 正是用户要的目录。加了「这一层没有版本清单」这条：实例目录必然
/// 有自己的 `<实例名>.json`，启动器根目录没有。
fn launcher_root_hint(root: &Path) -> Option<String> {
    let versions = root.join("versions");
    if !versions.is_dir() || root.join("mods").is_dir() {
        return None;
    }
    // 这一层自己就是实例（有自己的版本清单），不是启动器根
    if find_version_json(root).is_some() {
        return None;
    }

    let launcher_markers = [
        root.join("libraries"),
        root.join("assets"),
        root.join("launcher_profiles.json"),
        root.join("PCL.ini"),
    ];
    if !launcher_markers.iter().any(|p| p.exists()) {
        return None;
    }

    let mut names: Vec<String> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&versions) {
        for e in entries.flatten() {
            if e.path().is_dir() {
                names.push(e.file_name().to_string_lossy().to_string());
            }
        }
    }
    if names.is_empty() {
        return None;
    }
    names.sort();

    let shown: Vec<String> = names.iter().take(8).cloned().collect();
    let more = names.len().saturating_sub(shown.len());
    let list = if more > 0 {
        format!("{} 等 {} 个", shown.join("、"), names.len())
    } else {
        shown.join("、")
    };

    let example = versions.join(&names[0]);

    Some(format!(
        "你选的是启动器根目录，不是实例目录。它下面有 {list}。\n\
         请选到具体实例那一层，例如：{}\n\
         （判断方法：正确的目录里同时有 `mods` 和 `<实例名>.json`。）",
        example.display()
    ))
}

/// 探测一个客户端实例目录。
pub fn probe(root: &Path) -> Result<ClientInstance, String> {
    probe_with_confirmation(root, false)
}

/// 实例探测只读取描述契约，不依赖导入下载模块。
#[derive(serde::Serialize, serde::Deserialize)]
struct ImportedInstanceDescriptor {
    schema_version: u32,
    complete: bool,
    game_version: String,
    loader: Loader,
    loader_version: String,
    source_archive_sha256: String,
}

/// 读取本程序完整导入后的实例描述；不完整或异常描述不能降级成猜测。
fn imported_version_info(root: &Path) -> Result<Option<VersionInfo>, String> {
    use std::io::Read;
    let path = root.join(".mcservertool-instance.json");
    let metadata = match std::fs::symlink_metadata(&path) {
        Ok(value) => value,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let parent = root.parent();
            let has_progress = parent.is_some_and(|path| path.join("progress.json").exists());
            let workspace_shape = root.file_name().is_some_and(|name| name == "instance")
                && parent.is_some_and(|path| {
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|hash| {
                            hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
                        })
                        && path
                            .parent()
                            .and_then(Path::file_name)
                            .is_some_and(|name| name == "import-workspaces")
                });
            if has_progress || workspace_shape {
                return Err(
                    "该导入工作区尚未完整导入，请返回整合包导入并重试，不能直接生成服务端。".into(),
                );
            }
            return Ok(None);
        }
        Err(_) => return Err("无法读取导入实例描述，请重试导入。".into()),
    };
    if !metadata.file_type().is_file() || metadata.len() > 64 * 1024 {
        return Err("导入实例描述不是有效普通文件，请重试导入。".into());
    }
    let file = std::fs::File::open(&path).map_err(|_| "无法打开导入实例描述。".to_string())?;
    let mut bytes = Vec::new();
    file.take(64 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "无法读取导入实例描述。".to_string())?;
    let descriptor: ImportedInstanceDescriptor =
        serde_json::from_slice(&bytes).map_err(|_| "导入实例描述损坏，请重试导入。".to_string())?;
    if bytes.len() > 64 * 1024
        || descriptor.schema_version != 1
        || !descriptor.complete
        || !looks_like_version_number(&descriptor.game_version)
        || descriptor.loader == Loader::Unknown
        || descriptor.loader_version.trim().is_empty()
        || descriptor.loader_version.len() > 128
        || descriptor.source_archive_sha256.len() != 64
        || !descriptor
            .source_archive_sha256
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
    {
        return Err("导入实例描述不完整或格式不受支持，请重新导入。".into());
    }
    Ok(Some(VersionInfo {
        game_version: Some(descriptor.game_version),
        loader: Some(descriptor.loader),
        loader_version: Some(descriptor.loader_version),
    }))
}

/// 仅在用户明确确认后允许探测不符合常见结构的实例目录。
pub fn probe_with_confirmation(root: &Path, confirmed: bool) -> Result<ClientInstance, String> {
    if !root.is_dir() {
        return Err(format!("不是一个目录：{}", root.display()));
    }
    std::fs::read_dir(root).map_err(|e| format!("无法读取客户端目录 {}：{e}", root.display()))?;

    // 判断像不像 Minecraft 目录。
    //
    // ⚠ 这里**必须**把「有 PCL 实例配置」也算一种合法形态。
    // 实测 21 个真实实例里有 4 个是下载中断留下的空壳：
    // 只有 `PCL/config.v1.yml`，`mods` 目录没建、版本 json 没下完。
    // 它们仍然是用户眼里的实例，而且 PCL 配置里版本信息齐全；
    // 只按「mods / versions / options.txt」判会把这 4 个直接拒掉，
    // 用户看到的是「这不像 Minecraft 目录」——既不对，也不可操作。
    let mods_path = root.join("mods");
    let mods_metadata = std::fs::metadata(&mods_path);
    let has_mods = mods_metadata.as_ref().is_ok_and(std::fs::Metadata::is_dir);
    let has_versions = root.join("versions").is_dir();
    let has_pcl_config = root.join("PCL").join("config.v1.yml").is_file();
    let looks_like_mc =
        has_mods || has_versions || has_pcl_config || root.join("options.txt").is_file();

    if !looks_like_mc && !confirmed {
        return Err(
            "这个目录看起来不是 Minecraft 客户端实例：没有找到 mods、versions、options.txt 或 PCL/config.v1.yml"
                .into(),
        );
    }

    // 选到启动器根目录时直接报错并指路。
    //
    // 不这么做的话，这里会一路走到「没有识别出游戏版本」——那条提示
    // 让用户去补 `minecraftinstance.json`，而他要的东西其实就在下面
    // 一层目录里。给出具体路径比任何解释都有效。
    if !confirmed && let Some(hint) = launcher_root_hint(root) {
        return Err(hint);
    }

    // 版本信息的取用顺序，从可信到不可信：
    //
    //   1. 版本清单的 `libraries` —— 启动器真正拿去拼 classpath 的东西
    //   2. PCL 的 `config.v1.yml` —— 私有格式，但实例只剩空壳时还在
    //   3. 目录名 / mods 里的文件名 —— 间接证据，只在上面全失败时兜底
    //
    // 前两路合成一次读取（`read_version_info`），逐字段互补；
    // 只有它给不出加载器时，才落到第三路。
    let mut warnings = Vec::new();
    let info =
        imported_version_info(root)?.unwrap_or_else(|| read_version_info(root, &mut warnings));
    let game_version = info.game_version;

    let (loader, loader_version) = match info.loader {
        Some(l) => (l, info.loader_version),
        None => detect_loader(root),
    };

    let counted = match mods_metadata {
        Ok(meta) if meta.is_dir() => std::fs::read_dir(&mods_path).and_then(|entries| {
            count_mod_paths(entries.map(|entry| entry.map(|value| value.path())))
        }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(0),
        Err(error) => Err(error),
        Ok(_) => Err(std::io::Error::other("mods 不是目录")),
    };
    let mods_count = match counted {
        Ok(count) => Some(count),
        Err(error) => {
            warnings.push(format!(
                "无法完整统计模组目录 {}：{error}。请核对目录和访问权限。",
                mods_path.display()
            ));
            None
        }
    };

    let required_java = game_version.as_deref().and_then(required_java_for);

    // 列出实例根目录下的所有目录；未知目录不自动勾选。
    let entries = std::fs::read_dir(root)
        .map_err(|e| format!("无法读取客户端目录 {}：{e}", root.display()))?;
    let mut dirs = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| format!("读取客户端目录条目失败：{e}"))?;
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let recommended = CANDIDATE_DIRS
            .iter()
            .find(|(candidate, _)| candidate.eq_ignore_ascii_case(&name))
            .is_some_and(|(_, recommended)| *recommended);
        let loader_managed = is_loader_runtime_dir(&name);
        let (file_count, bytes) = dir_stats(&path, 5000);
        dirs.push(CopyableDir {
            name,
            path: path.display().to_string(),
            file_count,
            bytes,
            recommended,
            loader_managed,
        });
    }
    dirs.sort_by(|a, b| {
        let position = |name: &str| {
            CANDIDATE_DIRS
                .iter()
                .position(|(candidate, _)| candidate.eq_ignore_ascii_case(name))
                .unwrap_or(CANDIDATE_DIRS.len())
        };
        position(&a.name)
            .cmp(&position(&b.name))
            .then_with(|| a.name.cmp(&b.name))
    });

    Ok(ClientInstance {
        root: root.display().to_string(),
        loader,
        loader_capabilities: LoaderCapabilities::for_loader(loader),
        warnings,
        loader_version,
        game_version,
        mods_count,
        required_java,
        dirs,
    })
}

fn count_mod_paths(
    entries: impl Iterator<Item = std::io::Result<PathBuf>>,
) -> std::io::Result<usize> {
    let mut count = 0;
    for entry in entries {
        if entry?
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("jar"))
        {
            count += 1;
        }
    }
    Ok(count)
}

/// 从 mods 里推断加载器。
///
/// 目录结构判断不出来时，读几个 jar 的元数据。这个函数由命令层
/// 在 `probe` 返回 Unknown 时调用。
/// 从一个实例的 `mods` 目录推断它属于哪个加载器。
///
/// **不是纯计数投票**。NeoForge 在 1.20.2–1.20.4 用的就是 `META-INF/mods.toml`，
/// 与 Forge 同名；那批 jar 会被探测器判成 Forge。如果只看计数，
/// 一个 NeoForge 实例可能被误判成 Forge，进而让 `installer.rs` 选错安装器
/// 去装 Forge——装完当然开不起来，而报错信息完全指向别处。
///
/// 所以规则是三层，按可信度从高到低：
/// 1. **一票优势**：只要有一个 jar 带 `META-INF/neoforge.mods.toml`，
///    整个实例就是 NeoForge。这个文件名只存在于 1.20.5+ 的 NeoForge，
///    不可能出现在 Forge 实例里。
/// 2. 同样地，`quilt.mod.json` 出现即 Quilt（Fabric 不会写这个文件）。
/// 3. 其余情况才退回计数投票。
pub fn detect_loader_from_jars(mods_dir: &Path) -> Loader {
    let Ok(entries) = std::fs::read_dir(mods_dir) else {
        return Loader::Unknown;
    };

    // 最多看 60 个。原来是 20——真实整合包里前 20 个 jar 可能全是纯客户端模组，
    // 而加载器特征文件往往只在少数几个核心模组里。
    const SCAN_LIMIT: usize = 60;

    let mut counts: std::collections::HashMap<Loader, usize> = std::collections::HashMap::new();
    let mut decisive: Option<Loader> = None;

    for e in entries.flatten().take(SCAN_LIMIT * 4) {
        // 命中决定性证据就提前结束，不必读完整个目录
        if decisive.is_some() {
            break;
        }
        if counts.values().sum::<usize>() >= SCAN_LIMIT {
            break;
        }

        let p = e.path();
        if !p
            .extension()
            .and_then(|x| x.to_str())
            .is_some_and(|x| x.eq_ignore_ascii_case("jar"))
        {
            continue;
        }

        // 先只看 zip 里的文件名清单：这比完整解析元数据便宜得多，
        // 而且决定性证据只需要「这个文件存在」。
        if let Some(loader) = decisive_marker(&p) {
            decisive = Some(loader);
            continue;
        }

        if let Ok(parsed) = triage_archive::read_jar(&p, &triage_archive::default_probes()) {
            *counts.entry(parsed.metadata.loader).or_insert(0) += 1;
        }
    }

    if let Some(loader) = decisive {
        return loader;
    }

    counts
        .into_iter()
        .max_by_key(|(l, n)| (*n, priority(*l)))
        .map_or(Loader::Unknown, |(l, _)| l)
}

/// 同分时的取优顺序。
///
/// 真实整合包里 Forge 与 NeoForge 的 jar 数量往往接近，同分时选错代价很大。
/// 让更「特异」的加载器优先：NeoForge 的分叉晚于 Forge，判定更保守。
fn priority(loader: Loader) -> u8 {
    match loader {
        Loader::NeoForge => 4,
        Loader::Quilt => 3,
        Loader::Fabric => 2,
        Loader::Forge => 1,
        Loader::Unknown => 0,
    }
}

/// 检查 jar 里有没有「只可能属于某个加载器」的描述符文件。
///
/// 只读 zip 的文件名表，不解压任何内容。
///
/// ⚠ **`neoforge.mods.toml` 不是一票否决。** 原来这里写成「只要看到它
/// 就判 NeoForge」是错的：多加载器模组（同一个 jar 同时支持 Fabric 与
/// NeoForge）会**同时**包含 `fabric.mod.json` 与 `META-INF/neoforge.mods.toml`。
/// 实测 `lambdynamiclights-4.8.7+1.21.10.jar` 与
/// `puzzle-fabric-2.3.0+1.21.10.jar` 都是这种结构，而它们所在的实例
/// 是纯 Fabric（PCL 配置写的 `VersionFabric: 0.19.3`）。
///
/// 所以：`fabric.mod.json` 同时存在时，`neoforge.mods.toml` 降级为
/// 「这个 jar 也支持 NeoForge」，不能据此判定实例。`quilt.mod.json`
/// 不受影响——Fabric 不会写它，它仍是 Quilt 的独占证据。
fn decisive_marker(path: &Path) -> Option<Loader> {
    let file = std::fs::File::open(path).ok()?;
    let archive = zip::ZipArchive::new(file).ok()?;

    let mut has_neoforge = false;
    let mut has_quilt = false;
    let mut has_fabric = false;
    for name in archive.file_names().filter_map(Result::ok) {
        let lower = name.to_ascii_lowercase();
        if lower.ends_with("meta-inf/neoforge.mods.toml") {
            has_neoforge = true;
        } else if lower.ends_with("quilt.mod.json") {
            has_quilt = true;
        } else if lower.ends_with("fabric.mod.json") {
            has_fabric = true;
        }
    }

    // NeoForge 优先于 Quilt：一个 jar 不可能同时是两者，但万一有混合包，
    // 宁可判 NeoForge（它的容错路径更保守）。
    if has_neoforge && !has_fabric {
        Some(Loader::NeoForge)
    } else if has_quilt {
        Some(Loader::Quilt)
    } else {
        None
    }
}

/// 生成服务端目录结构里需要的路径。
pub fn server_paths(out_dir: &Path) -> ServerPaths {
    use crate::diagnostic_names::{
        BAT_NAME, EULA_NAME, JVM_ARGS_NAME, SERVER_PROPERTIES_NAME, VARIABLES_NAME,
    };
    ServerPaths {
        out_dir: out_dir.to_path_buf(),
        mods: out_dir.join("mods"),
        config: out_dir.join("config"),
        eula: out_dir.join(EULA_NAME),
        properties: out_dir.join(SERVER_PROPERTIES_NAME),
        jvm_args: out_dir.join(JVM_ARGS_NAME),
        launch_bat: out_dir.join(BAT_NAME),
        variables: out_dir.join(VARIABLES_NAME),
    }
}

#[derive(Debug, Clone)]
pub struct ServerPaths {
    pub out_dir: PathBuf,
    pub mods: PathBuf,
    pub config: PathBuf,
    pub eula: PathBuf,
    pub properties: PathBuf,
    pub jvm_args: PathBuf,
    pub launch_bat: PathBuf,
    /// `variables.txt`：三个平台脚本共读的可调项
    pub variables: PathBuf,
}

/// 把服务端目录打包成一个 zip。
///
/// 服务端文件按相对路径收录，排除本机诊断。模组、配置等仍需用户在分享前核对。
///
/// 返回 zip 的完整路径。同名 zip 已存在时自动加数字后缀，
/// 不覆盖——覆盖掉用户上一份可开服包是危险的。
pub(crate) fn pack_zip(
    out_dir: &Path,
    cancel: &dyn Fn() -> bool,
    replacements: &std::collections::BTreeMap<&str, Vec<u8>>,
) -> Result<PathBuf, String> {
    let name = out_dir.file_name().ok_or("输出目录缺少名称。")?;
    pack_zip_named_cancellable(out_dir, &out_dir.join(name), cancel, replacements)
}

/// 将目录内容打包到指定输出目录名对应的 ZIP，不覆盖已有文件。
#[cfg(test)]
pub fn pack_zip_named(out_dir: &Path, output_name: &Path) -> Result<PathBuf, String> {
    pack_zip_named_cancellable(
        out_dir,
        output_name,
        &|| false,
        &std::collections::BTreeMap::new(),
    )
}

fn report_zip_failure(zip_path: &Path, error: &str) -> String {
    match std::fs::remove_file(zip_path) {
        Ok(()) => error.to_owned(),
        Err(cleanup) => format!(
            "{error}；未能清理不完整压缩包 {}：{cleanup}",
            zip_path.display()
        ),
    }
}

pub(crate) fn pack_zip_named_cancellable(
    out_dir: &Path,
    output_name: &Path,
    cancel: &dyn Fn() -> bool,
    replacements: &std::collections::BTreeMap<&str, Vec<u8>>,
) -> Result<PathBuf, String> {
    use std::io::{Read, Write};
    use zip::write::SimpleFileOptions;

    if cancel() {
        return Err("打包已取消。".into());
    }

    if !out_dir.is_dir() {
        return Err(format!("不是一个目录：{}", out_dir.display()));
    }

    let name = output_name
        .file_name()
        .map_or_else(|| "服务端".into(), |n| n.to_string_lossy().to_string());

    // 选一个不冲突的文件名
    let parent = output_name.parent().unwrap_or(output_name);
    let mut zip_path = parent.join(format!("{name}.zip"));
    let mut n = 1;
    while zip_path.exists() {
        zip_path = parent.join(format!("{name} ({n}).zip"));
        n += 1;
        if n > 999 {
            return Err("同名 zip 太多了，请先清理一下".into());
        }
    }

    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&zip_path)
        .map_err(|e| format!("创建 zip 失败：{e}"))?;
    let result = (|| -> Result<usize, String> {
        let mut zw = zip::ZipWriter::new(file);
        let options = SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .unix_permissions(0o644);

        // 收集所有文件。用栈而不是递归，避免深目录把调用栈打爆
        let mut stack = vec![out_dir.to_path_buf()];
        let mut written = 0usize;

        while let Some(cur) = stack.pop() {
            let entries = std::fs::read_dir(&cur)
                .map_err(|e| format!("读取目录失败 {}：{e}", cur.display()))?;
            for entry in entries {
                let p = entry.map_err(|e| format!("读取目录项失败：{e}"))?.path();
                if p == zip_path {
                    continue;
                }
                let rel = p
                    .strip_prefix(out_dir)
                    .map_err(|e| format!("计算压缩路径失败：{e}"))?;
                if crate::diagnostic_names::is_local_diagnostic(rel) {
                    continue;
                }
                let kind = std::fs::symlink_metadata(&p)
                    .map_err(|e| format!("读取文件信息失败 {}：{e}", p.display()))?;
                if crate::path_safety::is_link_or_reparse(&kind) {
                    return Err(format!("不能打包符号链接：{}", p.display()));
                }
                if kind.is_dir() {
                    stack.push(p);
                    continue;
                }

                // zip 里的路径用相对路径，且统一用正斜杠——
                // Windows 的反斜杠在其他平台上解析不出来
                if !kind.is_file() {
                    return Err(format!("不能打包特殊文件：{}", p.display()));
                }
                let rel_str = rel
                    .to_str()
                    .ok_or_else(|| format!("文件路径不是有效文本：{}", p.display()))?;
                let entry_name = rel_str.replace('\\', "/");
                if let Some(replacement) = replacements.get(entry_name.as_str()) {
                    if cancel() {
                        return Err("打包已取消。".into());
                    }
                    zw.start_file(&entry_name, options)
                        .map_err(|e| format!("打开压缩包条目失败 {entry_name}：{e}"))?;
                    zw.write_all(replacement)
                        .map_err(|e| format!("写入压缩包条目失败 {entry_name}：{e}"))?;
                    written += 1;
                    continue;
                }

                let mut src = std::fs::File::open(&p)
                    .map_err(|e| format!("打开文件失败 {}：{e}", p.display()))?;
                zw.start_file(&entry_name, options)
                    .map_err(|e| format!("写入压缩包条目失败 {entry_name}：{e}"))?;
                let mut buffer = vec![0u8; 65536];
                loop {
                    if cancel() {
                        return Err("打包已取消。".into());
                    }
                    let count = src
                        .read(&mut buffer)
                        .map_err(|e| format!("读取文件失败 {}：{e}", p.display()))?;
                    if count == 0 {
                        break;
                    }
                    zw.write_all(&buffer[..count])
                        .map_err(|e| format!("压缩文件失败 {}：{e}", p.display()))?;
                }
                written += 1;
            }
        }

        if cancel() {
            return Err("打包已取消。".into());
        }
        zw.finish().map_err(|e| format!("完成 zip 失败：{e}"))?;
        if cancel() {
            return Err("打包已取消。".into());
        }
        Ok(written)
    })();
    let written = match result {
        Ok(written) => written,
        Err(error) => return Err(report_zip_failure(&zip_path, &error)),
    };

    tracing::info!(
        zip = %zip_path.display(),
        files = written,
        "打包完成"
    );
    Ok(zip_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 加载器能力只依据安装能力且保留旧协议字段() {
        for (loader, recognized, auto_install) in [
            (Loader::Fabric, true, "supported"),
            (Loader::Forge, true, "supported"),
            (Loader::NeoForge, true, "supported"),
            (Loader::Quilt, true, "unsupported-quilt"),
            (Loader::Unknown, false, "unknown-loader"),
        ] {
            let capabilities = LoaderCapabilities::for_loader(loader);
            let wire = serde_json::to_value(capabilities).unwrap();
            assert_eq!(
                wire,
                serde_json::json!({
                    "recognized": recognized, "can_classify": true, "auto_install": auto_install,
                })
            );
            let parsed: LoaderCapabilities = serde_json::from_value(wire).unwrap();
            assert_eq!(parsed.auto_install, capabilities.auto_install);
        }
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("modtriage_probe_{}_{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn 导入描述样本() -> ImportedInstanceDescriptor {
        ImportedInstanceDescriptor {
            schema_version: 1,
            complete: true,
            game_version: "1.20.1".into(),
            loader: Loader::Fabric,
            loader_version: "0.16.0".into(),
            source_archive_sha256: "a".repeat(64),
        }
    }

    #[test]
    fn 导入实例描述读取完整类型化版本信息() {
        let root = temp_dir("imported_descriptor_valid");
        let descriptor = 导入描述样本();
        std::fs::write(
            root.join(".mcservertool-instance.json"),
            serde_json::to_vec(&descriptor).unwrap(),
        )
        .unwrap();
        let result = imported_version_info(&root).unwrap().unwrap();
        assert_eq!(result.game_version.as_deref(), Some("1.20.1"));
        assert_eq!(result.loader, Some(Loader::Fabric));
        assert_eq!(result.loader_version.as_deref(), Some("0.16.0"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn 导入实例描述拒绝未知版本与未完成状态() {
        let root = temp_dir("imported_descriptor_invalid");
        let mut descriptor = 导入描述样本();
        descriptor.schema_version = 2;
        std::fs::write(
            root.join(".mcservertool-instance.json"),
            serde_json::to_vec(&descriptor).unwrap(),
        )
        .unwrap();
        assert!(imported_version_info(&root).is_err());
        descriptor.schema_version = 1;
        descriptor.complete = false;
        std::fs::write(
            root.join(".mcservertool-instance.json"),
            serde_json::to_vec(&descriptor).unwrap(),
        )
        .unwrap();
        assert!(imported_version_info(&root).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn 导入实例描述缺失时拒绝失败工作区而不影响普通实例() {
        let root = temp_dir("imported_descriptor_missing");
        let ordinary = root.join("普通实例");
        std::fs::create_dir_all(&ordinary).unwrap();
        assert!(imported_version_info(&ordinary).unwrap().is_none());
        let workspace = root.join("import-workspaces").join("a".repeat(64));
        let instance = workspace.join("instance");
        std::fs::create_dir_all(instance.join("mods")).unwrap();
        assert!(imported_version_info(&instance).is_err());
        let moved = root.join("改名工作区");
        let moved_instance = moved.join("客户端");
        std::fs::create_dir_all(&moved_instance).unwrap();
        std::fs::write(moved.join("progress.json"), br#"{"status":"failed"}"#).unwrap();
        assert!(imported_version_info(&moved_instance).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn 识别中文存档并复制而不覆盖() {
        let root = temp_dir("world_copy");
        let client = root.join("客户端");
        let world = client.join("saves").join("中文存档");
        std::fs::create_dir_all(world.join("region")).unwrap();
        std::fs::write(world.join("level.dat"), b"level").unwrap();
        std::fs::write(world.join("region").join("r.0.0.mca"), b"region").unwrap();
        std::fs::write(world.join("session.lock"), b"lock").unwrap();
        let listing = list_worlds(&client).unwrap();
        assert_eq!(listing.names, ["中文存档"]);
        assert_eq!(listing.warnings, [] as [String; 0]);
        assert!(validate_world(&client, "../中文存档", &|| false, true).is_err());
        assert!(validate_world(&client, "中文存档", &|| true, true).is_err());
        let checked = validate_world(&client, "中文存档", &|| false, true).unwrap();
        let target = root.join("World");
        copy_world(&checked, &target, &|| false).unwrap();
        assert_eq!(std::fs::read(target.join("level.dat")).unwrap(), b"level");
        assert!(!target.join("session.lock").exists());
        assert!(copy_world(&checked, &target, &|| false).is_err());
        assert_eq!(std::fs::read(world.join("session.lock")).unwrap(), b"lock");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn 存档一项不可读不影响其他存档且保留警告() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = tempfile::tempdir().unwrap();
        let good = root.path().join("saves/正常");
        let blocked = root.path().join("saves/占用");
        for world in [&good, &blocked] {
            std::fs::create_dir_all(world).unwrap();
            std::fs::write(world.join("level.dat"), b"world").unwrap();
        }
        let _held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(blocked.join("level.dat"))
            .unwrap();
        let listed = list_worlds(root.path()).unwrap();
        assert_eq!(listed.names, ["正常"]);
        assert_eq!(listed.warnings.len(), 1);
        assert!(listed.warnings[0].contains("占用"));
    }

    #[cfg(unix)]
    #[test]
    fn 存档中的符号链接必须拒绝() {
        let root = temp_dir("world_symlink");
        let client = root.join("客户端");
        let world = client.join("saves").join("存档");
        std::fs::create_dir_all(&world).unwrap();
        std::fs::write(world.join("level.dat"), b"level").unwrap();
        std::os::unix::fs::symlink(root.join("外部"), world.join("链接")).unwrap();
        assert!(validate_world(&client, "存档", &|| false, true).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn 指定名称打包不覆盖原目录和已有压缩包() {
        let root = temp_dir("zip_named");
        let staging = root.join("临时目录");
        let target = root.join("服务端");
        std::fs::create_dir_all(staging.join("mods")).unwrap();
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(staging.join("mods").join("测试.jar"), b"mod").unwrap();
        std::fs::write(target.join("用户文件"), "保留".as_bytes()).unwrap();
        std::fs::write(root.join("服务端.zip"), "旧包".as_bytes()).unwrap();
        let path = pack_zip_named(&staging, &target).unwrap();
        assert_eq!(path, root.join("服务端 (1).zip"));
        assert_eq!(
            std::fs::read(root.join("服务端.zip")).unwrap(),
            "旧包".as_bytes()
        );
        assert_eq!(
            std::fs::read(target.join("用户文件")).unwrap(),
            "保留".as_bytes()
        );
        let mut zip = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
        use std::io::Read;
        let mut data = Vec::new();
        zip.by_name("mods/测试.jar")
            .unwrap()
            .read_to_end(&mut data)
            .unwrap();
        assert_eq!(data, b"mod");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn 打包失败时保留生成目录() {
        let root = temp_dir("zip_failure");
        let staging = root.join("临时目录");
        std::fs::create_dir(&staging).unwrap();
        std::fs::write(staging.join("文件.txt"), b"data").unwrap();
        let invalid_parent = root.join("不是目录");
        std::fs::write(&invalid_parent, b"data").unwrap();
        assert!(pack_zip_named(&staging, &invalid_parent.join("服务端")).is_err());
        assert_eq!(std::fs::read(staging.join("文件.txt")).unwrap(), b"data");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn 清理失败时报告残留路径并保留内容() {
        let root = (0..1000)
            .map(|n| {
                std::env::temp_dir().join(format!(
                    "modtriage_zip_cleanup_{}_{}",
                    std::process::id(),
                    n
                ))
            })
            .find(|path| std::fs::create_dir(path).is_ok())
            .expect("无法创建隔离测试目录");
        let occupied = root.join("保留.zip");
        std::fs::create_dir(&occupied).unwrap();
        std::fs::write(occupied.join("用户文件"), b"keep").unwrap();
        let error = report_zip_failure(&occupied, "打包失败");
        assert!(error.contains("打包失败"));
        assert!(error.contains("未能清理"));
        assert!(error.contains(&occupied.display().to_string()));
        assert_eq!(std::fs::read(occupied.join("用户文件")).unwrap(), b"keep");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn 普通打包写入输出目录且不打包自身() {
        let root = (0..1000)
            .map(|n| {
                std::env::temp_dir().join(format!(
                    "modtriage_zip_inside_{}_{}",
                    std::process::id(),
                    n
                ))
            })
            .find(|path| std::fs::create_dir(path).is_ok())
            .expect("无法创建隔离测试目录");
        let output = root.join("服务端");
        std::fs::create_dir(&output).unwrap();
        std::fs::write(output.join("文件.txt"), b"content").unwrap();
        let zip_path = pack_zip(&output, &|| false, &std::collections::BTreeMap::new()).unwrap();
        assert_eq!(zip_path, output.join("服务端.zip"));
        let archive = zip::ZipArchive::new(std::fs::File::open(&zip_path).unwrap()).unwrap();
        assert_eq!(archive.len(), 1);
        assert_eq!(archive.file_names().next().unwrap().unwrap(), "文件.txt");
        drop(archive);
        assert!(!root.join("服务端.zip").exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn 打包过程中取消保留原文件与已有压缩包() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let root = (0..1000)
            .map(|n| {
                std::env::temp_dir().join(format!(
                    "modtriage_zip_cancel_{}_{}",
                    std::process::id(),
                    n
                ))
            })
            .find(|path| std::fs::create_dir(path).is_ok())
            .expect("无法创建隔离测试目录");
        let source = root.join("生成目录");
        std::fs::create_dir(&source).unwrap();
        let contents = vec![42; 200_000];
        std::fs::write(source.join("文件"), &contents).unwrap();
        let old = root.join("服务端.zip");
        std::fs::write(&old, b"old").unwrap();
        let calls = AtomicUsize::new(0);
        let error = pack_zip_named_cancellable(
            &source,
            &root.join("服务端"),
            &|| calls.fetch_add(1, Ordering::SeqCst) >= 2,
            &std::collections::BTreeMap::new(),
        )
        .unwrap_err();
        assert!(error.contains("取消"), "{error}");
        assert_eq!(std::fs::read(source.join("文件")).unwrap(), contents);
        assert_eq!(std::fs::read(old).unwrap(), b"old");
        assert!(!root.join("服务端 (1).zip").exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn java_生产规则有序且展示样本与推断一致() {
        #[derive(serde::Deserialize)]
        struct DisplayRule {
            from: [u32; 3],
            major: u32,
            range: String,
            samples: Vec<String>,
        }
        #[derive(serde::Deserialize)]
        struct DisplayRules {
            rules: Vec<DisplayRule>,
        }
        let data: DisplayRules =
            serde_json::from_str(include_str!("../../src/lib/java-requirements.rules.json"))
                .unwrap();
        assert!(!data.rules.is_empty(), "生产规则不能为空");
        assert_eq!(data.rules.last().unwrap().from, [1, 0, 0]);
        for pair in data.rules.windows(2) {
            assert!(pair[0].from > pair[1].from, "阈值必须严格降序");
        }
        for rule in data.rules {
            assert!(!rule.range.is_empty(), "中文展示区间不能为空");
            assert!(!rule.samples.is_empty(), "展示样本不能为空");
            let boundary = format!("{}.{}.{}", rule.from[0], rule.from[1], rule.from[2]);
            assert_eq!(required_java_for(&boundary), Some(rule.major), "{boundary}");
            for sample in rule.samples {
                assert_eq!(required_java_for(&sample), Some(rule.major), "{sample}");
            }
        }
    }

    #[test]
    fn java_版本映射与前端共用契约样本() {
        #[derive(serde::Deserialize)]
        struct Case {
            version: String,
            required: Option<u32>,
        }
        let cases: Vec<Case> =
            serde_json::from_str(include_str!("../../src/lib/java-requirements.fixture.json"))
                .unwrap();
        assert!(cases.len() >= 30);
        for case in cases {
            assert_eq!(
                required_java_for(&case.version),
                case.required,
                "版本：{}",
                case.version
            );
        }
    }

    #[test]
    fn java_版本推断_1_20_1_要_17() {
        assert_eq!(required_java_for("1.20.1"), Some(17));
    }

    #[test]
    fn java_版本推断_1_20_6_要_21() {
        assert_eq!(required_java_for("1.20.6"), Some(21));
    }

    #[test]
    fn java_版本推断_1_21_要_21() {
        assert_eq!(required_java_for("1.21.1"), Some(21));
    }

    #[test]
    fn java_版本推断_1_18_要_17() {
        assert_eq!(required_java_for("1.18.2"), Some(17));
    }

    #[test]
    fn java_版本推断_1_16_要_8() {
        assert_eq!(required_java_for("1.16.5"), Some(8));
    }

    #[test]
    fn java_版本推断_1_17_要_16() {
        assert_eq!(required_java_for("1.17.1"), Some(16));
    }

    #[test]
    fn java_版本推断无法解析返回_none() {
        assert_eq!(required_java_for("不知道"), None);
        assert_eq!(required_java_for(""), None);
    }

    #[test]
    fn 非_me_目录被拒绝() {
        let dir = temp_dir("notmc");
        std::fs::write(dir.join("随便.txt"), b"x").unwrap();

        let err = probe(&dir).unwrap_err();
        assert!(err.contains("不是 Minecraft"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 未知结构只有确认后可探测且不伪造版本() {
        let dir = temp_dir("confirmed_unknown");
        std::fs::write(dir.join("说明.txt"), "示例").unwrap();
        assert!(probe(&dir).is_err());
        assert!(probe_with_confirmation(&dir, false).is_err());
        let instance = probe_with_confirmation(&dir, true).unwrap();
        assert_eq!(Path::new(&instance.root), dir);
        assert_eq!(instance.loader, Loader::Unknown);
        assert!(instance.game_version.is_none());
        assert!(!dir.join("mods").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 确认也不能放行不存在的目录或文件() {
        let dir = temp_dir("confirmed_invalid");
        assert!(probe_with_confirmation(&dir.join("missing"), true).is_err());
        let file = dir.join("file");
        std::fs::write(&file, "示例").unwrap();
        assert!(probe_with_confirmation(&file, true).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 不存在的目录返回错误() {
        assert!(probe(Path::new("C:/绝对不存在_abc_xyz")).is_err());
    }

    #[test]
    fn 有_mods_就算合法目录() {
        let dir = temp_dir("withmods");
        std::fs::create_dir_all(dir.join("mods")).unwrap();
        std::fs::write(dir.join("mods").join("a.jar"), b"x").unwrap();

        let inst = probe(&dir).unwrap();
        assert_eq!(inst.mods_count, Some(1));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 统计可复制目录() {
        let dir = temp_dir("dirs");
        std::fs::create_dir_all(dir.join("mods")).unwrap();
        std::fs::create_dir_all(dir.join("config")).unwrap();
        std::fs::write(dir.join("config").join("a.toml"), b"12345").unwrap();
        std::fs::create_dir_all(dir.join("shaderpacks")).unwrap();
        std::fs::write(dir.join("shaderpacks").join("s.zip"), b"x").unwrap();
        std::fs::create_dir_all(dir.join("自定义数据").join("子目录")).unwrap();
        std::fs::write(
            dir.join("自定义数据").join("子目录").join("数据.txt"),
            b"123",
        )
        .unwrap();
        std::fs::create_dir_all(dir.join("worldgen")).unwrap();
        std::fs::write(dir.join("普通文件.txt"), b"x").unwrap();

        let inst = probe(&dir).unwrap();
        let names: Vec<&str> = inst.dirs.iter().map(|d| d.name.as_str()).collect();

        assert_eq!(
            names,
            ["config", "worldgen", "mods", "shaderpacks", "自定义数据"]
        );
        let config = inst.dirs.iter().find(|d| d.name == "config").unwrap();
        assert_eq!(config.file_count, 1);
        assert_eq!(config.bytes, 5);
        assert!(config.recommended);
        for name in ["worldgen", "mods", "shaderpacks", "自定义数据"] {
            assert!(
                !inst
                    .dirs
                    .iter()
                    .find(|d| d.name == name)
                    .unwrap()
                    .recommended
            );
        }
        let custom = inst.dirs.iter().find(|d| d.name == "自定义数据").unwrap();
        assert_eq!((custom.file_count, custom.bytes), (1, 3));
        assert_eq!(Path::new(&custom.path), dir.join("自定义数据"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 模组目录缺失或真实空目录是零且逐项失败不是部分计数() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(
            probe_with_confirmation(root.path(), true)
                .unwrap()
                .mods_count,
            Some(0)
        );
        let mods = root.path().join("mods");
        std::fs::create_dir(&mods).unwrap();
        assert_eq!(probe(root.path()).unwrap().mods_count, Some(0));
        let error = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        let entries = [Ok(mods.join("可见.jar")), Err(error)].into_iter();
        assert_eq!(
            count_mod_paths(entries).unwrap_err().kind(),
            std::io::ErrorKind::PermissionDenied
        );
    }

    #[test]
    fn 从_versions_识别_forge() {
        let dir = temp_dir("forge");
        std::fs::create_dir_all(dir.join("mods")).unwrap();
        std::fs::create_dir_all(dir.join("versions").join("1.20.1-forge-47.2.0")).unwrap();

        let inst = probe(&dir).unwrap();
        assert_eq!(inst.loader, Loader::Forge);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn neoforge_不会被识别成_forge() {
        let dir = temp_dir("neoforge");
        std::fs::create_dir_all(dir.join("mods")).unwrap();
        std::fs::create_dir_all(dir.join("versions").join("1.21.1-neoforge-21.1.0")).unwrap();

        let inst = probe(&dir).unwrap();
        assert_eq!(
            inst.loader,
            Loader::NeoForge,
            "neoforge 含有 forge 子串，必须优先匹配更长的那条"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 提取版本号() {
        assert_eq!(
            extract_version("1.20.1-forge-47.2.0", "forge").as_deref(),
            Some("47.2.0")
        );
        assert_eq!(
            extract_version("1.21.1-neoforge-21.1.0", "neoforge").as_deref(),
            Some("21.1.0")
        );
    }

    #[test]
    fn 目录统计有上限() {
        let dir = temp_dir("manystats");
        for i in 0..50 {
            std::fs::write(dir.join(format!("f{i}.txt")), b"x").unwrap();
        }
        let (count, _) = dir_stats(&dir, 10);
        assert_eq!(count, 10, "到上限应停止，避免卡住界面");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 服务端路径结构正确() {
        let p = server_paths(Path::new("D:/srv"));
        assert!(p.mods.ends_with("mods"));
        assert!(p.eula.ends_with("eula.txt"));
        assert!(p.launch_bat.ends_with("启动服务器.bat"));
    }

    #[test]
    fn 无_mods_时推断加载器返回未知() {
        let dir = temp_dir("nojar");
        assert_eq!(detect_loader_from_jars(&dir), Loader::Unknown);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 造一个只含指定描述符的 jar。
    fn make_jar(dir: &Path, name: &str, entries: &[(&str, &str)]) {
        use zip::write::SimpleFileOptions;
        let file = std::fs::File::create(dir.join(name)).unwrap();
        let mut zw = zip::ZipWriter::new(file);
        for (path, content) in entries {
            zw.start_file(*path, SimpleFileOptions::default()).unwrap();
            std::io::Write::write_all(&mut zw, content.as_bytes()).unwrap();
        }
        zw.finish().unwrap();
    }

    /// NeoForge 独占描述符的优势：就算 Forge 形态的 jar 更多也判 NeoForge。
    ///
    /// 这是真实会踩的坑：NeoForge 1.20.2–1.20.4 也发 `mods.toml`，
    /// 那批 jar 全被判成 Forge；纯计数会让整个实例走错安装器。
    ///
    /// 限定条件见 `decisive_marker`：jar 同时带 `fabric.mod.json` 时
    /// 这条优势失效（多加载器模组），那种情况由
    /// `多加载器模组不会把_fabric_实例判成_neoforge` 覆盖。
    #[test]
    fn neoforge_描述符有一票优势() {
        let dir = temp_dir("neovote");

        // 三个 Forge 形态的 jar（mods.toml），数量上占绝对优势
        for i in 0..3 {
            make_jar(
                &dir,
                &format!("forge_mod_{i}.jar"),
                &[("META-INF/mods.toml", "[[mods]]\nmodId=\"f\"\n")],
            );
        }
        // 只有一个 NeoForge 形态的 jar
        make_jar(
            &dir,
            "neo_mod.jar",
            &[("META-INF/neoforge.mods.toml", "[[mods]]\nmodId=\"n\"\n")],
        );

        assert_eq!(
            detect_loader_from_jars(&dir),
            Loader::NeoForge,
            "只要出现 neoforge.mods.toml，整个实例就是 NeoForge，不能被数量投票压过"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn quilt_描述符也有一票优势() {
        let dir = temp_dir("quiltvote");
        for i in 0..3 {
            make_jar(
                &dir,
                &format!("fabric_mod_{i}.jar"),
                &[("fabric.mod.json", "{\"id\":\"f\"}")],
            );
        }
        make_jar(
            &dir,
            "quilt_mod.jar",
            &[("quilt.mod.json", "{\"quilt_loader\":{\"id\":\"q\"}}")],
        );

        assert_eq!(
            detect_loader_from_jars(&dir),
            Loader::Quilt,
            "quilt.mod.json 只可能来自 Quilt，应当有一票优势"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 没有决定性证据时仍按计数投票() {
        let dir = temp_dir("countvote");
        for i in 0..3 {
            make_jar(
                &dir,
                &format!("fabric_{i}.jar"),
                &[("fabric.mod.json", "{\"id\":\"f\"}")],
            );
        }
        make_jar(
            &dir,
            "forge.jar",
            &[("META-INF/mods.toml", "[[mods]]\nmodId=\"x\"\n")],
        );

        assert_eq!(detect_loader_from_jars(&dir), Loader::Fabric);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 同分时更特异的加载器优先() {
        // 数量完全相同：NeoForge 应当胜过 Forge
        let dir = temp_dir("tiebreak");
        make_jar(
            &dir,
            "forge.jar",
            &[("META-INF/mods.toml", "[[mods]]\nmodId=\"x\"\n")],
        );
        make_jar(
            &dir,
            "neo.jar",
            &[("META-INF/neoforge.mods.toml", "[[mods]]\nmodId=\"n\"\n")],
        );

        // 这里 neo.jar 本身就带决定性描述符，所以走的是分支一；
        // 断言它不等于 Forge 即可（不依赖具体实现走哪条路）。
        assert_ne!(detect_loader_from_jars(&dir), Loader::Forge);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /* ── 版本清单识别 ── */

    /// 多加载器模组同时带 `fabric.mod.json` 与 `neoforge.mods.toml`，
    /// 不能据此把整个 Fabric 实例判成 NeoForge。
    ///
    /// 实测证据：`lambdynamiclights-4.8.7+1.21.10.jar` 与
    /// `puzzle-fabric-2.3.0+1.21.10.jar` 都是这种结构，而它们所在的
    /// `versions\抛起来` 是纯 Fabric 实例（PCL 记着 `VersionFabric: 0.19.3`）。
    #[test]
    fn 多加载器模组不会把_fabric_实例判成_neoforge() {
        let dir = temp_dir("multiloader");
        for i in 0..3 {
            make_jar(
                &dir,
                &format!("fabric_only_{i}.jar"),
                &[("fabric.mod.json", "{\"id\":\"f\"}")],
            );
        }
        // 一个同时支持两边的模组
        make_jar(
            &dir,
            "lambdynamiclights.jar",
            &[
                ("fabric.mod.json", "{\"id\":\"lambdynlights\"}"),
                (
                    "META-INF/neoforge.mods.toml",
                    "[[mods]]\nmodId=\"lambdynlights\"\n",
                ),
            ],
        );

        assert_eq!(
            detect_loader_from_jars(&dir),
            Loader::Fabric,
            "同时含 fabric.mod.json 时，neoforge.mods.toml 不能一票定 NeoForge"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `ForgeConfigAPIPort-...-Fabric.jar` 是模组，不是 Forge 加载器。
    ///
    /// 这是用户实例里真实触发过的误判：界面上显示 Forge，
    /// 实际是 Fabric。判错的后果是下错安装器，装出来的服务端开不了。
    #[test]
    fn 名字里带_forge_的模组不算加载器() {
        assert_eq!(
            loader_jar_in_mods("forgeconfigapiport-v21.10.1+mc1.21.10-fabric.jar"),
            None,
            "ForgeConfigAPIPort 是模组，切词后没有独占的 forge 段"
        );
        assert_eq!(
            loader_jar_in_mods("forge-1.20.1-47.2.0.jar"),
            Some(Loader::Forge)
        );
        assert_eq!(
            loader_jar_in_mods("neoforge-21.1.72.jar"),
            Some(Loader::NeoForge),
            "neoforge 必须先于 forge 判定"
        );
        assert_eq!(loader_jar_in_mods("sodium-fabric-0.7.3.jar"), None);
    }

    /// PCL2 的版本清单里 `id` 是实例名，不是版本号。
    ///
    /// 实测 `versions\抛起来\抛起来.json`：`id` 是 `抛起来`、
    /// `clientVersion` 才是 `1.21.10`。用 `id` 拼下载地址必然 404。
    #[test]
    fn 实例名不会被当成游戏版本() {
        assert!(!looks_like_version_number("抛起来"));
        assert!(!looks_like_version_number("latest-release"));
        assert!(!looks_like_version_number(""));
        assert!(looks_like_version_number("1.20.1"));
        assert!(looks_like_version_number("26.2"));

        let v: serde_json::Value = serde_json::from_str(
            r#"{"id":"抛起来","clientVersion":"1.21.10","mainClass":"net.fabricmc.loader.impl.launch.knot.KnotClient"}"#,
        )
        .unwrap();
        let info = parse_version_json(&v);
        assert_eq!(info.game_version.as_deref(), Some("1.21.10"));
    }

    /// 加载器从 `libraries` 读，不从文件名猜。
    #[test]
    fn 从_libraries_读出_fabric_及其版本() {
        let v: serde_json::Value = serde_json::from_str(
            r#"{"libraries":[
                {"name":"net.fabricmc:sponge-mixin:0.17.3+mixin.0.8.7"},
                {"name":"net.fabricmc:intermediary:1.21.10"},
                {"name":"net.fabricmc:fabric-loader:0.19.3"}
            ]}"#,
        )
        .unwrap();
        let (loader, ver) = loader_from_libraries(&v);
        assert_eq!(loader, Some(Loader::Fabric));
        assert_eq!(ver.as_deref(), Some("0.19.3"));
    }

    /// Forge 的坐标版本是 `1.20.1-47.4.12`，游戏版本在前。
    #[test]
    fn forge_版本号从坐标里剥出来() {
        let v: serde_json::Value = serde_json::from_str(
            r#"{"libraries":[{"name":"net.minecraftforge:fmlloader:1.20.1-47.4.12"}]}"#,
        )
        .unwrap();
        let (loader, ver) = loader_from_libraries(&v);
        assert_eq!(loader, Some(Loader::Forge));
        assert_eq!(
            ver.as_deref(),
            Some("47.4.12"),
            "不能把 1.20.1 当成 Forge 版本"
        );
    }

    /// NeoForge 的 FML 坐标只用来判定「是 NeoForge」，版本号不采信。
    #[test]
    fn neoforge_靠_fml_坐标识别_版本留空() {
        let v: serde_json::Value = serde_json::from_str(
            r#"{"libraries":[
                {"name":"net.neoforged.fancymodloader:loader:4.0.43"},
                {"name":"net.neoforged:bus:8.0.5"}
            ]}"#,
        )
        .unwrap();
        let (loader, ver) = loader_from_libraries(&v);
        assert_eq!(loader, Some(Loader::NeoForge));
        assert_eq!(
            ver, None,
            "FML 的 4.0.43 不是 NeoForge 版本，不能拿去装服务端"
        );
    }

    /* ── PCL 配置兜底 ── */

    #[test]
    fn 解析_pcl_配置里的版本与加载器() {
        let text = "State: 9\n\
                    VersionFabric: 0.19.3\n\
                    VersionLegacyFabric: ''\n\
                    VersionQuilt: ''\n\
                    VersionForge: ''\n\
                    VersionNeoForge: ''\n\
                    VersionVanillaName: 1.21.10\n";
        let info = parse_pcl_config_text(text);
        assert_eq!(info.game_version.as_deref(), Some("1.21.10"));
        assert_eq!(info.loader, Some(Loader::Fabric));
        assert_eq!(info.loader_version.as_deref(), Some("0.19.3"));
    }

    #[test]
    fn pcl_空值不被当成版本号() {
        let text = "VersionFabric: ''\nVersionForge: ''\nVersionVanillaName: 1.20.1\n";
        let info = parse_pcl_config_text(text);
        assert_eq!(info.loader, None, "两个空引号不算加载器");
        assert_eq!(info.game_version.as_deref(), Some("1.20.1"));
    }

    #[test]
    fn pcl_配置里的_neoforge_优先于_forge() {
        let text = "VersionForge: ''\nVersionNeoForge: 21.1.241\nVersionVanillaName: 1.21.1\n";
        let info = parse_pcl_config_text(text);
        assert_eq!(info.loader, Some(Loader::NeoForge));
        assert_eq!(info.loader_version.as_deref(), Some("21.1.241"));
    }

    #[test]
    fn pcl_实际读取量不超过清单上限加一字节() {
        let mut reader = std::io::repeat(b' ');
        let (bytes, too_long) = read_manifest_up_to(&mut reader).unwrap();
        assert!(too_long);
        assert_eq!(bytes.len() as u64, MAX_MANIFEST_BYTES + 1);

        let (bytes, too_long) = read_manifest_up_to(reader.take(MAX_MANIFEST_BYTES)).unwrap();
        assert!(!too_long);
        assert_eq!(bytes.len() as u64, MAX_MANIFEST_BYTES);
    }

    #[test]
    fn pcl_过大有提示但保留有效版本清单和中文配置兼容() {
        let dir = temp_dir("pcl_bounded");
        let pcl = dir.join("PCL/config.v1.yml");
        std::fs::create_dir_all(pcl.parent().unwrap()).unwrap();
        std::fs::create_dir_all(dir.join("mods")).unwrap();
        assert_eq!(probe(&dir).unwrap().warnings, Vec::<String>::new());
        std::fs::write(
            &pcl,
            "实例名称: 中文整合包\nVersionVanillaName: 1.21.1\nVersionFabric: 0.16.0\n",
        )
        .unwrap();
        assert_eq!(probe(&dir).unwrap().loader, Loader::Fabric);
        std::fs::write(
            dir.join("minecraftinstance.json"),
            r#"{"clientVersion":"1.20.1","libraries":[{"name":"net.minecraftforge:forge:1.20.1-47.2.0"}]}"#,
        ).unwrap();
        std::fs::File::create(&pcl)
            .unwrap()
            .set_len(MAX_MANIFEST_BYTES + 1)
            .unwrap();
        let instance = probe(&dir).unwrap();
        assert_eq!(instance.warnings.len(), 1);
        assert!(instance.warnings[0].contains("4 MiB"));
        assert_eq!(instance.loader, Loader::Forge);
        assert_eq!(instance.game_version.as_deref(), Some("1.20.1"));
        assert_eq!(instance.loader_version.as_deref(), Some("47.2.0"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /* ── 端到端：一个 PCL 形态的实例目录 ── */

    #[test]
    fn 从实例同名_json_读出游戏版本与加载器() {
        let dir = temp_dir("pclinstance");
        std::fs::create_dir_all(dir.join("mods")).unwrap();
        std::fs::write(dir.join("mods").join("a.jar"), b"x").unwrap();
        let name = dir.file_name().unwrap().to_string_lossy().to_string();
        std::fs::write(
            dir.join(format!("{name}.json")),
            r#"{"id":"某整合包","clientVersion":"1.21.10",
                 "mainClass":"net.fabricmc.loader.impl.launch.knot.KnotClient",
                 "libraries":[{"name":"net.fabricmc:fabric-loader:0.19.3"}]}"#
                .as_bytes(),
        )
        .unwrap();

        let inst = probe(&dir).unwrap();
        assert_eq!(inst.game_version.as_deref(), Some("1.21.10"));
        assert_eq!(inst.loader, Loader::Fabric);
        assert_eq!(inst.loader_version.as_deref(), Some("0.19.3"));
        assert_eq!(inst.required_java, Some(21));

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 只剩 `PCL/config.v1.yml` 的空壳实例也要能报出版本。
    ///
    /// 实测 21 个真实实例里有 4 个是这种（下载中断留下的），
    /// 版本 json 和 jar 都没下完，只有 PCL 自己的记录还在。
    #[test]
    fn 空壳实例靠_pcl_配置报出版本() {
        let dir = temp_dir("shellinstance");
        std::fs::create_dir_all(dir.join("mods")).unwrap();
        std::fs::create_dir_all(dir.join("PCL")).unwrap();
        std::fs::write(
            dir.join("PCL").join("config.v1.yml"),
            "VersionFabric: 0.18.6\nVersionForge: ''\nVersionNeoForge: ''\nVersionVanillaName: 1.21.5\n",
        )
        .unwrap();

        let inst = probe(&dir).unwrap();
        assert_eq!(inst.game_version.as_deref(), Some("1.21.5"));
        assert_eq!(inst.loader, Loader::Fabric);
        assert_eq!(inst.loader_version.as_deref(), Some("0.18.6"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 版本清单优先于 PCL 配置：两份都在时以清单为准。
    #[test]
    fn 版本清单压过_pcl_配置() {
        let dir = temp_dir("bothsources");
        std::fs::create_dir_all(dir.join("mods")).unwrap();
        std::fs::create_dir_all(dir.join("PCL")).unwrap();
        std::fs::write(
            dir.join("PCL").join("config.v1.yml"),
            "VersionFabric: 0.15.11\nVersionVanillaName: 1.20.4\n",
        )
        .unwrap();
        let name = dir.file_name().unwrap().to_string_lossy().to_string();
        std::fs::write(
            dir.join(format!("{name}.json")),
            br#"{"clientVersion":"1.21.10","libraries":[{"name":"net.fabricmc:fabric-loader:0.19.3"}]}"#,
        )
        .unwrap();

        let inst = probe(&dir).unwrap();
        assert_eq!(inst.game_version.as_deref(), Some("1.21.10"));
        assert_eq!(inst.loader_version.as_deref(), Some("0.19.3"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// ⚠ 空壳实例不能被「不像 Minecraft 目录」那道检查拒掉。
    ///
    /// 实测 21 个真实实例里有 4 个是这种：下载中断，只剩
    /// `PCL/config.v1.yml`，`mods` 目录都没建。如果「像不像 MC 目录」
    /// 只认 mods / versions / options.txt，这 4 个会被直接打回，
    /// 而 PCL 配置里的版本信息其实是齐全的。
    #[test]
    fn 只有_pcl_配置的空壳也算合法实例() {
        let dir = temp_dir("onlypcl");
        std::fs::create_dir_all(dir.join("PCL")).unwrap();
        std::fs::write(
            dir.join("PCL").join("config.v1.yml"),
            "VersionFabric: 0.19.3\nVersionVanillaName: 1.20.1\n",
        )
        .unwrap();

        let inst = probe(&dir).expect("只有 PCL 配置也应当被当成实例");
        assert_eq!(inst.game_version.as_deref(), Some("1.20.1"));
        assert_eq!(inst.loader, Loader::Fabric);
        assert_eq!(inst.loader_version.as_deref(), Some("0.19.3"));
        assert_eq!(inst.mods_count, Some(0));

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 失败提示要指出查过哪些位置，且不能要求用户去补 CurseForge 的文件。
    #[test]
    fn 缺少版本时的提示指向真实路径() {
        let dir = temp_dir("hint");
        let hint = manifest_search_hint(&dir);
        assert!(hint.contains("minecraftinstance.json"));
        assert!(hint.contains("PCL/config.v1.yml"));
        assert!(hint.contains("没有"), "要写出每个位置查到的结果");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /* ── 启动器根目录拦截 ── */

    /// 选到 `.minecraft` 这一层时要指路，而不是报「未识别出游戏版本」。
    #[test]
    fn 选到启动器根目录时指出实例在哪() {
        let dir = temp_dir("launcherroot");
        std::fs::create_dir_all(dir.join("versions").join("某整合包")).unwrap();
        std::fs::create_dir_all(dir.join("libraries")).unwrap();
        std::fs::write(dir.join("PCL.ini"), b"Version:\xe6\x9f\x90").unwrap();

        let hint = launcher_root_hint(&dir).expect("应当识别成启动器根目录");
        assert!(hint.contains("某整合包"), "要列出下面的实例名");
        assert!(hint.contains("versions"), "要给出可照抄的路径");

        // 走完整 probe 时也应当是这个错误，而不是「没有识别出游戏版本」
        let err = probe(&dir).unwrap_err();
        assert!(err.contains("启动器根目录"));
        assert!(probe_with_confirmation(&dir, false).is_err());
        let explicitly_chosen = probe_with_confirmation(&dir, true).unwrap();
        assert_eq!(Path::new(&explicitly_chosen.root), dir);

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// ⚠ 还没装模组的实例同样没有 `mods` 目录，不能被误判成启动器根目录。
    ///
    /// 这是判据最容易写错的地方：只看「没有 mods」会把用户真正想选的
    /// 目录拒掉，而那个目录本身完全正常。
    #[test]
    fn 没有_mods_的实例不算启动器根目录() {
        let dir = temp_dir("nomodsinstance");
        std::fs::create_dir_all(dir.join("versions").join("别的实例")).unwrap();
        let name = dir.file_name().unwrap().to_string_lossy().to_string();
        std::fs::write(
            dir.join(format!("{name}.json")),
            r#"{"clientVersion":"1.21.10","libraries":[{"name":"net.fabricmc:fabric-loader:0.19.3"}]}"#
                .as_bytes(),
        )
        .unwrap();

        assert_eq!(
            launcher_root_hint(&dir),
            None,
            "这一层自己的版本清单一存在，它就是实例目录"
        );

        let inst = probe(&dir).unwrap();
        assert_eq!(inst.game_version.as_deref(), Some("1.21.10"));
        assert_eq!(inst.loader, Loader::Fabric);

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 没有任何启动器级标记时也不拦：宁可放行让人工判断，也不要误拒。
    #[test]
    fn 缺少启动器标记时不拦() {
        let dir = temp_dir("noversionsmarker");
        std::fs::create_dir_all(dir.join("versions").join("x")).unwrap();
        assert_eq!(launcher_root_hint(&dir), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
