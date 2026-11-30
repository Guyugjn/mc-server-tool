//! 有界的内存与磁盘两级缓存；克隆共享数据、清除代次及磁盘操作顺序。

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, RwLock, RwLockReadGuard,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant, SystemTime};

use tokio::sync::Mutex;
use triage_core::fingerprint::fingerprint;

mod database;
mod files;

/// 查询响应专用数据库文件；不能按文件名删除。
const QUERY_DATABASE_FILE: &str = "query-cache.redb";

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

    #[cfg(test)]
    fn file_stem(&self) -> String {
        format!("v2-fnv1a64-{:016x}", self.digest())
    }

    fn digest(&self) -> u64 {
        let mut bytes = Vec::new();
        for field in [&self.provider, &self.query, &self.version] {
            bytes.extend_from_slice(&(field.len() as u64).to_le_bytes());
            bytes.extend_from_slice(field.as_bytes());
        }
        fingerprint(&bytes)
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
    prepared: bool,
    store: Option<database::Store>,
}

struct DiskLocation {
    path: PathBuf,
    unavailable: AtomicBool,
}

impl DiskLocation {
    fn prepare(&self, disk: &mut DiskState, ttl: Duration) -> Result<(), database::Error> {
        if !disk.prepared {
            disk.store = database::Store::prepare(&self.path, ttl)?;
            disk.prepared = true;
            self.unavailable.store(false, Ordering::Release);
        }
        Ok(())
    }

    fn store<'a>(
        &self,
        disk: &'a mut DiskState,
        ttl: Duration,
        create: bool,
    ) -> Option<&'a mut database::Store> {
        if let Err(error) = self.prepare(disk, ttl) {
            self.note_failure(&error);
            return None;
        }
        if disk.store.is_none() {
            match database::Store::open(&self.path, create) {
                Ok(store) => {
                    disk.store = store;
                    self.unavailable.store(false, Ordering::Release);
                }
                Err(error) => self.note_failure(&error),
            }
        }
        disk.store.as_mut()
    }

    fn prepare_explicitly(
        &self,
        disk: &mut DiskState,
        ttl: Duration,
    ) -> Result<(), database::Error> {
        // 没有句柄时重新核验现状：原来不存在的目录可能已经出现，也可能变得不可写。
        let result = if let Some(store) = disk.store.as_mut() {
            store.verify_writable()
        } else {
            (|| {
                let store = database::Store::prepare_writable(&self.path, ttl)?;
                if let Some(store) = store {
                    store.verify_writable()?;
                    disk.store = Some(store);
                }
                Ok(())
            })()
        };
        match result {
            Ok(()) => {
                disk.prepared = true;
                self.unavailable.store(false, Ordering::Release);
            }
            Err(ref error) => self.note_failure(error),
        }
        result
    }

    fn note_failure(&self, error: &database::Error) {
        if !self.unavailable.swap(true, Ordering::AcqRel) {
            tracing::warn!(dir = %self.path.display(), %error, "查询缓存磁盘暂不可用，暂用内存缓存");
        }
    }
}

/// 内存与磁盘锁独立；磁盘任务持有拥有型锁，取消不会提前解除清除屏障。
/// 克隆共用内存清除代次，独立实例通过数据库事务访问同一磁盘缓存。
#[derive(Clone)]
pub struct Cache {
    state: Arc<Mutex<CacheState>>,
    disk: Arc<Mutex<DiskState>>,
    ttl: Arc<RwLock<Duration>>,
    disk_dir: Option<Arc<DiskLocation>>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct CacheStats {
    pub hits: u64,
    pub misses: u64,
}

/// 查询缓存的物理文件数和文件长度总和，不含判定记忆或内存条目。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct QueryDiskSummary {
    pub files: u64,
    pub bytes: u64,
}

/// 只读统计受管查询缓存文件，不加载库、不迁移、不创建缓存目录。
/// 不存在的目录视为空；调用方可将失败与确实没有缓存区分展示。
pub fn measure_query_disk(dir: &Path) -> io::Result<QueryDiskSummary> {
    files::measure(dir)
}

/// 显式准备磁盘缓存未完成，内存缓存仍可使用。
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct CachePrepareError(#[from] CachePrepareFailure);

#[derive(Debug, thiserror::Error)]
enum CachePrepareFailure {
    #[error("查询缓存磁盘准备失败：{0}")]
    Disk(#[source] database::Error),
    #[error("查询缓存磁盘准备任务异常：{0}")]
    Task(#[from] tokio::task::JoinError),
}

/// 清除的实际数量；`failed_files` 非零表示未完全清除，调用方不得报告成功。
#[derive(Debug, Clone, Copy, Default)]
pub struct CacheClearReport {
    pub memory_entries: usize,
    pub disk_files: u64,
    pub disk_bytes: u64,
    pub failed_files: u64,
    /// 数据库事务已清空的逻辑条目数，不计入物理文件数。
    pub disk_entries: u64,
    /// 已清空数据库条目的正文总字节数，不计入实际释放空间。
    pub disk_logical_bytes: u64,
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

    /// 只配置磁盘位置，不执行 I/O；首次磁盘操作在阻塞池中初始化。
    pub fn with_disk(ttl: Duration, dir: impl Into<PathBuf>) -> Self {
        Self {
            disk_dir: Some(Arc::new(DiskLocation {
                path: dir.into(),
                unavailable: AtomicBool::new(false),
            })),
            ..Self::new(ttl)
        }
    }

    /// 在阻塞池准备并验证磁盘缓存、迁移有效旧件；必要时建目录，但不创建空库。
    /// 失败时仍可使用内存，同一实例可再次调用；仅使用内存时无操作并返回成功。
    pub async fn prepare_disk(&self) -> Result<(), CachePrepareError> {
        let Some(dir) = self.disk_dir.clone() else {
            return Ok(());
        };
        let mut disk = self.disk.clone().lock_owned().await;
        let policy = Arc::clone(&self.ttl);
        tokio::task::spawn_blocking(move || {
            let ttl = read_ttl(&policy);
            dir.prepare_explicitly(&mut disk, *ttl)
                .map_err(CachePrepareFailure::Disk)
        })
        .await
        .map_err(CachePrepareFailure::from)??;
        Ok(())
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
            let digest = key.digest();
            let dir = Arc::clone(dir);
            let policy = Arc::clone(&self.ttl);
            tokio::task::spawn_blocking(move || {
                let ttl = read_ttl(&policy);
                let store = dir.store(&mut disk, *ttl, false)?;
                match store.get(digest, *ttl) {
                    Ok(entry) => entry,
                    Err(error) => {
                        tracing::debug!(%error, "查询缓存读取失败");
                        None
                    }
                }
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
        let digest = key.digest();
        let dir = Arc::clone(dir);
        let expected = expected.to_owned();
        let policy = Arc::clone(&self.ttl);
        let _ = tokio::task::spawn_blocking(move || {
            let ttl = read_ttl(&policy);
            if let Some(store) = dir.store(&mut disk, *ttl, false)
                && let Err(error) = store.invalidate(digest, &expected, *ttl)
            {
                tracing::warn!(%error, "坏查询缓存条目移除失败");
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
        let digest = key.digest();
        let dir = Arc::clone(dir);
        let policy = Arc::clone(&self.ttl);
        // 拥有型磁盘锁随任务移动；内存锁不跨磁盘 IO。
        let _ = tokio::task::spawn_blocking(move || {
            let ttl = read_ttl(&policy);
            if let Some(store) = dir.store(&mut disk, *ttl, true)
                && let Err(error) = store.put(digest, &value, *ttl, SystemTime::now())
            {
                tracing::debug!(%error, "查询缓存写入失败");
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
        let Some(dir) = self.disk_dir.clone() else {
            return report;
        };
        tokio::task::spawn_blocking(move || {
            let mut report = report;
            database::clear(&dir.path, disk.store.as_mut(), &mut report);
            disk.prepared = report.failed_files == 0 || disk.store.is_some();
            report
        })
        .await
        .unwrap_or(CacheClearReport {
            failed_files: 1,
            ..report
        })
    }

    /// 没有活动缓存句柄时，只清除指定目录的查询缓存，不创建或移除数据库文件。
    pub async fn clear_configured_disk(dir: PathBuf) -> CacheClearReport {
        tokio::task::spawn_blocking(move || {
            let mut report = CacheClearReport::default();
            database::clear(&dir, None, &mut report);
            report
        })
        .await
        .unwrap_or(CacheClearReport {
            failed_files: 1,
            ..CacheClearReport::default()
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

    /// 返回已配置且尚未降级的路径，本方法不执行磁盘探测。
    pub fn disk_dir(&self) -> Option<&Path> {
        self.disk_dir
            .as_deref()
            .filter(|dir| !dir.unavailable.load(Ordering::Acquire))
            .map(|dir| dir.path.as_path())
    }
}

// TTL 锁只在内存临界区或阻塞磁盘任务内持有，不跨 async 等待。
fn read_ttl(policy: &RwLock<Duration>) -> RwLockReadGuard<'_, Duration> {
    policy
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// 仅检查旧缓存文件名；不证明路径存在、类型、归属或可删除。
fn is_legacy_cache_file(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let stem = name
        .strip_suffix(".json.tmp")
        .or_else(|| name.strip_suffix(".json"));
    let Some(stem) = stem else { return false };
    let digest = stem.strip_prefix("v2-fnv1a64-").unwrap_or(stem);
    digest.len() == 16 && digest.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn legacy_digest(path: &Path) -> Option<u64> {
    let name = path.file_name()?.to_str()?;
    let digest = name.strip_prefix("v2-fnv1a64-")?.strip_suffix(".json")?;
    (digest.len() == 16 && digest.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then(|| u64::from_str_radix(digest, 16).ok())
        .flatten()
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
            let client = crate::HttpClient::new_loopback_fixture(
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
    async fn 响应收完后等待写缓存不占网络许可() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let (network_started, started) = tokio::sync::oneshot::channel();
        let (send_body, body_allowed) = tokio::sync::oneshot::channel();
        let serve = async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut input = [0; 4096];
            assert!(stream.read(&mut input).await.unwrap() > 0);
            network_started.send(()).unwrap();
            body_allowed.await.unwrap();
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                .await
                .unwrap();
            let (mut stream, _) = listener.accept().await.unwrap();
            assert!(stream.read(&mut input).await.unwrap() > 0);
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await
                .unwrap();
        };
        let cache = Cache::with_default_ttl();
        let client = crate::HttpClient::new_loopback_fixture(
            crate::SiteLimiter::new(crate::ThrottleConfig {
                concurrency: 1,
                min_interval: Duration::ZERO,
            }),
            cache.clone(),
        )
        .unwrap();
        let request = client.get_text("测试", "测试", &base);
        let observe = async {
            started.await.unwrap();
            let locked = cache.disk.lock().await;
            send_body.send(()).unwrap();
            let (ok, detail) = client.check_endpoint("测试", &base).await;
            assert!(ok, "同站后续请求须在缓存解锁前能发送：{detail}");
            assert_eq!(
                client.inflight().available_permits(),
                client.inflight().capacity()
            );
            drop(locked);
        };
        let ((), outcome, ()) = tokio::time::timeout(Duration::from_secs(2), async {
            tokio::join!(serve, request, observe)
        })
        .await
        .expect("磁盘缓存未解锁时，已收完正文的请求不应占用网络许可");
        assert!(matches!(outcome.unwrap(), crate::FetchOutcome::Ok(body) if body == "ok"));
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
        assert_eq!(fresh.clear().await.disk_entries, 1);
        drop(fresh);
        drop(cache);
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
        drop(cache);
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
        assert_eq!(report.disk_files, 0);
        assert_eq!(report.disk_entries, 1);
        assert_eq!(report.disk_logical_bytes, "数据".len() as u64);
        assert!(dir.join(QUERY_DATABASE_FILE).is_file());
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
        drop(fresh);
        drop(cache);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn 磁盘摘要不建目录不迁移且只统计独立查询文件() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("查询缓存");
        assert_eq!(
            measure_query_disk(&dir).unwrap(),
            QueryDiskSummary::default()
        );
        assert!(!dir.exists());
        let cache = Cache::with_disk(Duration::from_hours(1), &dir);
        cache
            .put(CacheKey::new("测试", "库内"), "条目".into())
            .await;
        let database = dir.join(QUERY_DATABASE_FILE);
        let legacy = dir.join("v2-fnv1a64-0123456789abcdef.json");
        std::fs::write(&legacy, "旧件").unwrap();
        std::fs::hard_link(&database, dir.join("未知库副本")).unwrap();
        std::fs::write(dir.join("local-decisions-v1.json"), "不是查询").unwrap();
        std::fs::create_dir(dir.join("0123456789abcde1.json")).unwrap();
        assert_eq!(
            measure_query_disk(&dir).unwrap(),
            QueryDiskSummary {
                files: 1,
                bytes: "旧件".len() as u64
            }
        );
        let duplicate = dir.join("未知库副本");
        drop(cache);
        std::fs::remove_file(duplicate).unwrap();
        let before = std::fs::read(&database).unwrap();
        assert_eq!(
            measure_query_disk(&dir).unwrap(),
            QueryDiskSummary {
                files: 2,
                bytes: (before.len() + "旧件".len()) as u64
            }
        );
        assert_eq!(std::fs::read(&database).unwrap(), before);
        assert_eq!(std::fs::read_to_string(legacy).unwrap(), "旧件");
    }

    #[tokio::test]
    async fn 显式准备返回真实失败且同一缓存修复后可重试() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("查询缓存");
        std::fs::write(&dir, "暂非目录").unwrap();
        let cache = Cache::with_disk(Duration::from_hours(1), &dir);
        assert!(cache.prepare_disk().await.is_err());
        assert!(cache.disk_dir().is_none());
        let key = CacheKey::new("测试", "保留内存");
        cache.put(key.clone(), "内存值".into()).await;
        assert_eq!(cache.get(&key).await.as_deref(), Some("内存值"));
        std::fs::remove_file(&dir).unwrap();
        cache.prepare_disk().await.unwrap();
        assert_eq!(cache.disk_dir(), Some(dir.as_path()));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        let database = dir.join(QUERY_DATABASE_FILE);
        std::fs::write(&database, "既有未知文件").unwrap();
        assert!(cache.prepare_disk().await.is_err());
        assert_eq!(std::fs::read_to_string(&database).unwrap(), "既有未知文件");
        std::fs::remove_file(database).unwrap();
        cache.prepare_disk().await.unwrap();
        cache.put(key.clone(), "磁盘值".into()).await;
        let fresh = Cache::with_disk(Duration::from_hours(1), &dir);
        fresh.prepare_disk().await.unwrap();
        assert_eq!(fresh.get(&key).await.as_deref(), Some("磁盘值"));
    }

    #[tokio::test]
    async fn 构造不枚举且准备仅迁移仍有效的旧条目() {
        let dir = temp_dir("lazy_full");
        let expired = SystemTime::now() - Duration::from_hours(2);
        for index in 0..16 {
            let key = CacheKey::new("p", index.to_string());
            let file =
                std::fs::File::create(dir.join(format!("{}.json", key.file_stem()))).unwrap();
            if index % 2 == 0 {
                file.set_times(std::fs::FileTimes::new().set_modified(expired))
                    .unwrap();
            }
        }
        let cache = Cache::with_disk(Duration::from_hours(1), &dir);
        assert!(!cache.disk.lock().await.prepared);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 16);
        assert_eq!(cache.len().await, 0, "仅读取内存条数不能触发磁盘维护");
        cache.prepare_disk().await.unwrap();
        assert!(cache.disk.lock().await.prepared);
        assert_eq!(
            cache.get(&CacheKey::new("p", "1")).await.as_deref(),
            Some("")
        );
        assert!(cache.get(&CacheKey::new("p", "0")).await.is_none());
        assert!(
            dir.join(format!("{}.json", CacheKey::new("p", "0").file_stem()))
                .exists()
        );
        #[cfg(windows)]
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 9);
        let report = cache.clear().await;
        assert_eq!(report.disk_entries, 8);
        drop(cache);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn 首次清除使用共享屏障且不先做过期淘汰() {
        let dir = temp_dir("lazy_clear");
        let key = CacheKey::new("p", "磁盘旧值");
        let path = dir.join(format!("{}.json", key.file_stem()));
        let mut file = std::fs::File::create(&path).unwrap();
        std::io::Write::write_all(&mut file, b"old").unwrap();
        file.set_times(
            std::fs::FileTimes::new().set_modified(SystemTime::now() - Duration::from_hours(2)),
        )
        .unwrap();
        drop(file);
        let cache = Cache::with_disk(Duration::from_hours(1), &dir);
        let clone = cache.clone();
        let previous = clone.generation().await;
        assert!(path.is_file(), "缓存构造不能先淘汰磁盘内容");
        let report = cache.clear().await;
        assert_eq!(report.disk_files, 1);
        assert_eq!(report.disk_bytes, 3);
        assert_eq!(report.failed_files, 0);
        clone
            .put_if_current(key.clone(), "旧代请求".into(), previous)
            .await;
        assert!(clone.get(&key).await.is_none());
        clone.put(key.clone(), "新代请求".into()).await;
        assert_eq!(cache.get(&key).await.as_deref(), Some("新代请求"));
        drop(clone);
        drop(cache);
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
        drop(cache);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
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
            std::fs::write(&path, "在途写入").unwrap();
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
        drop(cache);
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
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        drop(updated);
        drop(original);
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
        drop(cache);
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
        #[cfg(windows)]
        assert!(!path.exists());
        drop(cache);
        let reopened = Cache::with_disk(Duration::from_secs(1), &dir);
        assert!(reopened.get(&key).await.is_none());
        assert_eq!(reopened.clear().await.disk_entries, 0);
        drop(reopened);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn 损坏与超长旧条目不回填且后台不删除原文件() {
        let dir = temp_dir("invalid");
        let cache = Cache::with_disk(Duration::from_hours(1), &dir);
        let key = CacheKey::new("p", "q");
        cache
            .put(key.clone(), "x".repeat(MAX_ENTRY_BYTES + 1))
            .await;
        assert!(cache.is_empty().await);
        let invalid = dir.join(format!("{}.json", key.file_stem()));
        std::fs::write(&invalid, [0xff]).unwrap();
        let oversized_key = CacheKey::new("p", "oversized");
        let oversized = dir.join(format!("{}.json", oversized_key.file_stem()));
        std::fs::File::create(&oversized)
            .unwrap()
            .set_len(MAX_ENTRY_BYTES as u64 + 1)
            .unwrap();
        assert!(cache.get(&key).await.is_none());
        assert!(cache.get(&oversized_key).await.is_none());
        assert_eq!(std::fs::read(&invalid).unwrap(), [0xff]);
        assert!(oversized.exists());
        assert!(!dir.join(QUERY_DATABASE_FILE).exists());
        drop(cache);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn 清除不存在目录不创建空库且不递归删除目录() {
        let dir = temp_dir("error");
        let child = dir.join("without-cache");
        let report = Cache::clear_configured_disk(child.clone()).await;
        assert_eq!(report.failed_files, 0);
        assert!(!child.exists());
        let child = dir.join("0123456789abcdef.json");
        std::fs::create_dir(&child).unwrap();
        let report = Cache::clear_configured_disk(dir.clone()).await;
        assert_eq!(report.disk_files, 0);
        assert!(child.is_dir());
        std::fs::remove_dir_all(dir).unwrap();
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

    async fn 预置旧条目(cache: &Cache, key: &CacheKey, age: Duration) {
        cache.put(key.clone(), "原结果".into()).await;
        cache
            .state
            .lock()
            .await
            .entries
            .get_mut(key)
            .unwrap()
            .inserted = Instant::now().checked_sub(age).unwrap();
        cache
            .disk
            .lock()
            .await
            .store
            .as_mut()
            .unwrap()
            .put(
                key.digest(),
                "原结果",
                Duration::from_hours(1),
                SystemTime::now() - age,
            )
            .unwrap();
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
        预置旧条目(&original, &key, Duration::from_mins(2)).await;
        let generation = original.generation().await;
        let updated = original.with_ttl(Duration::from_mins(10));
        original
            .put_if_current(CacheKey::new("p", "另一请求"), "新结果".into(), generation)
            .await;
        assert_eq!(updated.get(&key).await.as_deref(), Some("原结果"));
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
        drop(updated);
        drop(original);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn 缩短有效期后所有旧克隆立即拒绝过期内存和磁盘() {
        let dir = temp_dir("shared_ttl_shorten");
        let original = Cache::with_disk(Duration::from_mins(10), &dir);
        let key = CacheKey::new("p", "应当过期");
        预置旧条目(&original, &key, Duration::from_mins(2)).await;
        let old_clone = original.clone();
        let updated = original.with_ttl(Duration::from_mins(1));
        assert!(old_clone.get(&key).await.is_none());
        assert!(updated.get(&key).await.is_none());
        assert_eq!(original.len().await, 0);
        drop(old_clone);
        drop(updated);
        drop(original);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn 等待磁盘锁的旧写入恢复后采用当前有效期() {
        let dir = temp_dir("shared_ttl_disk_wait");
        let original = Cache::with_disk(Duration::from_mins(1), &dir);
        let key = CacheKey::new("p", "等待期间延长");
        预置旧条目(&original, &key, Duration::from_mins(2)).await;
        {
            let disk = original.disk.lock().await;
            let writing = original.put(CacheKey::new("p", "另一项"), "新结果".into());
            let mut writing = std::pin::pin!(writing);
            确认等待(writing.as_mut()).await;
            let updated = original.with_ttl(Duration::from_mins(10));
            drop(disk);
            writing.await;
            assert_eq!(updated.get(&key).await.as_deref(), Some("原结果"));
        }
        drop(original);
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
        {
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
        }
        drop(original);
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
            预置旧条目(&original, &key, Duration::from_mins(2)).await;
            original.state.lock().await.entries.clear();
            let (started, started_rx) = tokio::sync::oneshot::channel();
            let (release, release_rx) = std::sync::mpsc::channel();
            let blocker = tokio::task::spawn_blocking(move || {
                started.send(()).unwrap();
                release_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            });
            started_rx.await.unwrap();
            {
                let reading = original.get(&key);
                let mut reading = std::pin::pin!(reading);
                确认等待(reading.as_mut()).await;
                let updated = original.with_ttl(Duration::from_mins(10));
                release.send(()).unwrap();
                assert_eq!(reading.await.as_deref(), Some("原结果"));
                assert_eq!(updated.get(&key).await.as_deref(), Some("原结果"));
            }
            blocker.await.unwrap();
            drop(original);
            std::fs::remove_dir_all(dir).unwrap();
        });
    }
}
