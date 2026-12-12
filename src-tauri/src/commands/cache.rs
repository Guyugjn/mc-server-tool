//! 查询缓存管理。

use crate::AppState;
use serde::Serialize;
use tauri::State;

/* ───────────────────────── 缓存管理 ───────────────────────── */

/// 缓存目录的统计结果。
///
/// 字段名全部 snake_case，前端 `types.ts` 里的 `CacheInfo` 逐字对应。
#[derive(Serialize)]
pub struct CacheInfo {
    /// 缓存目录绝对路径
    pub dir: String,
    /// 磁盘占用字节数
    pub bytes: u64,
    /// 磁盘上的已知缓存文件数
    pub entries: u64,
    /// 统计失败时 `bytes` 与 `entries` 不代表真实值；其余健康信息仍有效。
    pub disk_usage_error: Option<&'static str>,
    /// 当前内存缓存条目数，与磁盘文件数分别展示。
    pub memory_entries: usize,
    /// 内存缓存不可用时的原因；有值时 `memory_entries` 的 0 不代表缓存为空。
    pub memory_error: Option<String>,
    /// 查询缓存当前无法持久化的原因；恢复后清除。
    pub cache_warning: Option<crate::InitFailure>,
    /// 当前 TTL，秒
    pub ttl_secs: u64,
}

/// 缓存保留天数的合法区间。
///
/// **不提供「永久」**：缓存无限膨胀既占盘又让过时数据永远不被刷新，
/// 而配置里 `cache_ttl_secs` 是 `u64`，用 0 或极大值表示「永久」会让
/// 读取方各自解释一遍。90 天足够覆盖任何真实的模组换代周期。
pub(super) const CACHE_TTL_MIN_DAYS: u64 = 1;
pub(super) const CACHE_TTL_MAX_DAYS: u64 = 90;

/// 读缓存占用。
///
/// 只读，不触发任何网络请求，也不会在扫描进行中失败——
/// 用户想看「现在占了多少」不该被别的事情挡住。
#[tauri::command]
pub async fn cache_info(state: State<'_, AppState>) -> Result<CacheInfo, String> {
    Ok(cache_info_snapshot(&state).await)
}

async fn cache_info_snapshot(state: &AppState) -> CacheInfo {
    let dir = state.cache_dir();
    let ttl_secs = state.config().cache_ttl_secs;

    // 遍历目录可能上万条，放阻塞线程池，别占 tokio 的 worker。
    let (bytes, entries, disk_usage_error) =
        match tokio::task::spawn_blocking(move || measure_dir(&dir)).await {
            Ok(Ok((bytes, entries))) => (bytes, entries, None),
            _ => (0, 0, Some("无法读取磁盘缓存占用。请检查缓存目录及其权限。")),
        };

    let (memory_entries, memory_error) = match state.http() {
        Ok(http) => (http.cache().len().await, None),
        Err(error) => (0, Some(error)),
    };

    let (_, cache_warning) = state.query_cache_status();
    CacheInfo {
        dir: state.cache_dir().display().to_string(),
        bytes,
        entries,
        disk_usage_error,
        memory_entries,
        memory_error,
        cache_warning,
        ttl_secs,
    }
}

/// 合并查询缓存所有者的摘要和独立判定记忆的空间占用。
pub(super) fn measure_dir(dir: &std::path::Path) -> std::io::Result<(u64, u64)> {
    let query = triage_net::cache::measure_query_disk(dir)?;
    let mut result = (query.bytes, query.files);
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(result),
        Err(error) => return Err(error),
    };
    for entry in entries {
        let path = entry?.path();
        if crate::scanner::decision_memory::owns_file(&path) {
            match std::fs::symlink_metadata(&path) {
                Ok(meta) if meta.is_file() && !crate::path_safety::is_link_or_reparse(&meta) => {
                    result.0 = result.0.saturating_add(meta.len());
                    result.1 = result.1.saturating_add(1);
                }
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
    }
    Ok(result)
}

/// 清空查询缓存，返回删掉的文件数。
///
/// **只清理受管理缓存**，不删配置、不删上次结果——
/// 那两样是用户的数据，清缓存不该连带清掉。
///
/// **扫描进行中必须拒绝**。判断依据是 `scan_running` 而不是 `scan_cancel`：
/// 用户点了取消之后扫描还在收尾，这段时间缓存仍在被读写，
/// 此时删文件会让扫描读到半截条目或写入到已删除的目录。
#[tauri::command]
pub async fn clear_query_cache(state: State<'_, AppState>) -> Result<CacheClearResult, String> {
    let _scan = crate::ScanRunningGuard::try_acquire(state.scan_running())
        .ok_or("扫描进行中，结束后再清缓存")?;
    clear_cache_state(&state).await
}

/// 两层缓存的清除统计，内存项与磁盘文件分别计数，不能相加误称条目数。
#[derive(Serialize)]
pub struct CacheClearResult {
    pub memory_entries: usize,
    pub disk_files: u64,
    pub disk_bytes: u64,
    pub disk_entries: u64,
}

pub(super) async fn clear_cache_state(state: &AppState) -> Result<CacheClearResult, String> {
    let http = state.http().ok();
    clear_cache_layers(http.as_ref().map(|http| http.cache()), state.cache_dir()).await
}

/// 共享实例及回退路径走同一数据库清除契约；判定记忆另用自己的进程间锁。
async fn clear_cache_layers(
    cache: Option<&triage_net::Cache>,
    configured_dir: std::path::PathBuf,
) -> Result<CacheClearResult, String> {
    let mut report = if let Some(cache) = cache {
        cache.clear().await
    } else {
        triage_net::Cache::clear_configured_disk(configured_dir.clone()).await
    };
    if report.failed_files > 0 {
        return Err(format!(
            "清空缓存失败：已清理 {} 条内存缓存、{} 条库内记录和 {} 个旧文件，但仍有 {} 个磁盘操作失败。请关闭其他程序副本、检查权限后重试。",
            report.memory_entries, report.disk_entries, report.disk_files, report.failed_files
        ));
    }
    let (files, bytes) = tokio::task::spawn_blocking(move || {
        crate::scanner::decision_memory::clear(&configured_dir)
    })
    .await
    .map_err(|e| format!("清空判定缓存任务失败：{e}"))?
    .map_err(|e| format!("查询缓存已清理，但清空判定缓存失败：{e}"))?;
    report.disk_bytes += bytes;
    report.disk_files += files;
    tracing::info!(
        memory_entries = report.memory_entries,
        disk_entries = report.disk_entries,
        disk_files = report.disk_files,
        "已清理查询缓存和本地判定记忆"
    );
    Ok(CacheClearResult {
        memory_entries: report.memory_entries,
        disk_files: report.disk_files,
        disk_bytes: report.disk_bytes,
        disk_entries: report.disk_entries,
    })
}

/// 改缓存保留天数，返回落盘后的实际秒数。
///
/// 夹到 `[1, 90]` 天：调用方传 0 或 10000 都不会让配置进入无意义状态。
/// **返回值是落盘后重新读出来的**，而不是入参换算的结果——
/// 前端据此显示「已保存为 X 天」，必须与磁盘一致。
///
/// 写盘失败必须拒绝命令，不能把仅存在内存中的数值报告为「已保存」。
#[tauri::command]
pub fn set_cache_ttl(state: State<'_, AppState>, days: u64) -> Result<u64, String> {
    let secs = ttl_days_to_secs(days);

    let saved = state
        .try_mutate_config(|c| {
            c.cache_ttl_secs = secs;
        })?
        .cache_ttl_secs;
    tracing::info!(days, secs = saved, "缓存保留时长已更新");
    Ok(saved)
}

/// 把用户给的天数夹到合法区间并换算成秒。
///
/// 抽成纯函数只为一件事：**让夹取行为能被测试覆盖**。原来这段逻辑内联在
/// 命令里，而命令要 `State<AppState>`，测试根本构造不出来——于是「传 0 会怎样」
/// 「传 u64::MAX 会不会溢出」这两个问题谁也没验过。
///
/// 顺序很重要：**先夹再乘**。先乘的话 `u64::MAX * 86400` 会溢出，
/// debug 构建直接 panic，release 构建静默回绕成一个很小的数——
/// 那会让缓存变成「立刻全过期」，而用户以为自己设的是永久。
///
/// 夹取走 `validate::clamp_u64`：数值型 IPC 参数的区间规则集中在一处，
/// 免得「这里夹了、那里忘了」。
pub(super) fn ttl_days_to_secs(days: u64) -> u64 {
    crate::validate::clamp_u64(days, CACHE_TTL_MIN_DAYS, CACHE_TTL_MAX_DAYS) * 24 * 3600
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;
    use triage_net::{Cache, CacheKey};

    fn 临时目录(label: &str) -> std::path::PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "modtriage_command_cache_{label}_{}_{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[tokio::test]
    async fn 磁盘占用不可读仍公开内存和持久化状态且恢复后清除告警() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::config_test_state(root.path());
        let dir = state.cache_dir();
        state.retry_http_init().unwrap();
        let http = state.http().unwrap();
        std::fs::write(&dir, "暂非目录").unwrap();
        let key = CacheKey::new("夹具", "键");
        http.cache().put(key.clone(), "内存值".into()).await;

        let degraded = cache_info_snapshot(&state).await;
        assert!(degraded.disk_usage_error.is_some());
        assert_eq!(degraded.cache_warning.unwrap().stage, "准备缓存目录");
        assert!(degraded.memory_error.is_none());
        assert_eq!(degraded.memory_entries, 1);

        std::fs::remove_file(&dir).unwrap();
        http.cache().put(key, "磁盘值".into()).await;
        let recovered = cache_info_snapshot(&state).await;
        assert!(recovered.cache_warning.is_none());
        assert!(recovered.disk_usage_error.is_none());
        assert_eq!(recovered.entries, 1);
        assert_eq!(recovered.memory_entries, 1);
    }

    #[tokio::test]
    async fn 内存降级后恢复的磁盘目录也清除且根目录保留() {
        let root = 临时目录("degraded");
        let dir = root.join("cache");
        std::fs::write(&dir, "暂时不是目录").unwrap();
        let cache = Cache::with_disk(Duration::from_mins(10), &dir);
        cache.put(CacheKey::new("p", "内存条目"), "值".into()).await;
        assert!(cache.disk_dir().is_none());
        std::fs::remove_file(&dir).unwrap();
        let key = CacheKey::new("p", "磁盘旧条目");
        {
            let disk = Cache::with_disk(Duration::from_mins(10), &dir);
            disk.put(key.clone(), "旧结果".into()).await;
        }
        let report = clear_cache_layers(Some(&cache), dir.clone()).await.unwrap();
        assert_eq!(report.memory_entries, 1);
        assert_eq!(report.disk_entries, 1);
        assert!(cache.is_empty().await);
        assert!(dir.is_dir());
        assert!(
            Cache::with_disk(Duration::from_mins(10), &dir)
                .get(&key)
                .await
                .is_none()
        );
        drop(cache);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn 正常磁盘缓存清除共享克隆且仍可继续写盘() {
        let root = 临时目录("normal");
        let dir = root.join("cache");
        let cache = Cache::with_disk(Duration::from_mins(10), &dir);
        let clone = cache.clone();
        let key = CacheKey::new("p", "结果");
        cache.put(key.clone(), "旧结果".into()).await;
        let report = clear_cache_layers(Some(&cache), dir.clone()).await.unwrap();
        assert_eq!(report.memory_entries, 1);
        assert_eq!(report.disk_entries, 1);
        assert!(dir.is_dir());
        assert!(clone.get(&key).await.is_none());
        clone.put(key.clone(), "新结果".into()).await;
        assert_eq!(
            Cache::with_disk(Duration::from_mins(10), &dir)
                .get(&key)
                .await
                .as_deref(),
            Some("新结果")
        );
        drop(clone);
        drop(cache);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn 正常磁盘清理同时移除判定记忆并按实际字节计数() {
        let root = 临时目录("decision_memory");
        let dir = root.join("cache");
        std::fs::create_dir_all(&dir).unwrap();
        let cache = Cache::with_disk(Duration::from_mins(10), &dir);
        std::fs::write(dir.join("local-decisions-v1.json"), "abc").unwrap();
        std::fs::write(dir.join("local-decisions-v1.tmp"), "ab").unwrap();
        cache.put(CacheKey::new("p", "结果"), "a".into()).await;
        let (before_bytes, before_files) = measure_dir(&dir).unwrap();
        assert!(before_bytes > 5);
        assert_eq!(before_files, 3);
        let report = clear_cache_layers(Some(&cache), dir.clone()).await.unwrap();
        assert!(report.disk_bytes >= 5);
        assert_eq!(report.disk_files, 2);
        assert_eq!(report.disk_entries, 1);
        assert_eq!(report.memory_entries, 1);
        assert!(!dir.join("local-decisions-v1.json").exists());
        assert!(!dir.join("local-decisions-v1.tmp").exists());
        assert!(measure_dir(&dir).unwrap().1 <= 1);
        drop(cache);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn 未初始化客户端也清除旧格式但保留未知文件和子目录() {
        let root = 临时目录("no_client");
        let dir = root.join("cache");
        std::fs::create_dir_all(dir.join("保留子目录")).unwrap();
        std::fs::write(dir.join("v2-fnv1a64-0123456789abcdef.json"), "旧结果").unwrap();
        std::fs::write(dir.join("用户文件.json"), "保留").unwrap();
        std::fs::write(root.join("config.json"), "用户配置").unwrap();
        let report = clear_cache_layers(None, dir.clone()).await.unwrap();
        assert_eq!(report.memory_entries, 0);
        assert_eq!(report.disk_files, 1);
        assert_eq!(report.disk_bytes, "旧结果".len() as u64);
        assert!(dir.join("保留子目录").is_dir());
        assert!(root.join("config.json").is_file());
        assert!(dir.join("用户文件.json").is_file());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn 降级磁盘清除失败不能报告成功() {
        let root = 临时目录("failure");
        let dir = root.join("cache");
        std::fs::write(&dir, "仍不是目录").unwrap();
        let cache = Cache::with_disk(Duration::from_mins(10), &dir);
        cache.put(CacheKey::new("p", "内存条目"), "值".into()).await;
        let error = clear_cache_layers(Some(&cache), dir).await.err().unwrap();
        assert!(error.contains("清空缓存失败"));
        assert!(cache.is_empty().await);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn 无缓存目录视为空且不会新建目录() {
        let root = 临时目录("absent");
        let dir = root.join("cache");
        let report = clear_cache_layers(None, dir.clone()).await.unwrap();
        assert_eq!(report.disk_files, 0);
        assert_eq!(report.disk_bytes, 0);
        assert!(!dir.exists());
        std::fs::remove_dir_all(root).unwrap();
    }
}
