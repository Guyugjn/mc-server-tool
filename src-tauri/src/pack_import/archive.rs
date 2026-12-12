//! 整合包清单解析与有界覆盖文件提取。

use std::collections::{BTreeMap, HashSet};
use std::io::{Read, Seek};
use std::path::{Path, PathBuf};

use serde::Deserialize;
use triage_archive::{PreparedReader, open_limited_archive};
use triage_core::Loader;

use super::model::ImportFormat;
use super::safety::{self, ExpectedHash, MAX_ENTRIES, MAX_FILE, MAX_TOTAL};

const MANIFEST_LIMIT: u64 = 8 * 1024 * 1024;
type PackZip = zip::ZipArchive<PreparedReader<std::fs::File>>;

#[derive(Clone)]
pub(super) struct PreparedImport {
    pub archive_path: PathBuf,
    pub archive_sha256: String,
    pub plan: ImportPlan,
}

#[derive(Clone)]
pub(super) struct ImportPlan {
    pub format: ImportFormat,
    pub name: String,
    pub game_version: String,
    pub loader: Loader,
    pub loader_version: String,
    pub files: Vec<PendingFile>,
    pub overrides: Vec<OverrideFile>,
    pub warnings: Vec<String>,
}

#[derive(Clone)]
pub(super) enum PendingFile {
    Mrpack(DownloadFile),
    Curseforge { project_id: u64, file_id: u64 },
}

impl PendingFile {
    pub fn path(&self) -> &str {
        match self {
            Self::Mrpack(file) => &file.path,
            Self::Curseforge { .. } => "正在解析 CurseForge 文件",
        }
    }
}

#[derive(Clone)]
pub(super) struct DownloadFile {
    pub source: ImportFormat,
    pub path: String,
    pub size: u64,
    pub hash: ExpectedHash,
    pub urls: Vec<String>,
}

#[derive(Clone)]
pub(super) struct OverrideFile {
    pub entry_index: usize,
    pub path: String,
    pub size: u64,
}

pub(super) fn prepare(
    path: &Path,
    cancel: &dyn Fn() -> bool,
) -> Result<PreparedImport, super::model::ImportError> {
    use super::model::ImportError;
    safety::reject_links(path).map_err(|message| {
        ImportError::ActionRequired(format!("{message}。请检查路径或重新选择整合包。"))
    })?;
    let meta = std::fs::symlink_metadata(path).map_err(|_| "无法读取整合包文件".to_string())?;
    if !meta.is_file() || meta.len() > MAX_FILE {
        return Err(ImportError::replace_archive(
            "整合包必须为不超过 512 MiB 的普通文件".into(),
        ));
    }
    let file = std::fs::File::open(path).map_err(|_| "无法打开整合包".to_string())?;
    let archive_sha256 = safety::hash_reader::<sha2::Sha256>(file, MAX_FILE, cancel)?;
    let file = std::fs::File::open(path).map_err(|_| "无法打开整合包".to_string())?;
    let mut archive = open_limited_archive(file)
        .map_err(|error| ImportError::replace_archive(format!("整合包归档检查失败：{error}")))?;
    let plan = plan_archive(&mut archive, cancel).map_err(ImportError::replace_archive)?;
    let after = std::fs::symlink_metadata(path).map_err(|_| "无法复核整合包文件".to_string())?;
    if meta.len() != after.len() || meta.modified().ok() != after.modified().ok() {
        return Err("整合包读取期间已变化，请重试".to_string().into());
    }
    Ok(PreparedImport {
        archive_path: path.to_path_buf(),
        archive_sha256,
        plan,
    })
}

fn plan_archive(archive: &mut PackZip, cancel: &dyn Fn() -> bool) -> Result<ImportPlan, String> {
    let names = inspect(archive, cancel)?;
    let mr = names.iter().position(|name| name == "modrinth.index.json");
    let cf = names.iter().position(|name| name == "manifest.json");
    let mut plan = match (mr, cf) {
        (Some(index), None) => parse_mr(&read_entry(archive, index, MANIFEST_LIMIT)?)?,
        (None, Some(index)) => parse_cf(&read_entry(archive, index, MANIFEST_LIMIT)?)?,
        (Some(_), Some(_)) => return Err("整合包同时含有两种清单，无法安全确定格式".into()),
        (None, None) => return Err("未找到 MRPACK 或 CurseForge 格式清单".into()),
    };
    let prefix = match plan.format {
        ImportFormat::Mrpack => "overrides".to_owned(),
        ImportFormat::Curseforge => {
            let manifest: CfManifest = serde_json::from_slice(&read_entry(
                archive,
                cf.ok_or("缺少清单")?,
                MANIFEST_LIMIT,
            )?)
            .map_err(|_| "CurseForge 清单格式不正确")?;
            manifest.overrides
        }
    };
    safety::relative(&prefix)?;
    let mut destinations = BTreeMap::<String, OverrideFile>::new();
    for (index, name) in names.iter().enumerate() {
        let target = name.strip_prefix(&format!("{prefix}/"));
        if let Some(relative) = target.filter(|p| !p.is_empty() && !name.ends_with('/')) {
            add_override(archive, &mut destinations, index, relative)?;
        }
    }
    if plan.format == ImportFormat::Mrpack {
        for (index, name) in names.iter().enumerate() {
            if let Some(relative) = name
                .strip_prefix("client-overrides/")
                .filter(|p| !p.is_empty() && !name.ends_with('/'))
            {
                // MRPACK 规定客户端覆盖目录优先于通用覆盖目录。
                add_override(archive, &mut destinations, index, relative)?;
            }
        }
    }
    plan.overrides = destinations.into_values().collect();
    check_plan(&plan)?;
    Ok(plan)
}

fn open_pack(path: &Path) -> Result<PackZip, String> {
    let file = std::fs::File::open(path).map_err(|_| "无法打开整合包".to_string())?;
    open_limited_archive(file).map_err(|error| format!("整合包归档检查失败：{error}"))
}

fn inspect(archive: &mut PackZip, cancel: &dyn Fn() -> bool) -> Result<Vec<String>, String> {
    if archive.len() > MAX_ENTRIES {
        return Err("整合包文件数量超过上限".into());
    }
    let mut seen = HashSet::new();
    let mut names = Vec::new();
    let mut total = 0_u64;
    for index in 0..archive.len() {
        if cancel() {
            return Err(super::pipeline::CANCELLED.into());
        }
        let entry = archive.by_index(index).map_err(|_| "整合包条目无法读取")?;
        let name = entry
            .name()
            .map_err(|_| "整合包条目名称编码无效")?
            .into_owned();
        let plain = name.trim_end_matches('/');
        safety::relative(plain)?;
        if !seen.insert(plain.to_lowercase()) {
            return Err("整合包包含重复或大小写冲突的路径".into());
        }
        if entry.unix_mode().is_some_and(|mode| {
            mode & 0o170_000 != 0 && mode & 0o170_000 != 0o100_000 && mode & 0o170_000 != 0o040_000
        }) {
            return Err("整合包包含符号链接或特殊文件".into());
        }
        if entry.size() > MAX_FILE {
            return Err("整合包单个文件解压后超过 512 MiB 上限".into());
        }
        total = total.checked_add(entry.size()).ok_or("整合包大小溢出")?;
        if total > MAX_TOTAL {
            return Err("整合包总解压体积超过 8 GiB 上限".into());
        }
        names.push(name);
    }
    Ok(names)
}

fn read_entry<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
    index: usize,
    limit: u64,
) -> Result<Vec<u8>, String> {
    let entry = archive.by_index(index).map_err(|_| "无法读取整合包清单")?;
    if entry.size() > limit {
        return Err("整合包清单超过读取上限".into());
    }
    let mut bytes = Vec::new();
    entry
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "整合包条目解压或校验失败")?;
    if bytes.len() as u64 > limit {
        return Err("整合包条目解压超过上限".into());
    }
    Ok(bytes)
}

fn add_override(
    archive: &mut PackZip,
    files: &mut BTreeMap<String, OverrideFile>,
    index: usize,
    path: &str,
) -> Result<(), String> {
    safety::relative(path)?;
    let entry = archive.by_index(index).map_err(|_| "无法读取覆盖文件")?;
    files.insert(
        path.to_lowercase(),
        OverrideFile {
            entry_index: index,
            path: path.into(),
            size: entry.size(),
        },
    );
    Ok(())
}

fn check_plan(plan: &ImportPlan) -> Result<(), String> {
    if plan.files.len() + plan.overrides.len() > MAX_ENTRIES {
        return Err("待导入文件数量超过上限".into());
    }
    let mut paths = HashSet::new();
    let mut total = 0_u64;
    for (path, size) in plan
        .files
        .iter()
        .filter_map(|f| match f {
            PendingFile::Mrpack(f) => Some((f.path.as_str(), f.size)),
            PendingFile::Curseforge { .. } => None,
        })
        .chain(plan.overrides.iter().map(|f| (f.path.as_str(), f.size)))
    {
        safety::relative(path)?;
        let key = path.to_lowercase();
        if !paths.insert(key) {
            return Err("下载文件与覆盖文件的目标路径发生冲突".into());
        }
        total = total.checked_add(size).ok_or("导入总大小溢出")?;
        if size > MAX_FILE || total > MAX_TOTAL {
            return Err("导入文件超过体积上限".into());
        }
    }
    for path in &paths {
        let mut prefix = String::new();
        let parts: Vec<_> = path.split('/').collect();
        for part in parts.iter().take(parts.len().saturating_sub(1)) {
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(part);
            if paths.contains(&prefix) {
                return Err("整合包存在文件与目录目标冲突".into());
            }
        }
    }
    Ok(())
}

#[derive(Deserialize)]
struct MrManifest {
    #[serde(rename = "formatVersion")]
    format_version: u32,
    game: String,
    name: String,
    dependencies: BTreeMap<String, String>,
    files: Vec<MrFile>,
}
#[derive(Deserialize)]
struct MrFile {
    path: String,
    hashes: BTreeMap<String, String>,
    downloads: Vec<String>,
    #[serde(rename = "fileSize")]
    file_size: u64,
    #[serde(default)]
    env: BTreeMap<String, String>,
}

fn parse_mr(bytes: &[u8]) -> Result<ImportPlan, String> {
    let manifest: MrManifest =
        serde_json::from_slice(bytes).map_err(|_| "MRPACK 清单格式不正确")?;
    if manifest.format_version != 1 || manifest.game != "minecraft" {
        return Err("MRPACK 版本或游戏类型不受支持".into());
    }
    let game_version = manifest
        .dependencies
        .get("minecraft")
        .ok_or("MRPACK 缺少 Minecraft 版本")?
        .clone();
    let mut loaders = Vec::new();
    for (key, loader) in [
        ("fabric-loader", Loader::Fabric),
        ("forge", Loader::Forge),
        ("neoforge", Loader::NeoForge),
        ("quilt-loader", Loader::Quilt),
    ] {
        if let Some(version) = manifest.dependencies.get(key) {
            loaders.push((loader, version.clone()));
        }
    }
    let (loader, loader_version) = single_loader(loaders)?;
    let mut warnings = Vec::new();
    let mut files = Vec::new();
    if manifest.files.len() > MAX_ENTRIES {
        return Err("MRPACK 文件数量超过上限".into());
    }
    for file in manifest.files {
        safety::relative(&file.path)?;
        if file.downloads.is_empty() || file.downloads.len() > 8 {
            return Err("MRPACK 文件缺少下载地址或地址数量超限".into());
        }
        for url in &file.downloads {
            super::download::source_url(url, ImportFormat::Mrpack)?;
        }
        let hash = if let Some(hash) = file.hashes.get("sha512") {
            ExpectedHash::parse("sha512", hash)?
        } else if let Some(hash) = file.hashes.get("sha1") {
            ExpectedHash::parse("sha1", hash)?
        } else {
            return Err("MRPACK 文件缺少支持的内容摘要".into());
        };
        if file
            .env
            .values()
            .any(|value| !matches!(value.as_str(), "required" | "optional" | "unsupported"))
        {
            warnings.push(format!("文件 {} 环境声明未知，已保守保留。", file.path));
        }
        // 不依据服务端环境声明剔除文件，导入完整实例后交由分类流程处理。
        files.push(PendingFile::Mrpack(DownloadFile {
            source: ImportFormat::Mrpack,
            path: file.path,
            size: file.file_size,
            hash,
            urls: file.downloads,
        }));
    }
    Ok(ImportPlan {
        format: ImportFormat::Mrpack,
        name: bounded_name(&manifest.name)?,
        game_version: token(&game_version)?,
        loader,
        loader_version: token(&loader_version)?,
        files,
        overrides: Vec::new(),
        warnings,
    })
}

#[derive(Deserialize)]
struct CfManifest {
    #[serde(rename = "manifestType")]
    manifest_type: String,
    #[serde(rename = "manifestVersion")]
    manifest_version: u32,
    name: String,
    minecraft: CfMinecraft,
    files: Vec<CfFile>,
    overrides: String,
}
#[derive(Deserialize)]
struct CfMinecraft {
    version: String,
    #[serde(rename = "modLoaders")]
    mod_loaders: Vec<CfLoader>,
}
#[derive(Deserialize)]
struct CfLoader {
    id: String,
    #[serde(default)]
    primary: bool,
}
#[derive(Deserialize)]
struct CfFile {
    #[serde(rename = "projectID")]
    project_id: u64,
    #[serde(rename = "fileID")]
    file_id: u64,
}

fn parse_cf(bytes: &[u8]) -> Result<ImportPlan, String> {
    let manifest: CfManifest =
        serde_json::from_slice(bytes).map_err(|_| "CurseForge 清单格式不正确")?;
    if manifest.manifest_type != "minecraftModpack" || manifest.manifest_version != 1 {
        return Err("CurseForge 清单版本或类型不受支持".into());
    }
    safety::relative(&manifest.overrides)?;
    if manifest.files.len() > MAX_ENTRIES {
        return Err("CurseForge 文件数量超过上限".into());
    }
    let chosen: Vec<_> = if manifest
        .minecraft
        .mod_loaders
        .iter()
        .any(|entry| entry.primary)
    {
        manifest
            .minecraft
            .mod_loaders
            .iter()
            .filter(|entry| entry.primary)
            .collect()
    } else {
        manifest.minecraft.mod_loaders.iter().collect()
    };
    let mut loaders = Vec::new();
    for entry in chosen {
        let (prefix, version) = entry
            .id
            .split_once('-')
            .ok_or("CurseForge 加载器声明不正确")?;
        let loader = match prefix {
            "forge" => Loader::Forge,
            "neoforge" => Loader::NeoForge,
            "fabric" => Loader::Fabric,
            "quilt" => Loader::Quilt,
            _ => return Err("CurseForge 加载器不受支持".into()),
        };
        loaders.push((loader, version.into()));
    }
    let (loader, loader_version) = single_loader(loaders)?;
    let mut identities = HashSet::new();
    let mut files = Vec::new();
    for file in manifest.files {
        if file.project_id == 0
            || file.file_id == 0
            || !identities.insert((file.project_id, file.file_id))
        {
            return Err("CurseForge 文件身份缺失或重复".into());
        }
        files.push(PendingFile::Curseforge {
            project_id: file.project_id,
            file_id: file.file_id,
        });
    }
    let warnings = if files.is_empty() {
        Vec::new()
    } else {
        vec![super::download::CURSEFORGE_INTEGRITY_NOTICE.into()]
    };
    Ok(ImportPlan {
        format: ImportFormat::Curseforge,
        name: bounded_name(&manifest.name)?,
        game_version: token(&manifest.minecraft.version)?,
        loader,
        loader_version: token(&loader_version)?,
        files,
        overrides: Vec::new(),
        warnings,
    })
}

fn single_loader(mut values: Vec<(Loader, String)>) -> Result<(Loader, String), String> {
    if values.len() != 1 {
        return Err("整合包必须声明唯一的受支持模组加载器".into());
    }
    values.pop().ok_or_else(|| "整合包缺少加载器".into())
}
fn token(raw: &str) -> Result<String, String> {
    if raw.is_empty()
        || raw.len() > 128
        || !raw
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b".-_+".contains(&c))
    {
        return Err("整合包版本标识无效".into());
    }
    Ok(raw.to_owned())
}
fn bounded_name(raw: &str) -> Result<String, String> {
    if raw.trim().is_empty() || raw.len() > 512 || raw.chars().any(char::is_control) {
        return Err("整合包名称为空或无效".into());
    }
    Ok(raw.to_owned())
}

pub(super) fn verify_complete(
    prepared: &PreparedImport,
    instance: &Path,
    downloaded: &[DownloadFile],
    cancel: &dyn Fn() -> bool,
) -> Result<(), String> {
    let source = std::fs::File::open(&prepared.archive_path).map_err(|_| "无法复核原整合包")?;
    if safety::hash_reader::<sha2::Sha256>(source, MAX_FILE, cancel)? != prepared.archive_sha256 {
        return Err("原整合包发生变化，未标记导入成功".into());
    }
    let mut archive = open_pack(&prepared.archive_path)?;
    let mut expected = HashSet::new();
    for item in &prepared.plan.overrides {
        let entry = archive
            .by_index(item.entry_index)
            .map_err(|_| "无法复核覆盖文件")?;
        let digest = ExpectedHash::Sha256(safety::hash_reader::<sha2::Sha256>(
            entry.take(item.size + 1),
            item.size,
            cancel,
        )?);
        let path = safety::target(instance, &item.path)?;
        if !safety::verified(&path, item.size, &digest, cancel)? {
            return Err("覆盖文件缺失或已变化，未标记导入成功".into());
        }
        expected.insert(item.path.to_lowercase());
    }
    for item in downloaded {
        let path = safety::target(instance, &item.path)?;
        if !safety::verified(&path, item.size, &item.hash, cancel)? {
            return Err("必需下载文件缺失或已变化，未标记导入成功".into());
        }
        expected.insert(item.path.to_lowercase());
    }
    let expected_parents: HashSet<_> = expected
        .iter()
        .filter_map(|path| path.rsplit_once('/').map(|(parent, _)| parent))
        .chain(std::iter::once(""))
        .collect();
    let mut pending = vec![instance.to_path_buf()];
    let mut entries = 0_usize;
    while let Some(directory) = pending.pop() {
        safety::reject_links(&directory)?;
        for item in std::fs::read_dir(directory).map_err(|_| "无法复核实例文件列表")? {
            if cancel() {
                return Err(super::pipeline::CANCELLED.into());
            }
            entries += 1;
            if entries > MAX_ENTRIES * 2 {
                return Err("工作区文件数量异常，未标记导入成功".into());
            }
            let item = item.map_err(|_| "无法读取实例文件列表")?;
            let path = item.path();
            safety::reject_links(&path)?;
            let meta = std::fs::symlink_metadata(&path).map_err(|_| "无法检查实例文件")?;
            if meta.is_dir() {
                pending.push(path);
                continue;
            }
            let relative = path
                .strip_prefix(instance)
                .map_err(|_| "工作区文件越界")?
                .to_str()
                .ok_or("工作区路径编码不受支持")?
                .replace('\\', "/");
            if !meta.is_file() || !expected.contains(&relative.to_lowercase()) {
                let (parent, name) = relative.rsplit_once('/').unwrap_or(("", &relative));
                if meta.is_file()
                    && expected_parents.contains(parent.to_lowercase().as_str())
                    && safety::legacy_temp(name)
                {
                    return Err(format!(
                        "工作区中发现疑似旧版导入暂存文件：{}。归属无法确认，未移动或删除。请先将该文件备份到导入工作区之外，再重试。",
                        path.display()
                    ));
                }
                return Err("工作区含有清单外文件；请勿手动修改导入工作区，未标记成功".into());
            }
        }
    }
    Ok(())
}

fn copy_cancelled(
    reader: &mut impl Read,
    writer: &mut impl std::io::Write,
    cancel: &dyn Fn() -> bool,
) -> Result<u64, String> {
    let mut buffer = vec![0_u8; 64 * 1024];
    let mut total = 0_u64;
    loop {
        if cancel() {
            return Err(super::pipeline::CANCELLED.into());
        }
        let count = reader
            .read(&mut buffer)
            .map_err(|_| "覆盖文件解压或校验失败")?;
        if count == 0 {
            return Ok(total);
        }
        total = total.checked_add(count as u64).ok_or("覆盖文件体积溢出")?;
        writer
            .write_all(&buffer[..count])
            .map_err(|_| "写入覆盖文件失败")?;
    }
}

pub(super) fn extract_overrides(
    prepared: &PreparedImport,
    instance: &Path,
    staging: &safety::Staging,
    cancel: &dyn Fn() -> bool,
    mut observe: impl FnMut(&str, bool) -> Result<(), String>,
) -> Result<(), String> {
    safety::reject_links(&prepared.archive_path)?;
    let source = std::fs::File::open(&prepared.archive_path).map_err(|_| "无法重新打开整合包")?;
    let hash = safety::hash_reader::<sha2::Sha256>(source, MAX_FILE, cancel)?;
    if hash != prepared.archive_sha256 {
        return Err("整合包已发生变化，未继续导入".into());
    }
    let mut archive = open_pack(&prepared.archive_path)?;
    for item in &prepared.plan.overrides {
        if cancel() {
            return Err(super::pipeline::CANCELLED.into());
        }
        let target = safety::target(instance, &item.path)?;
        let entry = archive
            .by_index(item.entry_index)
            .map_err(|_| "覆盖文件无法读取")?;
        let expected =
            safety::hash_reader::<sha2::Sha256>(entry.take(item.size + 1), item.size, cancel)?;
        let digest = ExpectedHash::Sha256(expected);
        let reused = safety::verified(&target, item.size, &digest, cancel)?;
        if !reused {
            let (temporary, mut output) = staging.new_temp()?;
            let result = (|| {
                let entry = archive
                    .by_index(item.entry_index)
                    .map_err(|_| "覆盖文件无法重新读取")?;
                let mut reader = entry.take(item.size + 1);
                let written = copy_cancelled(&mut reader, &mut output, cancel)?;
                if written != item.size {
                    return Err("覆盖文件实际体积与清单不符".into());
                }
                output.sync_all().map_err(|_| "保存覆盖文件失败")?;
                drop(output);
                if !safety::verified(&temporary, item.size, &digest, cancel)? {
                    return Err("覆盖文件摘要校验失败".into());
                }
                safety::commit(&temporary, &target)
            })();
            if result.is_err() {
                let _ = std::fs::remove_file(&temporary);
            }
            result?;
        }
        observe(&item.path, reused)?;
    }
    Ok(())
}
