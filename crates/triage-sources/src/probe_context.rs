//! 一轮来源查询持有的文件摘要；不会挂到来源实例或 HTTP 缓存上。

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use triage_core::ModProfile;
use triage_net::{HttpClient, throttle::InflightTicket};

#[derive(Clone)]
pub struct ProbeContext {
    pub(crate) ticket: InflightTicket,
    cancelled: Arc<dyn Fn() -> bool + Send + Sync>,
    pub(crate) hashes: Arc<Mutex<HashMap<String, crate::file_identity::FileDigest>>>,
    snapshot_hashes: Arc<Mutex<HashMap<String, crate::file_identity::FileDigest>>>,
    /// CurseForge 来源自己的本轮状态，通用上下文不再平铺站点字段。
    curseforge: CurseForgeProbeState,
    /// Modrinth 来源自己的本轮状态。
    modrinth: ModrinthProbeState,
    #[cfg(windows)]
    snapshot_directories: Arc<Mutex<HashMap<std::path::PathBuf, std::fs::File>>>,
    #[cfg(test)]
    pub(crate) reads: Arc<std::sync::atomic::AtomicUsize>,
    #[cfg(test)]
    pub(crate) sha512_jobs: Arc<std::sync::atomic::AtomicUsize>,
}

#[derive(Clone, Default)]
struct CurseForgeProbeState {
    key: Option<Arc<String>>,
    missing: Arc<Mutex<HashSet<String>>>,
    web_denied: Arc<AtomicBool>,
    api_denied: Arc<AtomicBool>,
}

#[derive(Clone, Default)]
struct ModrinthProbeState {
    batch_missing: Arc<Mutex<HashSet<String>>>,
}

impl ProbeContext {
    /// 上下文仅用于当前扫描；取消代次固定，不借用下一轮的网络票据。
    pub fn new(http: &HttpClient, cancelled: Arc<dyn Fn() -> bool + Send + Sync>) -> Self {
        Self {
            ticket: http.inflight().ticket(),
            cancelled,
            hashes: Arc::default(),
            snapshot_hashes: Arc::default(),
            curseforge: CurseForgeProbeState::default(),
            modrinth: ModrinthProbeState::default(),
            #[cfg(windows)]
            snapshot_directories: Arc::default(),
            #[cfg(test)]
            reads: Arc::default(),
            #[cfg(test)]
            sha512_jobs: Arc::default(),
        }
    }

    /// 仅传入已独立取得扫描授权的凭据；不会写入缓存或序列化。
    #[must_use]
    pub fn with_curseforge_key(mut self, key: String) -> Self {
        self.curseforge.key = (!key.is_empty()).then(|| Arc::new(key));
        self
    }

    pub(crate) fn curseforge_key(&self) -> Option<&str> {
        self.curseforge.key.as_deref().map(String::as_str)
    }

    /// 为有界文件块建立独立摘要表，仍固定在原取消代次。
    #[must_use]
    pub fn for_batch(&self) -> Self {
        Self {
            ticket: self.ticket.clone(),
            cancelled: Arc::clone(&self.cancelled),
            hashes: Arc::default(),
            snapshot_hashes: Arc::clone(&self.snapshot_hashes),
            curseforge: CurseForgeProbeState {
                key: self.curseforge.key.clone(),
                missing: Arc::default(),
                web_denied: Arc::clone(&self.curseforge.web_denied),
                api_denied: Arc::clone(&self.curseforge.api_denied),
            },
            modrinth: ModrinthProbeState {
                batch_missing: Arc::default(),
            },
            #[cfg(windows)]
            snapshot_directories: Arc::clone(&self.snapshot_directories),
            #[cfg(test)]
            reads: Arc::default(),
            #[cfg(test)]
            sha512_jobs: Arc::default(),
        }
    }

    /// 建立扫描前完整摘要；Windows 上保留禁止写入和替换的读取句柄。
    pub fn snapshot_file(
        &self,
        path: &str,
        size: u64,
        include_sha512: bool,
    ) -> Result<String, String> {
        if self.is_cancelled() {
            return Err("操作已取消".into());
        }
        #[cfg(windows)]
        let reusable = self
            .protect_snapshot_path(std::path::Path::new(path))
            .is_ok();
        let digest =
            crate::file_identity::digest_path(path, size, || self.is_cancelled(), include_sha512)?;
        #[cfg(test)]
        self.reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let hash = digest.sha256().to_owned();
        // 只有强制共享模式保护的内容才能跨元数据读取阶段复用。
        #[cfg(windows)]
        if reusable {
            self.snapshot_hashes
                .lock()
                .map_err(|_| "扫描摘要状态不可用")?
                .insert(path.to_owned(), digest);
        }
        Ok(hash)
    }

    #[cfg(windows)]
    fn protect_snapshot_path(&self, path: &std::path::Path) -> Result<(), String> {
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
        const FILE_SHARE_READ_WRITE: u32 = 1 | 2;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        let absolute = std::path::absolute(path).map_err(|e| format!("无法固定扫描路径：{e}"))?;
        let mut directories = self
            .snapshot_directories
            .lock()
            .map_err(|_| "扫描路径状态不可用")?;
        // 从根向下固定每层目录；禁止删除共享防止祖先目录被换走。
        let ancestors: Vec<_> = absolute.ancestors().skip(1).collect();
        for directory in ancestors.into_iter().rev() {
            if directories.contains_key(directory) {
                continue;
            }
            let guard = std::fs::OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ_WRITE)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
                .open(directory)
                .map_err(|e| format!("无法固定扫描目录身份：{e}"))?;
            let metadata = guard
                .metadata()
                .map_err(|e| format!("无法核实扫描目录：{e}"))?;
            if !metadata.is_dir() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            {
                return Err("扫描摘要复用不接受重解析目录，请使用真实目录重新扫描。".into());
            }
            directories.insert(directory.to_owned(), guard);
        }
        Ok(())
    }

    /// 返回受保护的扫描摘要；缺少强制保护的平台不使用属性近似匹配。
    pub fn snapshot_sha256(&self, profile: &ModProfile) -> Result<Option<String>, String> {
        if self.is_cancelled() {
            return Err("操作已取消".into());
        }
        let hashes = self
            .snapshot_hashes
            .lock()
            .map_err(|_| "扫描摘要状态不可用")?;
        let Some(digest) = hashes.get(&profile.file_path) else {
            return Ok(None);
        };
        digest.verify(profile)?;
        Ok(Some(digest.sha256().to_owned()))
    }

    /// 缺项仅在当前分块副本及其克隆间复用，不写入磁盘；锁故障时沿用单查。
    pub(crate) fn record_modrinth_missing(&self, hash: &str) {
        if let Ok(mut missing) = self.modrinth.batch_missing.lock() {
            missing.insert(hash.to_owned());
        }
    }

    pub(crate) fn curseforge_web_denied(&self) -> bool {
        self.curseforge.web_denied.load(Ordering::Relaxed)
    }

    pub(crate) fn deny_curseforge_web(&self) {
        self.curseforge.web_denied.store(true, Ordering::Relaxed);
    }

    pub(crate) fn curseforge_api_denied(&self) -> bool {
        self.curseforge.api_denied.load(Ordering::Relaxed)
    }

    pub(crate) fn deny_curseforge_api(&self) {
        self.curseforge.api_denied.store(true, Ordering::Relaxed);
    }

    pub(crate) fn record_curseforge_miss(&self, profile: &ModProfile) {
        if let Some(hash) = &profile.file_sha256
            && let Ok(mut set) = self.curseforge.missing.lock()
        {
            set.insert(hash.clone());
        }
    }

    pub(crate) fn curseforge_missed(&self, profile: &ModProfile) -> bool {
        profile.file_sha256.as_ref().is_some_and(|hash| {
            self.curseforge
                .missing
                .lock()
                .is_ok_and(|set| set.contains(hash))
        })
    }

    pub(crate) fn modrinth_missing(&self, hash: &str) -> bool {
        self.modrinth
            .batch_missing
            .lock()
            .is_ok_and(|set| set.contains(hash))
    }

    /// 本轮扫描已取消或网络票据已关闭。
    pub fn is_cancelled(&self) -> bool {
        self.ticket.is_closed() || (self.cancelled)()
    }

    pub(crate) async fn sha512(&self, profile: &ModProfile) -> Result<String, String> {
        let profile = profile.clone();
        self.spawn_sha512(move |context| context.sha512_blocking(&profile))
            .await?
    }

    pub(crate) async fn sha512_batch(
        &self,
        profiles: &[ModProfile],
    ) -> Vec<Result<String, String>> {
        if profiles.is_empty() || self.is_cancelled() {
            return Vec::new();
        }
        let count = profiles.len();
        let profiles = profiles.to_vec();
        self.spawn_sha512(move |context| {
            profiles
                .iter()
                .take_while(|_| !context.is_cancelled())
                .map(|profile| context.sha512_blocking(profile))
                .collect()
        })
        .await
        .unwrap_or_else(|error| vec![Err(error); count])
    }

    async fn spawn_sha512<T: Send + 'static>(
        &self,
        run: impl FnOnce(Self) -> T + Send + 'static,
    ) -> Result<T, String> {
        #[cfg(test)]
        self.sha512_jobs
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let context = self.clone();
        tokio::task::spawn_blocking(move || run(context))
            .await
            .map_err(|error| format!("文件哈希计算未完成：{error}"))
    }

    fn sha512_blocking(&self, profile: &ModProfile) -> Result<String, String> {
        if self.is_cancelled() {
            return Err("本次扫描已取消，未读取文件哈希".into());
        }
        let key = &profile.file_path;
        let cached = self
            .hashes
            .lock()
            .map_err(|_| "文件摘要状态不可用")?
            .get(key)
            .cloned();
        if let Some(cached) = cached {
            cached.verify(profile)?;
            if self.is_cancelled() {
                return Err("本次扫描已取消，未复用文件哈希".into());
            }
            if let Some(hash) = cached.sha512 {
                return Ok(hash);
            }
        }
        let snapshot = self
            .snapshot_hashes
            .lock()
            .map_err(|_| "扫描摘要状态不可用")?
            .get(key)
            .cloned();
        if let Some(snapshot) = snapshot {
            if profile.file_size > crate::file_identity::MAX_FILE_BYTES {
                return Err("文件大小超过哈希读取上限，请重新扫描".into());
            }
            snapshot.verify(profile)?;
            if self.is_cancelled() {
                return Err("操作已取消".into());
            }
            if let Some(hash) = snapshot.sha512 {
                return Ok(hash);
            }
        }
        let digest = crate::file_identity::digest_file(profile, || self.is_cancelled())?;
        #[cfg(test)]
        self.reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if self.is_cancelled() {
            return Err("本次扫描已取消，未保存文件哈希".into());
        }
        let hash = digest.sha512.clone().expect("来源身份读取包含 SHA-512");
        self.hashes
            .lock()
            .map_err(|_| "文件摘要状态不可用")?
            .insert(key.clone(), digest);
        Ok(hash)
    }
}

#[cfg(all(test, windows))]
mod snapshot_tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::sync::atomic::{AtomicBool, Ordering};

    #[tokio::test]
    async fn 前快照同遍双摘要跨批次复用并阻止原地改写替换() {
        let directory =
            std::env::temp_dir().join(format!("modtriage-snapshot-context-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("中文模组.jar");
        let bytes = vec![7_u8; 131_073];
        std::fs::write(&path, &bytes).unwrap();
        let http = triage_net::HttpClient::new(
            triage_net::SiteLimiter::new(triage_net::ThrottleConfig::api()),
            triage_net::Cache::new(std::time::Duration::from_mins(1)),
        )
        .unwrap();
        let flag = Arc::new(AtomicBool::new(false));
        let cancelled = Arc::clone(&flag);
        let context = ProbeContext::new(&http, Arc::new(move || cancelled.load(Ordering::SeqCst)));
        let hash = context
            .snapshot_file(&path.display().to_string(), bytes.len() as u64, true)
            .unwrap();
        let mut profile: ModProfile = serde_json::from_value(serde_json::json!({
            "id":"测试", "file_name":"测试.jar", "file_path":path.display().to_string(),
            "file_size":bytes.len(), "loader":"unknown", "mod_id":"测试", "display_name":"测试",
            "description":"", "version":"1", "entrypoints":[], "dependency_sides":[],
            "readable":true, "overridden":false,
            "verdict":{"requirement":"unresolved", "supporting":[], "dissenting":[], "inconclusive":[]}
        })).unwrap();
        use std::fmt::Write;
        let expected = Sha256::digest(&bytes)
            .iter()
            .fold(String::new(), |mut text, byte| {
                write!(&mut text, "{byte:02x}").expect("内存字符串写入不应失败");
                text
            });
        assert_eq!(hash, expected);
        profile.file_sha256 = Some(hash.clone());
        assert_eq!(context.snapshot_sha256(&profile).unwrap(), Some(hash));
        let batch = context.for_batch();
        let first = batch.sha512(&profile).await.unwrap();
        let next_batch = context.for_batch();
        let hashes = next_batch
            .sha512_batch(&[profile.clone(), profile.clone()])
            .await;
        assert_eq!(hashes, vec![Ok(first.clone()), Ok(first)]);
        assert_eq!(next_batch.sha512_jobs.load(Ordering::SeqCst), 1);
        assert_eq!(next_batch.reads.load(Ordering::SeqCst), 0);
        assert_eq!(context.reads.load(Ordering::SeqCst), 1);
        assert_eq!(
            batch.reads.load(Ordering::SeqCst),
            0,
            "来源不得重复完整读取"
        );
        assert!(
            std::fs::write(&path, vec![8_u8; bytes.len()]).is_err(),
            "原地同长度改写必须被共享模式拒绝"
        );
        let renamed = path.with_extension("replacement");
        assert!(
            std::fs::rename(&path, &renamed).is_err(),
            "替换或移动必须被共享模式拒绝"
        );
        assert!(
            std::fs::rename(&directory, directory.with_extension("replacement")).is_err(),
            "父目录换位不能让扫描路径指向另一份内容"
        );
        let mut wrong_profile = profile.clone();
        wrong_profile.file_sha256 = Some("0".repeat(64));
        assert!(context.snapshot_sha256(&wrong_profile).is_err());
        flag.store(true, Ordering::SeqCst);
        assert!(context.snapshot_sha256(&profile).is_err());
        assert!(batch.sha512(&profile).await.is_err());
        drop(next_batch);
        drop(batch);
        drop(context);
        std::fs::write(&path, vec![8_u8; bytes.len()]).unwrap();
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(directory).unwrap();
    }
}
