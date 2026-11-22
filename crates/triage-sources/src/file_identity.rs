//! 文件识别只读取内容，不解压、不修改客户端文件。

use sha2::{Digest, Sha256, Sha512};
use triage_core::ModProfile;

#[derive(Clone, Debug, PartialEq, Eq)]
struct FileStamp {
    canonical: std::path::PathBuf,
    len: u64,
    modified: std::time::SystemTime,
    created: Option<std::time::SystemTime>,
    #[cfg(unix)]
    inode: (u64, u64, i64, i64),
    #[cfg(windows)]
    attributes: u32,
}

fn stamp(path: &str) -> Result<FileStamp, String> {
    let meta = std::fs::symlink_metadata(path).map_err(|e| format!("无法检查模组文件：{e}"))?;
    if !meta.is_file() {
        return Err("文件哈希只接受普通文件".into());
    }
    Ok(FileStamp {
        canonical: std::fs::canonicalize(path).map_err(|e| format!("无法核实文件路径：{e}"))?,
        len: meta.len(),
        modified: meta
            .modified()
            .map_err(|e| format!("无法核实文件修改时间：{e}"))?,
        created: meta.created().ok(),
        #[cfg(unix)]
        inode: {
            use std::os::unix::fs::MetadataExt;
            (meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec())
        },
        #[cfg(windows)]
        attributes: {
            use std::os::windows::fs::MetadataExt;
            meta.file_attributes()
        },
    })
}

#[derive(Clone)]
pub(crate) struct FileDigest {
    #[cfg(windows)]
    _read_guard: std::sync::Arc<std::fs::File>,
    pub(crate) sha512: Option<String>,
    sha256: String,
    stamp: FileStamp,
}

impl FileDigest {
    pub(crate) fn sha256(&self) -> &str {
        &self.sha256
    }

    pub(crate) fn verify(&self, profile: &ModProfile) -> Result<(), String> {
        if self.stamp != stamp(&profile.file_path)?
            || self.stamp.len != profile.file_size
            || profile
                .file_sha256
                .as_ref()
                .is_some_and(|hash| !hash.eq_ignore_ascii_case(&self.sha256))
        {
            return Err("文件身份已变化，未复用旧摘要，请重新扫描".into());
        }
        Ok(())
    }
}

pub(crate) fn digest_file(
    profile: &ModProfile,
    cancelled: impl Fn() -> bool,
) -> Result<FileDigest, String> {
    if profile.file_size > MAX_FILE_BYTES {
        return Err("文件大小超过哈希读取上限，请重新扫描".into());
    }
    let digest = digest_path(&profile.file_path, profile.file_size, cancelled, true)?;
    digest.verify(profile)?;
    Ok(digest)
}

pub(crate) fn digest_path(
    path: &str,
    expected_size: u64,
    cancelled: impl Fn() -> bool,
    include_sha512: bool,
) -> Result<FileDigest, String> {
    if cancelled() {
        return Err("操作已取消".into());
    }
    #[cfg(windows)]
    let read_guard = {
        use std::os::windows::fs::OpenOptionsExt;
        // 保留只共享读取的句柄，摘要复用期间不能原地改写或替换文件。
        std::sync::Arc::new(
            std::fs::OpenOptions::new()
                .read(true)
                .share_mode(1)
                .open(path)
                .map_err(|e| format!("无法固定模组文件身份：{e}"))?,
        )
    };
    let before = stamp(path)?;
    let (sha512, sha256) = hash_pair(path, expected_size, &cancelled, include_sha512)?;
    if before != stamp(path)? {
        return Err("文件身份在读取期间发生变化，请重新扫描".into());
    }
    Ok(FileDigest {
        sha512,
        sha256,
        stamp: before,
        #[cfg(windows)]
        _read_guard: read_guard,
    })
}

pub(crate) fn hex(bytes: impl IntoIterator<Item = u8>) -> String {
    let mut out = String::new();
    for byte in bytes {
        write!(&mut out, "{byte:02x}").expect("写入字符串不会失败");
    }
    out
}
use std::fmt::Write as _;
use std::io::Read;

pub(crate) const MAX_FILE_BYTES: u64 = 512 * 1024 * 1024;

#[cfg(test)]
pub(super) fn hash_file(
    path: &str,
    expected_size: u64,
    cancelled: impl Fn() -> bool,
) -> Result<String, String> {
    if expected_size > MAX_FILE_BYTES {
        return Err("文件大小超过哈希读取上限，请重新扫描".into());
    }
    hash_pair(path, expected_size, cancelled, true)
        .map(|(sha512, _)| sha512.expect("已请求 SHA-512"))
}

fn hash_pair(
    path: &str,
    expected_size: u64,
    cancelled: impl Fn() -> bool,
    include_sha512: bool,
) -> Result<(Option<String>, String), String> {
    if cancelled() {
        return Err("本次扫描已取消，未读取文件哈希".into());
    }
    let info =
        std::fs::symlink_metadata(path).map_err(|error| format!("无法检查模组文件：{error}"))?;
    if !info.file_type().is_file() {
        return Err("文件哈希只接受普通文件".into());
    }
    let mut file =
        std::fs::File::open(path).map_err(|error| format!("无法读取模组文件：{error}"))?;
    let before = file
        .metadata()
        .map_err(|error| format!("无法检查已打开的文件：{error}"))?;
    if before.len() != expected_size {
        return Err("文件大小已变化或超过哈希读取上限，请重新扫描".into());
    }
    let mut hasher = include_sha512.then(Sha512::new);
    let mut trusted = Sha256::new();
    let mut read_bytes = 0_u64;
    let mut buffer = vec![0_u8; 64 * 1024];
    loop {
        if cancelled() {
            return Err("本次扫描已取消，已停止文件哈希读取".into());
        }
        let count = match file.read(&mut buffer) {
            Ok(count) => count,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(format!("文件哈希读取失败：{error}")),
        };
        if count == 0 {
            break;
        }
        read_bytes += count as u64;
        if read_bytes > expected_size {
            return Err("文件在读取期间增长，未使用该哈希，请重新扫描".into());
        }
        if let Some(hasher) = &mut hasher {
            hasher.update(&buffer[..count]);
        }
        trusted.update(&buffer[..count]);
    }
    let after = file
        .metadata()
        .map_err(|error| format!("无法复核文件属性：{error}"))?;
    if read_bytes != expected_size
        || after.len() != before.len()
        || after.modified().ok() != before.modified().ok()
    {
        return Err("文件在哈希读取期间发生变化，请重新扫描".into());
    }
    Ok((
        hasher.map(|hash| hex(hash.finalize())),
        hex(trusted.finalize()),
    ))
}
