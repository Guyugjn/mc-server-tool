use std::ffi::{OsStr, OsString};
use std::fs::{File, Metadata};
use std::io;
use std::path::{Path, PathBuf};

pub(super) const MAX_SCANNED_FILES: usize = 32_768;

pub(super) struct Folder {
    path: PathBuf,
    #[cfg(windows)]
    _ancestors: Vec<File>,
    #[cfg(unix)]
    root: File,
}

#[derive(Clone, Copy)]
pub(super) enum Access {
    Database,
    Legacy,
}

fn checked_directory(file: &File) -> io::Result<()> {
    let metadata = file.metadata()?;
    if metadata.is_dir() && !is_link(&metadata) {
        Ok(())
    } else {
        Err(io::Error::other("查询缓存不接受链接或非普通目录"))
    }
}

#[cfg(windows)]
fn is_link(meta: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    meta.file_attributes() & 0x400 != 0
}

#[cfg(unix)]
fn is_link(meta: &Metadata) -> bool {
    meta.file_type().is_symlink()
}

#[cfg(windows)]
fn link_count(file: &File, _: &Metadata) -> io::Result<u64> {
    winapi_util::file::information(file).map(|info| info.number_of_links())
}

#[cfg(unix)]
fn link_count(_: &File, meta: &Metadata) -> io::Result<u64> {
    use std::os::unix::fs::MetadataExt;
    Ok(meta.nlink())
}

impl Folder {
    pub(super) fn open(path: &Path, create: bool) -> io::Result<Self> {
        if path
            .components()
            .any(|part| part == std::path::Component::ParentDir)
        {
            return Err(io::Error::other("查询缓存目录不接受上级目录组件"));
        }
        Self::open_absolute(std::path::absolute(path)?, create)
    }

    #[cfg(windows)]
    fn open_absolute(path: PathBuf, create: bool) -> io::Result<Self> {
        use std::fs::OpenOptions;
        use std::os::windows::fs::OpenOptionsExt;
        const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        const BACKUP_SEMANTICS: u32 = 0x0200_0000;
        let mut chain: Vec<_> = path.ancestors().filter(|part| part.has_root()).collect();
        chain.reverse();
        let mut handles = Vec::with_capacity(chain.len());
        for part in chain {
            let mut options = OpenOptions::new();
            options
                .read(true)
                .share_mode(3)
                .custom_flags(OPEN_REPARSE_POINT | BACKUP_SEMANTICS);
            let handle = match options.open(part) {
                Err(error)
                    if create && error.kind() == io::ErrorKind::NotFound && !handles.is_empty() =>
                {
                    match std::fs::create_dir(part) {
                        Ok(()) => {}
                        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                        Err(error) => return Err(error),
                    }
                    options.open(part)?
                }
                value => value?,
            };
            checked_directory(&handle)?;
            handles.push(handle);
        }
        if handles.is_empty() {
            return Err(io::Error::other("无法固定查询缓存目录"));
        }
        Ok(Self {
            path,
            _ancestors: handles,
        })
    }

    #[cfg(unix)]
    fn open_absolute(path: PathBuf, create: bool) -> io::Result<Self> {
        use rustix::fs::{Mode, OFlags, mkdirat, openat};
        use std::path::Component;
        let mut root = File::open("/")?;
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        for part in path.components() {
            let Component::Normal(name) = part else {
                continue;
            };
            let next = match openat(&root, name, flags, Mode::empty()) {
                Err(rustix::io::Errno::NOENT) if create => {
                    match mkdirat(&root, name, Mode::RWXU) {
                        Ok(()) | Err(rustix::io::Errno::EXIST) => {}
                        Err(error) => return Err(error.into()),
                    }
                    openat(&root, name, flags, Mode::empty())?
                }
                value => value?,
            };
            root = File::from(next);
        }
        checked_directory(&root)?;
        Ok(Self { path, root })
    }

    pub(super) fn stage(&self) -> io::Result<tempfile::NamedTempFile> {
        tempfile::Builder::new()
            .prefix(".query-cache-init-")
            .tempfile_in(&self.path)
    }

    pub(super) fn database_path(&self, name: &OsStr) -> PathBuf {
        self.path.join(name)
    }

    #[cfg(windows)]
    pub(super) fn entries(&self) -> io::Result<impl Iterator<Item = io::Result<OsString>>> {
        Ok(std::fs::read_dir(&self.path)?.map(|item| item.map(|item| item.file_name())))
    }

    #[cfg(unix)]
    pub(super) fn entries(&self) -> io::Result<impl Iterator<Item = io::Result<OsString>>> {
        use std::os::unix::ffi::OsStrExt;
        Ok(rustix::fs::Dir::read_from(&self.root)?.map(|item| {
            item.map(|item| OsStr::from_bytes(item.file_name().to_bytes()).to_owned())
                .map_err(Into::into)
        }))
    }

    pub(super) fn file(&self, name: &OsStr, access: Access) -> io::Result<(File, Metadata)> {
        let file = self.open_file(name, access)?;
        let metadata = file.metadata()?;
        if !metadata.is_file() || is_link(&metadata) || link_count(&file, &metadata)? != 1 {
            return Err(io::Error::other("查询缓存文件不是独立的普通文件"));
        }
        Ok((file, metadata))
    }

    #[cfg(windows)]
    fn open_file(&self, name: &OsStr, access: Access) -> io::Result<File> {
        use std::fs::OpenOptions;
        use std::os::windows::fs::OpenOptionsExt;
        const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        const GENERIC_READ: u32 = 0x8000_0000;
        const DELETE: u32 = 0x0001_0000;
        let mut options = OpenOptions::new();
        options.read(true).custom_flags(OPEN_REPARSE_POINT);
        match access {
            Access::Legacy => options.access_mode(GENERIC_READ | DELETE).share_mode(1),
            Access::Database => options.write(true).share_mode(3),
        };
        options.open(self.path.join(name))
    }

    #[cfg(unix)]
    fn open_file(&self, name: &OsStr, access: Access) -> io::Result<File> {
        use rustix::fs::{Mode, OFlags, openat};
        let mut flags = OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK | OFlags::NOCTTY;
        flags |= match access {
            Access::Legacy => OFlags::RDONLY,
            Access::Database => OFlags::RDWR,
        };
        Ok(File::from(openat(
            &self.root,
            name,
            flags,
            Mode::RUSR | Mode::WUSR,
        )?))
    }
}

#[cfg(windows)]
pub(super) fn remove_legacy(file: File) -> io::Result<()> {
    use fs_at::os::windows::FileExt as _;
    let metadata = file.metadata()?;
    if !metadata.is_file() || is_link(&metadata) || link_count(&file, &metadata)? != 1 {
        return Err(io::Error::other("旧查询缓存已不再是独立的普通文件"));
    }
    file.delete_by_handle().map_err(|(_, error)| error)
}

#[cfg(unix)]
pub(super) fn remove_legacy(_: File) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "当前平台不支持按已核验句柄删除旧查询缓存",
    ))
}
