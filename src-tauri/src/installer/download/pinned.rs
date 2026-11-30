//! Windows 下载目录：持有不共享删除的目录句柄，逐段创建缺失子目录。

#[cfg(windows)]
use std::fs::File;
use std::path::{Path, PathBuf};

pub(in crate::installer) struct PinnedDirectory {
    path: PathBuf,
    #[cfg(windows)]
    handles: Vec<File>,
}

impl PinnedDirectory {
    pub(in crate::installer) fn path(&self) -> &Path {
        &self.path
    }

    pub(in crate::installer) fn existing(path: &Path) -> Result<Self, String> {
        let absolute = std::path::absolute(path).map_err(|e| format!("无法解析下载目录：{e}"))?;
        #[cfg(windows)]
        {
            use std::path::{Component, Prefix};
            if !matches!(absolute.components().next(), Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
                || absolute
                    .components()
                    .any(|component| matches!(component, Component::ParentDir))
            {
                return Err("运行资源下载只允许安全的本地磁盘路径。".into());
            }
            let mut handles = Vec::new();
            for ancestor in absolute
                .ancestors()
                .filter(|path| path.has_root())
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
            {
                handles.push(open_directory(ancestor)?);
            }
            Ok(Self {
                path: absolute,
                handles,
            })
        }
        #[cfg(not(windows))]
        {
            super::super::supervise_destination(&absolute)?;
            Ok(Self { path: absolute })
        }
    }

    pub(in crate::installer) fn supports_hard_links(&self) -> Result<bool, String> {
        #[cfg(windows)]
        {
            let probe = tempfile::Builder::new()
                .prefix(".runtime-prefetch-")
                .tempdir_in(&self.path)
                .map_err(|error| format!("无法创建文件系统能力探测目录：{error}"))?;
            let directory = open_directory(probe.path())?;
            let staged = tempfile::NamedTempFile::new_in(probe.path())
                .map_err(|error| format!("无法创建文件系统能力探测文件：{error}"))?;
            let link = probe.path().join("link");
            let supported = match std::fs::hard_link(staged.path(), &link) {
                Ok(()) => {
                    std::fs::remove_file(&link)
                        .map_err(|error| format!("无法清理文件系统能力探测链接：{error}"))?;
                    true
                }
                Err(error) if hard_link_unsupported(&error) => false,
                Err(error) => return Err(format!("无法安全确认输出目录的硬链接能力：{error}")),
            };
            staged
                .close()
                .map_err(|error| format!("无法清理文件系统能力探测文件：{error}"))?;
            drop(directory);
            probe
                .close()
                .map_err(|error| format!("无法清理文件系统能力探测目录：{error}"))?;
            Ok(supported)
        }
        #[cfg(not(windows))]
        {
            Ok(false)
        }
    }

    pub(in crate::installer) fn descendants(&self, relative: &Path) -> Result<Self, String> {
        use std::path::Component;
        let mut path = self.path.clone();
        #[cfg(windows)]
        let mut handles = Vec::new();
        for component in relative.components() {
            let Component::Normal(name) = component else {
                return Err("运行资源目录包含非普通路径段。".into());
            };
            path.push(name);
            #[cfg(windows)]
            {
                let parent = handles
                    .last()
                    .or_else(|| self.handles.last())
                    .ok_or("运行资源目录缺少父句柄")?;
                handles.push(open_or_create_directory(parent, &path)?);
            }
            #[cfg(not(windows))]
            {
                super::super::supervise_destination(&path)?;
                match std::fs::create_dir(&path) {
                    Ok(()) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                    Err(error) => return Err(format!("无法创建运行资源目录：{error}")),
                }
                super::super::supervise_destination(&path)?;
                if !path.is_dir() {
                    return Err("运行资源路径不是目录。".into());
                }
            }
        }
        Ok(Self {
            path,
            #[cfg(windows)]
            handles,
        })
    }
}

#[cfg(windows)]
fn hard_link_unsupported(error: &std::io::Error) -> bool {
    // ERROR_INVALID_FUNCTION 和 ERROR_NOT_SUPPORTED；拒绝访问或路径冲突不能回退。
    matches!(error.raw_os_error(), Some(1 | 50)) || error.kind() == std::io::ErrorKind::Unsupported
}

#[cfg(all(windows, test))]
#[test]
fn 只允许确定不支持硬链接时回退() {
    for code in [1, 50] {
        assert!(hard_link_unsupported(&std::io::Error::from_raw_os_error(
            code
        )));
    }
    for code in [2, 3, 5, 32, 80, 183] {
        assert!(!hard_link_unsupported(&std::io::Error::from_raw_os_error(
            code
        )));
    }
    let root = tempfile::tempdir().unwrap();
    let pinned = PinnedDirectory::existing(root.path()).unwrap();
    let supported = pinned.supports_hard_links().unwrap();
    let source = tempfile::NamedTempFile::new_in(root.path()).unwrap();
    assert_eq!(
        supported,
        std::fs::hard_link(source.path(), root.path().join("link")).is_ok()
    );
}

#[cfg(windows)]
pub(in crate::installer) fn read_staged(path: &Path) -> Result<File, String> {
    use std::os::windows::fs::OpenOptionsExt as _;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(OPEN_REPARSE_POINT)
        .share_mode(1) // 复核及发布时禁止修改内容或改名。
        .open(path)
        .map_err(|error| format!("无法固定临时下载文件：{error}"))?;
    let metadata = file
        .metadata()
        .map_err(|error| format!("无法读取临时文件属性：{error}"))?;
    let info = winapi_util::file::information(&file)
        .map_err(|error| format!("无法核验临时文件硬链接数：{error}"))?;
    if !metadata.is_file()
        || crate::path_safety::is_link_or_reparse(&metadata)
        || info.number_of_links() != 1
    {
        return Err("临时下载文件不是独立的普通文件。".into());
    }
    Ok(file)
}

#[cfg(windows)]
const LIST_AND_READ_ATTRIBUTES: u32 = 1 | 0x80;
#[cfg(windows)]
const OPEN_REPARSE_POINT: u32 = 0x0020_0000;

#[cfg(windows)]
fn open_directory(path: &Path) -> Result<File, String> {
    use std::os::windows::fs::OpenOptionsExt as _;
    let file = std::fs::OpenOptions::new()
        .access_mode(LIST_AND_READ_ATTRIBUTES)
        .share_mode(3) // 不共享删除或改名。
        .custom_flags(OPEN_REPARSE_POINT | 0x0200_0000)
        .open(path)
        .map_err(|e| format!("无法安全打开下载目录 {}：{e}", path.display()))?;
    let metadata = file
        .metadata()
        .map_err(|e| format!("无法读取下载目录属性：{e}"))?;
    if crate::path_safety::is_link_or_reparse(&metadata) || !metadata.is_dir() {
        return Err(format!("下载目录不是安全的普通目录：{}", path.display()));
    }
    Ok(file)
}

#[cfg(windows)]
fn open_or_create_directory(parent: &File, path: &Path) -> Result<File, String> {
    use fs_at::os::windows::OpenOptionsExt as _;
    let name = path.file_name().ok_or("运行资源目录段无效")?;
    let created = fs_at::OpenOptions::default()
        .create_new(true)
        .follow(false)
        .desired_access(LIST_AND_READ_ATTRIBUTES)
        .create_options(OPEN_REPARSE_POINT | 1)
        .open_at(parent, name);
    match created {
        Ok(created) => {
            let pinned = open_directory(path)?;
            let info = |f: &File| {
                winapi_util::file::information(f)
                    .map_err(|e| format!("无法验证运行资源目录身份：{e}"))
            };
            let a = info(&created)?;
            let b = info(&pinned)?;
            if a.file_index() == 0
                || (a.volume_serial_number(), a.file_index())
                    != (b.volume_serial_number(), b.file_index())
            {
                return Err("新建运行资源目录身份发生变化。".into());
            }
            Ok(pinned)
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => open_directory(path),
        Err(error) => Err(format!(
            "无法创建安全的运行资源目录 {}：{error}",
            path.display()
        )),
    }
}
