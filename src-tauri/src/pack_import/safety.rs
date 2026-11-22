//! Windows 与 Unix 共用的受限路径、工作区与摘要校验。

use sha2::{Digest, Sha256, Sha512};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub(super) const MAX_FILE: u64 = 512 * 1024 * 1024;
pub(super) const MAX_TOTAL: u64 = 8 * 1024 * 1024 * 1024;
pub(super) const MAX_ENTRIES: usize = 32_768;

pub(super) fn relative(raw: &str) -> Result<PathBuf, String> {
    if raw.is_empty() || raw.len() > 1024 || raw.contains(['\\', ':', '\0']) || raw.starts_with('/')
    {
        return Err("整合包含不安全或过长的文件路径".into());
    }
    let mut output = PathBuf::new();
    let mut depth = 0;
    for part in raw.split('/') {
        depth += 1;
        if depth > 32
            || part.len() > 255
            || part.is_empty()
            || part == "."
            || part == ".."
            || part.ends_with([' ', '.'])
            || part
                .chars()
                .any(|c| c.is_control() || "<>\"|?*".contains(c))
        {
            return Err("整合包含不安全的路径组成部分".into());
        }
        let stem = part
            .split('.')
            .next()
            .unwrap_or_default()
            .to_ascii_uppercase();
        if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || (stem.len() == 4
                && (stem.starts_with("COM") || stem.starts_with("LPT"))
                && stem.as_bytes().get(3).is_some_and(u8::is_ascii_digit))
        {
            return Err("整合包路径使用系统保留名称".into());
        }
        if part.eq_ignore_ascii_case(super::INSTANCE_DESCRIPTOR)
            || part.eq_ignore_ascii_case("import.lock")
        {
            return Err("整合包不能覆盖产品自有描述文件".into());
        }
        output.push(part);
    }
    Ok(output)
}

pub(super) fn reject_links(path: &Path) -> Result<(), String> {
    for ancestor in path.ancestors() {
        if ancestor.as_os_str().is_empty() {
            continue;
        }
        match std::fs::symlink_metadata(ancestor) {
            Ok(meta) if is_link(&meta) => return Err("导入路径包含符号链接或重解析点".into()),
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err("无法核查导入路径".into()),
        }
    }
    Ok(())
}

fn is_link(meta: &std::fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    false
}

pub(super) fn workspace(data: &Path, hash: &str) -> Result<PathBuf, String> {
    if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("整合包身份摘要无效".into());
    }
    reject_links(data)?;
    let root = data.join("import-workspaces").join(hash);
    reject_links(&root.join("instance").join("mods"))?;
    std::fs::create_dir_all(&root).map_err(|_| "无法创建隔离导入工作区".to_string())?;
    reject_links(&root)?;
    Ok(root)
}

pub(super) fn begin_instance(instance: &Path) -> Result<(), String> {
    let descriptor = instance.join(super::INSTANCE_DESCRIPTOR);
    if regular_file(&descriptor)? {
        std::fs::remove_file(&descriptor).map_err(|_| "无法清除上次导入完成标记".to_string())?;
    }
    let mods = instance.join("mods");
    reject_links(&mods)?;
    std::fs::create_dir_all(&mods).map_err(|_| "无法创建隔离导入实例".to_string())?;
    reject_links(&mods)
}

pub(super) fn target(root: &Path, relative_path: &str) -> Result<PathBuf, String> {
    let relative = relative(relative_path)?;
    let destination = root.join(relative);
    reject_links(&destination)?;
    if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent).map_err(|_| "无法创建实例子目录".to_string())?;
    }
    reject_links(&destination)?;
    Ok(destination)
}

const STAGING: &str = ".mc-import-staging-v1";
const OWNER: &str = ".mc-import-owner-v1";
const SLOTS: [&str; super::pipeline::MAX_IN_FLIGHT + 1] = [
    "import-0.part",
    "import-1.part",
    "import-2.part",
    "import-3.part",
    "import-4.part",
];

#[derive(Clone)]
pub(super) struct Staging(PathBuf);

impl Staging {
    /// 在持有导入工作区锁时调用。仅回收已确认属于本程序的固定暂存槽。
    pub fn begin(workspace: &Path) -> Result<Self, String> {
        let root = workspace.join(STAGING);
        reject_links(&root)?;
        match std::fs::create_dir(&root) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(_) => return Err("无法创建导入暂存区".into()),
        }
        reject_links(&root)?;
        let owner = root.join(OWNER);
        if regular_file(&owner)? {
            if std::fs::symlink_metadata(&owner).map_or(true, |meta| meta.len() != 0) {
                return Err("导入暂存区归属标记不符，未改动其中的文件".into());
            }
        } else {
            let mut entries = std::fs::read_dir(&root).map_err(|_| "无法读取导入暂存区")?;
            if entries.next().is_some() {
                return Err("无法确认导入暂存区归属，未改动其中的文件".into());
            }
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&owner)
                .and_then(|file| file.sync_all())
                .map_err(|_| "无法保存导入暂存区归属标记")?;
        }
        for name in SLOTS {
            let path = root.join(name);
            if regular_file(&path)? {
                std::fs::remove_file(path).map_err(|_| "无法清理上次导入的暂存文件")?;
            }
        }
        Ok(Self(root))
    }

    pub fn new_temp(&self) -> Result<(PathBuf, std::fs::File), String> {
        reject_links(&self.0)?;
        for name in SLOTS {
            let temporary = self.0.join(name);
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temporary)
            {
                Ok(file) => return Ok((temporary, file)),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(_) => return Err("无法创建导入临时文件".into()),
            }
        }
        Err("无法分配导入临时文件".into())
    }

    pub fn write_owned(&self, path: &Path, bytes: &[u8]) -> Result<(), String> {
        let (temporary, mut file) = self.new_temp()?;
        let result = (|| {
            file.write_all(bytes).map_err(|_| "写入导入记录失败")?;
            file.sync_all().map_err(|_| "保存导入记录失败")?;
            drop(file);
            commit(&temporary, path)
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(temporary);
        }
        result
    }

    pub fn write_descriptor(
        &self,
        instance: &Path,
        descriptor: &super::InstanceDescriptor,
    ) -> Result<(), String> {
        let bytes =
            serde_json::to_vec_pretty(descriptor).map_err(|_| "无法编码实例描述".to_string())?;
        self.write_owned(&instance.join(super::INSTANCE_DESCRIPTOR), &bytes)
            .map_err(|error| format!("无法提交导入完成标记：{error}"))
    }
}

fn regular_file(path: &Path) -> Result<bool, String> {
    reject_links(path)?;
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => Ok(true),
        Ok(_) => Err("导入目标不是普通文件".into()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err("无法核查导入目标文件".into()),
    }
}

pub(super) fn commit(temporary: &Path, destination: &Path) -> Result<(), String> {
    regular_file(temporary)?;
    regular_file(destination)?;
    std::fs::rename(temporary, destination).map_err(|_| "无法提交已验证的导入文件".into())
}

/// 仅识别旧版的候选命名以给出迁移提示，不据此变更任何文件。
pub(super) fn legacy_temp(name: &str) -> bool {
    let Some(parts) = name
        .strip_prefix(".mc-import-")
        .and_then(|suffix| suffix.strip_suffix(".part"))
    else {
        return false;
    };
    let mut parts = parts.split('-');
    fn canonical_number<T: std::str::FromStr + ToString>(raw: Option<&str>) -> Option<T> {
        let raw = raw?;
        let value: T = raw.parse().ok()?;
        (value.to_string() == raw).then_some(value)
    }
    canonical_number::<u32>(parts.next()).is_some_and(|pid| pid > 0)
        && canonical_number::<u128>(parts.next()).is_some_and(|stamp| stamp > 0)
        && canonical_number::<u32>(parts.next()).is_some_and(|sequence| sequence < 32)
        && parts.next().is_none()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ExpectedHash {
    Sha512(String),
    Sha256(String),
    Sha1(String),
}

impl ExpectedHash {
    pub fn parse(algorithm: &str, value: &str) -> Result<Self, String> {
        let length = match algorithm {
            "sha512" => 128,
            "sha256" => 64,
            "sha1" => 40,
            _ => return Err("文件摘要算法不受支持".into()),
        };
        if value.len() != length || !value.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err("文件摘要格式不正确".into());
        }
        Ok(match algorithm {
            "sha512" => Self::Sha512(value.to_ascii_lowercase()),
            "sha256" => Self::Sha256(value.to_ascii_lowercase()),
            _ => Self::Sha1(value.to_ascii_lowercase()),
        })
    }
    pub fn matches(
        &self,
        reader: impl Read,
        limit: u64,
        cancel: &dyn Fn() -> bool,
    ) -> Result<bool, String> {
        match self {
            Self::Sha512(value) => {
                Ok(hash_reader::<Sha512>(reader, limit, cancel)?.eq_ignore_ascii_case(value))
            }
            Self::Sha256(value) => {
                Ok(hash_reader::<Sha256>(reader, limit, cancel)?.eq_ignore_ascii_case(value))
            }
            Self::Sha1(value) => {
                Ok(hash_reader::<sha1::Sha1>(reader, limit, cancel)?.eq_ignore_ascii_case(value))
            }
        }
    }
}

pub(super) fn hash_reader<D: Digest + Default>(
    mut reader: impl Read,
    limit: u64,
    cancel: &dyn Fn() -> bool,
) -> Result<String, String> {
    let mut hasher = D::default();
    let mut count = 0_u64;
    let mut buffer = vec![0_u8; 64 * 1024];
    loop {
        if cancel() {
            return Err(super::pipeline::CANCELLED.into());
        }
        let got = reader
            .read(&mut buffer)
            .map_err(|_| "读取文件以校验摘要失败".to_string())?;
        if got == 0 {
            break;
        }
        count = count.checked_add(got as u64).ok_or("文件大小溢出")?;
        if count > limit {
            return Err("导入文件超过大小上限".into());
        }
        hasher.update(&buffer[..got]);
    }
    use std::fmt::Write as _;
    let digest = hasher.finalize();
    let mut encoded = String::with_capacity(digest.len() * 2);
    for byte in digest {
        write!(&mut encoded, "{byte:02x}").map_err(|_| "无法编码文件摘要")?;
    }
    Ok(encoded)
}

pub(super) fn verified(
    path: &Path,
    size: u64,
    hash: &ExpectedHash,
    cancel: &dyn Fn() -> bool,
) -> Result<bool, String> {
    reject_links(path)?;
    let info = match std::fs::symlink_metadata(path) {
        Ok(info) => info,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(_) => return Err("无法检查已有导入文件".into()),
    };
    if !info.is_file() || info.len() != size {
        return Ok(false);
    }
    let file = std::fs::File::open(path).map_err(|_| "无法读取已有导入文件".to_string())?;
    hash.matches(file, size, cancel)
}
