//! 文件识别只读取内容，不解压、不修改客户端文件。

use sha2::{Digest, Sha512};
use std::fmt::Write as _;
use std::io::Read;

const MAX_FILE_BYTES: u64 = 512 * 1024 * 1024;

pub(super) fn hash_file(
    path: &str,
    expected_size: u64,
    cancelled: impl Fn() -> bool,
) -> Result<String, String> {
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
    if before.len() != expected_size || before.len() > MAX_FILE_BYTES {
        return Err("文件大小已变化或超过哈希读取上限，请重新扫描".into());
    }
    let mut hasher = Sha512::new();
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
        if read_bytes > expected_size || read_bytes > MAX_FILE_BYTES {
            return Err("文件在读取期间增长，未使用该哈希，请重新扫描".into());
        }
        hasher.update(&buffer[..count]);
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
    let mut hex = String::with_capacity(128);
    for byte in hasher.finalize() {
        write!(&mut hex, "{byte:02x}").expect("写入字符串不会失败");
    }
    Ok(hex)
}
