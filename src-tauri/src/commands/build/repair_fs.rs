//! 启动修复的本地文件边界：先固定目录身份，完整验证后再发布；从不覆盖现有目录项。

use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
#[cfg(windows)]
use std::fs::OpenOptions;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

pub(super) type Hashes = BTreeMap<String, String>;
type Result<T> = std::result::Result<T, String>;
const LOCK: &str = ".mc-launch-repair.lock";
const JOURNAL: &str = "修复记录.jsonl";

fn component(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    let device = ["COM", "LPT"].iter().any(|p| {
        stem.strip_prefix(p).is_some_and(|s| {
            matches!(
                s,
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    });
    !name.is_empty()
        && name.encode_utf16().count() <= 255
        && !name.ends_with([' ', '.'])
        && !name
            .chars()
            .any(|c| c.is_control() || "<>:\"/\\|?*".contains(c))
        && !device
        && !matches!(
            stem.as_str(),
            "CON" | "AUX" | "PRN" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
        )
}
fn jar(name: &str) -> bool {
    component(name)
        && !name.starts_with('.')
        && Path::new(name)
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("jar"))
}
fn script(raw: &str) -> Result<PathBuf> {
    let parts: Vec<_> = raw.split('/').take(34).collect();
    if raw.len() > 1024
        || parts.len() > 32
        || !matches!(
            parts.as_slice(),
            ["kubejs", "startup_scripts" | "server_scripts", _, ..]
        )
        || parts.iter().any(|s| !component(s) || s.starts_with('.'))
        || !Path::new(raw)
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("js"))
    {
        return Err("只允许隔离输出目录内已核验的 KubeJS 服务端或启动脚本。".into());
    }
    Ok(parts.iter().collect())
}
fn session_dir(root: &Path, attempt: &str) -> Result<PathBuf> {
    if attempt.is_empty()
        || attempt.len() > 96
        || !attempt
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err("启动轮次标识无效。".into());
    }
    Ok(root.join(format!(".mc-repair-{attempt}")))
}
fn round_dir(base: &Path, round: usize) -> PathBuf {
    base.join(format!("轮次-{round}"))
}
fn shown(a: &Path, b: &Path) -> (String, String) {
    (a.display().to_string(), b.display().to_string())
}
fn cancelled(cancel: &dyn Fn() -> bool) -> Result<()> {
    if cancel() {
        Err("操作已取消。".into())
    } else {
        Ok(())
    }
}

#[cfg(windows)]
mod platform {
    use super::{File, OpenOptions, Path, Result, component, io};
    use fs_at::os::windows::{FileExt as _, OpenOptionsExt as _};
    use std::os::windows::fs::OpenOptionsExt as _;
    use std::path::{Component, Prefix};

    const READ_ATTRIBUTES: u32 = 0x80;
    const DELETE: u32 = 0x0001_0000;
    const READ: u32 = 0x8000_0000;
    const WRITE: u32 = 0x4000_0000;
    const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const BACKUP_SEMANTICS: u32 = 0x0200_0000;
    // 普通源文件和暂存文件拒绝共享写入及删除，防止复核期间更换内容或目录项。
    fn options(access: u32, flags: u32) -> OpenOptions {
        let mut o = OpenOptions::new();
        o.access_mode(access)
            .custom_flags(OPEN_REPARSE_POINT | flags)
            .share_mode(1);
        o
    }
    pub(super) fn root_path(p: &Path) -> bool {
        p.is_absolute()
            && matches!(p.components().next(),Some(Component::Prefix(v)) if matches!(v.kind(),Prefix::Disk(_)|Prefix::VerbatimDisk(_)))
            && p.components().all(|c| match c {
                Component::Normal(v) => v.to_str().is_some_and(component),
                Component::RootDir | Component::Prefix(_) => true,
                _ => false,
            })
    }
    pub(super) fn directory(p: &Path) -> io::Result<File> {
        // 仅 FILE_READ_ATTRIBUTES 的句柄不参与 Windows 共享检查，必须同时打开目录列举权。
        const LIST_DIRECTORY: u32 = 1;
        options(READ_ATTRIBUTES | LIST_DIRECTORY, BACKUP_SEMANTICS)
            .share_mode(3)
            .open(p)
    }
    pub(super) fn create_directory(parent: &File, p: &Path) -> Result<File> {
        // 在父句柄下原子创建目录并取得可查询身份的只读句柄。NT 创建标志
        // FILE_DIRECTORY_FILE=1、FILE_OPEN_REPARSE_POINT=0x00200000。
        let created = fs_at::OpenOptions::default()
            .create_new(true)
            .follow(false)
            .desired_access(READ_ATTRIBUTES | 1)
            .create_options(OPEN_REPARSE_POINT | 1)
            .open_at(parent, p.file_name().ok_or("工作目录名称无效")?)
            .map_err(|e| {
                format!(
                    "无法独占创建修复目录 {}（已有目录不会复用）：{e}",
                    p.display()
                )
            })?;
        // 原对象保持存活直到交接完成，不会在比对时复用文件号。
        let pinned = directory(p).map_err(|e| format!("无法固定新建修复目录：{e}"))?;
        super::plain(&pinned, true)?;
        if id(&created)? != id(&pinned)? {
            return Err("新建修复目录已被替换。".into());
        }
        Ok(pinned)
    }
    pub(super) fn id(file: &File) -> Result<(u64, u64)> {
        let info =
            winapi_util::file::information(file).map_err(|e| format!("无法确定目录身份：{e}"))?;
        if info.file_index() == 0 {
            return Err("文件系统不提供可核验的目录身份。".into());
        }
        Ok((info.volume_serial_number(), info.file_index()))
    }
    pub(super) fn links(f: &File) -> Result<u64> {
        winapi_util::file::information(f)
            .map(|i| i.number_of_links())
            .map_err(|e| format!("无法检查文件硬链接：{e}"))
    }
    pub(super) fn open(p: &Path, removing: bool) -> io::Result<File> {
        options(READ | if removing { DELETE } else { 0 }, 0).open(p)
    }
    pub(super) fn create(p: &Path, removable: bool) -> io::Result<File> {
        options(READ | WRITE | if removable { DELETE } else { 0 }, 0)
            .write(true)
            .create_new(true)
            .open(p)
    }
    pub(super) fn lock(p: &Path) -> io::Result<File> {
        // 只读打开既有哨兵；任何内容、链接或特殊文件都不会被截断。
        match create(p, false) {
            Ok(f) => {
                f.try_lock().map_err(io::Error::other)?;
                Ok(f)
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                let f = open(p, false)?;
                f.try_lock().map_err(io::Error::other)?;
                Ok(f)
            }
            Err(e) => Err(e),
        }
    }
    pub(super) fn unlink(f: File) -> Result<()> {
        f.delete_by_handle()
            .map_err(|(_, e)| format!("无法撤出已核验的文件：{e}"))
    }
    pub(super) fn publish(stage: &File, stage_path: &Path, to: &Path) -> Result<File> {
        // 新增的是已验证暂存副本的目录项；不对既有目标或客户端原文件建硬链接。
        // 暂存句柄在此期间拒绝改名、删除和写入，硬链接创建本身拒绝覆盖。
        std::fs::hard_link(stage_path, to)
            .map_err(|e| format!("发布 {} 失败，未覆盖原有文件：{e}", to.display()))?;
        let target = options(READ, 0)
            .share_mode(7)
            .open(to)
            .map_err(|e| format!("目标已发布到 {} 但无法核验，原件未撤出：{e}", to.display()))?;
        if id(stage)? != id(&target)? {
            return Err(format!(
                "目标 {} 已变化，原件未撤出；请人工核对。",
                to.display()
            ));
        }
        Ok(target)
    }
}

// 其他平台不降级到按路径删除或覆盖式改名。
#[cfg(not(windows))]
mod platform {
    use super::{File, Path, Result, io};
    const UNSUPPORTED: &str = "当前平台不支持安全的启动修复文件事务。";
    pub(super) fn enabled() -> Result<()> {
        Err(UNSUPPORTED.into())
    }
    pub(super) fn root_path(_: &Path) -> bool {
        false
    }
    pub(super) fn directory(_: &Path) -> io::Result<File> {
        Err(io::Error::other(UNSUPPORTED))
    }
    pub(super) fn create_directory(_: &File, _: &Path) -> Result<File> {
        Err(UNSUPPORTED.into())
    }
    pub(super) fn id(_: &File) -> Result<(u64, u64)> {
        Err(UNSUPPORTED.into())
    }
    pub(super) fn links(_: &File) -> Result<u64> {
        Err(UNSUPPORTED.into())
    }
    pub(super) fn open(_: &Path, _: bool) -> io::Result<File> {
        Err(io::Error::other(UNSUPPORTED))
    }
    pub(super) fn create(_: &Path, _: bool) -> io::Result<File> {
        Err(io::Error::other(UNSUPPORTED))
    }
    pub(super) fn lock(_: &Path) -> io::Result<File> {
        Err(io::Error::other(UNSUPPORTED))
    }
    pub(super) fn unlink(_: File) -> Result<()> {
        Err(UNSUPPORTED.into())
    }
    pub(super) fn publish(_: &File, _: &Path, _: &Path) -> Result<File> {
        Err(UNSUPPORTED.into())
    }
}

fn plain(f: &File, directory: bool) -> Result<()> {
    let m = f
        .metadata()
        .map_err(|e| format!("无法检查已打开的修复路径：{e}"))?;
    if crate::path_safety::is_link_or_reparse(&m)
        || (if directory { !m.is_dir() } else { !m.is_file() })
    {
        return Err("修复路径不是普通文件或目录，或包含重解析点。".into());
    }
    Ok(())
}
fn open_data(p: &Path, removing: bool, owned: bool) -> Result<File> {
    let f =
        platform::open(p, removing).map_err(|e| format!("无法安全打开 {}：{e}", p.display()))?;
    plain(&f, false)?;
    if owned && platform::links(&f)? != 1 {
        return Err("输出文件存在其他硬链接，已停止修复。".into());
    }
    if removing
        && f.metadata()
            .map_err(|e| e.to_string())?
            .permissions()
            .readonly()
    {
        return Err("目标文件为只读，未修改其属性。".into());
    }
    Ok(f)
}
#[derive(Debug)]
struct Chain(Vec<File>);
impl Chain {
    fn open(path: &Path) -> Result<Self> {
        if !platform::root_path(path) {
            return Err("修复只接受本地磁盘上的安全绝对路径。".into());
        }
        let mut dirs = Vec::new();
        for p in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
            let f =
                platform::directory(p).map_err(|e| format!("无法固定目录 {}：{e}", p.display()))?;
            plain(&f, true)?;
            dirs.push(f);
        }
        Ok(Self(dirs))
    }
    fn last(&self) -> Result<&File> {
        self.0.last().ok_or_else(|| "目录身份缺失。".into())
    }
    fn includes(&self, other: &File) -> Result<bool> {
        let id = platform::id(other)?;
        for f in &self.0 {
            if platform::id(f)? == id {
                return Ok(true);
            }
        }
        Ok(false)
    }
}
#[derive(Debug)]
pub(super) struct Roots {
    out: Chain,
    client: Chain,
}
pub(super) fn pin_roots(root: &Path, client: &Path) -> Result<Roots> {
    #[cfg(not(windows))]
    platform::enabled()?;
    let out = Chain::open(&root.join("mods"))?;
    let input = Chain::open(&client.join("mods"))?;
    // 最后一层是 mods，倒数第二层为实例根；同时检查短路径、大小写和卷别名。
    let out_root = out.0.iter().rev().nth(1).ok_or("缺少输出根身份")?;
    let client_root = input.0.iter().rev().nth(1).ok_or("缺少客户端根身份")?;
    if out.includes(client_root)? || input.includes(out_root)? {
        return Err("修复输出目录与客户端来源重叠。".into());
    }
    Ok(Roots { out, client: input })
}

fn stream(
    f: &mut File,
    mut to: impl Write,
    expected: &str,
    cancel: &dyn Fn() -> bool,
) -> Result<()> {
    if expected.len() != 64 || !expected.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("模组或脚本缺少完整 SHA-256。".into());
    }
    const LIMIT: u64 = 512 * 1024 * 1024;
    let size = f
        .metadata()
        .map_err(|e| format!("无法核实文件大小：{e}"))?
        .len();
    if size > LIMIT {
        return Err("文件超过单次修复 512 MiB 上限。".into());
    }
    let mut hash = Sha256::new();
    let total =
        match triage_sources::stream_hash::read_limited(f, 64 * 1024, size, cancel, |bytes| {
            hash.update(bytes);
            to.write_all(bytes)
                .map_err(|error| format!("写入独立副本失败：{error}"))
        }) {
            Ok(total) => total,
            Err(triage_sources::stream_hash::StreamError::Cancelled) => {
                return Err("操作已取消".into());
            }
            Err(triage_sources::stream_hash::StreamError::LimitExceeded) => {
                return Err("文件在核验期间变长。".into());
            }
            Err(triage_sources::stream_hash::StreamError::Io(error)) => {
                return Err(format!("无法读取已固定的文件：{error}"));
            }
            Err(triage_sources::stream_hash::StreamError::Visit(error)) => return Err(error),
        };
    if size != total || !crate::output::digest_hex(&hash.finalize()).eq_ignore_ascii_case(expected)
    {
        return Err("文件 SHA-256 与本轮记录不符。".into());
    }
    cancelled(cancel)
}

pub(super) fn verify_mods(
    root: &Path,
    client: &Path,
    active: &Hashes,
    cancel: &dyn Fn() -> bool,
) -> Result<()> {
    let _roots = pin_roots(root, client)?;
    let mut seen = BTreeSet::new();
    cancelled(cancel)?;
    for item in fs::read_dir(root.join("mods")).map_err(|e| format!("无法读取输出模组目录：{e}"))?
    {
        cancelled(cancel)?;
        let item = item.map_err(|e| format!("无法核验输出模组条目：{e}"))?;
        let name = item
            .file_name()
            .into_string()
            .map_err(|_| "模组目录含无法识别的文件名")?;
        let expected = active
            .get(&name)
            .filter(|_| jar(&name))
            .ok_or_else(|| format!("输出 mods 存在未知文件或子目录：{name}"))?;
        if !seen.insert(name) {
            return Err("输出模组名称重复。".into());
        }
        stream(
            &mut open_data(&item.path(), false, true)?,
            io::sink(),
            expected,
            cancel,
        )?;
    }
    if seen.len() != active.len() {
        return Err("输出模组集合与本轮记录不符，存在缺失项。".into());
    }
    cancelled(cancel)
}

pub(super) struct Store {
    root: PathBuf,
    client: PathBuf,
    base: PathBuf,
    roots: Roots,
    dir: File,
    _lock: File,
    log: File,
    rounds: BTreeMap<usize, File>,
}
impl Store {
    pub(super) fn new(root: &Path, client: &Path, attempt: &str) -> Result<Self> {
        let base = session_dir(root, attempt)?;
        let roots = pin_roots(root, client)?;
        let lock = platform::lock(&root.join(LOCK))
            .map_err(|e| format!("无法独占修复输出目录（其他修复可能正在运行）：{e}"))?;
        plain(&lock, false)?;
        if platform::links(&lock)? != 1 || lock.metadata().map_err(|e| e.to_string())?.len() != 0 {
            return Err("修复锁文件异常，已停止。".into());
        }
        let root_dir = roots.out.0.iter().rev().nth(1).ok_or("缺少输出根目录")?;
        let dir = platform::create_directory(root_dir, &base)?;
        let log = platform::create(&base.join(JOURNAL), false)
            .map_err(|e| format!("无法独占创建修复日志：{e}"))?;
        Ok(Self {
            root: root.into(),
            client: client.into(),
            base,
            roots,
            dir,
            _lock: lock,
            log,
            rounds: BTreeMap::new(),
        })
    }
    pub(super) fn log_path(&self) -> PathBuf {
        self.base.join(JOURNAL)
    }
    pub(super) fn record(&mut self, event: &Value) -> Result<()> {
        if platform::links(&self.log)? != 1 {
            return Err("修复日志存在其他硬链接，已停止写入。".into());
        }
        let mut data = serde_json::to_vec(event).map_err(|e| format!("编码修复日志失败：{e}"))?;
        data.push(b'\n');
        self.log
            .write_all(&data)
            .and_then(|()| self.log.sync_all())
            .map_err(|e| format!("无法同步保存修复日志：{e}"))
    }
    pub(super) fn locations(
        root: &Path,
        client: &Path,
        attempt: &str,
        round: usize,
        restore: bool,
        name: &str,
    ) -> (String, String) {
        let Ok(base) = session_dir(root, attempt) else {
            return Default::default();
        };
        if !jar(name) {
            return Default::default();
        }
        let target = root.join("mods").join(name);
        if restore {
            shown(&client.join("mods").join(name), &target)
        } else {
            shown(&target, &round_dir(&base, round).join(name))
        }
    }
    pub(super) fn script_locations(
        root: &Path,
        attempt: &str,
        round: usize,
        path: &str,
    ) -> (String, String) {
        let (Ok(base), Ok(rel)) = (session_dir(root, attempt), script(path)) else {
            return Default::default();
        };
        let Some(leaf) = rel.file_name() else {
            return Default::default();
        };
        shown(&root.join(&rel), &round_dir(&base, round).join(leaf))
    }
    fn check_client(&self, client: &Path) -> Result<()> {
        if self.client != client {
            let current = Chain::open(&client.join("mods"))?;
            if platform::id(current.last()?)? != platform::id(self.roots.client.last()?)? {
                return Err("修复客户端与生成记录不一致。".into());
            }
        }
        Ok(())
    }
    fn prepare(&mut self, round: usize, undo: bool) -> Result<PathBuf> {
        let path = round_dir(&self.base, round);
        if undo {
            if !self.rounds.contains_key(&round) {
                return Err("本次修复没有对应的可撤销轮次。".into());
            }
        } else {
            let dir = platform::create_directory(&self.dir, &path)?;
            self.rounds.insert(round, dir);
        }
        Ok(path)
    }
    #[expect(
        clippy::too_many_arguments,
        reason = "轮次、方向与摘要分别绑定已确认的修复动作"
    )]
    pub(super) fn change(
        &mut self,
        client: &Path,
        round: usize,
        restore: bool,
        undo: bool,
        name: &str,
        sha256: &str,
        cancel: &dyn Fn() -> bool,
    ) -> Result<()> {
        if !jar(name) {
            return Err("修复只接受单个安全模组文件名。".into());
        }
        self.check_client(client)?;
        cancelled(cancel)?;
        let side = self.prepare(round, undo)?;
        let active = self.root.join("mods").join(name);
        let backup = side.join(name);
        let (from, to, remove) = match (restore, undo) {
            (true, false) => (self.client.join("mods").join(name), active, false),
            (false, true) => (backup, active, true),
            _ => (active, backup, true),
        };
        transfer(&from, &to, &side, remove, undo, sha256, cancel)
    }
    pub(super) fn change_script(
        &mut self,
        client: &Path,
        round: usize,
        undo: bool,
        path: &str,
        sha256: &str,
        cancel: &dyn Fn() -> bool,
    ) -> Result<()> {
        let rel = script(path)?;
        self.check_client(client)?;
        cancelled(cancel)?;
        let active = self.root.join(&rel);
        let _parents = Chain::open(active.parent().ok_or("脚本路径无效")?)?;
        let side = self.prepare(round, undo)?;
        let backup = side.join(rel.file_name().ok_or("脚本名称无效")?);
        let (from, to) = if undo {
            (&backup, &active)
        } else {
            (&active, &backup)
        };
        transfer(from, to, &side, true, undo, sha256, cancel)
    }
}

fn transfer(
    from: &Path,
    to: &Path,
    side: &Path,
    remove: bool,
    undo: bool,
    sha: &str,
    cancel: &dyn Fn() -> bool,
) -> Result<()> {
    let mut source = open_data(from, remove, remove)?;
    // 暂存位从不位于加载目录；崩溃时不可能留下半个可加载的文件。
    static STAGES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let seq = STAGES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let stage_path = side.join(format!("{}-{seq}.part", if undo { "撤销" } else { "应用" }));
    let mut stage = platform::create(&stage_path, true)
        .map_err(|e| format!("无法独占创建修复暂存文件：{e}"))?;
    let publish = (|| {
        stream(&mut source, &mut stage, sha, cancel)?;
        stage
            .sync_all()
            .map_err(|e| format!("无法同步修复副本：{e}"))?;
        cancelled(cancel)?;
        Ok(())
    })();
    if let Err(e) = publish {
        return match platform::unlink(stage) {
            Ok(()) => Err(e),
            Err(c) => Err(format!("{e}；暂存保留在 {}：{c}", stage_path.display())),
        };
    }
    // 从这里开始不再采纳取消。无覆盖发布后，旧暂存目录项与已发布目录项共存。
    let verified = platform::publish(&stage, &stage_path, to)
        .map_err(|e| format!("{e}；请核对暂存 {}；原件未撤出。", stage_path.display()))?;
    platform::unlink(stage).map_err(|e| {
        format!(
            "完整副本已发布到 {}，但未能收回暂存 {}；原件未撤出：{e}",
            to.display(),
            stage_path.display()
        )
    })?;
    // 换成禁止删除及写入共享的目标句柄；后续只对已验证原件的句柄进行摘除。
    let mut pinned = open_data(to, false, true)?;
    if platform::id(&verified)? != platform::id(&pinned)? {
        return Err("目标文件已被替换，原件未撤出。".into());
    }
    stream(&mut pinned, io::sink(), sha, &|| false)
        .map_err(|e| format!("目标 {} 已发布但复核失败，原件未撤出：{e}", to.display()))?;
    if remove {
        platform::unlink(source).map_err(|e| {
            format!(
                "完整副本已发布到 {}；未能撤出 {}，请人工核查：{e}",
                to.display(),
                from.display()
            )
        })?;
    }
    Ok(())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::cell::Cell;
    use tempfile::TempDir;
    struct Fixture {
        _tmp: TempDir,
        client: PathBuf,
        out: PathBuf,
    }
    impl Fixture {
        fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let client = tmp.path().join("客户端");
            let out = tmp.path().join("服务端");
            for p in [&client, &out] {
                fs::create_dir_all(p.join("mods")).unwrap();
            }
            Self {
                _tmp: tmp,
                client,
                out,
            }
        }
        fn store(&self) -> Store {
            Store::new(&self.out, &self.client, "round-1").unwrap()
        }
    }
    fn sha(bytes: &[u8]) -> String {
        crate::output::digest_hex(&Sha256::digest(bytes))
    }
    const NAME: &str = "合成测试.JAR";
    #[test]
    fn restore_and_undo_never_modify_client() {
        let f = Fixture::new();
        let src = f.client.join("mods").join(NAME);
        let dst = f.out.join("mods").join(NAME);
        fs::write(&src, b"a").unwrap();
        let mut store = f.store();
        let expected = sha(b"a");
        store.record(&serde_json::json!({"类型":"意图"})).unwrap();
        store
            .change(&f.client, 1, true, false, NAME, &expected, &|| false)
            .unwrap();
        fs::write(&src, b"b").unwrap();
        assert_eq!(fs::read(&dst).unwrap(), b"a");
        store
            .change(&f.client, 1, true, true, NAME, &expected, &|| false)
            .unwrap();
        assert!(!dst.exists());
        assert_eq!(fs::read(&src).unwrap(), b"b");
        assert_eq!(
            fs::read(round_dir(&store.base, 1).join(NAME)).unwrap(),
            b"a"
        );
        let log = store.log_path();
        drop(store);
        assert!(fs::read_to_string(log).unwrap().contains("意图"));
    }
    #[test]
    fn quarantine_round_trip_and_no_clobber() {
        let f = Fixture::new();
        let dst = f.out.join("mods").join(NAME);
        fs::write(&dst, b"a").unwrap();
        let mut store = f.store();
        store
            .change(&f.client, 1, false, false, NAME, &sha(b"a"), &|| false)
            .unwrap();
        assert!(!dst.exists());
        fs::write(&dst, b"occupied").unwrap();
        let err = store
            .change(&f.client, 1, false, true, NAME, &sha(b"a"), &|| false)
            .unwrap_err();
        assert!(err.contains("未覆盖"), "{err}");
        assert_eq!(fs::read(&dst).unwrap(), b"occupied");
        assert_eq!(
            fs::read(round_dir(&store.base, 1).join(NAME)).unwrap(),
            b"a"
        );
        fs::remove_file(&dst).unwrap();
        store
            .change(&f.client, 1, false, true, NAME, &sha(b"a"), &|| false)
            .unwrap();
        assert_eq!(fs::read(&dst).unwrap(), b"a");
    }
    #[test]
    fn nested_script_only_moves_the_confirmed_file() {
        let f = Fixture::new();
        let rel = "kubejs/startup_scripts/配方/一.js";
        let p = f.out.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, b"example").unwrap();
        fs::write(p.with_file_name("二.js"), b"keep").unwrap();
        let mut store = f.store();
        for bad in [
            "kubejs/startup_scripts/../../config.js",
            "kubejs/startup_scripts/x.js:隐蔽",
            "kubejs/client_scripts/no.js",
            "kubejs/server_scripts/COM¹.txt/x.js",
            "kubejs/server_scripts/./x.js",
            "kubejs/startup_scripts/.dir/x.js",
        ] {
            assert!(
                store
                    .change_script(&f.client, 1, false, bad, &sha(b"example"), &|| false)
                    .unwrap_err()
                    .contains("KubeJS")
            );
        }
        store
            .change_script(&f.client, 1, false, rel, &sha(b"example"), &|| false)
            .unwrap();
        assert!(!p.exists());
        assert_eq!(fs::read(p.with_file_name("二.js")).unwrap(), b"keep");
        store
            .change_script(&f.client, 1, true, rel, &sha(b"example"), &|| false)
            .unwrap();
        assert_eq!(fs::read(p).unwrap(), b"example");
    }
    #[test]
    fn lock_root_pin_and_exclusive_attempt() {
        let f = Fixture::new();
        let store = f.store();
        assert!(
            Store::new(&f.out, &f.client, "round-2")
                .err()
                .unwrap()
                .contains("独占")
        );
        assert!(fs::rename(&f.out, f.out.with_file_name("替换")).is_err());
        assert!(fs::rename(f.out.join("mods"), f.out.join("替换")).is_err());
        drop(store);
        assert!(
            Store::new(&f.out, &f.client, "round-1")
                .err()
                .unwrap()
                .contains("不会复用")
        );
        let store = Store::new(&f.out, &f.client, "round-2").unwrap();
        drop(store);
        assert!(
            pin_roots(&f.client, &f.client)
                .unwrap_err()
                .contains("重叠")
        );
    }
    #[test]
    fn verify_exact_names_hashes_and_no_hidden_or_nested_files() {
        let f = Fixture::new();
        let mods = f.out.join("mods");
        let dst = mods.join(NAME);
        fs::write(&dst, b"a").unwrap();
        let active = Hashes::from([(NAME.to_owned(), sha(b"a"))]);
        verify_mods(&f.out, &f.client, &active, &|| false).unwrap();
        fs::create_dir(mods.join(".隐藏")).unwrap();
        assert!(
            verify_mods(&f.out, &f.client, &active, &|| false)
                .unwrap_err()
                .contains("未知")
        );
        fs::remove_dir(mods.join(".隐藏")).unwrap();
        fs::write(&dst, b"b").unwrap();
        assert!(
            verify_mods(&f.out, &f.client, &active, &|| false)
                .unwrap_err()
                .contains("SHA-256")
        );
        fs::remove_file(&dst).unwrap();
        assert!(
            verify_mods(&f.out, &f.client, &active, &|| false)
                .unwrap_err()
                .contains("缺失")
        );
    }
    #[test]
    fn hardened_paths_and_client_hardlinks_are_refused() {
        let f = Fixture::new();
        let src = f.client.join("mods").join(NAME);
        let dst = f.out.join("mods").join(NAME);
        fs::write(&src, b"original").unwrap();
        fs::hard_link(&src, &dst).unwrap();
        let mut store = f.store();
        let expected = sha(b"original");
        for bad in [
            "../other.jar",
            "C:x.jar",
            "foo\\bar.jar",
            "NUL.jar",
            "x.jar:hidden.jar",
            ".hidden.jar",
        ] {
            assert!(
                store
                    .change(&f.client, 1, false, false, bad, &expected, &|| false)
                    .unwrap_err()
                    .contains("文件名")
            );
        }
        assert!(
            store
                .change(&f.client, 1, false, false, NAME, &expected, &|| false)
                .unwrap_err()
                .contains("硬链接")
        );
        assert_eq!(fs::read(&src).unwrap(), b"original");
        assert_eq!(fs::read(&dst).unwrap(), b"original");
    }
    #[test]
    fn rejects_junction_in_source_or_script_parent() {
        let f = Fixture::new();
        let alias = f.client.with_file_name("目录联接");
        let link = |p: &Path| {
            let s = crate::proc::hidden("cmd.exe")
                .args(["/D", "/C", "mklink", "/J"])
                .arg(p)
                .arg(&f.client)
                .status()
                .unwrap();
            assert!(s.success());
        };
        link(&alias);
        assert!(pin_roots(&f.out, &alias).unwrap_err().contains("重解析"));
        let mut store = f.store();
        let scripts = f.out.join("kubejs").join("server_scripts");
        fs::create_dir_all(&scripts).unwrap();
        link(&scripts.join("引用"));
        fs::write(f.client.join("保持.js"), b"original").unwrap();
        let e = store
            .change_script(
                &f.client,
                1,
                false,
                "kubejs/server_scripts/引用/保持.js",
                &sha(b"original"),
                &|| false,
            )
            .unwrap_err();
        assert!(e.contains("重解析"), "{e}");
        assert_eq!(fs::read(f.client.join("保持.js")).unwrap(), b"original");
    }
    #[test]
    fn bad_hash_and_cancel_do_not_publish_or_remove() {
        let f = Fixture::new();
        let dst = f.out.join("mods").join(NAME);
        let bytes = vec![1; 200_000];
        fs::write(&dst, &bytes).unwrap();
        let mut store = f.store();
        assert!(
            store
                .change(&f.client, 1, false, false, NAME, &sha(b"x"), &|| false)
                .unwrap_err()
                .contains("SHA-256")
        );
        assert!(!round_dir(&store.base, 1).join(NAME).exists());
        let count = Cell::new(0);
        let err = store
            .change(&f.client, 2, false, false, NAME, &sha(&bytes), &|| {
                count.set(count.get() + 1);
                count.get() > 2
            })
            .unwrap_err();
        assert!(err.contains("取消"));
        assert_eq!(fs::read(dst).unwrap(), bytes);
        assert!(!round_dir(&store.base, 2).join(NAME).exists());
    }
}
