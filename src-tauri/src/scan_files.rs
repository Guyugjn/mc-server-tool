//! 扫描、生成和启动验证共享的普通目录、模组文件句柄及内容身份。

use crate::path_safety::is_link_or_reparse;
use rayon::prelude::*;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// 扫描目录固定后才允许按单个文件名打开。Windows 不共享删除，Unix 相对目录句柄打开。
pub(crate) struct ScanDirectory {
    path: std::path::PathBuf,
    #[cfg(windows)]
    _handles: Vec<std::fs::File>,
    #[cfg(unix)]
    handle: std::fs::File,
}

impl ScanDirectory {
    pub(crate) fn open(path: &Path) -> std::io::Result<Self> {
        use std::path::Component;
        let path = std::path::absolute(path)?;
        if path
            .components()
            .any(|part| matches!(part, Component::ParentDir))
        {
            return Err(std::io::Error::other("扫描路径不接受上级目录段"));
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt as _;
            use std::path::Prefix;
            if !matches!(path.components().next(), Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
                || path.components().any(|part| matches!(part, Component::Normal(name) if name.to_string_lossy().contains(':')))
            {
                return Err(std::io::Error::other("扫描只接受本机磁盘的普通路径"));
            }
            let mut parents: Vec<_> = path.ancestors().filter(|path| path.has_root()).collect();
            parents.reverse();
            let mut handles = Vec::with_capacity(parents.len());
            for directory in parents {
                let handle = std::fs::OpenOptions::new()
                    .read(true)
                    .share_mode(3)
                    .custom_flags(0x0200_0000 | 0x0020_0000)
                    .open(directory)?;
                let metadata = handle.metadata()?;
                if is_link_or_reparse(&metadata) {
                    return Err(std::io::Error::other("扫描路径包含符号链接或重解析点"));
                }
                if !metadata.is_dir() {
                    return Err(std::io::Error::from(std::io::ErrorKind::NotADirectory));
                }
                handles.push(handle);
            }
            Ok(Self {
                path,
                _handles: handles,
            })
        }
        #[cfg(unix)]
        {
            use rustix::fs::{Mode, OFlags, openat};
            let mut handle = std::fs::File::open("/")?;
            let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
            for part in path.components() {
                if let Component::Normal(name) = part {
                    handle = openat(&handle, name, flags, Mode::empty())?.into();
                }
            }
            Ok(Self { path, handle })
        }
        #[cfg(not(any(windows, unix)))]
        {
            let _ = path;
            Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "当前平台无法安全打开扫描目录",
            ))
        }
    }

    pub(crate) fn ordinary_file(&self, name: &std::ffi::OsStr) -> std::io::Result<std::fs::File> {
        use std::path::Component;
        let part = Path::new(name);
        if !matches!(part.components().next(), Some(Component::Normal(segment)) if segment == name)
            || (cfg!(windows) && name.to_string_lossy().contains(':'))
        {
            return Err(std::io::Error::other("无效的模组文件名"));
        }
        #[cfg(windows)]
        let file = {
            use std::os::windows::fs::OpenOptionsExt as _;
            std::fs::OpenOptions::new()
                .read(true)
                .share_mode(1)
                .custom_flags(0x0020_0000)
                .open(self.path.join(name))?
        };
        #[cfg(unix)]
        let file: std::fs::File = {
            use rustix::fs::{Mode, OFlags, openat};
            let flags = OFlags::RDONLY
                | OFlags::NOFOLLOW
                | OFlags::NONBLOCK
                | OFlags::NOCTTY
                | OFlags::CLOEXEC;
            openat(&self.handle, name, flags, Mode::empty())?.into()
        };
        #[cfg(any(windows, unix))]
        {
            validate_scan_file(&file, &file.metadata()?)?;
            Ok(file)
        }
        #[cfg(not(any(windows, unix)))]
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "当前平台无法安全打开模组文件",
        ))
    }

    pub(crate) fn metadata(&self, name: &std::ffi::OsStr) -> std::io::Result<bool> {
        #[cfg(unix)]
        {
            use rustix::fs::{AtFlags, FileType, statat};
            let info = statat(&self.handle, name, AtFlags::SYMLINK_NOFOLLOW)?;
            Ok(
                FileType::from_raw_mode(info.st_mode) == FileType::RegularFile
                    && info.st_nlink == 1,
            )
        }
        #[cfg(not(unix))]
        {
            let meta = std::fs::symlink_metadata(self.path.join(name))?;
            Ok(meta.is_file() && !is_link_or_reparse(&meta))
        }
    }

    pub(crate) fn verify_file(
        &self,
        file: &std::fs::File,
        before: &std::fs::Metadata,
        name: &std::ffi::OsStr,
    ) -> Result<(), String> {
        let check = || -> std::io::Result<bool> {
            let after = file.metadata()?;
            validate_scan_file(file, &after)?;
            if before.len() != after.len() || before.modified()? != after.modified()? {
                return Ok(false);
            }
            #[cfg(windows)]
            {
                let _ = name;
                let _ = self;
                Ok(true)
            }
            #[cfg(unix)]
            {
                use rustix::fs::{AtFlags, statat};
                use std::os::unix::fs::MetadataExt as _;
                let entry = statat(&self.handle, name, AtFlags::SYMLINK_NOFOLLOW)?;
                Ok(entry.st_dev == after.dev()
                    && entry.st_ino == after.ino()
                    && before.ctime() == after.ctime()
                    && before.ctime_nsec() == after.ctime_nsec())
            }
            #[cfg(not(any(windows, unix)))]
            {
                let _ = name;
                Ok(false)
            }
        };
        match check() {
            Ok(true) => Ok(()),
            Ok(false) => Err("模组文件在读取期间发生变化，请重新扫描。".into()),
            Err(error) => Err(format!("无法复核已读取的模组文件：{error}")),
        }
    }

    #[cfg(unix)]
    pub(crate) fn entries(
        &self,
    ) -> std::io::Result<impl Iterator<Item = std::io::Result<std::path::PathBuf>>> {
        use std::os::unix::ffi::OsStrExt as _;
        Ok(
            rustix::fs::Dir::read_from(&self.handle)?.filter_map(|item| match item {
                Ok(entry) if matches!(entry.file_name().to_bytes(), b"." | b"..") => None,
                Ok(entry) => Some(Ok(self
                    .path
                    .join(std::ffi::OsStr::from_bytes(entry.file_name().to_bytes())))),
                Err(error) => Some(Err(error.into())),
            }),
        )
    }

    #[cfg(not(unix))]
    pub(crate) fn entries(
        &self,
    ) -> std::io::Result<impl Iterator<Item = std::io::Result<std::path::PathBuf>>> {
        Ok(std::fs::read_dir(&self.path)?.map(|entry| entry.map(|entry| entry.path())))
    }
}

fn validate_scan_file(file: &std::fs::File, meta: &std::fs::Metadata) -> std::io::Result<()> {
    if !meta.is_file() || is_link_or_reparse(meta) {
        return Err(std::io::Error::other("模组不是普通文件或属于重解析点"));
    }
    #[cfg(windows)]
    let links = winapi_util::file::information(file)?.number_of_links();
    #[cfg(unix)]
    let links = {
        use std::os::unix::fs::MetadataExt as _;
        let _ = file;
        meta.nlink()
    };
    #[cfg(not(any(windows, unix)))]
    let links = {
        let _ = file;
        0
    };
    if links != 1 {
        return Err(std::io::Error::other("模组文件必须具有唯一的硬链接"));
    }
    Ok(())
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum ScanDirectoryError {
    #[error("目录不存在：{0}")]
    NotADirectory(String),
    #[error("读取目录失败（{path}）：{detail}")]
    ReadDir { path: String, detail: String },
}

pub(crate) fn open_scan_directory(dir: &Path) -> Result<ScanDirectory, ScanDirectoryError> {
    ScanDirectory::open(dir).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory => {
            ScanDirectoryError::NotADirectory(dir.display().to_string())
        }
        _ => ScanDirectoryError::ReadDir {
            path: dir.display().to_string(),
            detail: e.to_string(),
        },
    })
}

#[derive(Debug)]
pub(crate) struct ScanEntries {
    pub(crate) jars: Vec<PathBuf>,
    pub(crate) skipped: Vec<PathBuf>,
}

/// 列出目录下的 JAR 文件，按名字排序保证结果稳定。
pub(crate) fn scan_entries(
    dir: &Path,
    root: &ScanDirectory,
) -> Result<ScanEntries, ScanDirectoryError> {
    let entries = root.entries().map_err(|e| ScanDirectoryError::ReadDir {
        path: dir.display().to_string(),
        detail: e.to_string(),
    })?;
    collect_jar_paths(dir, entries, |path| {
        let name = path
            .file_name()
            .ok_or_else(|| std::io::Error::other("无效的模组文件名"))?;
        root.metadata(name)
    })
}

fn collect_jar_paths(
    dir: &Path,
    entries: impl IntoIterator<Item = std::io::Result<PathBuf>>,
    mut ordinary: impl FnMut(&Path) -> std::io::Result<bool>,
) -> Result<ScanEntries, ScanDirectoryError> {
    let mut jars = Vec::new();
    let mut skipped = Vec::new();
    for entry in entries {
        let path = entry.map_err(|e| ScanDirectoryError::ReadDir {
            path: dir.display().to_string(),
            detail: e.to_string(),
        })?;
        let is_jar = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("jar"));
        if !is_jar {
            continue;
        }
        let accepted = ordinary(&path).map_err(|e| ScanDirectoryError::ReadDir {
            path: path.display().to_string(),
            detail: e.to_string(),
        })?;
        if accepted {
            jars.push(path);
        } else {
            skipped.push(path);
        }
    }

    jars.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
    skipped.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
    Ok(ScanEntries { jars, skipped })
}

/// 完整摘要只在读前读后属性一致时可供文件作用域匹配。
pub(crate) fn checked_file_digest(
    path: &Path,
    expected_size: u64,
    cancel: &dyn Fn() -> bool,
) -> Result<String, String> {
    with_verified_jar(&scan_parent(path)?, path, |file, size| {
        if size != expected_size {
            return Err("模组文件身份发生变化，未应用文件作用域改判，请重新扫描。".into());
        }
        digest_open_file(file, size, cancel)
    })
}

pub(crate) fn scan_parent(path: &Path) -> Result<ScanDirectory, String> {
    let parent = path.parent().ok_or("无效的模组路径")?;
    open_scan_directory(if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    })
    .map_err(|e| e.to_string())
}

/// 在受保护的普通文件句柄上读取，并复核读前、读后及目录项身份。
pub(crate) fn with_verified_jar<T>(
    root: &ScanDirectory,
    path: &Path,
    read: impl FnOnce(&mut std::fs::File, u64) -> Result<T, String>,
) -> Result<T, String> {
    let name = path.file_name().ok_or("无效的模组文件名")?;
    let mut file = root
        .ordinary_file(name)
        .map_err(|e| format!("无法核验模组文件：{e}"))?;
    let before = file.metadata().map_err(|e| e.to_string())?;
    let value = read(&mut file, before.len())?;
    root.verify_file(&file, &before, name)?;
    Ok(value)
}

pub(crate) fn digest_open_file(
    file: &mut std::fs::File,
    size: u64,
    cancel: &dyn Fn() -> bool,
) -> Result<String, String> {
    use std::io::{Read, Seek};
    if size > triage_archive::MAX_ARCHIVE_BYTES {
        return Err("模组大小超过读取上限，请重新扫描。".into());
    }
    file.rewind().map_err(|e| e.to_string())?;
    let (digest, read) = digest_reader(file.take(size + 1), cancel)?;
    if read != size {
        return Err("模组文件在摘要读取期间大小发生变化。".into());
    }
    Ok(digest)
}

/// 流式计算文件摘要，可在读取过程中取消。调用方负责传入已准入的路径。
pub(crate) fn digest_file(path: &Path, cancel: &dyn Fn() -> bool) -> Result<String, String> {
    let input =
        std::fs::File::open(path).map_err(|e| format!("读取模组 {} 失败：{e}", path.display()))?;
    digest_reader(input, cancel).map(|(digest, _)| digest)
}

fn digest_reader(
    input: impl std::io::Read,
    cancel: &dyn Fn() -> bool,
) -> Result<(String, u64), String> {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    // 256 KiB 一块：大整合包里每个 jar 都是整文件流式哈希，块太小会让
    // 「读系统调用 + SHA-256 压栈」的固定开销盖过盘速。取消标记仍逐块检查。
    let bytes = match triage_sources::stream_hash::read_limited(
        input,
        256 * 1024,
        u64::MAX,
        cancel,
        |chunk| {
            hash.update(chunk);
            Ok(())
        },
    ) {
        Ok(bytes) => bytes,
        Err(triage_sources::stream_hash::StreamError::Cancelled) => {
            return Err("操作已取消".into());
        }
        Err(triage_sources::stream_hash::StreamError::LimitExceeded) => {
            return Err("模组文件超过读取上限".into());
        }
        Err(triage_sources::stream_hash::StreamError::Io(error)) => {
            return Err(format!("读取模组失败：{error}"));
        }
        Err(triage_sources::stream_hash::StreamError::Visit(error)) => return Err(error),
    };
    Ok((triage_core::digest_hex(&hash.finalize()), bytes))
}

/// 枚举普通 JAR 文件名；局部重扫只比较全目录名称，不重新读取未选中文件的内容。
pub(crate) fn jar_file_names(dir: &Path) -> Result<BTreeSet<String>, String> {
    let root = open_scan_directory(dir).map_err(|e| e.to_string())?;
    scan_entries(dir, &root)
        .map_err(|e| e.to_string())?
        .jars
        .iter()
        .map(|path| jar_file_name(path).map(str::to_owned))
        .collect()
}

fn jar_file_name(path: &Path) -> Result<&str, String> {
    path.file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| "模组文件名不是有效 UTF-8，请重命名后重试。".to_owned())
}

/// 仅为局部目标建立 SHA-256；不使用长度或时间戳判断内容相同。
pub(crate) fn target_jar_snapshot(
    dir: &Path,
    targets: &[String],
    digest: impl Fn(&Path) -> Result<String, String> + Sync,
) -> Result<BTreeMap<String, String>, String> {
    let rows = targets
        .par_iter()
        .map(|name| {
        let path = Path::new(name);
        if !matches!(path.components().next(), Some(std::path::Component::Normal(part)) if part == path.as_os_str())
        {
            return Err("上次分类记录包含无效模组文件名，请重新完整分类。".into());
        }
            digest(&dir.join(path)).map(|digest| (name.clone(), digest))
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(rows.into_iter().collect())
}

/// 为目录中的全部 JAR 建立内容身份。
pub(crate) fn jar_snapshot(
    dir: &Path,
    cancel: &(dyn Fn() -> bool + Sync),
) -> Result<BTreeMap<String, String>, String> {
    jar_snapshot_by(dir, |root, path| {
        with_verified_jar(root, path, |file, size| {
            digest_open_file(file, size, cancel)
        })
    })
}

pub(crate) fn jar_snapshot_by(
    dir: &Path,
    digest: impl Fn(&ScanDirectory, &Path) -> Result<String, String> + Sync,
) -> Result<BTreeMap<String, String>, String> {
    let root = open_scan_directory(dir).map_err(|e| e.to_string())?;
    let rows = scan_entries(dir, &root)
        .map_err(|e| e.to_string())?
        .jars
        .par_iter()
        .map(|path| {
            let name = jar_file_name(path)?.to_owned();
            digest(&root, path).map(|digest| (name, digest))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let mut result = BTreeMap::new();
    for (name, digest) in rows {
        if result.insert(name, digest).is_some() {
            return Err("模组文件名重复，请重新分类。".into());
        }
    }
    Ok(result)
}

/// 由完整路径的 UTF-8 展示字节派生稳定 ID，沿用既有 FNV-1a 编码。
pub(crate) fn id_for_path(path: &Path) -> String {
    let hash = triage_core::fingerprint::fingerprint(path.display().to_string().as_bytes());
    format!("{hash:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 枚举错误和模组属性读取失败不能当作完整扫描() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let jar = dir.join("模组.jar");
        std::fs::write(&jar, "测试").unwrap();
        let entries = vec![
            Ok(jar.clone()),
            Err(std::io::Error::other("模拟目录读取失败")),
        ];
        let ordinary = |path: &Path| std::fs::symlink_metadata(path).map(|meta| meta.is_file());
        let error = collect_jar_paths(dir, entries, ordinary).unwrap_err();
        assert!(error.to_string().contains("模拟目录读取失败"));

        let missing = dir.join("缺失.jar");
        let error = collect_jar_paths(dir, vec![Ok(missing)], ordinary).unwrap_err();
        assert!(error.to_string().contains("缺失.jar"));
        assert_eq!(
            collect_jar_paths(dir, [Ok(jar)], ordinary)
                .unwrap()
                .jars
                .len(),
            1
        );
    }
}
