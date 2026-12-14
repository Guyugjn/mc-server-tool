//! 跨扫描复用明确的本地判定。历史结果、远程响应、依赖救援、人工改判从不作为输入。

use super::ScanRequest;
use crate::scan_files::{digest_open_file, id_for_path};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, Write};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};
use triage_core::{Confidence, EvidenceKind, Loader, ModProfile, SideRequirement};

const FILE: &str = "local-decisions-v1.json";
const TEMP: &str = "local-decisions-v1.tmp";
// 解析器、侧别或档案语义变化时递增；程序版本也参与作用域。
const POLICY: u32 = 3;
const ENTRIES: usize = 1024;
const ENTRY_BYTES: usize = 12 * 1024;
const FILE_BYTES: u64 = 16 * 1024 * 1024;
const REVISIONS: usize = 4;

pub(crate) fn owns_file(path: &Path) -> bool {
    matches!(path.file_name().and_then(|n| n.to_str()), Some(FILE | TEMP))
}

fn now() -> io::Result<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| d.as_millis().try_into().ok())
        .ok_or_else(|| io::Error::other("无法核对判定记忆时间"))
}

fn fingerprint(value: &impl Serialize) -> io::Result<String> {
    use std::fmt::Write as _;
    let hash = Sha256::digest(serde_json::to_vec(value)?);
    Ok(hash
        .iter()
        .fold(String::with_capacity(64), |mut text, byte| {
            write!(text, "{byte:02x}").expect("向字符串写入不会失败");
            text
        }))
}

pub(crate) fn scope(req: &ScanRequest) -> io::Result<String> {
    fingerprint(&(
        POLICY,
        env!("CARGO_PKG_VERSION"),
        &req.rules,
        req.scan_mode,
        req.recheck,
        &req.source_ids,
        &req.client_list,
    ))
}

fn eligible(profile: &ModProfile) -> bool {
    let [item] = profile.verdict.supporting.as_slice() else {
        return false;
    };
    profile.readable
        && profile.descriptor_read
        && profile.read_error.is_none()
        && profile.warnings.is_empty()
        && !profile.overridden
        && !profile.mod_id.trim().is_empty()
        && !profile.version.trim().is_empty()
        && profile.loader != Loader::Unknown
        && profile.metadata_origin.is_some()
        && profile.nested_jars == 0
        && profile.bundled_mods.is_empty()
        && profile
            .file_sha256
            .as_deref()
            .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        && profile.verdict.dissenting.is_empty()
        && profile.verdict.inconclusive.is_empty()
        && item.provider == "local-metadata"
        && item.kind == EvidenceKind::Data
        && item.confidence == Confidence::Certain
        && profile.verdict.requirement != SideRequirement::Unresolved
        && item.supports == Some(profile.verdict.requirement)
}

/// 首次解析的档案，进入此类型前剔除路径、界面行标识和非确定性证据。
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct LocalFact(ModProfile);

impl LocalFact {
    pub(super) fn capture(profile: &ModProfile) -> Option<Self> {
        if !eligible(profile) {
            return None;
        }
        let mut local = profile.clone();
        local.id.clear();
        local.file_path.clear();
        let fact = Self(local);
        (serde_json::to_vec(&fact).ok()?.len() <= ENTRY_BYTES).then_some(fact)
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Revision {
    scope: String,
    side: SideRequirement,
    reason: String,
    confirmed: u64,
}

#[derive(Clone, Serialize, Deserialize)]
struct Record {
    scope: String,
    fact: LocalFact,
    checksum: String,
    first: u64,
    confirmed: u64,
    revisions: Vec<Revision>,
}

impl Record {
    fn valid(&self) -> bool {
        self.first <= self.confirmed
            && self.revisions.len() <= REVISIONS
            && eligible(&self.fact.0)
            && self.fact.0.file_path.is_empty()
            && self.fact.0.id.is_empty()
            && fingerprint(&(&self.scope, &self.fact)).is_ok_and(|v| v == self.checksum)
    }
}

type Records = BTreeMap<String, Record>;

fn check_directory(dir: &Path) -> io::Result<()> {
    if !fs::symlink_metadata(dir)?.file_type().is_dir() {
        return Err(io::Error::other("缓存路径不是普通目录"));
    }
    Ok(())
}

/// 在支持写入的桌面平台固定路径上的目录，防止经重解析点访问缓存外的位置。
#[cfg(windows)]
fn pin_directories(path: &Path) -> io::Result<Vec<File>> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    let absolute = std::path::absolute(path)?;
    let mut chain: Vec<_> = absolute.ancestors().collect();
    chain.reverse();
    chain
        .into_iter()
        .map(|path| {
            // 允许常规读写但不共享删除；重解析点本身必须能被识别和拒绝。
            let handle = OpenOptions::new()
                .read(true)
                .share_mode(3)
                .custom_flags(0x0200_0000 | 0x0020_0000)
                .open(path)?;
            let metadata = handle.metadata()?;
            if !metadata.is_dir() || metadata.file_attributes() & 0x400 != 0 {
                return Err(io::Error::other("判定记忆不接受重解析目录"));
            }
            Ok(handle)
        })
        .collect()
}

#[cfg(not(windows))]
fn pin_directories(path: &Path) -> io::Result<Vec<File>> {
    let path = std::path::absolute(path)?;
    for dir in path.ancestors() {
        check_directory(dir)?;
    }
    Ok(Vec::new())
}

struct Guard {
    file: File,
    _directories: Vec<File>,
}

/// 锁文件与缓存目录同级，绝不随清理删除或替换。文件锁随进程退出释放。
/// 内容为清理代次，防止另一进程把清除前开始的一轮扫描重新写入。
fn locked(dir: &Path) -> io::Result<(Guard, u64)> {
    check_directory(dir)?;
    let directories = pin_directories(dir)?;
    let path = dir.with_file_name("local-decisions.lock");
    if fs::symlink_metadata(&path).is_ok_and(|m| !m.file_type().is_file()) {
        return Err(io::Error::other("判定记忆锁不是普通文件"));
    }
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(3).custom_flags(0x0020_0000);
    }
    let mut file = options.open(path)?;
    let metadata = file.metadata()?;
    #[cfg(windows)]
    let ordinary = {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 == 0
            && winapi_util::file::information(&file)?.number_of_links() == 1
    };
    #[cfg(unix)]
    let ordinary = std::os::unix::fs::MetadataExt::nlink(&metadata) == 1;
    #[cfg(not(any(windows, unix)))]
    let ordinary = false;
    if !ordinary || !metadata.file_type().is_file() {
        return Err(io::Error::other("判定记忆锁不是独立普通文件"));
    }
    let started = std::time::Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => break,
            Err(std::fs::TryLockError::WouldBlock)
                if started.elapsed() < std::time::Duration::from_millis(600) =>
            {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Err(error) => return Err(io::Error::other(error)),
        }
    }
    let generation = match file.metadata()?.len() {
        0 => 0,
        8 => {
            let mut bytes = [0; 8];
            file.read_exact(&mut bytes)?;
            u64::from_le_bytes(bytes)
        }
        _ => return Err(io::Error::other("判定记忆清理代次损坏")),
    };
    Ok((
        Guard {
            file,
            _directories: directories,
        },
        generation,
    ))
}

fn load(dir: &Path) -> io::Result<Records> {
    let path = dir.join(FILE);
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Records::new()),
        Err(e) => return Err(e),
    };
    if !metadata.file_type().is_file() || metadata.len() > FILE_BYTES {
        return Err(io::Error::other("判定记忆不是普通文件或大小超限"));
    }
    let mut bytes = Vec::new();
    File::open(path)?
        .take(FILE_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > FILE_BYTES {
        return Err(io::Error::other("判定记忆大小超限"));
    }
    let records: Records = serde_json::from_slice(&bytes)?;
    if records.len() > ENTRIES {
        return Err(io::Error::other("判定记忆条数超限"));
    }
    Ok(records)
}

fn remove_if_exists(path: &Path) -> io::Result<(u64, u64)> {
    match fs::symlink_metadata(path) {
        Ok(m) => {
            fs::remove_file(path)?;
            Ok((1, m.len()))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok((0, 0)),
        Err(e) => Err(e),
    }
}

pub(crate) fn clear(dir: &Path) -> io::Result<(u64, u64)> {
    if fs::symlink_metadata(dir).is_err_and(|e| e.kind() == io::ErrorKind::NotFound) {
        return Ok((0, 0));
    }
    let (mut guard, generation) = locked(dir)?;
    guard.file.rewind()?;
    guard.file.write_all(
        &generation
            .checked_add(1)
            .ok_or_else(|| io::Error::other("判定记忆清理代次已满"))?
            .to_le_bytes(),
    )?;
    guard.file.sync_all()?;
    let (files, bytes) = remove_if_exists(&dir.join(FILE))?;
    let (temps, temp_bytes) = remove_if_exists(&dir.join(TEMP))?;
    Ok((files + temps, bytes + temp_bytes))
}

pub(crate) struct Session {
    scope: String,
    generation: u64,
    opened: u64,
    ttl_ms: u64,
    hits: HashMap<String, Record>,
    records: Records,
    signature: Option<(u64, Option<SystemTime>)>,
}

fn file_signature(dir: &Path) -> io::Result<Option<(u64, Option<SystemTime>)>> {
    match fs::symlink_metadata(dir.join(FILE)) {
        Ok(metadata) if metadata.file_type().is_file() => {
            Ok(Some((metadata.len(), metadata.modified().ok())))
        }
        Ok(_) => Err(io::Error::other("判定记忆不是普通文件")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

impl Session {
    pub(crate) fn open(
        dir: &Path,
        scope: String,
        before: &BTreeMap<String, String>,
        ttl_secs: u64,
    ) -> io::Result<Self> {
        let opened = now()?;
        let ttl_ms = ttl_secs.saturating_mul(1000);
        let parent = dir
            .parent()
            .ok_or_else(|| io::Error::other("缓存目录缺少父目录"))?;
        let _parent_guard = pin_directories(parent)?;
        match fs::create_dir(dir) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (),
            result => result?,
        }
        let (_guard, generation) = locked(dir)?;
        let records = load(dir)?;
        let signature = file_signature(dir)?;
        let mut hits = HashMap::new();
        for record in records.values() {
            let profile = &record.fact.0;
            if scope == record.scope
                && opened
                    .checked_sub(record.confirmed)
                    .is_some_and(|age| age < ttl_ms)
                && before
                    .get(&profile.file_name)
                    .is_some_and(|digest| Some(digest) == profile.file_sha256.as_ref())
                && record.valid()
            {
                hits.insert(profile.file_name.clone(), record.clone());
            }
        }
        Ok(Self {
            scope,
            generation,
            opened,
            ttl_ms,
            hits,
            records,
            signature,
        })
    }

    /// 前快照已核实完整 SHA-256；使用前再检查受保护句柄，不能保护时重新完整读取。
    pub(super) fn lookup(
        &self,
        path: &Path,
        context: Option<&triage_sources::ProbeContext>,
        cancel: &super::CancelFn,
        file: &mut File,
    ) -> Option<(ModProfile, u64)> {
        let record = self.hits.get(path.file_name()?.to_str()?)?;
        let age_ms = now().ok()?.checked_sub(record.confirmed)?;
        if age_ms >= self.ttl_ms {
            return None;
        }
        let mut profile = record.fact.0.clone();
        path.to_str()?.clone_into(&mut profile.file_path);
        profile.id = id_for_path(path);
        let hash = match context
            .map(|ctx| ctx.snapshot_sha256(&profile))
            .transpose()
            .ok()?
            .flatten()
        {
            Some(hash) => hash,
            None => digest_open_file(file, profile.file_size, cancel.as_ref()).ok()?,
        };
        (Some(&hash) == profile.file_sha256.as_ref()).then_some((profile, age_ms / 60_000))
    }

    pub(crate) fn commit(&self, dir: &Path, facts: Vec<LocalFact>) -> io::Result<()> {
        if facts.is_empty() {
            return Ok(());
        }
        let (_guard, generation) = locked(dir)?;
        if generation != self.generation {
            return Ok(());
        }
        let mut records = if self.signature == file_signature(dir)? {
            // open 之后没有其他进程改写记忆文件，直接复用已解析记录，
            // 避免每次扫描收尾再次反序列化整份 JSON。
            self.records.clone()
        } else {
            load(dir)?
        };
        for fact in facts {
            let key = fingerprint(&(&fact.0.file_sha256, &fact.0.file_name))?;
            let checksum = fingerprint(&(&self.scope, &fact))?;
            let mut next = Record {
                scope: self.scope.clone(),
                checksum,
                fact,
                first: self.opened,
                confirmed: self.opened,
                revisions: vec![],
            };
            if let Some(old) = records.get_mut(&key).filter(|r| r.valid()) {
                if old.confirmed > self.opened {
                    continue;
                }
                next.first = old.first;
                next.revisions = std::mem::take(&mut old.revisions);
                if old.checksum != next.checksum {
                    if next.revisions.len() == REVISIONS {
                        next.revisions.remove(0);
                    }
                    next.revisions.push(Revision {
                        scope: old.scope.clone(),
                        side: old.fact.0.verdict.requirement,
                        reason: old.fact.0.verdict.supporting[0]
                            .rationale
                            .chars()
                            .take(160)
                            .collect(),
                        confirmed: old.confirmed,
                    });
                }
            }
            records.insert(key, next);
        }
        // 超时条目不复活；同键重新解析时先保留修订轨迹，再淘汰其余超时项。
        records.retain(|_, r| self.opened.saturating_sub(r.confirmed) < self.ttl_ms);
        if records.len() > ENTRIES {
            let mut order: Vec<_> = records
                .iter()
                .map(|(k, v)| (v.confirmed, k.clone()))
                .collect();
            order.sort_unstable();
            for (_, key) in order.into_iter().take(records.len() - ENTRIES) {
                records.remove(&key);
            }
        }
        let bytes = serde_json::to_vec(&records)?;
        if bytes.len() as u64 > FILE_BYTES {
            return Err(io::Error::other("判定记忆大小超限"));
        }
        let temp = dir.join(TEMP);
        remove_if_exists(&temp)?;
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(0);
        }
        let mut file = options.open(&temp)?;
        let result = (|| {
            file.write_all(&bytes)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temp, dir.join(FILE))
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temp);
        }
        result
    }
}

pub(super) const MAX_FRESH: usize = ENTRIES;
