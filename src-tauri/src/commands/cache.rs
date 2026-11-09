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
    /// cache 目录下的文件数
    pub entries: u64,
    /// 当前内存缓存条目数，与磁盘文件数分别展示。
    pub memory_entries: usize,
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
    let dir = state.cache_dir();
    let ttl_secs = state.config().cache_ttl_secs;

    // 遍历目录可能上万条，放阻塞线程池，别占 tokio 的 worker。
    let (bytes, entries) = tokio::task::spawn_blocking(move || measure_dir(&dir))
        .await
        .map_err(|e| format!("统计缓存占用时出错：{e}"))?;

    Ok(CacheInfo {
        dir: state.cache_dir().display().to_string(),
        bytes,
        entries,
        memory_entries: if let Ok(http) = state.http() {
            http.cache().len().await
        } else {
            0
        },
        ttl_secs,
    })
}

/// 统计一个目录下的文件数与总字节数。
///
/// 不递归：缓存目录是**平铺**的（`Cache::with_disk` 只往里写 `<hash>.json`
/// 与同级的 `.json.tmp`），递归只会让「条目数」这个指标变得没有意义。
/// 目录不存在时返回 `(0, 0)`——还没扫过就没有缓存，这不是错误。
pub(super) fn measure_dir(dir: &std::path::Path) -> (u64, u64) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return (0, 0);
    };

    let mut bytes = 0u64;
    let mut count = 0u64;
    for entry in entries.flatten() {
        if let Ok(meta) = entry.metadata()
            && meta.is_file()
        {
            bytes += meta.len();
            count += 1;
        }
    }
    (bytes, count)
}

/// 清空查询缓存，返回删掉的文件数。
///
/// **只删 `cache/` 目录的内容**，不删配置、不删上次结果——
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
}

pub(super) async fn clear_cache_state(state: &AppState) -> Result<CacheClearResult, String> {
    let http = state.http().ok();
    clear_cache_layers(http.as_ref().map(|http| http.cache()), state.cache_dir()).await
}

/// 先保留共享缓存的清除屏障，降级或未初始化时再清理配置中的磁盘目录。
async fn clear_cache_layers(
    cache: Option<&triage_net::Cache>,
    configured_dir: std::path::PathBuf,
) -> Result<CacheClearResult, String> {
    let mut report = if let Some(cache) = cache {
        cache.clear().await
    } else {
        triage_net::cache::CacheClearReport::default()
    };
    if report.failed_files > 0 {
        return Err(format!(
            "已清除 {} 条内存缓存及 {} 个磁盘文件，但仍有 {} 个文件或目录操作失败。请检查占用和权限后重试。",
            report.memory_entries, report.disk_files, report.failed_files
        ));
    }
    if cache.is_none_or(|cache| cache.disk_dir().is_none()) {
        let result = tokio::task::spawn_blocking(move || clear_dir_files_counted(&configured_dir))
            .await
            .map_err(|e| format!("清空缓存任务失败：{e}"))?
            .map_err(|e| format!("清空缓存失败：{e}"))?;
        report.disk_bytes = result.bytes;
        report.disk_files = result.files;
    }
    tracing::info!(
        memory_entries = report.memory_entries,
        disk_files = report.disk_files,
        "已清空两层查询缓存"
    );
    Ok(CacheClearResult {
        memory_entries: report.memory_entries,
        disk_files: report.disk_files,
        disk_bytes: report.disk_bytes,
    })
}

/// 兼容已有计数契约；清除实现同时统计真正删除的文件字节。
#[cfg(test)]
pub(super) fn clear_dir_files(dir: &std::path::Path) -> std::io::Result<u64> {
    clear_dir_files_counted(dir).map(|report| report.files)
}

#[derive(Default)]
struct RemovedFiles {
    files: u64,
    bytes: u64,
}

/// 不递归真实目录；符号链接仅删链接本身，不读取链接目标。
fn clear_dir_files_counted(dir: &std::path::Path) -> std::io::Result<RemovedFiles> {
    match std::fs::symlink_metadata(dir) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            return Err(std::io::Error::other(
                "缓存根目录是链接，为避免清除外部目录已停止。",
            ));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(RemovedFiles::default());
        }
        Err(error) => return Err(error),
        Ok(_) => {}
    }
    let entries = std::fs::read_dir(dir)?;
    clear_file_entries(entries.map(|entry| entry.map(|entry| entry.path())))
}

fn clear_file_entries(
    entries: impl IntoIterator<Item = std::io::Result<std::path::PathBuf>>,
) -> std::io::Result<RemovedFiles> {
    let mut report = RemovedFiles::default();
    let mut failed = 0u64;
    for entry in entries {
        let path = match entry {
            Ok(path) => path,
            Err(error) => {
                failed += 1;
                tracing::warn!(%error, "枚举缓存条目失败");
                continue;
            }
        };
        // 同一次不跟随链接的元数据查询提供类型与大小，失败不能当成非文件跳过。
        let metadata = match std::fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) => {
                failed += 1;
                tracing::warn!(path = %path.display(), %error, "读取缓存条目元数据失败");
                continue;
            }
        };
        let kind = metadata.file_type();
        if !kind.is_file() && !kind.is_symlink() {
            continue;
        }
        match remove_cache_file(&path, kind) {
            Ok(()) => {
                report.files += 1;
                // 链接只报告自身元数据长度，不把目标文件字节算成已删除。
                report.bytes += metadata.len();
            }
            Err(error) => {
                failed += 1;
                tracing::warn!(path = %path.display(), %error, "缓存条目删除失败");
            }
        }
    }
    if failed > 0 {
        return Err(std::io::Error::other(format!(
            "已清除 {} 个缓存文件，但仍有 {failed} 个条目读取或删除失败。请检查文件占用和权限后重试。",
            report.files
        )));
    }
    Ok(report)
}

fn remove_cache_file(path: &std::path::Path, kind: std::fs::FileType) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileTypeExt;
        if kind.is_symlink_dir() {
            return std::fs::remove_dir(path);
        }
    }
    #[cfg(not(windows))]
    let _ = kind;
    std::fs::remove_file(path)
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
    async fn 内存降级后恢复的磁盘目录也清除且根目录保留() {
        let root = 临时目录("degraded");
        let dir = root.join("cache");
        std::fs::write(&dir, "暂时不是目录").unwrap();
        let cache = Cache::with_disk(Duration::from_mins(10), &dir);
        assert!(cache.disk_dir().is_none());
        cache.put(CacheKey::new("p", "内存条目"), "值".into()).await;
        std::fs::remove_file(&dir).unwrap();
        let key = CacheKey::new("p", "磁盘旧条目");
        {
            let disk = Cache::with_disk(Duration::from_mins(10), &dir);
            disk.put(key.clone(), "旧结果".into()).await;
        }
        let report = clear_cache_layers(Some(&cache), dir.clone()).await.unwrap();
        assert_eq!(report.memory_entries, 1);
        assert_eq!(report.disk_files, 1);
        assert_eq!(report.disk_bytes, "旧结果".len() as u64);
        assert!(cache.is_empty().await);
        assert!(dir.is_dir());
        assert!(
            Cache::with_disk(Duration::from_mins(10), &dir)
                .get(&key)
                .await
                .is_none()
        );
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
        assert_eq!(report.disk_files, 1);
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
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn 未初始化客户端也清除磁盘文件但不递归目录() {
        let root = 临时目录("no_client");
        let dir = root.join("cache");
        std::fs::create_dir_all(dir.join("保留子目录")).unwrap();
        std::fs::write(dir.join("旧文件.json"), "旧结果").unwrap();
        std::fs::write(root.join("config.json"), "用户配置").unwrap();
        let report = clear_cache_layers(None, dir.clone()).await.unwrap();
        assert_eq!(report.memory_entries, 0);
        assert_eq!(report.disk_files, 1);
        assert_eq!(report.disk_bytes, "旧结果".len() as u64);
        assert!(dir.join("保留子目录").is_dir());
        assert!(root.join("config.json").is_file());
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
        let cache = Cache::new(Duration::from_mins(10));
        let report = clear_cache_layers(Some(&cache), dir.clone()).await.unwrap();
        assert_eq!(report.disk_files, 0);
        assert_eq!(report.disk_bytes, 0);
        assert!(!dir.exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn 枚举错误不吞掉且仍清理其余条目() {
        let root = 临时目录("entry_error");
        let valid = root.join("正常.json");
        std::fs::write(&valid, "值").unwrap();
        let error = clear_file_entries([
            Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "模拟枚举失败",
            )),
            Ok(valid.clone()),
        ])
        .err()
        .unwrap();
        assert!(error.to_string().contains("1 个条目读取或删除失败"));
        assert!(error.to_string().contains("已清除 1 个"));
        assert!(!valid.exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn 元数据读取失败不冒充清除成功() {
        let root = 临时目录("metadata_error");
        let missing = root.join("已经不存在.json");
        let kept = root.join("真实子目录");
        std::fs::create_dir(&kept).unwrap();
        let error = clear_file_entries([Ok(missing), Ok(kept.clone())])
            .err()
            .unwrap();
        assert!(error.to_string().contains("1 个条目读取或删除失败"));
        assert!(kept.is_dir());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn 文件部分删除成功仍因被占用条目拒绝成功() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = 临时目录("partial_delete");
        let locked = root.join("被占用.json");
        let valid = root.join("正常.json");
        std::fs::write(&locked, "保留").unwrap();
        std::fs::write(&valid, "删除").unwrap();
        let handle = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&locked)
            .unwrap();
        let error = clear_dir_files_counted(&root).err().unwrap();
        assert!(error.to_string().contains("1 个条目读取或删除失败"));
        assert!(locked.exists());
        assert!(!valid.exists());
        drop(handle);
        let report = clear_dir_files_counted(&root).unwrap();
        assert_eq!(report.files, 1);
        assert_eq!(report.bytes, "保留".len() as u64);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(any(windows, unix))]
    #[test]
    fn 清理链接不跟随外部文件且保留真实目录() {
        let root = 临时目录("link_boundary");
        let dir = root.join("cache");
        std::fs::create_dir(&dir).unwrap();
        let outside = root.join("外部文件.json");
        let link = dir.join("链接.json");
        std::fs::write(&outside, "不得删除的外部内容").unwrap();
        #[cfg(windows)]
        let created = std::os::windows::fs::symlink_file(&outside, &link);
        #[cfg(unix)]
        let created = std::os::unix::fs::symlink(&outside, &link);
        if let Err(error) = created {
            assert_eq!(
                error.kind(),
                std::io::ErrorKind::PermissionDenied,
                "只允许因系统缺少符号链接权限跳过验证"
            );
            eprintln!("系统未授予符号链接创建权限，跳过链接实物验证：{error}");
            std::fs::remove_dir_all(root).unwrap();
            return;
        }
        let link_bytes = std::fs::symlink_metadata(&link).unwrap().len();
        let report = clear_dir_files_counted(&dir).unwrap();
        assert_eq!(report.files, 1);
        assert_eq!(report.bytes, link_bytes);
        assert!(std::fs::symlink_metadata(&link).is_err());
        assert_eq!(
            std::fs::read_to_string(&outside).unwrap(),
            "不得删除的外部内容"
        );
        assert!(dir.is_dir());
        std::fs::remove_dir_all(root).unwrap();
    }
}
