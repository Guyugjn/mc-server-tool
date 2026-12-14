//! 普通文件与目录的共享路径判据。
//!
//! 落盘只保留两套语义，其余路径一律走它们：
//! - [`StagedFile`]：同目录唯一暂存文件 → 写入 → `sync_all` → 发布，
//!   失败自动清理；发布方式见 [`PublishMode`]。
//! - [`open_unique_temp`]：只取暂存文件句柄、由调用方自己控制发布
//!   （`output.rs` 的硬链接发布、生成时按取消状态分支复制等场景，
//!   它们要在发布前后夹带校验与计数，不能塞进固定流程）。
//!
//! 需要「临时名不可预测」的下载探测（如 `installer/download/pinned.rs`
//! 的硬链接能力探测）仍用 `tempfile`：那里随机名本身就是目的。

use std::{
    fs, io,
    path::{Path, PathBuf},
};

/// 独占创建目标同级的暂存文件；遇到旧残留或其他写入者时换名，不覆盖原件。
pub(crate) fn open_unique_temp(dest: &Path, suffix: &str) -> io::Result<(PathBuf, fs::File)> {
    for attempt in 0..100u32 {
        let mut name = dest.as_os_str().to_os_string();
        name.push(suffix);
        if attempt != 0 {
            name.push(attempt.to_string());
        }
        let candidate = PathBuf::from(name);
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => return Ok((candidate, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        format!("目标目录里的同名 {suffix} 暂存文件过多，请核对残留文件后重试"),
    ))
}

/// 暂存文件的发布方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PublishMode {
    /// 目标已存在时替换它。
    Replace,
    /// 目标已存在时保留原件、放弃本次写入（不覆盖别人刚写的文件）。
    NoClobber,
}

/// 同目录唯一暂存文件：写完后 [`StagedFile::publish`] 发布，失败自动删除。
pub(crate) struct StagedFile {
    path: PathBuf,
    file: Option<fs::File>,
}

impl StagedFile {
    /// 在目标同目录创建独占暂存文件。
    pub(crate) fn create(dest: &Path, suffix: &str) -> io::Result<Self> {
        let (path, file) = open_unique_temp(dest, suffix)?;
        Ok(Self {
            path,
            file: Some(file),
        })
    }

    /// 暂存文件路径；发布前可用来读取元数据（如缓存键）。
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// 写句柄；调用方可直接流式写入（图片编码、BufWriter 等）。
    pub(crate) fn file(&mut self) -> &mut fs::File {
        self.file.as_mut().expect("暂存文件在发布后不再提供写句柄")
    }

    /// 写入全部字节并落盘。
    pub(crate) fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        use std::io::Write;
        self.file().write_all(bytes)?;
        self.sync()
    }

    /// 把已写入的内容刷到磁盘。
    pub(crate) fn sync(&mut self) -> io::Result<()> {
        match self.file.as_mut() {
            Some(file) => file.sync_all(),
            None => Ok(()),
        }
    }

    /// 发布到目标路径。成功后不再需要调用方清理。
    pub(crate) fn publish(mut self, dest: &Path, mode: PublishMode) -> io::Result<()> {
        self.sync()?;
        // 目标目录项可能被替换，发布前重新确认祖先不是链接。
        reject_link_ancestors(
            dest.parent()
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "目标路径缺少父目录"))?,
        )
        .map_err(io::Error::other)?;
        self.file = None;
        match mode {
            PublishMode::Replace => fs::rename(&self.path, dest)?,
            PublishMode::NoClobber => {
                // 硬链接是原子的「不存在才创建」；随后删掉暂存名，目标内容不变。
                fs::hard_link(&self.path, dest)?;
                let _ = fs::remove_file(&self.path);
            }
        }
        // 已发布：Drop 不再动任何文件。
        self.path = PathBuf::new();
        Ok(())
    }
}

impl Drop for StagedFile {
    fn drop(&mut self) {
        if self.path.as_os_str().is_empty() {
            return;
        }
        self.file = None;
        let _ = fs::remove_file(&self.path);
    }
}

pub(crate) fn is_link_or_reparse(meta: &std::fs::Metadata) -> bool {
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

pub(crate) fn reject_link_ancestors(path: &Path) -> Result<(), String> {
    for ancestor in path.ancestors() {
        if ancestor.as_os_str().is_empty() {
            continue;
        }
        match std::fs::symlink_metadata(ancestor) {
            Ok(meta) if is_link_or_reparse(&meta) => {
                return Err(format!(
                    "路径包含符号链接或重解析点：{}",
                    ancestor.display()
                ));
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("无法检查路径 {}：{e}", ancestor.display())),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn 临时目录(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "modtriage_path_{}_{}_{}",
            tag,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn 暂存残留(dir: &Path) -> Vec<String> {
        fs::read_dir(dir)
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains(".writing"))
            .collect()
    }

    #[test]
    fn 暂存文件发布后替换目标且不留残留() {
        let dir = 临时目录("publish_replace");
        let dest = dir.join("config.json");
        fs::write(&dest, b"old").unwrap();
        let mut staged = StagedFile::create(&dest, ".writing").unwrap();
        staged.write_all(b"new").unwrap();
        staged.publish(&dest, PublishMode::Replace).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"new");
        let 残留 = 暂存残留(&dir);
        assert!(残留.is_empty(), "替换发布后不应残留暂存文件: {残留:?}");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn 不覆盖模式遇到已存在目标时保留原件() {
        let dir = 临时目录("publish_noclobber");
        let dest = dir.join("mod.jar");
        fs::write(&dest, b"original").unwrap();
        let mut staged = StagedFile::create(&dest, ".copying").unwrap();
        staged.write_all(b"newcomer").unwrap();
        let error = staged.publish(&dest, PublishMode::NoClobber).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&dest).unwrap(), b"original");
        assert!(
            fs::read_dir(&dir)
                .unwrap()
                .filter_map(Result::ok)
                .all(|entry| !entry.file_name().to_string_lossy().contains(".copying")),
            "发布失败后必须清理暂存文件"
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn 放弃发布时自动删除暂存文件且目标保持不变() {
        let dir = 临时目录("publish_abandon");
        let dest = dir.join("manifest.json");
        fs::write(&dest, b"untouched").unwrap();
        {
            let mut staged = StagedFile::create(&dest, ".writing").unwrap();
            staged.write_all(b"half written").unwrap();
            // 故意不发布，模拟中途失败或取消。
        }
        assert_eq!(fs::read(&dest).unwrap(), b"untouched");
        let 残留 = 暂存残留(&dir);
        assert!(残留.is_empty(), "放弃发布后不应残留暂存文件: {残留:?}");
        fs::remove_dir_all(dir).unwrap();
    }
}
