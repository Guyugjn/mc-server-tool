//! 有界的内存与磁盘两级缓存；克隆共享数据、清除代次及磁盘操作顺序。

use std::collections::{BTreeSet, HashMap};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock, RwLockReadGuard};
use std::time::{Duration, Instant, SystemTime};

use tokio::sync::Mutex;
use triage_core::fingerprint::fingerprint;

/// 来源、规范化查询及模组版本共同决定缓存身份。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CacheKey {
    pub provider: String,
    pub query: String,
    pub version: String,
}

impl CacheKey {
    pub fn new(provider: impl Into<String>, query: impl Into<String>) -> Self {
        Self::with_version(provider, query, "")
    }

    pub fn with_version(
        provider: impl Into<String>,
        query: impl Into<String>,
        version: impl Into<String>,
    ) -> Self {
        Self {
            provider: provider.into(),
            query: query.into().to_lowercase(),
            version: version.into().to_lowercase(),
        }
    }

    fn file_stem(&self) -> String {
        let mut bytes = Vec::new();
        for field in [&self.provider, &self.query, &self.version] {
            bytes.extend_from_slice(&(field.len() as u64).to_le_bytes());
            bytes.extend_from_slice(field.as_bytes());
        }
        format!("v2-fnv1a64-{:016x}", fingerprint(&bytes))
    }
}

struct Entry {
    value: String,
    inserted: Instant,
}

const MAX_MEMORY_ENTRIES: usize = 512;
const MAX_MEMORY_BYTES: usize = 32 * 1024 * 1024;
const MAX_DISK_ENTRIES: usize = 2048;
const MAX_DISK_BYTES: u64 = 128 * 1024 * 1024;
const MAX_ENTRY_BYTES: usize = 4 * 1024 * 1024;

#[derive(Default)]
struct CacheState {
    entries: HashMap<CacheKey, Entry>,
    stats: CacheStats,
    generation: u64,
}

impl CacheState {
    fn insert(&mut self, key: CacheKey, entry: Entry, ttl: Duration) {
        self.entries
            .retain(|_, value| value.inserted.elapsed() <= ttl);
        self.entries.remove(&key);
        if entry.value.len() > MAX_ENTRY_BYTES {
            return;
        }
        let mut bytes = self.entries.values().map(|e| e.value.len()).sum::<usize>();
        while self.entries.len() >= MAX_MEMORY_ENTRIES
            || bytes + entry.value.len() > MAX_MEMORY_BYTES
        {
            let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, e)| e.inserted)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            if let Some(removed) = self.entries.remove(&oldest) {
                bytes -= removed.value.len();
            }
        }
        self.entries.insert(key, entry);
    }
}

#[derive(Default)]
struct DiskState {
    files: HashMap<PathBuf, (SystemTime, u64)>,
    oldest: BTreeSet<(SystemTime, PathBuf)>,
    bytes: u64,
}

impl DiskState {
    fn forget(&mut self, path: &Path) {
        if let Some((modified, bytes)) = self.files.remove(path) {
            self.oldest.remove(&(modified, path.to_path_buf()));
            self.bytes -= bytes;
        }
    }

    fn record(&mut self, path: PathBuf, modified: SystemTime, bytes: u64) {
        self.forget(&path);
        self.oldest.insert((modified, path.clone()));
        self.files.insert(path, (modified, bytes));
        self.bytes += bytes;
    }

    fn remove_oldest(&mut self) -> bool {
        let Some((_, path)) = self.oldest.first().cloned() else {
            return false;
        };
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                tracing::debug!(path = %path.display(), %error, "缓存维护删除失败");
                return false;
            }
        }
        self.forget(&path);
        true
    }

    fn prune(&mut self, ttl: Duration, max_entries: usize, max_bytes: u64) {
        while let Some((modified, _)) = self.oldest.first() {
            let expired = modified.elapsed().map_or(true, |age| age > ttl);
            if !expired && self.files.len() <= max_entries && self.bytes <= max_bytes {
                break;
            }
            if !self.remove_oldest() {
                break;
            }
        }
    }

    fn make_room(&mut self, path: &Path, bytes: u64) -> bool {
        loop {
            let previous = self.files.get(path).map(|(_, size)| *size);
            let count = self.files.len() + usize::from(previous.is_none());
            let size = self.bytes - previous.unwrap_or(0) + bytes;
            if count <= MAX_DISK_ENTRIES && size <= MAX_DISK_BYTES {
                return true;
            }
            if !self.remove_oldest() {
                return false;
            }
        }
    }
}

/// 内存与磁盘锁独立；磁盘任务持有拥有型锁，取消不会提前解除清除屏障。
/// 同一目录由本实例及克隆管理；进程外修改会在下次启动重新建立索引。
#[derive(Clone)]
pub struct Cache {
    state: Arc<Mutex<CacheState>>,
    disk: Arc<Mutex<DiskState>>,
    ttl: Arc<RwLock<Duration>>,
    disk_dir: Option<Arc<PathBuf>>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct CacheStats {
    pub hits: u64,
    pub misses: u64,
}

/// 清除的实际数量；`failed_files` 非零表示未完全清除，调用方不得报告成功。
#[derive(Debug, Clone, Copy, Default)]
pub struct CacheClearReport {
    pub memory_entries: usize,
    pub disk_files: u64,
    pub disk_bytes: u64,
    pub failed_files: u64,
}

impl Cache {
    pub fn new(ttl: Duration) -> Self {
        Self {
            state: Arc::new(Mutex::new(CacheState::default())),
            disk: Arc::new(Mutex::new(DiskState::default())),
            ttl: Arc::new(RwLock::new(ttl)),
            disk_dir: None,
        }
    }

    /// 更新所有克隆共用的有效期，保留条目、清除代次及磁盘操作顺序。
    /// 已进入读写临界区的操作先完成；返回后旧请求也采用新的过期策略。
    #[must_use = "返回的缓存与原实例共享已更新的有效期"]
    pub fn with_ttl(&self, ttl: Duration) -> Self {
        *self
            .ttl
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = ttl;
        self.clone()
    }

    pub fn with_default_ttl() -> Self {
        Self::new(Duration::from_hours(3 * 24))
    }

    /// 创建失败退化为内存；启动时清理过期、旧格式及超出容量的缓存文件。
    pub fn with_disk(ttl: Duration, dir: impl Into<PathBuf>) -> Self {
        let dir = dir.into();
        if let Err(error) = std::fs::create_dir_all(&dir) {
            tracing::warn!(dir = %dir.display(), %error, "缓存目录创建失败，退化为纯内存缓存");
            return Self::new(ttl);
        }
        let disk = maintain_disk(&dir, ttl, MAX_DISK_ENTRIES, MAX_DISK_BYTES);
        Self {
            disk: Arc::new(Mutex::new(disk)),
            disk_dir: Some(Arc::new(dir)),
            ..Self::new(ttl)
        }
    }

    /// 在请求开始前捕获代次，供网络完成后条件写入。
    pub(crate) async fn generation(&self) -> u64 {
        self.state.lock().await.generation
    }

    pub async fn get(&self, key: &CacheKey) -> Option<String> {
        let generation = {
            let mut state = self.state.lock().await;
            let ttl = read_ttl(&self.ttl);
            state
                .entries
                .retain(|_, value| value.inserted.elapsed() <= *ttl);
            if let Some(value) = state.entries.get(key).map(|e| e.value.clone()) {
                state.stats.hits += 1;
                return Some(value);
            }
            state.generation
        };
        let entry = if let Some(dir) = &self.disk_dir {
            let mut disk = self.disk.clone().lock_owned().await;
            let path = dir.join(format!("{}.json", key.file_stem()));
            let policy = Arc::clone(&self.ttl);
            tokio::task::spawn_blocking(move || {
                let ttl = read_ttl(&policy);
                let entry = read_disk_entry(&path, *ttl);
                if entry.is_none() && !path.exists() {
                    disk.forget(&path);
                }
                entry
            })
            .await
            .ok()
            .flatten()
        } else {
            None
        };
        let mut state = self.state.lock().await;
        if state.generation != generation {
            return None;
        }
        let ttl = read_ttl(&self.ttl);
        if let Some(value) = state
            .entries
            .get(key)
            .filter(|current| current.inserted.elapsed() <= *ttl)
            .map(|current| current.value.clone())
        {
            state.stats.hits += 1;
            return Some(value);
        }
        if let Some(entry) = entry.filter(|entry| entry.inserted.elapsed() <= *ttl) {
            let value = entry.value.clone();
            state.insert(key.clone(), entry, *ttl);
            state.stats.hits += 1;
            Some(value)
        } else {
            state.stats.misses += 1;
            None
        }
    }

    /// 仅逐出本次读到的坏条目，不影响清除后的代次或已被并发替换的新值。
    /// 磁盘删除同样持有清除屏障；调用方随后可重新请求，而无需清空其它缓存。
    pub(crate) async fn invalidate_if_current(
        &self,
        key: &CacheKey,
        expected: &str,
        generation: u64,
    ) {
        let mut disk = self.disk.clone().lock_owned().await;
        {
            let mut state = self.state.lock().await;
            if state.generation != generation
                || state
                    .entries
                    .get(key)
                    .is_some_and(|entry| entry.value != expected)
            {
                return;
            }
            state.entries.remove(key);
        }
        let Some(dir) = &self.disk_dir else {
            return;
        };
        let path = dir.join(format!("{}.json", key.file_stem()));
        let expected = expected.to_owned();
        let policy = Arc::clone(&self.ttl);
        let _ = tokio::task::spawn_blocking(move || {
            let ttl = read_ttl(&policy);
            if read_disk_entry(&path, *ttl).is_some_and(|entry| entry.value == expected) {
                match std::fs::remove_file(&path) {
                    Ok(()) => disk.forget(&path),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        disk.forget(&path);
                    }
                    Err(error) => {
                        tracing::warn!(path = %path.display(), %error, "坏缓存条目删除失败");
                    }
                }
            } else if !path.exists() {
                disk.forget(&path);
            }
        })
        .await;
    }

    pub async fn put(&self, key: CacheKey, value: String) {
        let generation = self.generation().await;
        self.put_if_current(key, value, generation).await;
    }

    /// 清除前已开始的请求不再回填；所有磁盘操作与清除共享同一顺序。
    pub(crate) async fn put_if_current(&self, key: CacheKey, value: String, generation: u64) {
        if value.len() > MAX_ENTRY_BYTES {
            return;
        }
        let mut disk = self.disk.clone().lock_owned().await;
        {
            let mut state = self.state.lock().await;
            if state.generation != generation {
                return;
            }
            let ttl = read_ttl(&self.ttl);
            state.insert(
                key.clone(),
                Entry {
                    value: value.clone(),
                    inserted: Instant::now(),
                },
                *ttl,
            );
        }
        let Some(dir) = &self.disk_dir else {
            return;
        };
        let path = dir.join(format!("{}.json", key.file_stem()));
        let policy = Arc::clone(&self.ttl);
        // 拥有型磁盘锁随任务移动；内存锁不跨磁盘IO。
        let _ = tokio::task::spawn_blocking(move || {
            let ttl = read_ttl(&policy);
            disk.prune(*ttl, MAX_DISK_ENTRIES, MAX_DISK_BYTES);
            if disk.make_room(&path, value.len() as u64) && write_disk_entry(&path, &value) {
                disk.record(path, SystemTime::now(), value.len() as u64);
            }
        })
        .await;
    }

    pub async fn stats(&self) -> CacheStats {
        self.state.lock().await.stats
    }

    /// 同时清空内存和磁盘、重置统计，并使此前捕获的网络请求代次失效。
    /// 不删除子目录或非缓存文件；磁盘失败通过报告显式交给上层处理。
    pub async fn clear(&self) -> CacheClearReport {
        let mut disk = self.disk.clone().lock_owned().await;
        let report = {
            let mut state = self.state.lock().await;
            state.generation = state.generation.wrapping_add(1);
            let report = CacheClearReport {
                memory_entries: state.entries.len(),
                ..CacheClearReport::default()
            };
            state.entries.clear();
            state.stats = CacheStats::default();
            report
        };
        let Some(dir) = &self.disk_dir else {
            return report;
        };
        let dir = Arc::clone(dir);
        tokio::task::spawn_blocking(move || {
            let report = clear_disk(&dir, report);
            disk.files.retain(|path, _| path.exists());
            disk.oldest = disk
                .files
                .iter()
                .map(|(path, (modified, _))| (*modified, path.clone()))
                .collect();
            disk.bytes = disk.files.values().map(|(_, bytes)| bytes).sum();
            report
        })
        .await
        .unwrap_or(CacheClearReport {
            failed_files: 1,
            ..report
        })
    }

    pub async fn len(&self) -> usize {
        let mut state = self.state.lock().await;
        let ttl = read_ttl(&self.ttl);
        state
            .entries
            .retain(|_, value| value.inserted.elapsed() <= *ttl);
        state.entries.len()
    }

    pub async fn is_empty(&self) -> bool {
        self.len().await == 0
    }

    pub fn disk_dir(&self) -> Option<&Path> {
        self.disk_dir.as_deref().map(PathBuf::as_path)
    }
}

// TTL 锁只在内存临界区或阻塞磁盘任务内持有，不跨 async 等待。
fn read_ttl(policy: &RwLock<Duration>) -> RwLockReadGuard<'_, Duration> {
    policy
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn cache_file(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let stem = name
        .strip_suffix(".json.tmp")
        .or_else(|| name.strip_suffix(".json"));
    let Some(stem) = stem else {
        return false;
    };
    let digest = stem.strip_prefix("v2-fnv1a64-").unwrap_or(stem);
    digest.len() == 16 && digest.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn clear_disk(dir: &Path, mut report: CacheClearReport) -> CacheClearReport {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) => {
            tracing::warn!(dir = %dir.display(), %error, "缓存目录清除失败");
            report.failed_files += 1;
            return report;
        }
    };
    for entry in entries {
        let Ok(entry) = entry else {
            report.failed_files += 1;
            continue;
        };
        let path = entry.path();
        if !cache_file(&path) {
            continue;
        }
        match entry.file_type() {
            Ok(kind) if kind.is_file() || kind.is_symlink() => {}
            Ok(_) => continue,
            Err(_) => {
                report.failed_files += 1;
                continue;
            }
        }
        let bytes = entry.metadata().map_or(0, |meta| meta.len());
        match std::fs::remove_file(&path) {
            Ok(()) => {
                report.disk_files += 1;
                report.disk_bytes += bytes;
            }
            Err(error) => {
                report.failed_files += 1;
                tracing::warn!(path = %path.display(), %error, "缓存文件清除失败");
            }
        }
    }
    report
}

fn maintain_disk(dir: &Path, ttl: Duration, max_entries: usize, max_bytes: u64) -> DiskState {
    let mut disk = DiskState::default();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return disk;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !cache_file(&path) || !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let current_format = path
            .extension()
            .is_some_and(|extension| extension == "json")
            && path
                .file_stem()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("v2-fnv1a64-"));
        let modified = if current_format && meta.len() <= MAX_ENTRY_BYTES as u64 {
            meta.modified().unwrap_or(SystemTime::UNIX_EPOCH)
        } else {
            SystemTime::UNIX_EPOCH
        };
        disk.record(path, modified, meta.len());
    }
    disk.prune(ttl, max_entries, max_bytes);
    disk
}

fn read_disk_entry(path: &Path, ttl: Duration) -> Option<Entry> {
    let metadata = std::fs::symlink_metadata(path).ok()?;
    if !metadata.file_type().is_file() {
        return None;
    }
    let age = metadata.modified().ok()?.elapsed().ok()?;
    if age > ttl || metadata.len() > MAX_ENTRY_BYTES as u64 {
        let _ = std::fs::remove_file(path);
        return None;
    }
    let mut value = String::new();
    let result = std::fs::File::open(path).and_then(|file| {
        file.take(MAX_ENTRY_BYTES as u64 + 1)
            .read_to_string(&mut value)
    });
    if result.is_err() || value.len() > MAX_ENTRY_BYTES {
        let _ = std::fs::remove_file(path);
        return None;
    }
    Some(Entry {
        value,
        inserted: Instant::now().checked_sub(age)?,
    })
}

fn write_disk_entry(path: &Path, value: &str) -> bool {
    let tmp = path.with_extension("json.tmp");
    if let Err(error) = std::fs::write(&tmp, value).and_then(|()| std::fs::rename(&tmp, path)) {
        tracing::debug!(path = %path.display(), %error, "缓存写入失败");
        let _ = std::fs::remove_file(&tmp);
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_dir(tag: &str) -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "modtriage_cache_{tag}_{}_{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[tokio::test]
    async fn 缓存锁等待期间取消并重建后旧请求不得发出() {
        for explicit_ticket in [false, true] {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let url = format!("http://{}/", listener.local_addr().unwrap());
            let cache = Cache::with_default_ttl();
            let client = crate::HttpClient::new(
                crate::SiteLimiter::new(crate::ThrottleConfig::api()),
                cache.clone(),
            )
            .unwrap();
            let ticket = client.inflight().ticket().clone();
            let state = cache.state.lock().await;
            let request = async {
                if explicit_ticket {
                    client
                        .get_json_versioned_with_ticket::<serde_json::Value>(
                            "测试", "测试", &url, "v1", &ticket,
                        )
                        .await
                } else {
                    client
                        .get_json_versioned::<serde_json::Value>("测试", "测试", &url, "v1")
                        .await
                }
            };
            let mut request = std::pin::pin!(request);
            确认等待(request.as_mut()).await;
            client.inflight().close();
            assert!(client.inflight().rebuild_if_closed());
            assert!(ticket.is_closed());
            drop(state);
            let outcome = tokio::time::timeout(Duration::from_millis(300), request)
                .await
                .expect("旧请求必须立刻观察到原代次取消")
                .unwrap();
            assert!(matches!(outcome, crate::FetchOutcome::Failed(_)));
            assert!(
                matches!(listener.accept(), Err(error) if error.kind() == std::io::ErrorKind::WouldBlock),
                "缓存等待结束后不得误用新代次建立连接"
            );
        }
    }

    #[tokio::test]
    async fn 坏条目失效同步逐出磁盘而不改代次和其他条目() {
        let dir = temp_dir("invalidate");
        let cache = Cache::with_disk(Duration::from_hours(1), &dir);
        let key = CacheKey::new("测试", "坏条目");
        let other = CacheKey::new("测试", "保留条目");
        cache.put(key.clone(), "坏JSON".into()).await;
        cache.put(other.clone(), "保留".into()).await;
        let generation = cache.generation().await;
        cache
            .invalidate_if_current(&key, "坏JSON", generation)
            .await;
        assert_eq!(cache.generation().await, generation);
        assert!(cache.get(&key).await.is_none());
        let fresh = Cache::with_disk(Duration::from_hours(1), &dir);
        assert!(fresh.get(&key).await.is_none(), "逐出的坏值不可从磁盘复活");
        assert_eq!(fresh.get(&other).await.as_deref(), Some("保留"));
        let disk = cache.disk.lock().await;
        assert_eq!(disk.files.len(), 1);
        assert_eq!(disk.bytes, "保留".len() as u64);
        drop(disk);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn 旧坏值失效不能逐出并发替换或清除后新代条目() {
        let dir = temp_dir("invalidate_race");
        let cache = Cache::with_disk(Duration::from_hours(1), &dir);
        let key = CacheKey::new("测试", "同一条目");
        let generation = cache.generation().await;
        cache.put(key.clone(), "新值".into()).await;
        cache.invalidate_if_current(&key, "旧值", generation).await;
        assert_eq!(cache.get(&key).await.as_deref(), Some("新值"));
        cache.clear().await;
        cache.put(key.clone(), "旧值".into()).await;
        cache.invalidate_if_current(&key, "旧值", generation).await;
        assert_eq!(cache.get(&key).await.as_deref(), Some("旧值"));
        assert_eq!(
            Cache::with_disk(Duration::from_hours(1), &dir)
                .get(&key)
                .await
                .as_deref(),
            Some("旧值")
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn 存入后能取出且统计共享() {
        let cache = Cache::new(Duration::from_mins(1));
        let key = CacheKey::new("p", "JEI");
        assert!(cache.get(&key).await.is_none());
        cache.put(key, "结果".into()).await;
        assert_eq!(
            cache
                .clone()
                .get(&CacheKey::new("p", "jei"))
                .await
                .as_deref(),
            Some("结果")
        );
        assert_eq!(cache.stats().await.hits, 1);
        assert_eq!(cache.stats().await.misses, 1);
        assert!(cache.get(&CacheKey::new("另一来源", "jei")).await.is_none());
    }

    #[tokio::test]
    async fn 版本不同不命中且版本大小写归一() {
        let cache = Cache::with_default_ttl();
        cache
            .put(CacheKey::with_version("p", "q", "1-BETA"), "值".into())
            .await;
        assert!(
            cache
                .get(&CacheKey::with_version("p", "q", "2"))
                .await
                .is_none()
        );
        assert!(
            cache
                .get(&CacheKey::with_version("p", "q", "1-beta"))
                .await
                .is_some()
        );
        assert_eq!(
            CacheKey::new("p", "q"),
            CacheKey::with_version("p", "q", "")
        );
        assert_eq!(*read_ttl(&cache.ttl), Duration::from_hours(3 * 24));
    }

    #[test]
    fn 稳定指纹带格式版本且字段边界不碰撞() {
        let key = CacheKey::with_version("site:1", "a/b c 机械动力", "1");
        assert_eq!(key.file_stem(), key.clone().file_stem());
        assert!(key.file_stem().starts_with("v2-fnv1a64-"));
        assert_ne!(
            CacheKey::new("ab", "c").file_stem(),
            CacheKey::new("a", "bc").file_stem()
        );
        assert_ne!(
            key.file_stem(),
            CacheKey::with_version("site:1", "a/b c 机械动力", "2").file_stem()
        );
    }

    #[tokio::test]
    async fn 磁盘跨实例可读且清除返回实际数量() {
        let dir = temp_dir("clear");
        let cache = Cache::with_disk(Duration::from_hours(1), &dir);
        let key = CacheKey::new("p", "q");
        cache.put(key.clone(), "数据".into()).await;
        let fresh = Cache::with_disk(Duration::from_hours(1), &dir);
        assert_eq!(fresh.get(&key).await.as_deref(), Some("数据"));
        std::fs::write(dir.join("保留.txt"), "不是缓存").unwrap();
        let report = cache.clear().await;
        assert_eq!(report.memory_entries, 1);
        assert_eq!(report.disk_files, 1);
        assert_eq!(report.disk_bytes, "数据".len() as u64);
        assert_eq!(report.failed_files, 0);
        assert!(cache.is_empty().await);
        assert_eq!(cache.stats().await.hits, 0);
        assert!(dir.join("保留.txt").exists());
        assert!(
            Cache::with_disk(Duration::from_hours(1), &dir)
                .get(&key)
                .await
                .is_none()
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn 清除前在途结果不可回填但新请求可以写入() {
        let dir = temp_dir("generation");
        let cache = Cache::with_disk(Duration::from_hours(1), &dir);
        let generation = cache.generation().await;
        cache.clear().await;
        let key = CacheKey::new("p", "q");
        cache
            .put_if_current(key.clone(), "旧请求".into(), generation)
            .await;
        assert!(cache.get(&key).await.is_none());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        cache.put(key.clone(), "新请求".into()).await;
        assert_eq!(cache.get(&key).await.as_deref(), Some("新请求"));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn 取消磁盘任务不提前释放清除屏障() {
        let dir = temp_dir("cancel");
        let cache = Cache::with_disk(Duration::from_hours(1), &dir);
        let guard = cache.disk.clone().lock_owned().await;
        let (started, started_rx) = tokio::sync::oneshot::channel();
        let (release, release_rx) = std::sync::mpsc::channel();
        let path = dir.join(format!("{}.json", CacheKey::new("p", "q").file_stem()));
        let task = tokio::task::spawn_blocking(move || {
            let _guard = guard;
            started.send(()).unwrap();
            release_rx.recv().unwrap();
            write_disk_entry(&path, "在途写入");
        });
        started_rx.await.unwrap();
        task.abort();
        let clearing = {
            let cache = cache.clone();
            tokio::spawn(async move { cache.clear().await })
        };
        tokio::task::yield_now().await;
        assert!(!clearing.is_finished());
        release.send(()).unwrap();
        let report = clearing.await.unwrap();
        assert_eq!(report.disk_files, 1);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        task.await.unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn 内存按条数及字节淘汰() {
        let cache = Cache::with_default_ttl();
        for i in 0..MAX_MEMORY_ENTRIES + 10 {
            cache
                .put(CacheKey::new("p", i.to_string()), "值".into())
                .await;
        }
        assert_eq!(cache.len().await, MAX_MEMORY_ENTRIES);
        for i in 0..10 {
            cache
                .put(
                    CacheKey::new("大条目", i.to_string()),
                    "x".repeat(MAX_ENTRY_BYTES),
                )
                .await;
        }
        let state = cache.state.lock().await;
        assert!(
            state
                .entries
                .values()
                .map(|entry| entry.value.len())
                .sum::<usize>()
                <= MAX_MEMORY_BYTES
        );
    }

    #[tokio::test]
    async fn 修改有效期保留数据及共享磁盘锁和清除代次() {
        let dir = temp_dir("ttl_change");
        let original = Cache::with_disk(Duration::from_hours(1), &dir);
        let key = CacheKey::new("p", "q");
        original.put(key.clone(), "数据".into()).await;
        let updated = original.with_ttl(Duration::from_hours(2));
        assert!(Arc::ptr_eq(&original.state, &updated.state));
        assert!(Arc::ptr_eq(&original.disk, &updated.disk));
        assert_eq!(*read_ttl(&updated.ttl), Duration::from_hours(2));
        assert!(Arc::ptr_eq(&original.ttl, &updated.ttl));
        assert_eq!(*read_ttl(&original.ttl), Duration::from_hours(2));
        assert_eq!(updated.get(&key).await.as_deref(), Some("数据"));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        let generation = original.generation().await;
        updated.clear().await;
        original
            .put_if_current(key.clone(), "旧请求".into(), generation)
            .await;
        assert!(updated.get(&key).await.is_none());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn 内存命中不等待磁盘任务() {
        let cache = Cache::with_default_ttl();
        let key = CacheKey::new("p", "q");
        cache.put(key.clone(), "值".into()).await;
        let _disk = cache.disk.lock().await;
        let hit = tokio::time::timeout(Duration::from_millis(100), cache.get(&key)).await;
        assert_eq!(hit.unwrap().as_deref(), Some("值"));
    }

    #[test]
    fn 增量磁盘索引同时限制条数和字节且覆盖不重复计数() {
        let dir = temp_dir("index");
        let mut disk = DiskState::default();
        for i in 0..MAX_DISK_ENTRIES {
            disk.record(
                dir.join(format!("不存在的缓存-{i}")),
                SystemTime::UNIX_EPOCH,
                1,
            );
        }
        let path = dir.join("新缓存");
        assert!(disk.make_room(&path, 1));
        disk.record(path.clone(), SystemTime::now(), 1);
        assert_eq!(disk.files.len(), MAX_DISK_ENTRIES);
        disk.record(path.clone(), SystemTime::now(), 2);
        assert_eq!(disk.files.len(), MAX_DISK_ENTRIES);
        assert_eq!(disk.bytes, MAX_DISK_ENTRIES as u64 + 1);
        let mut disk = DiskState::default();
        disk.record(
            dir.join("不存在的大缓存"),
            SystemTime::UNIX_EPOCH,
            MAX_DISK_BYTES,
        );
        assert!(disk.make_room(&path, 1));
        disk.record(path, SystemTime::now(), 1);
        assert_eq!(disk.bytes, 1);
        assert_eq!(disk.files.len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn 磁盘回填同样遵守内存条数上限() {
        let dir = temp_dir("refill");
        for i in 0..MAX_MEMORY_ENTRIES + 3 {
            let key = CacheKey::new("p", i.to_string());
            std::fs::write(dir.join(format!("{}.json", key.file_stem())), "值").unwrap();
        }
        let cache = Cache::with_disk(Duration::from_hours(1), &dir);
        for i in 0..MAX_MEMORY_ENTRIES + 3 {
            assert!(
                cache
                    .get(&CacheKey::new("p", i.to_string()))
                    .await
                    .is_some()
            );
        }
        assert_eq!(cache.len().await, MAX_MEMORY_ENTRIES);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn 插入及读取会清理未被再次访问的过期项() {
        let cache = Cache::new(Duration::from_secs(10));
        let old_key = CacheKey::new("p", "old");
        cache.state.lock().await.entries.insert(
            old_key.clone(),
            Entry {
                value: "旧条目".into(),
                inserted: Instant::now().checked_sub(Duration::from_secs(20)).unwrap(),
            },
        );
        cache.put(CacheKey::new("p", "new"), "新条目".into()).await;
        assert_eq!(cache.len().await, 1);
        assert!(cache.get(&old_key).await.is_none());
    }

    #[tokio::test]
    async fn 磁盘回填不延长剩余有效期且过期项主动清理() {
        let dir = temp_dir("ttl");
        let key = CacheKey::new("p", "q");
        let path = dir.join(format!("{}.json", key.file_stem()));
        std::fs::write(&path, "值").unwrap();
        let age = Duration::from_secs(30);
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(SystemTime::now() - age))
            .unwrap();
        let cache = Cache::with_disk(Duration::from_mins(1), &dir);
        assert!(cache.get(&key).await.is_some());
        assert!(
            cache
                .state
                .lock()
                .await
                .entries
                .get(&key)
                .unwrap()
                .inserted
                .elapsed()
                >= age
        );
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_times(
                std::fs::FileTimes::new()
                    .set_modified(SystemTime::now() - Duration::from_secs(100)),
            )
            .unwrap();
        maintain_disk(
            &dir,
            Duration::from_mins(1),
            MAX_DISK_ENTRIES,
            MAX_DISK_BYTES,
        );
        assert!(!path.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn 磁盘维护按条数及字节淘汰且清理旧版和临时文件() {
        let dir = temp_dir("limits");
        for i in 0..5 {
            std::fs::write(dir.join(format!("v2-fnv1a64-{i:016x}.json")), "1234").unwrap();
        }
        std::fs::write(dir.join("0123456789abcdef.json"), "旧格式").unwrap();
        std::fs::write(dir.join("v2-fnv1a64-0123456789abcdef.json.tmp"), "临时").unwrap();
        maintain_disk(&dir, Duration::from_hours(1), 3, 8);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        assert!(!dir.join("0123456789abcdef.json").exists());
        assert!(!dir.join("v2-fnv1a64-0123456789abcdef.json.tmp").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn 损坏及超长磁盘条目不回填() {
        let dir = temp_dir("invalid");
        let cache = Cache::with_default_ttl();
        let key = CacheKey::new("p", "q");
        cache
            .put(key.clone(), "x".repeat(MAX_ENTRY_BYTES + 1))
            .await;
        assert!(cache.is_empty().await);
        let path = dir.join("invalid.json");
        std::fs::write(&path, [0xff]).unwrap();
        assert!(read_disk_entry(&path, Duration::from_hours(1)).is_none());
        assert!(!path.exists());
        std::fs::write(&path, "x".repeat(MAX_ENTRY_BYTES + 1)).unwrap();
        assert!(read_disk_entry(&path, Duration::from_hours(1)).is_none());
        assert!(!path.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn 清除失败显式返回且不递归删除目录() {
        let dir = temp_dir("error");
        std::fs::create_dir(dir.join("0123456789abcdef.json")).unwrap();
        let report = clear_disk(&dir, CacheClearReport::default());
        assert_eq!(report.disk_files, 0);
        assert!(dir.join("0123456789abcdef.json").is_dir());
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(
            clear_disk(&dir, CacheClearReport::default()).failed_files,
            1
        );
    }

    #[tokio::test]
    async fn 磁盘目录不可用时退化为内存() {
        let dir = temp_dir("blocked");
        let blocker = dir.join("file");
        std::fs::write(&blocker, "值").unwrap();
        let cache = Cache::with_disk(Duration::from_mins(1), blocker);
        cache.put(CacheKey::new("p", "q"), "值".into()).await;
        assert_eq!(cache.len().await, 1);
        assert!(cache.disk_dir().is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    async fn 预置旧条目(cache: &Cache, key: &CacheKey, age: Duration) -> PathBuf {
        cache.put(key.clone(), "原结果".into()).await;
        cache
            .state
            .lock()
            .await
            .entries
            .get_mut(key)
            .unwrap()
            .inserted = Instant::now().checked_sub(age).unwrap();
        let path = cache
            .disk_dir()
            .unwrap()
            .join(format!("{}.json", key.file_stem()));
        let modified = SystemTime::now() - age;
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(modified))
            .unwrap();
        cache
            .disk
            .lock()
            .await
            .record(path.clone(), modified, "原结果".len() as u64);
        path
    }

    async fn 确认等待<F: std::future::Future>(mut future: std::pin::Pin<&mut F>) {
        let pending = std::future::poll_fn(|context| {
            std::task::Poll::Ready(future.as_mut().poll(context).is_pending())
        })
        .await;
        assert!(pending, "测试闸门应让操作进入等待");
    }

    #[tokio::test]
    async fn 延长有效期后旧请求写入不淘汰仍有效条目() {
        let dir = temp_dir("shared_ttl_extend");
        let original = Cache::with_disk(Duration::from_mins(1), &dir);
        let key = CacheKey::new("p", "需要保留");
        let path = 预置旧条目(&original, &key, Duration::from_mins(2)).await;
        let generation = original.generation().await;
        let updated = original.with_ttl(Duration::from_mins(10));
        original
            .put_if_current(CacheKey::new("p", "另一请求"), "新结果".into(), generation)
            .await;
        assert_eq!(updated.get(&key).await.as_deref(), Some("原结果"));
        assert!(path.exists());
        assert!(
            original
                .state
                .lock()
                .await
                .entries
                .get(&key)
                .unwrap()
                .inserted
                .elapsed()
                >= Duration::from_mins(2),
            "更新策略不能重置条目的原始年龄"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn 缩短有效期后所有旧克隆立即拒绝过期内存和磁盘() {
        let dir = temp_dir("shared_ttl_shorten");
        let original = Cache::with_disk(Duration::from_mins(10), &dir);
        let key = CacheKey::new("p", "应当过期");
        let path = 预置旧条目(&original, &key, Duration::from_mins(2)).await;
        let old_clone = original.clone();
        let updated = original.with_ttl(Duration::from_mins(1));
        assert!(old_clone.get(&key).await.is_none());
        assert!(!path.exists());
        assert!(updated.get(&key).await.is_none());
        assert_eq!(original.len().await, 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn 等待磁盘锁的旧写入恢复后采用当前有效期() {
        let dir = temp_dir("shared_ttl_disk_wait");
        let original = Cache::with_disk(Duration::from_mins(1), &dir);
        let key = CacheKey::new("p", "等待期间延长");
        let path = 预置旧条目(&original, &key, Duration::from_mins(2)).await;
        let disk = original.disk.lock().await;
        let writing = original.put(CacheKey::new("p", "另一项"), "新结果".into());
        let mut writing = std::pin::pin!(writing);
        确认等待(writing.as_mut()).await;
        let updated = original.with_ttl(Duration::from_mins(10));
        drop(disk);
        writing.await;
        assert!(path.exists());
        assert_eq!(updated.get(&key).await.as_deref(), Some("原结果"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn 等待内存锁的旧读取恢复后采用缩短的有效期() {
        let original = Cache::new(Duration::from_mins(10));
        let key = CacheKey::new("p", "内存等待");
        original.put(key.clone(), "值".into()).await;
        let mut state = original.state.lock().await;
        state.entries.get_mut(&key).unwrap().inserted =
            Instant::now().checked_sub(Duration::from_mins(2)).unwrap();
        let reading = original.get(&key);
        let mut reading = std::pin::pin!(reading);
        确认等待(reading.as_mut()).await;
        let _updated = original.with_ttl(Duration::from_mins(1));
        drop(state);
        assert!(reading.await.is_none());
    }

    #[tokio::test]
    async fn 磁盘读取后等待内存回填期间缩短有效期不会返回过期值() {
        let dir = temp_dir("shared_ttl_refill_wait");
        let original = Cache::with_disk(Duration::from_mins(10), &dir);
        let key = CacheKey::new("p", "回填等待");
        预置旧条目(&original, &key, Duration::from_mins(2)).await;
        original.state.lock().await.entries.clear();
        let disk = original.disk.lock().await;
        let reading = original.get(&key);
        let mut reading = std::pin::pin!(reading);
        确认等待(reading.as_mut()).await;
        let state = original.state.lock().await;
        drop(disk);
        确认等待(reading.as_mut()).await;
        // 磁盘任务已经结束，读取协程尚未拿到内存锁。
        drop(original.disk.lock().await);
        let _updated = original.with_ttl(Duration::from_mins(1));
        drop(state);
        assert!(reading.await.is_none());
        assert!(original.is_empty().await);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn 阻塞池排队的读取在执行时才锁定有效期策略() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .max_blocking_threads(1)
            .build()
            .unwrap();
        runtime.block_on(async {
            let dir = temp_dir("shared_ttl_blocking_queue");
            let original = Cache::with_disk(Duration::from_mins(1), &dir);
            let key = CacheKey::new("p", "阻塞池等待");
            let path = 预置旧条目(&original, &key, Duration::from_mins(2)).await;
            original.state.lock().await.entries.clear();
            let (started, started_rx) = tokio::sync::oneshot::channel();
            let (release, release_rx) = std::sync::mpsc::channel();
            let blocker = tokio::task::spawn_blocking(move || {
                started.send(()).unwrap();
                release_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            });
            started_rx.await.unwrap();
            let reading = original.get(&key);
            let mut reading = std::pin::pin!(reading);
            确认等待(reading.as_mut()).await;
            let updated = original.with_ttl(Duration::from_mins(10));
            release.send(()).unwrap();
            assert_eq!(reading.await.as_deref(), Some("原结果"));
            assert_eq!(updated.get(&key).await.as_deref(), Some("原结果"));
            assert!(path.exists());
            blocker.await.unwrap();
            std::fs::remove_dir_all(dir).unwrap();
        });
    }
}
