use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, Read};
use std::ops::Bound;
use std::path::Path;
use std::time::{Duration, Instant, SystemTime};

use redb::backends::FileBackend;
use redb::{
    CompactionMode, ConcurrencyMode, Database, ReadableDatabase, ReadableTable,
    ReadableTableMetadata, Table, TableDefinition, TableHandle, TransactionError, WriteTransaction,
};

use super::files::{Access, Folder, MAX_SCANNED_FILES, remove_legacy};
use super::{
    CacheClearReport, Entry, MAX_DISK_BYTES, MAX_DISK_ENTRIES, MAX_ENTRY_BYTES,
    QUERY_DATABASE_FILE, is_legacy_cache_file, legacy_digest,
};

const ROWS: TableDefinition<u64, (u64, u32, &[u8])> =
    TableDefinition::new("query_response_rows_v1");
const AGE: TableDefinition<(u64, u32, u64), u64> = TableDefinition::new("query_response_age_v1");
const LEGACY_SEEN: TableDefinition<u64, ()> = TableDefinition::new("query_response_legacy_seen_v1");
const USAGE: TableDefinition<(), (u64, u64)> = TableDefinition::new("query_response_usage_v1");
const MAGIC: [u8; 9] = *b"redb\x1a\x0a\xa9\x0d\x0a";
const DATABASE_CACHE_BYTES: usize = 16 * 1024 * 1024;
const SOFT_FILE_LIMIT: u64 = 4 * MAX_DISK_BYTES;
const MIGRATION_BATCH_ENTRIES: usize = 32;
const MIGRATION_BATCH_BYTES: usize = 12 * 1024 * 1024;

type Timestamp = (u64, u32);

#[cfg(test)]
mod tests;

pub(super) struct Store {
    database: Database,
    file: File,
    folder: Folder,
}

#[derive(Debug, thiserror::Error)]
pub(super) enum Error {
    #[error("{0}")]
    Io(#[from] io::Error),
    #[error("{0}")]
    Database(#[from] redb::Error),
}

type Result<T> = std::result::Result<T, Error>;

fn other(message: &str) -> Error {
    io::Error::other(message).into()
}

/// 并发创建同一个查询库时的重试上限与间隔。
///
/// 冲突窗口只有「对方发布文件、让出句柄」这一段，正常在毫秒级；上限 8 次 × 20ms
/// 足够覆盖磁盘抖动，又不会把真正的权限问题拖成十几秒的卡顿。
const ATTACH_RETRIES: u32 = 8;
const ATTACH_RETRY_DELAY: Duration = Duration::from_millis(20);

/// Windows 的共享冲突（32）与锁定冲突（33）。
///
/// 同一份文件正被另一个句柄占用时会报这两个码，而 Unix 上 32/33 分别是 EPIPE 与 EDOM，
/// 语义完全不同，所以只在 Windows 上把它们当作可重试的瞬时冲突。
fn transient_sharing(error: &io::Error) -> bool {
    cfg!(windows) && matches!(error.raw_os_error(), Some(32 | 33))
}

fn transient_attach_conflict(error: &Error) -> bool {
    match error {
        Error::Io(error) | Error::Database(redb::Error::Io(error)) => transient_sharing(error),
        Error::Database(_) => false,
    }
}

fn stamp(time: SystemTime) -> Option<Timestamp> {
    let delta = time.duration_since(SystemTime::UNIX_EPOCH).ok()?;
    Some((delta.as_secs(), delta.subsec_nanos()))
}

fn elapsed((seconds, nanos): Timestamp, now: SystemTime) -> Option<Duration> {
    if nanos >= 1_000_000_000 {
        return None;
    }
    let written = SystemTime::UNIX_EPOCH.checked_add(Duration::new(seconds, nanos))?;
    now.duration_since(written).ok()
}

fn fresh(time: Timestamp, now: SystemTime, ttl: Duration) -> bool {
    elapsed(time, now).is_some_and(|age| age <= ttl)
}

struct Legacy {
    digest: u64,
    time: Timestamp,
    file: File,
    bytes: Vec<u8>,
}

fn read_legacy(
    folder: &Folder,
    name: &OsStr,
    digest: u64,
    ttl: Duration,
) -> Result<Option<Legacy>> {
    let (mut file, metadata) = folder.file(name, Access::Legacy)?;
    let modified = metadata.modified()?;
    let Some(time) = stamp(modified).filter(|&time| fresh(time, SystemTime::now(), ttl)) else {
        return Ok(None);
    };
    if metadata.len() > MAX_ENTRY_BYTES as u64 {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    (&mut file)
        .take(MAX_ENTRY_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 != metadata.len()
        || file.metadata()?.modified()? != modified
        || std::str::from_utf8(&bytes).is_err()
    {
        return Ok(None);
    }
    Ok(Some(Legacy {
        digest,
        time,
        file,
        bytes,
    }))
}

type AgeKey = (u64, u32, u64);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct DiskBudget {
    entries: u64,
    bytes: u64,
}

impl DiskBudget {
    fn fits(self, size: u64) -> bool {
        self.entries < MAX_DISK_ENTRIES as u64
            && size <= MAX_ENTRY_BYTES as u64
            && self
                .bytes
                .checked_add(size)
                .is_some_and(|sum| sum <= MAX_DISK_BYTES)
    }

    fn add(&mut self, size: u64) -> Result<()> {
        if !self.fits(size) {
            return Err(other("查询缓存索引超过上限"));
        }
        self.entries += 1;
        self.bytes += size;
        Ok(())
    }

    fn remove(&mut self, size: u64) -> Result<()> {
        self.entries = self.entries.checked_sub(1).ok_or_else(inconsistent_usage)?;
        self.bytes = self
            .bytes
            .checked_sub(size)
            .ok_or_else(inconsistent_usage)?;
        Ok(())
    }
}

fn inconsistent_usage() -> Error {
    other("查询缓存记录、索引与用量不一致")
}

struct Records<'tx> {
    rows: Table<'tx, u64, (u64, u32, &'static [u8])>,
    age: Table<'tx, AgeKey, u64>,
    usage: Table<'tx, (), (u64, u64)>,
    budget: DiskBudget,
}

impl<'tx> Records<'tx> {
    fn open(tx: &'tx WriteTransaction) -> Result<Self> {
        let rows = tx.open_table(ROWS).map_err(redb::Error::from)?;
        let age = tx.open_table(AGE).map_err(redb::Error::from)?;
        let usage = tx.open_table(USAGE).map_err(redb::Error::from)?;
        let count = age.len().map_err(redb::Error::from)?;
        if count > MAX_DISK_ENTRIES as u64 || rows.len().map_err(redb::Error::from)? != count {
            return Err(inconsistent_usage());
        }
        let budget = if let Some(usage) = usage.get(()).map_err(redb::Error::from)? {
            let (entries, bytes) = usage.value();
            if entries != count || bytes > MAX_DISK_BYTES || bytes > count * MAX_ENTRY_BYTES as u64
            {
                return Err(inconsistent_usage());
            }
            DiskBudget { entries, bytes }
        } else {
            // 旧库首次写入才重建，并与本次写入原子提交。验证原记录，但不改其时间和正文。
            let mut budget = DiskBudget::default();
            for indexed in age.iter().map_err(redb::Error::from)? {
                let (key, size) = indexed.map_err(redb::Error::from)?;
                let (seconds, nanos, digest) = key.value();
                let row = rows.get(digest).map_err(redb::Error::from)?;
                if nanos >= 1_000_000_000
                    || !row.is_some_and(|row| {
                        let (row_sec, row_nanos, body) = row.value();
                        (row_sec, row_nanos) == (seconds, nanos)
                            && body.len() as u64 == size.value()
                    })
                {
                    return Err(inconsistent_usage());
                }
                budget.add(size.value())?;
            }
            budget
        };
        Ok(Self {
            rows,
            age,
            usage,
            budget,
        })
    }

    fn save_usage(&mut self) -> Result<()> {
        self.usage
            .insert((), (self.budget.entries, self.budget.bytes))
            .map_err(redb::Error::from)?;
        Ok(())
    }

    fn timestamp(&self, digest: u64) -> Result<Option<Timestamp>> {
        Ok(self
            .rows
            .get(digest)
            .map_err(redb::Error::from)?
            .map(|row| {
                let (seconds, nanos, _) = row.value();
                (seconds, nanos)
            }))
    }

    fn remove(&mut self, key: AgeKey) -> Result<()> {
        let size = self
            .age
            .remove(key)
            .map_err(redb::Error::from)?
            .ok_or_else(inconsistent_usage)?
            .value();
        let row = self
            .rows
            .remove(key.2)
            .map_err(redb::Error::from)?
            .ok_or_else(inconsistent_usage)?;
        let (seconds, nanos, body) = row.value();
        if (seconds, nanos) != (key.0, key.1)
            || body.len() as u64 != size
            || size > MAX_ENTRY_BYTES as u64
        {
            return Err(inconsistent_usage());
        }
        self.budget.remove(size)
    }

    fn prune(&mut self, now: SystemTime, ttl: Duration) -> Result<usize> {
        let mut expired = Vec::new();
        let mut append = |range: redb::Range<'_, AgeKey, u64>| -> Result<()> {
            for row in range {
                if expired.len() as u64 >= self.budget.entries {
                    return Err(inconsistent_usage());
                }
                expired.push(row.map_err(redb::Error::from)?.0.value());
            }
            Ok(())
        };
        if let Some((seconds, nanos)) = stamp(now) {
            if let Some((seconds, nanos)) = now.checked_sub(ttl).and_then(stamp) {
                // 等于有效期的记录仍有效，边界前的键才过期。
                append(
                    self.age
                        .range(..(seconds, nanos, u64::MIN))
                        .map_err(redb::Error::from)?,
                )?;
            }
            // 系统时钟回拨后，未来记录仍按原规则视为失效。
            append(
                self.age
                    .range((
                        Bound::Excluded((seconds, nanos, u64::MAX)),
                        Bound::Unbounded,
                    ))
                    .map_err(redb::Error::from)?,
            )?;
        } else {
            // 当前时间早于纪元时，库中的所有记录都来自未来。
            append(self.age.iter().map_err(redb::Error::from)?)?;
        }
        let visited = expired.len();
        for key in expired {
            self.remove(key)?;
        }
        Ok(visited)
    }

    fn insert(&mut self, digest: u64, time: Timestamp, bytes: &[u8]) -> Result<()> {
        let size = bytes.len() as u64;
        self.budget.add(size)?;
        if self
            .rows
            .insert(digest, (time.0, time.1, bytes))
            .map_err(redb::Error::from)?
            .is_some()
            || self
                .age
                .insert((time.0, time.1, digest), size)
                .map_err(redb::Error::from)?
                .is_some()
        {
            return Err(inconsistent_usage());
        }
        Ok(())
    }

    fn evict_for(&mut self, new_size: u64) -> Result<()> {
        while !self.budget.fits(new_size) {
            let oldest = self
                .age
                .first()
                .map_err(redb::Error::from)?
                .ok_or_else(inconsistent_usage)?
                .0
                .value();
            self.remove(oldest)?;
        }
        Ok(())
    }
}

impl Store {
    pub(super) fn open(path: &Path, create: bool) -> Result<Option<Self>> {
        match Folder::open(path, create) {
            Ok(folder) => Self::in_folder(folder, create),
            Err(error) if error.kind() == io::ErrorKind::NotFound && !create => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    fn in_folder(folder: Folder, create: bool) -> Result<Option<Self>> {
        let name = OsStr::new(QUERY_DATABASE_FILE);
        match folder.file(name, Access::Database) {
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound && create => {
                let stage = folder.stage()?;
                let db = builder()
                    .create_with_backend(FileBackend::new(stage.as_file().try_clone()?))
                    .map_err(redb::Error::from)?;
                let tx = begin_write(&db)?;
                tx.open_table(ROWS).map_err(redb::Error::from)?;
                tx.open_table(AGE).map_err(redb::Error::from)?;
                tx.open_table(LEGACY_SEEN).map_err(redb::Error::from)?;
                tx.open_table(USAGE)
                    .map_err(redb::Error::from)?
                    .insert((), (0, 0))
                    .map_err(redb::Error::from)?;
                tx.commit().map_err(redb::Error::from)?;
                db.close().map_err(redb::Error::from)?;
                stage.as_file().sync_all()?;
                match stage.persist_noclobber(folder.database_path(name)) {
                    Ok(file) => drop(file),
                    Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {}
                    // 并发发布同一个目标时，Windows 可能返回共享/锁定冲突而不是「已存在」：
                    // 对方已经把这个文件放到位置上，按竞争失败处理，下面重新打开它。
                    Err(error)
                        if transient_sharing(&error.error)
                            && folder.database_path(name).is_file() => {}
                    Err(error) => return Err(error.error.into()),
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        }
        // 另一个实例可能刚发布完库文件、句柄还没完全让出来。这类瞬时占用冲突只重试有限次，
        // 真正的损坏或权限问题仍会在重试用尽后原样报出。
        let mut attempts = 0;
        loop {
            match Self::attach(&folder, name) {
                Ok((database, file)) => {
                    return Ok(Some(Self {
                        database,
                        file,
                        folder,
                    }));
                }
                Err(error) if attempts < ATTACH_RETRIES && transient_attach_conflict(&error) => {
                    attempts += 1;
                    std::thread::sleep(ATTACH_RETRY_DELAY);
                }
                Err(error) => return Err(error),
            }
        }
    }

    /// 打开已发布的库文件、核对魔数与表结构，交给 redb 接管。
    fn attach(folder: &Folder, name: &OsStr) -> Result<(Database, File)> {
        let mut file = folder.file(name, Access::Database)?.0;
        let mut header = [0; MAGIC.len()];
        file.read_exact(&mut header)?;
        if header != MAGIC {
            return Err(other("查询缓存库位置存在无法识别的文件，未覆盖"));
        }
        let database = builder()
            .create_with_backend(FileBackend::new(file.try_clone()?))
            .map_err(redb::Error::from)?;
        {
            let tx = database.begin_read().map_err(redb::Error::from)?;
            let tables = tx.list_tables().map_err(redb::Error::from)?;
            let mut has_usage = false;
            for table in tables {
                if table.name() == USAGE.name() {
                    has_usage = true;
                } else if table.name() != ROWS.name()
                    && table.name() != AGE.name()
                    && table.name() != LEGACY_SEEN.name()
                {
                    return Err(other("查询缓存库包含未知表，未修改"));
                }
            }
            if tx
                .list_multimap_tables()
                .map_err(redb::Error::from)?
                .next()
                .is_some()
            {
                return Err(other("查询缓存库的表结构无法识别，未修改"));
            }
            tx.open_table(ROWS).map_err(redb::Error::from)?;
            tx.open_table(AGE).map_err(redb::Error::from)?;
            tx.open_table(LEGACY_SEEN).map_err(redb::Error::from)?;
            if has_usage {
                tx.open_table(USAGE).map_err(redb::Error::from)?;
            }
        }
        Ok((database, file))
    }

    pub(super) fn prepare(path: &Path, ttl: Duration) -> Result<Option<Self>> {
        let folder = match Folder::open(path, false) {
            Ok(folder) => folder,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        Self::prepare_in_folder(folder, path, ttl)
    }

    pub(super) fn prepare_writable(path: &Path, ttl: Duration) -> Result<Option<Self>> {
        let folder = Folder::open(path, true)?;
        let store = Self::prepare_in_folder(folder, path, ttl)?;
        if store.is_none() {
            // 没有库可验证时，实际测试同目录的暂存文件权限，但不建立空库。
            Folder::open(path, false)?.stage()?.close()?;
        }
        Ok(store)
    }

    pub(super) fn verify_writable(&mut self, verify_commit: bool) -> Result<()> {
        self.folder
            .file(OsStr::new(QUERY_DATABASE_FILE), Access::Database)?;
        if verify_commit {
            // 恢复核验遵循普通写入的磁盘预算，只提交现有库的用量元数据。
            self.check_space()?;
            let tx = begin_write(&self.database)?;
            Records::open(&tx)?.save_usage()?;
            tx.commit().map_err(redb::Error::from)?;
        } else {
            begin_write(&self.database)?
                .abort()
                .map_err(redb::Error::from)?;
        }
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn hold_write_for_test(&self) -> WriteTransaction {
        begin_write(&self.database).expect("夹具须取得数据库写入锁")
    }

    fn prepare_in_folder(folder: Folder, path: &Path, ttl: Duration) -> Result<Option<Self>> {
        let names = folder
            .entries()?
            .take(MAX_SCANNED_FILES)
            .filter_map(|entry| {
                let name = entry.ok()?;
                let digest = legacy_digest(Path::new(&name))?;
                Some((name, digest))
            })
            .collect::<Vec<_>>();
        if names.is_empty() {
            return Self::in_folder(folder, false);
        }
        let mut batch: Vec<Legacy> = Vec::new();
        let mut bytes = 0usize;
        let mut store = None;
        for (name, digest) in names {
            let Ok(Some(entry)) = read_legacy(
                store.as_ref().map_or(&folder, |store: &Self| &store.folder),
                &name,
                digest,
                ttl,
            ) else {
                continue;
            };
            bytes += entry.bytes.len();
            batch.push(entry);
            if batch.len() >= MIGRATION_BATCH_ENTRIES || bytes >= MIGRATION_BATCH_BYTES {
                flush_migration(path, ttl, &mut store, std::mem::take(&mut batch))?;
                bytes = 0;
            }
        }
        if !batch.is_empty() {
            flush_migration(path, ttl, &mut store, batch)?;
        }
        match store {
            Some(store) => Ok(Some(store)),
            None => Self::in_folder(folder, false),
        }
    }

    fn migrate(&mut self, batch: Vec<Legacy>, ttl: Duration) -> Result<()> {
        self.check_space()?;
        let tx = begin_write(&self.database)?;
        let now = SystemTime::now();
        let mut records = Records::open(&tx)?;
        records.prune(now, ttl)?;
        let mut committed = Vec::new();
        for legacy in batch {
            if !fresh(legacy.time, now, ttl) {
                continue;
            }
            let mut seen = tx.open_table(LEGACY_SEEN).map_err(redb::Error::from)?;
            let already_migrated = seen
                .get(legacy.digest)
                .map_err(redb::Error::from)?
                .is_some();
            let exists = records
                .rows
                .get(legacy.digest)
                .map_err(redb::Error::from)?
                .map(|row| {
                    let (seconds, nanos, bytes) = row.value();
                    (seconds, nanos) >= legacy.time || bytes == legacy.bytes
                });
            if already_migrated
                || seen.len().map_err(redb::Error::from)? >= MAX_SCANNED_FILES as u64
            {
                if exists == Some(true) {
                    committed.push(legacy);
                }
                continue;
            }
            if let Some(covered) = exists {
                if covered {
                    seen.insert(legacy.digest, ()).map_err(redb::Error::from)?;
                    committed.push(legacy);
                }
                continue;
            }
            let size = legacy.bytes.len() as u64;
            if records.budget.fits(size) {
                records.insert(legacy.digest, legacy.time, &legacy.bytes)?;
                seen.insert(legacy.digest, ()).map_err(redb::Error::from)?;
                committed.push(legacy);
            }
        }
        records.save_usage()?;
        drop(records);
        tx.commit().map_err(redb::Error::from)?;
        for entry in committed {
            if let Err(error) = remove_legacy(entry.file) {
                tracing::debug!(%error, "旧查询缓存已入库，原文件未删除");
            }
        }
        Ok(())
    }

    pub(super) fn get(&self, digest: u64, ttl: Duration) -> Result<Option<Entry>> {
        let tx = self.database.begin_read().map_err(redb::Error::from)?;
        let table = tx.open_table(ROWS).map_err(redb::Error::from)?;
        let Some(row) = table.get(digest).map_err(redb::Error::from)? else {
            return Ok(None);
        };
        let (seconds, nanos, bytes) = row.value();
        let Some(age) = elapsed((seconds, nanos), SystemTime::now()).filter(|&age| age <= ttl)
        else {
            drop(row);
            drop(table);
            drop(tx);
            let tx = begin_write(&self.database)?;
            let mut records = Records::open(&tx)?;
            records.prune(SystemTime::now(), ttl)?;
            records.save_usage()?;
            drop(records);
            tx.commit().map_err(redb::Error::from)?;
            return Ok(None);
        };
        if bytes.len() > MAX_ENTRY_BYTES {
            return Ok(None);
        }
        Ok(Instant::now()
            .checked_sub(age)
            .zip(std::str::from_utf8(bytes).ok())
            .map(|(inserted, value)| Entry {
                inserted,
                value: value.to_owned(),
                seq: 0,
            }))
    }

    fn check_space(&mut self) -> Result<()> {
        if self.file.metadata()?.len() > SOFT_FILE_LIMIT {
            self.database
                .compact(CompactionMode::Balanced)
                .map_err(redb::Error::from)?;
            if self.file.metadata()?.len() > SOFT_FILE_LIMIT {
                return Err(other("查询缓存库体积超过磁盘预算，暂停写入"));
            }
        }
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn put(
        &mut self,
        digest: u64,
        value: &str,
        ttl: Duration,
        time: SystemTime,
    ) -> Result<()> {
        self.put_batch([(digest, value, time)], ttl)
    }

    pub(super) fn put_batch<'a>(
        &mut self,
        writes: impl IntoIterator<Item = (u64, &'a str, SystemTime)>,
        ttl: Duration,
    ) -> Result<()> {
        self.check_space()?;
        let tx = begin_write(&self.database)?;
        let mut records = Records::open(&tx)?;
        records.prune(SystemTime::now(), ttl)?;
        for (digest, value, time) in writes {
            if value.len() > MAX_ENTRY_BYTES {
                return Err(other("查询缓存条目超过大小上限"));
            }
            let timestamp = stamp(time).ok_or_else(|| other("查询缓存写入时间无效"))?;
            if let Some((seconds, nanos)) = records.timestamp(digest)? {
                records.remove((seconds, nanos, digest))?;
            }
            records.evict_for(value.len() as u64)?;
            records.insert(digest, timestamp, value.as_bytes())?;
        }
        records.save_usage()?;
        drop(records);
        tx.commit().map_err(redb::Error::from)?;
        Ok(())
    }

    pub(super) fn invalidate(&self, digest: u64, expected: &str, ttl: Duration) -> Result<()> {
        let tx = begin_write(&self.database)?;
        let mut records = Records::open(&tx)?;
        let record = records
            .rows
            .get(digest)
            .map_err(redb::Error::from)?
            .and_then(|row| {
                let (seconds, nanos, bytes) = row.value();
                (bytes == expected.as_bytes() && fresh((seconds, nanos), SystemTime::now(), ttl))
                    .then_some((seconds, nanos, digest))
            });
        if let Some(key) = record {
            records.remove(key)?;
            records.save_usage()?;
            drop(records);
            tx.commit().map_err(redb::Error::from)?;
        }
        Ok(())
    }

    fn clear_database(&mut self, report: &mut CacheClearReport) -> Result<()> {
        let before = self.file.metadata()?.len();
        let tx = begin_write(&self.database)?;
        let mut records = Records::open(&tx)?;
        let budget = records.budget;
        records
            .rows
            .retain(|_, _| false)
            .map_err(redb::Error::from)?;
        records
            .age
            .retain(|_, _| false)
            .map_err(redb::Error::from)?;
        records.budget = DiskBudget::default();
        records.save_usage()?;
        drop(records);
        if report.failed_files == 0 {
            tx.open_table(LEGACY_SEEN)
                .map_err(redb::Error::from)?
                .retain(|_, ()| false)
                .map_err(redb::Error::from)?;
        }
        tx.commit().map_err(redb::Error::from)?;
        report.disk_entries += budget.entries;
        report.disk_logical_bytes += budget.bytes;
        let compact = self
            .database
            .compact(CompactionMode::Balanced)
            .map_err(redb::Error::from);
        report.disk_bytes += before.saturating_sub(self.file.metadata()?.len());
        compact?;
        Ok(())
    }
}

fn builder() -> redb::Builder {
    let mut builder = Database::builder();
    builder
        .set_cache_size(DATABASE_CACHE_BYTES)
        .set_concurrency_mode(ConcurrencyMode::MultiWriter);
    builder
}

fn begin_write(database: &Database) -> Result<WriteTransaction> {
    // 写锁竞争时的等待用指数退避，不用固定 5ms 睡眠：
    // 固定小睡在批写高峰会把 blocking 线程反复唤醒又立即睡回去，
    // 退避到 1ms 上限既保留「最多等 500ms」的可见预算，又不空转。
    let start = Instant::now();
    let mut backoff = Duration::from_micros(200);
    loop {
        match database.try_begin_write() {
            Ok(tx) => return Ok(tx),
            Err(TransactionError::WouldBlock) if start.elapsed() < Duration::from_millis(500) => {
                std::thread::sleep(backoff);
                backoff = (backoff * 2).min(Duration::from_millis(1));
            }
            Err(error) => return Err(redb::Error::from(error).into()),
        }
    }
}

fn flush_migration(
    path: &Path,
    ttl: Duration,
    store: &mut Option<Store>,
    batch: Vec<Legacy>,
) -> Result<()> {
    if store.is_none() {
        *store = Store::open(path, true)?;
    }
    if let Some(store) = store {
        store.migrate(batch, ttl)?;
    }
    Ok(())
}

fn clear_legacy(folder: &Folder, report: &mut CacheClearReport) -> io::Result<()> {
    for (index, entry) in folder.entries()?.enumerate() {
        if index >= MAX_SCANNED_FILES {
            return Err(io::Error::other(
                "旧查询缓存目录超过安全枚举上限，未完整清除",
            ));
        }
        let name = match entry {
            Ok(name) => name,
            Err(error) => {
                report.failed_files += 1;
                tracing::warn!(%error, "枚举旧查询缓存失败");
                continue;
            }
        };
        if !is_legacy_cache_file(Path::new(&name)) {
            continue;
        }
        match folder
            .file(&name, Access::Legacy)
            .and_then(|(file, meta)| remove_legacy(file).map(|()| meta.len()))
        {
            Ok(bytes) => {
                report.disk_files += 1;
                report.disk_bytes += bytes;
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                report.failed_files += 1;
                tracing::warn!(%error, "未能安全清除旧查询缓存文件");
            }
        }
    }
    Ok(())
}

pub(super) fn clear(path: &Path, store: Option<&mut Store>, report: &mut CacheClearReport) {
    // 先移除旧文件，防止库清空后旧文件再次入库。
    let database_result = if let Some(store) = store {
        if let Err(error) = clear_legacy(&store.folder, report) {
            report.failed_files += 1;
            tracing::warn!(%error, "清除旧查询缓存失败");
        }
        store.clear_database(report)
    } else {
        let folder = match Folder::open(path, false) {
            Ok(folder) => folder,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return,
            Err(error) => {
                report.failed_files += 1;
                tracing::warn!(%error, "查询缓存目录无法安全打开");
                return;
            }
        };
        if let Err(error) = clear_legacy(&folder, report) {
            report.failed_files += 1;
            tracing::warn!(%error, "清除旧查询缓存失败");
        }
        Store::in_folder(folder, false).and_then(|store| match store {
            Some(mut store) => store.clear_database(report),
            None => Ok(()),
        })
    };
    if let Err(error) = database_result {
        report.failed_files += 1;
        tracing::warn!(%error, "清除查询缓存库或回收库空间失败");
    }
}
