//! 缓存：避免对同一个模组反复请求。
//!
//! 缓存键由「来源 + 查询内容」组成。TTL 默认给得比较长，因为模组的
//! 服务端归属关系几乎不会变——一个模组去年是客户端模组，今年还是。
//!
//! **两级结构**：
//!
//! - 内存层：会话内重复查询直接命中，不碰磁盘
//! - 磁盘层：跨进程复用。用户关掉软件再打开、或者改完配置重扫一遍，
//!   已查过的模组不该再发一次请求
//!
//! 磁盘层存在的理由很实际：几百个模组的整合包，全量联网查一次要几分钟。
//! 用户调一下并发数、换个输出目录，不该导致这几分钟白跑。
//!
//! **克隆共享同一份状态**。`Cache` 内部全是 `Arc`，克隆只是多一个引用，
//! 底层数据是同一份。这点必须保证：并发查询任务各自持有 `Cache` 的克隆，
//! 如果克隆复制出独立数据，缓存就等于没有。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::Mutex;

/// 缓存键：来源标识 + 规范化后的查询串 + 该模组的版本号。
///
/// ## 为什么键里要带版本号
///
/// 2026-11-05 用户要求「同一个模组缓存三天」，并按选项 3 追加了
/// 「缓存键加上模组版本号」。
///
/// 只加 TTL 的话，语义仍然是「**按时间**过期」：模组作者今天发了新版，
/// 而旧条目还剩两天才过期，这两天里查到的一直是**旧版本**的归属结论。
/// 版本号进键之后语义变成「**按内容**过期」：
///
/// - 版本没变 → 同一个键，TTL 内直接命中，不必联网；
/// - 版本变了 → 换了一个键，**立刻**重新查，不用等 TTL 到期。
///
/// 两者是互补的，不是替代：TTL 兜住「同一版本但站上条目被修订」的情况，
/// 版本号兜住「换版本却还读旧结论」的情况。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CacheKey {
    pub provider: String,
    pub query: String,
    /// 查询所针对的模组版本。
    ///
    /// 空串表示「这次查询与版本无关」（比如按文件名推断的降级查询）。
    /// 刻意用空串而不是 `Option`：调用方到处传 `None` 会让签名噪音很大，
    /// 而 `String::new()` 在这里的语义是明确的——「没有版本维度」。
    pub version: String,
}

impl CacheKey {
    /// 不带版本维度的键（与版本无关的查询）。
    pub fn new(provider: impl Into<String>, query: impl Into<String>) -> Self {
        Self::with_version(provider, query, "")
    }

    /// 带版本维度的键。
    pub fn with_version(
        provider: impl Into<String>,
        query: impl Into<String>,
        version: impl Into<String>,
    ) -> Self {
        Self {
            provider: provider.into(),
            // 统一小写，避免大小写差异导致缓存失效
            query: query.into().to_lowercase(),
            // 版本号也归一成小写：`0.3.3` 与 `0.3.3-beta` 的大小写差异
            // 不该产生两个缓存条目
            version: version.into().to_lowercase(),
        }
    }

    /// 落盘时用的文件名。
    ///
    /// 直接用 hash 而不是拼原字符串：查询串里可能含 `/`、`:`、空格、
    /// 甚至中文，直接当文件名在 Windows 上会失败。hash 后的十六进制
    /// 文件名在哪个平台都安全。
    fn file_stem(&self) -> String {
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};

        let mut hasher = DefaultHasher::new();
        self.provider.hash(&mut hasher);
        self.query.hash(&mut hasher);
        // 版本参与哈希：这是「换版本 → 换键」得以成立的地方。
        // 少了这一行，版本号就只是一个没人读的字段。
        self.version.hash(&mut hasher);
        format!("{:016x}", hasher.finish())
    }
}

struct Entry {
    value: String,
    inserted: Instant,
}

/// 内存层最多保留多少条。
///
/// 没有上限时，几百个模组 × 多来源 × 每个来源两次请求（搜索页 + 详情页），
/// 网页类来源存的又是整页 HTML，一次扫描就能把几百 MB 常驻内存。
/// 过期项也只在「被再次读取」时才删，扫描结束后没人再读，
/// 等于永久驻留到进程退出。
///
/// 到上限后按插入时间淘汰最旧的一条。磁盘层不受影响，所以淘汰不会
/// 造成「数据丢了」，只是下次要从磁盘再读一次。
const MAX_MEMORY_ENTRIES: usize = 512;

/// 带 TTL 的两级缓存。
#[derive(Clone)]
pub struct Cache {
    entries: Arc<Mutex<HashMap<CacheKey, Entry>>>,
    ttl: Duration,
    /// 命中与未命中的计数，用于在界面上展示缓存效果
    stats: Arc<Mutex<CacheStats>>,
    /// 磁盘缓存目录。`None` 表示纯内存
    disk_dir: Option<Arc<PathBuf>>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct CacheStats {
    pub hits: u64,
    pub misses: u64,
}

impl Cache {
    pub fn new(ttl: Duration) -> Self {
        Self {
            entries: Arc::new(Mutex::new(HashMap::new())),
            ttl,
            stats: Arc::new(Mutex::new(CacheStats::default())),
            disk_dir: None,
        }
    }

    /// 默认 3 天。
    ///
    /// 2026-11-05 用户要求「同一个模组缓存三天」，由 7 天改为 3 天。
    ///
    /// ⚠ 单靠缩短 TTL 并不能解决「换了版本还在读旧结论」——
    /// 那要靠 [`CacheKey::with_version`] 把版本号放进键里。
    /// 两者是互补关系，不能只做其中一个。
    pub fn with_default_ttl() -> Self {
        // `Duration::from_days` 在当前 Rust 版本仍是不稳定的
        // （feature `duration_constructors`），所以用 `from_hours` 写「3 天」：
        // 3 × 24 小时照样一眼能读出业务含义。
        Self::new(Duration::from_hours(3 * 24))
    }

    /// 带磁盘持久化的缓存。
    ///
    /// 目录会被自动创建。创建失败时静默退化为纯内存——
    /// 缓存写不进去不该让程序用不了。
    pub fn with_disk(ttl: Duration, dir: impl Into<PathBuf>) -> Self {
        let dir: PathBuf = dir.into();
        if let Err(e) = std::fs::create_dir_all(&dir) {
            tracing::warn!(
                dir = %dir.display(),
                error = %e,
                "缓存目录创建失败，退化为纯内存缓存"
            );
            return Self::new(ttl);
        }

        Self {
            entries: Arc::new(Mutex::new(HashMap::new())),
            ttl,
            stats: Arc::new(Mutex::new(CacheStats::default())),
            disk_dir: Some(Arc::new(dir)),
        }
    }

    pub async fn get(&self, key: &CacheKey) -> Option<String> {
        // 先看内存
        {
            let mut entries = self.entries.lock().await;

            let expired = entries
                .get(key)
                .is_some_and(|e| e.inserted.elapsed() > self.ttl);

            if expired {
                entries.remove(key);
            }

            if let Some(v) = entries.get(key).map(|e| e.value.clone()) {
                drop(entries);
                self.stats.lock().await.hits += 1;
                return Some(v);
            }
        }

        // 再看磁盘。
        //
        // `read_disk` 是同步 IO，不能在 async 上下文里直接调：
        // 扫描时每个模组的每次查询都会走到这里，而 Windows 上文件系统抖动
        // （杀毒实时扫描、机械盘寻道）单次可达几十毫秒，会占住 tokio 的
        // worker 线程，让「并发 4」的实际吞吐明显低于配置值——
        // 而那组「并发 4 最优」的实测结论正是基于这个前提得出的。
        if let Some(value) = self.read_disk_async(key).await {
            // 回填内存，后续命中不再碰磁盘
            self.entries.lock().await.insert(
                key.clone(),
                Entry {
                    value: value.clone(),
                    inserted: Instant::now(),
                },
            );
            self.stats.lock().await.hits += 1;
            return Some(value);
        }

        self.stats.lock().await.misses += 1;
        None
    }

    pub async fn put(&self, key: CacheKey, value: String) {
        {
            let mut entries = self.entries.lock().await;

            // 到上限时先淘汰最旧的一条。
            // 只在真正要超限时才扫一遍，正常路径没有额外开销。
            if entries.len() >= MAX_MEMORY_ENTRIES
                && !entries.contains_key(&key)
                && let Some(oldest) = entries
                    .iter()
                    .min_by_key(|(_, e)| e.inserted)
                    .map(|(k, _)| k.clone())
            {
                entries.remove(&oldest);
            }

            entries.insert(
                key.clone(),
                Entry {
                    value: value.clone(),
                    inserted: Instant::now(),
                },
            );
        }

        self.write_disk_async(&key, &value).await;
    }

    pub async fn stats(&self) -> CacheStats {
        *self.stats.lock().await
    }

    /// 清空缓存。用户在界面上点「重新查询」时调用。
    ///
    /// 磁盘文件也一并删掉，否则「清空」只是清了内存，
    /// 下次启动又能读到旧数据，用户会觉得按钮没生效。
    pub async fn clear(&self) {
        self.entries.lock().await.clear();
        *self.stats.lock().await = CacheStats::default();

        if let Some(dir) = &self.disk_dir {
            let dir = dir.clone();
            let _ = tokio::task::spawn_blocking(move || {
                if let Ok(entries) = std::fs::read_dir(dir.as_ref()) {
                    for e in entries.flatten() {
                        let _ = std::fs::remove_file(e.path());
                    }
                }
            })
            .await;
        }
    }

    pub async fn len(&self) -> usize {
        self.entries.lock().await.len()
    }

    pub async fn is_empty(&self) -> bool {
        self.len().await == 0
    }

    /// 磁盘缓存目录，供设置页展示。
    pub fn disk_dir(&self) -> Option<&Path> {
        self.disk_dir.as_deref().map(std::path::PathBuf::as_path)
    }

    /* ── 磁盘读写的同步实现 ── */

    /// 在阻塞线程池里读磁盘，避免同步 IO 占住异步 worker。
    async fn read_disk_async(&self, key: &CacheKey) -> Option<String> {
        let path = self.entry_path(key)?;
        let ttl = self.ttl;

        tokio::task::spawn_blocking(move || read_disk_entry(&path, ttl))
            .await
            .ok()
            .flatten()
    }

    /// 在阻塞线程池里写磁盘。
    async fn write_disk_async(&self, key: &CacheKey, value: &str) {
        let Some(path) = self.entry_path(key) else {
            return;
        };
        let value = value.to_string();

        let _ = tokio::task::spawn_blocking(move || write_disk_entry(&path, &value)).await;
    }

    fn entry_path(&self, key: &CacheKey) -> Option<PathBuf> {
        self.disk_dir
            .as_ref()
            .map(|dir| dir.join(format!("{}.json", key.file_stem())))
    }
}

/// 读一条磁盘缓存。过期或损坏都返回 `None`。
fn read_disk_entry(path: &Path, ttl: Duration) -> Option<String> {
    // 用修改时间判断是否过期，省得在文件里存时间戳
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta.modified().ok()?;
    if modified.elapsed().ok()? > ttl {
        let _ = std::fs::remove_file(path);
        return None;
    }

    if let Ok(text) = std::fs::read_to_string(path) {
        Some(text)
    } else {
        // 半截文件（进程在写入途中被杀）会一直读失败下去：
        // TTL 没过，文件就一直在，每次启动都读它、每次都失败。
        // 删掉它，下次联网重新取一次，代价远小于永久缓存失效。
        let _ = std::fs::remove_file(path);
        None
    }
}

/// 写一条磁盘缓存。先写临时文件再改名。
fn write_disk_entry(path: &Path, value: &str) {
    // 直接覆盖目标文件时，进程若在写入途中被杀，留下的是半截内容；
    // 而 rename 在同一卷上是原子的，目录里要么是旧内容、要么是完整的新内容。
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, value).is_err() {
        tracing::debug!(path = %path.display(), "缓存写入失败");
        let _ = std::fs::remove_file(&tmp);
        return;
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        tracing::debug!(
            path = %path.display(),
            error = %e,
            "缓存写入失败"
        );
        let _ = std::fs::remove_file(&tmp);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("modtriage_cache_{}_{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[tokio::test]
    async fn 存入后能取出() {
        let cache = Cache::new(Duration::from_mins(1));
        let key = CacheKey::new("modrinth", "jei");
        cache.put(key.clone(), "结果".into()).await;
        assert_eq!(cache.get(&key).await.as_deref(), Some("结果"));
    }

    #[tokio::test]
    async fn 大小写不敏感() {
        let cache = Cache::new(Duration::from_mins(1));
        cache
            .put(CacheKey::new("modrinth", "JEI"), "v".into())
            .await;
        assert!(cache.get(&CacheKey::new("modrinth", "jei")).await.is_some());
    }

    #[tokio::test]
    async fn 不同来源不共享缓存() {
        let cache = Cache::new(Duration::from_mins(1));
        let k1 = CacheKey::new("modrinth", "jei");
        cache.put(k1.clone(), "a".into()).await;
        assert!(
            cache
                .get(&CacheKey::new("curseforge", "jei"))
                .await
                .is_none()
        );
    }

    #[tokio::test]
    async fn 过期后取不到() {
        let cache = Cache::new(Duration::from_millis(30));
        let key = CacheKey::new("p", "q");
        cache.put(key.clone(), "v".into()).await;
        assert!(cache.get(&key).await.is_some());
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert!(cache.get(&key).await.is_none());
    }

    #[tokio::test]
    async fn 统计命中与未命中() {
        let cache = Cache::new(Duration::from_mins(1));
        let key = CacheKey::new("p", "q");
        cache.get(&key).await;
        cache.put(key.clone(), "v".into()).await;
        cache.get(&key).await;

        let s = cache.stats().await;
        assert_eq!(s.misses, 1);
        assert_eq!(s.hits, 1);
    }

    #[tokio::test]
    async fn 清空后为空() {
        let cache = Cache::new(Duration::from_mins(1));
        cache.put(CacheKey::new("p", "q"), "v".into()).await;
        cache.clear().await;
        assert!(cache.is_empty().await);
    }

    #[tokio::test]
    async fn 克隆共享同一份数据() {
        let cache = Cache::new(Duration::from_mins(1));
        let clone = cache.clone();

        let key = CacheKey::new("p", "q");
        cache.put(key.clone(), "共享".into()).await;

        assert_eq!(
            clone.get(&key).await.as_deref(),
            Some("共享"),
            "克隆必须共享底层数据，否则并发任务间缓存失效"
        );
    }

    #[tokio::test]
    async fn 磁盘缓存跨实例可读() {
        let dir = temp_dir("disk");
        let key = CacheKey::new("minekuai", "jei");

        {
            let cache = Cache::with_disk(Duration::from_hours(1), &dir);
            cache.put(key.clone(), "磁盘数据".into()).await;
        }

        // 新建一个实例，模拟程序重启
        let cache2 = Cache::with_disk(Duration::from_hours(1), &dir);
        assert_eq!(
            cache2.get(&key).await.as_deref(),
            Some("磁盘数据"),
            "重启后应能从磁盘读到"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn 磁盘缓存清空后读不到() {
        let dir = temp_dir("disk_clear");
        let key = CacheKey::new("minekuai", "jei");

        let cache = Cache::with_disk(Duration::from_hours(1), &dir);
        cache.put(key.clone(), "x".into()).await;
        cache.clear().await;

        let fresh = Cache::with_disk(Duration::from_hours(1), &dir);
        assert!(
            fresh.get(&key).await.is_none(),
            "清空必须连磁盘一起清，否则按钮看起来没生效"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn 磁盘文件名对特殊字符安全() {
        let dir = temp_dir("safe");
        let cache = Cache::with_disk(Duration::from_hours(1), &dir);

        // 含斜杠、冒号、空格、中文的查询串
        let key = CacheKey::new("site:1", "a/b c 机械动力");
        cache.put(key.clone(), "v".into()).await;

        assert!(cache.get(&key).await.is_some(), "特殊字符不应导致落盘失败");
        assert_eq!(cache.len().await, 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn 磁盘目录不可用时退化为内存() {
        // 用一个必然无法创建的路径（把文件当目录用）
        let blocker = temp_dir("blocked").join("file");
        std::fs::write(&blocker, b"x").unwrap();

        let cache = Cache::with_disk(Duration::from_mins(1), &blocker);

        // 不应 panic，仍能当内存缓存用
        let key = CacheKey::new("p", "q");
        cache.put(key.clone(), "v".into()).await;
        assert_eq!(cache.get(&key).await.as_deref(), Some("v"));
        assert!(cache.disk_dir().is_none());

        let _ = std::fs::remove_dir_all(blocker.parent().unwrap());
    }

    // ── 版本参与缓存键（2026-11-05 用户要求）──

    /// 换版本必须换键：换了版本还读旧条目，等于把旧结论当成本版本的结论。
    ///
    /// 这条是「缓存三天」之外的另一半。只缩短 TTL 的话，换版本仍要等
    /// 最多三天；版本进键之后，换版本是**立刻**重查。
    #[tokio::test]
    async fn 版本不同的键互不影响() {
        let cache = Cache::new(Duration::from_mins(5));
        let v1 = CacheKey::with_version("mcmod", "https://x/class/1", "0.3.3");
        let v2 = CacheKey::with_version("mcmod", "https://x/class/1", "0.4.0");

        cache.put(v1.clone(), "旧版本结论".into()).await;

        assert!(
            cache.get(&v2).await.is_none(),
            "换了版本还命中旧条目，说明版本没有真正参与缓存键"
        );
        assert_eq!(
            cache.get(&v1).await.as_deref(),
            Some("旧版本结论"),
            "同一版本必须照常命中"
        );
    }

    /// 不带版本维度时，行为与旧接口一致（空串版本 == 无版本）。
    #[tokio::test]
    async fn 空版本与_new_等价() {
        let cache = Cache::new(Duration::from_mins(5));
        cache.put(CacheKey::new("p", "q"), "值".into()).await;
        assert!(
            cache
                .get(&CacheKey::with_version("p", "q", ""))
                .await
                .is_some(),
            "空版本应当等价于不带版本维度"
        );
    }

    /// 版本号的大小写不该产生两个条目（与查询串的归一化保持一致）。
    #[tokio::test]
    async fn 版本号大小写不敏感() {
        let cache = Cache::new(Duration::from_mins(5));
        cache
            .put(CacheKey::with_version("p", "q", "0.3.3-BETA"), "v".into())
            .await;
        assert!(
            cache
                .get(&CacheKey::with_version("p", "q", "0.3.3-beta"))
                .await
                .is_some(),
            "版本号大小写差异不该产生两个缓存条目"
        );
    }

    /// 默认 TTL 是 3 天（用户要求），不是 7 天。
    ///
    /// 注意：真正生效的是配置里的 `cache_ttl_secs`，这里守的是
    /// 纯内存场景（测试与 `make_scanner`）用的那个默认值。
    #[test]
    fn 默认缓存有效期是三天() {
        let cache = Cache::with_default_ttl();
        assert_eq!(
            cache.ttl,
            Duration::from_hours(3 * 24),
            "用户要求同一个模组缓存三天"
        );
    }
}
