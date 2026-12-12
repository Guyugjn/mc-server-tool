//! 从 jar 里读出模组元数据。
//!
//! 结构上分成两层：
//! - [`JarReader`]：只管从 zip 里取字节，不理解任何格式
//! - [`Probe`]：每个实现认识一种元数据格式，各自判断「这个 jar 是不是我的」
//!
//! 这样加一种新加载器只要写一个 `Probe` 并注册，不用动已有代码。

mod jarjar;
mod limited;
pub mod probes;
pub mod sanitize;

pub use limited::{PreparedReader, open_limited_archive};

use std::cmp::Reverse;
use std::io::{Read, Seek};
use std::path::Path;

use serde::{Deserialize, Serialize};
use triage_core::Loader;

pub use probes::default_probes;
use probes::forge::{FORGE_ENTRY_PATH, NEOFORGE_ENTRY_PATH, valid_mod_id};

/// 读取 jar 时可能出的问题。
#[derive(Debug, thiserror::Error)]
pub enum ArchiveError {
    #[error("文件无法打开：{0}")]
    Io(#[from] std::io::Error),

    #[error("不是有效的 zip 包：{0}")]
    Zip(#[from] zip::result::ZipError),

    #[error("归档{resource}超过上限：{actual} / {limit}")]
    Limit {
        resource: &'static str,
        actual: u64,
        limit: u64,
    },

    #[error("元数据文件 {name} 读取失败：{source}")]
    EntryRead {
        name: String,
        #[source]
        source: std::io::Error,
    },
}

/// 从 jar 中解析出来的、与判定相关的原始元数据。
///
/// 刻意保留原始字段值（如 `environment` 原文、`dependency_sides` 原文），
/// 不做提前归一化——用户在界面上需要看到「元数据里到底写了什么」，
/// 这是判断程序有没有判错的前提。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawMetadata {
    pub loader: Loader,
    /// 命中的元数据文件名
    pub origin: Option<String>,

    pub mod_id: String,
    pub display_name: String,
    pub description: String,
    pub version: String,

    /// 环境声明原文
    pub environment: Option<String>,
    pub entrypoints: Vec<String>,
    /// 依赖块里出现过的**全部** side 值，去重后的原文。
    ///
    /// 只用于展示与排查，**不参与判定**：它描述被依赖方所需侧别，
    /// 即使依赖的是平台，也不代表本模组自身的侧别。
    pub dependency_sides: Vec<String>,
    /// 只来自「平台依赖」的 side 值。
    ///
    /// 平台依赖指 `modId` 属于 `forge` / `neoforge` / `minecraft` 的那几条。
    /// 这是本项目最要紧的一条语义：`[[dependencies.X]] side=` 描述的是
    /// **被依赖方**需要在哪一侧，不是**声明它的这个模组**属于哪一侧。
    /// 一个服务端必需的模组完全可以顺带声明一个 `side = "CLIENT"` 的
    /// 客户端可选依赖；把那个 CLIENT 当成它自己的属性，就会把一个
    /// 服务端必需的模组判成「仅客户端」——正是本项目最怕的漏装。
    pub platform_sides: Vec<String>,
    /// 依赖、侧别、版本要求和负向声明的原始结构。
    #[serde(default)]
    pub dependency_details: Vec<triage_core::dependency::DependencyDetail>,
    /// 同一归档内明确声明的其他模组 ID 和版本。
    #[serde(default)]
    pub bundled_mods: Vec<triage_core::dependency::BundledMod>,
    /// 本模组对外提供的别名。Fabric 生态里 `fabric-api` 会声明
    /// `provides: ["fabric"]`，别的模组写 `depends: {"fabric": "*"}`，
    /// 只比 ID 会把 Fabric API 剔出服务端，包能装、起不来。
    pub provides: Vec<String>,
    /// jar 内任意路径的嵌套 JAR 数量，不代表这些内包已解析或需要独立安装。
    pub nested_jars: usize,
    /// 布尔标记字段名，如 `clientSideOnly`
    pub flags: Vec<String>,
    /// Forge/NeoForge 的 `[[mods]] displayTest` 原文，如 `IGNORE_SERVER_VERSION`。
    ///
    /// 这个字段表达的是「客户端与服务端版本不同时，连接校验怎么处理」。
    /// `IGNORE_SERVER_VERSION` 被社区广泛用于纯客户端模组——它等于作者
    /// 明确声明「服务端装不装都行」。覆盖率不高（实测 20 个样本只有 1 个），
    /// 所以只作辅助信号，不能单独定死结论。
    pub display_test: Option<String>,
}

/// 平台自身的模组 ID，用于依赖过滤与原始侧别展示。
const PLATFORM_MOD_IDS: [&str; 3] = ["forge", "neoforge", "minecraft"];

/// 判断一个依赖 ID 是不是平台自身。
pub fn is_platform_mod(mod_id: &str) -> bool {
    let folded = triage_core::text::fold(mod_id);
    PLATFORM_MOD_IDS.iter().any(|p| *p == folded)
}

impl RawMetadata {
    /// 只用文件名做降级推断。
    ///
    /// 元数据完全读不出来时走这条路。精度很低，所以加载器标记为
    /// `Unknown`，后续必然要联网核对。
    pub fn from_filename_only(file_name: &str) -> Self {
        let display = triage_core::text::name_from_filename(file_name);
        let lower = file_name.to_lowercase();

        // 文件名里偶尔带加载器标识，这个信号弱但免费
        let loader = if lower.contains("neoforge") {
            Loader::NeoForge
        } else if lower.contains("fabric") {
            Loader::Fabric
        } else if lower.contains("quilt") {
            Loader::Quilt
        } else if lower.contains("forge") {
            Loader::Forge
        } else {
            Loader::Unknown
        };

        Self {
            loader,
            origin: None,
            mod_id: String::new(),
            display_name: display,
            description: String::new(),
            version: String::new(),
            environment: None,
            entrypoints: Vec::new(),
            dependency_sides: Vec::new(),
            platform_sides: Vec::new(),
            dependency_details: Vec::new(),
            bundled_mods: Vec::new(),
            provides: Vec::new(),
            nested_jars: 0,
            flags: Vec::new(),
            display_test: None,
        }
    }

    /// 用于查询的候选词，按可信度排序。
    pub fn query_candidates(&self, file_name: &str) -> Vec<String> {
        triage_core::text::query_candidates(&self.display_name, &self.mod_id, file_name, &[])
    }

    /// 转成本地判定需要的输入。
    pub fn to_local_input(&self) -> triage_core::LocalInput {
        triage_core::LocalInput {
            loader: self.loader,
            flags: self.flags.clone(),
            // 所有依赖的 side 都描述被依赖方，只记录展示，不裁决自身。
            dependency_sides: Vec::new(),
            environment: match self.environment.as_deref() {
                Some("dedicated_server") if self.loader == Loader::Quilt => Some("server".into()),
                _ => self.environment.clone(),
            },
            entrypoints: self.entrypoints.clone(),
            display_test: self.display_test.clone(),
        }
    }
}

/// 一种元数据格式的探测器。
pub trait Probe: Send + Sync {
    /// 探测器名，出现在日志与证据里
    fn name(&self) -> &'static str;

    /// 这个探测器负责的元数据文件名（在 zip 内的路径）
    fn entry_path(&self) -> &'static str;

    /// 解析文件内容。返回 `None` 表示格式不匹配或内容不可用，
    /// 由下一个探测器接手。
    fn parse(&self, raw: &str) -> Option<RawMetadata>;
}

/// 解析结果 + 过程中遇到的问题。
pub struct ParsedJar {
    pub metadata: RawMetadata,
    /// 探测过程中遇到的问题；非空但仍有元数据时，说明是「部分可用」
    pub warnings: Vec<String>,
}

/// 单个元数据文件解压后的字节上限。
///
/// 正常元数据都远小于这个数（`fabric.mod.json` 一般几 KB，最啰嗦的
/// `mods.toml` 也就几十 KB）。设上限防的是 deflate 的解压炸弹：
/// 压缩比可以做到 1000:1，50 KB 的条目能解出 50 MB。
///
/// 这一条在本项目里格外重要：release profile 是 `panic = "abort"`，
/// 分配失败会直接 abort——用户看到的是程序凭空消失，没有任何提示。
const MAX_ENTRY_BYTES: u64 = 4 * 1024 * 1024;

/// 单个归档的压缩体积上限。
pub const MAX_ARCHIVE_BYTES: u64 = 512 * 1024 * 1024;
/// 单个归档最多包含的条目数。
pub const MAX_ARCHIVE_ENTRIES: u64 = 32 * 1024;
const MAX_DIRECTORY_BYTES: u64 = 16 * 1024 * 1024;

/// 兼容校验入口；生产消费应直接使用 [`open_limited_archive`]，
/// 不要在检查后重新让另一个解析器选择未经固定的目录。
/// ZIP64 仍明确拒绝；名称和目录对象均在资源预检后才分配。
pub fn check_archive_limits<R: Read + Seek>(reader: &mut R) -> Result<(), ArchiveError> {
    let result = open_limited_archive(&mut *reader).map(drop);
    reader.rewind()?;
    result
}

fn check_limit(resource: &'static str, actual: u64, limit: u64) -> Result<(), ArchiveError> {
    if actual > limit {
        return Err(ArchiveError::Limit {
            resource,
            actual,
            limit,
        });
    }
    Ok(())
}

/// 从 zip 里读一个条目，带解压上限与非 UTF-8 降级。
///
/// 两件事必须一起做：
///
/// 1. **限长**。先看 central directory 里声明的 `size()`，再用 `take()`
///    兜住——`size()` 来自文件头，是可以被伪造的。
/// 2. **不因编码失败整份丢弃**。保留可解析的字段并报告解码异常。
fn read_entry_text<R: Read>(
    entry: &mut zip::read::ZipFile<'_, R>,
) -> Result<(String, bool), EntryError> {
    let declared = entry.size();
    if declared > MAX_ENTRY_BYTES {
        return Err(EntryError::TooLarge(declared));
    }

    let mut bytes = Vec::with_capacity(declared.min(MAX_ENTRY_BYTES) as usize);
    entry
        .by_ref()
        .take(MAX_ENTRY_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(EntryError::Io)?;

    if bytes.len() as u64 > MAX_ENTRY_BYTES {
        return Err(EntryError::TooLarge(bytes.len() as u64));
    }

    Ok(match String::from_utf8(bytes) {
        Ok(text) => (text, false),
        Err(error) => (String::from_utf8_lossy(error.as_bytes()).into_owned(), true),
    })
}

/// 读取元数据条目时可能出的问题。
enum EntryError {
    Io(std::io::Error),
    TooLarge(u64),
}

struct MetadataCandidate {
    score: u32,
    probe_index: usize,
    metadata: RawMetadata,
    actual_name: String,
}

impl MetadataCandidate {
    fn rank(&self) -> (u32, Reverse<usize>) {
        (self.score, Reverse(self.probe_index))
    }
}

/// 打开一个 jar 并读取元数据。
///
/// ## 为什么不是「第一个解析成功就返回」
///
/// 四个探测器对**空壳内容**都会返回 `Some`：一个只有 `license = "MIT"`
/// 的 `META-INF/mods.toml`、一个空对象 `{}` 的 `fabric.mod.json`，都能
/// 被解析成一个「什么都没有」的 `RawMetadata`。如果循环在第一个成功处
/// 就 `return`，那个残桩会**完整遮蔽**同 jar 里内容齐全的另一份元数据：
///
/// - `mod_id` 为空 → 用户对该模组的改判彻底失效（`scanner` 见空 ID 就跳过）
/// - `loader` 判错 → `builder` 的底座投票被污染
/// - 查询词退化成文件名 → 远程查不中 → 落进「待确认」
/// - `descriptor_read = true` → 把「读到一个空壳」伪装成「读到了但没声明」，
///   连 `warnings` 都是空的，排查时没有任何线索
///
/// 所以现在：**收集全部成功的结果，按信息量择优**。信息量用
/// [`metadata_score`] 打分（有 ID 比没 ID 强，有展示名再加分）。
/// 如果领先结果来自现代 Forge 系的两份描述符之一，优先采用身份有效的
/// NeoForge 主模组；其身份无效时仍可回退到身份有效的 Forge。其他格式的
/// 比较不受此规则影响。
pub fn read_jar(path: &Path, probes: &[Box<dyn Probe>]) -> Result<ParsedJar, ArchiveError> {
    read_jar_from(std::fs::File::open(path)?, path, probes)
}

/// 从已打开的归档读取元数据。路径只提供文件名，不会再次打开文件。
pub fn read_jar_from(
    reader: impl Read + Seek,
    path: &Path,
    probes: &[Box<dyn Probe>],
) -> Result<ParsedJar, ArchiveError> {
    let mut archive = open_limited_archive(reader)?;

    let mut warnings = Vec::new();
    let mut neoforge: Option<MetadataCandidate> = None;
    let mut forge = None;
    let mut other = None;

    for (probe_index, probe) in probes.iter().enumerate() {
        // zip 里的路径可能带前缀（有些打包工具会把内容套一层目录），
        // 所以按后缀匹配而不是精确相等
        let Some(actual_name) = find_entry(&mut archive, probe.entry_path()) else {
            continue;
        };

        let (text, lossy) = match archive.by_name(&actual_name) {
            Ok(mut entry) => match read_entry_text(&mut entry) {
                Ok(t) => t,
                Err(EntryError::TooLarge(n)) => {
                    warnings.push(format!(
                        "{} 解压后超过 {MAX_ENTRY_BYTES} 字节上限（{n} 字节），已跳过",
                        probe.entry_path()
                    ));
                    continue;
                }
                Err(EntryError::Io(e)) => {
                    warnings.push(format!("{} 读取失败：{e}", probe.entry_path()));
                    continue;
                }
            },
            Err(e) => {
                warnings.push(format!("{} 打开失败：{e}", probe.entry_path()));
                continue;
            }
        };

        if lossy {
            warnings.push(format!(
                "{} 不是有效的 UTF-8，部分文本无法解码",
                probe.entry_path()
            ));
        }
        let buf = sanitize::strip_bom(&text);
        let Some(mut meta) = probe.parse(buf) else {
            warnings.push(format!("{} 存在但内容无法解析", probe.entry_path()));
            continue;
        };

        let invalid_name = triage_core::text::has_damaged_text(&meta.display_name);
        let invalid_description = triage_core::text::has_damaged_text(&meta.description);
        if invalid_name || invalid_description {
            warnings.push(format!(
                "{} 的名称或描述包含损坏字符，已使用可读信息",
                probe.entry_path()
            ));
            if invalid_name {
                meta.display_name = if !meta.mod_id.is_empty()
                    && !triage_core::text::has_damaged_text(&meta.mod_id)
                {
                    meta.mod_id.clone()
                } else {
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or_default()
                        .into()
                };
            }
            if invalid_description {
                meta.description.clear();
            }
        }

        let score = metadata_score(&meta);
        if score == 0 {
            // 空壳：解析出来了，但一个标识字段都没有。记一条警告后继续找，
            // 不能让它在「择优」里胜出。
            warnings.push(format!(
                "{} 解析成功但没有任何标识字段（残桩元数据），已跳过",
                probe.entry_path()
            ));
            continue;
        }

        let candidate = MetadataCandidate {
            score,
            probe_index,
            metadata: meta,
            actual_name,
        };
        let best = match (probe.entry_path(), candidate.metadata.loader) {
            (NEOFORGE_ENTRY_PATH, Loader::NeoForge) => &mut neoforge,
            (FORGE_ENTRY_PATH, Loader::Forge) => &mut forge,
            _ => &mut other,
        };
        if best
            .as_ref()
            .is_none_or(|current| candidate.rank() > current.rank())
        {
            *best = Some(candidate);
        }
    }

    // 先维持跨格式的原始评分，再消解两份现代 Forge 系描述符的优先级。
    let forge_family_rank = neoforge
        .iter()
        .chain(forge.iter())
        .map(MetadataCandidate::rank)
        .max();
    let other_rank = other.as_ref().map(MetadataCandidate::rank);
    let best = if forge_family_rank > other_rank {
        pick_forge_descriptor(neoforge, forge)
    } else {
        other
    };
    if let Some(MetadataCandidate {
        metadata: mut meta,
        actual_name,
        ..
    }) = best
    {
        // 探测器不负责填 origin，由这里统一补上实际命中的路径
        meta.origin = Some(actual_name);
        // 嵌套模组只数不展开：它们随宿主 jar 一起走，不需要单独判定，
        // 但「这个 jar 里还包着 3 个模组」是用户该知道的事实。
        meta.nested_jars = count_nested_jars(&archive);
        return Ok(ParsedJar {
            metadata: meta,
            warnings,
        });
    }

    // 全军覆没：降级到文件名
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_string();
    let mut meta = RawMetadata::from_filename_only(&file_name);
    meta.nested_jars = count_nested_jars(&archive);
    // 外层描述符存在但损坏或为空壳时，不能由内层身份替它背书。
    if warnings.is_empty() && meta.nested_jars != 0 {
        match jarjar::providers(&mut archive, probes) {
            Ok(Some((origin, providers))) => {
                meta.origin = Some(origin);
                meta.bundled_mods = providers;
                meta.flags.push("multipleMods".into());
                return Ok(ParsedJar {
                    metadata: meta,
                    warnings,
                });
            }
            Ok(None) => {}
            Err(reason) => warnings.push(format!("JarJar 提供者未采信：{reason}")),
        }
    }
    warnings.push("未找到可用的元数据文件，改用文件名推断".into());
    Ok(ParsedJar {
        metadata: meta,
        warnings,
    })
}

fn pick_forge_descriptor(
    neoforge: Option<MetadataCandidate>,
    forge: Option<MetadataCandidate>,
) -> Option<MetadataCandidate> {
    match (neoforge, forge) {
        (Some(neo), Some(forge)) => {
            // 优先级只依据主 ID；名称、描述等字段仍可按原规则降级恢复。
            if valid_mod_id(&neo.metadata.mod_id)
                || (!valid_mod_id(&forge.metadata.mod_id) && neo.rank() > forge.rank())
            {
                Some(neo)
            } else {
                Some(forge)
            }
        }
        (neo, forge) => neo.or(forge),
    }
}

/// 给一份元数据打「信息量」分，用于在多个探测器的结果里择优。
///
/// 0 分表示**空壳**：解析成功但一个标识字段都没有。这类结果不能胜出，
/// 否则会遮蔽同 jar 里内容齐全的另一份元数据（见 [`read_jar`] 的说明）。
///
/// 权重按「对判定的价值」排：
/// - `mod_id` 最要紧（改判匹配、远程查询、依赖救援全靠它）
/// - `display_name` 次之（查询词的第二个来源）
/// - 入口点/依赖/环境声明是加分项，能帮助判定但不决定「这是哪个模组」
fn metadata_score(meta: &RawMetadata) -> u32 {
    let mut score = 0;
    if !meta.mod_id.trim().is_empty() {
        score += 100;
    }
    if !meta.display_name.trim().is_empty() {
        score += 10;
    }
    if !meta.version.trim().is_empty() {
        score += 5;
    }
    if !meta.description.trim().is_empty() {
        score += 2;
    }
    if !meta.entrypoints.is_empty() {
        score += 3;
    }
    if meta
        .dependency_details
        .iter()
        .any(triage_core::dependency::DependencyDetail::is_positive)
    {
        score += 2;
    }
    if meta.environment.is_some() {
        score += 1;
    }
    score
}

/// 数一数归档内的嵌套 JAR；不限定路径，以免漏掉 Fabric 自定义内嵌路径。
///
/// 只数不读：嵌套模组随宿主 jar 一起复制，单独判定它们既无必要也容易出错
/// （内层 jar 常常缺描述符）。这个数字只用于界面提示「此 jar 含 N 个内置模组」，
/// 让人知道为什么某些依赖在 mods 目录里找不到对应文件。
fn count_nested_jars<R: Read + std::io::Seek>(archive: &zip::ZipArchive<R>) -> usize {
    archive
        .file_names()
        .filter_map(Result::ok)
        .filter(|n| {
            let lower = n.to_ascii_lowercase();
            std::path::Path::new(&lower)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("jar"))
        })
        .count()
}

/// 在 zip 里找目标条目，允许路径前缀。
fn find_entry<R: Read + std::io::Seek>(
    archive: &mut zip::ZipArchive<R>,
    wanted: &str,
) -> Option<String> {
    // 先试精确匹配，这是最常见情形
    if archive.by_name(wanted).is_ok() {
        return Some(wanted.to_string());
    }

    // 再试后缀匹配，处理内容被套了一层目录的 jar
    let suffix = format!("/{wanted}");
    archive
        .file_names()
        .filter_map(Result::ok)
        .find(|n| *n == wanted || n.ends_with(&suffix))
        .map(std::borrow::Cow::into_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn metadata_zip(size: usize) -> std::io::Cursor<Vec<u8>> {
        use std::io::Write;
        let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        writer
            .start_file(
                "fabric.mod.json",
                zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Deflated),
            )
            .unwrap();
        writer.write_all(&vec![b' '; size]).unwrap();
        writer.finish().unwrap()
    }

    #[test]
    fn 元数据刚好最大字节数可读而超出一字节拒绝() {
        for size in [MAX_ENTRY_BYTES, MAX_ENTRY_BYTES + 1] {
            let mut archive = zip::ZipArchive::new(metadata_zip(size as usize)).unwrap();
            let mut entry = archive.by_name("fabric.mod.json").unwrap();
            match (size, read_entry_text(&mut entry)) {
                (MAX_ENTRY_BYTES, Ok((text, false))) => {
                    assert_eq!(text.len() as u64, MAX_ENTRY_BYTES);
                }
                (size, Err(EntryError::TooLarge(actual))) if size > MAX_ENTRY_BYTES => {
                    assert_eq!(actual, MAX_ENTRY_BYTES + 1);
                }
                _ => panic!("元数据未按精确大小边界处理"),
            }
        }
    }

    #[test]
    fn 资源上限精确边界() {
        for (resource, limit) in [
            ("条目数量", MAX_ARCHIVE_ENTRIES),
            ("中央目录体积", MAX_DIRECTORY_BYTES),
        ] {
            assert!(check_limit(resource, limit, limit).is_ok());
            assert!(matches!(
                check_limit(resource, limit + 1, limit),
                Err(ArchiveError::Limit { .. })
            ));
        }
    }

    #[test]
    fn 归档压缩体积精确边界() {
        assert!(check_limit("压缩体积", MAX_ARCHIVE_BYTES, MAX_ARCHIVE_BYTES).is_ok());
        assert!(matches!(
            check_limit("压缩体积", MAX_ARCHIVE_BYTES + 1, MAX_ARCHIVE_BYTES),
            Err(ArchiveError::Limit {
                resource: "压缩体积",
                ..
            })
        ));
    }

    #[test]
    fn 文件名降级推断加载器() {
        let m = RawMetadata::from_filename_only("jei-1.20.1-forge-15.2.0.27.jar");
        assert_eq!(m.loader, Loader::Forge);
        assert_eq!(m.display_name, "jei");
        assert!(m.origin.is_none());

        let m = RawMetadata::from_filename_only("sodium-fabric-0.5.8.jar");
        assert_eq!(m.loader, Loader::Fabric);
    }

    #[test]
    fn 拿不到加载器时为未知() {
        let m = RawMetadata::from_filename_only("mystery-mod-1.0.jar");
        assert_eq!(m.loader, Loader::Unknown);
    }

    #[test]
    fn 降级路径仍能产出查询词() {
        let m = RawMetadata::from_filename_only("Create-1.20.1.jar");
        let q = m.query_candidates("Create-1.20.1.jar");
        assert_ne!(q, [] as [String; 0]);
        assert!(q.iter().any(|s| s.to_lowercase() == "create"));
    }
}
