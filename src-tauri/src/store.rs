//! 扫描结果的持久化。
//!
//! 只保留**最新一次**结果，不保留历史。这个决定是有意的：
//! 保留历史会引出「哪次是哪次」「怎么对比」一堆界面与交互问题，
//! 而实际使用中用户只关心「现在该怎么办」。
//!
//! 打开软件时展示上次结果，但不自动重扫——扫描要联网、要花时间，
//! 不该在用户没要求的时候发生。用户看到的是上次的结论加上
//! 「这份结果是几号跑的」这个提示，自己决定要不要重扫。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use triage_core::{ModProfile, ScanSummary};

/// 一次扫描的结果，连同产生它的上下文一起存。
///
/// 存 `directory` 是为了恢复时能告诉用户「这份结果对应哪个目录」，
/// 也方便用户直接点「重扫这个目录」。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedResult {
    pub run_id: u64,
    pub profiles: Vec<ModProfile>,
    pub summary: ScanSummary,
    pub cancelled: bool,
    /// 产生时刻，ISO 8601
    pub finished_at: String,
    pub directory: String,
}

/// 结果存储。
pub struct Store {
    result_path: PathBuf,
}

impl Store {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            result_path: data_dir.join("last-result.json"),
        }
    }

    pub fn result_path(&self) -> &Path {
        &self.result_path
    }

    /// 读取上次结果。
    ///
    /// 文件不存在、损坏、或者结构对不上（程序升级后字段变了）时返回 `None`。
    /// 不报错——上次结果读不出来只是少了个便利，不该阻止程序启动。
    pub fn load_result(&self) -> Option<SavedResult> {
        let text = std::fs::read_to_string(&self.result_path).ok()?;
        match serde_json::from_str::<SavedResult>(&text) {
            Ok(r) => Some(r),
            Err(e) => {
                tracing::warn!(
                    path = %self.result_path.display(),
                    error = %e,
                    "上次结果解析失败，当作没有结果"
                );
                None
            }
        }
    }

    /// 保存结果。
    ///
    /// 先写临时文件再改名。几百个模组的结果文件可能有几 MB，
    /// 直接覆盖写到一半断电会留下半个 JSON，下次启动就读不出来了。
    pub fn save_result(&self, result: &SavedResult) -> Result<(), StoreError> {
        if let Some(parent) = self.result_path.parent() {
            std::fs::create_dir_all(parent)?;
        }

        let text = serde_json::to_string(result)?;
        let tmp = self.result_path.with_extension("json.tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, &self.result_path)?;
        Ok(())
    }

    /// 清空上次结果。
    pub fn clear_result(&self) -> Result<(), StoreError> {
        match std::fs::remove_file(&self.result_path) {
            Ok(()) => Ok(()),
            // 本来就没有，不算失败
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(StoreError::Io(e)),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("读写结果文件失败：{0}")]
    Io(#[from] std::io::Error),

    #[error("序列化结果失败：{0}")]
    Serialize(#[from] serde_json::Error),
}

#[cfg(test)]
mod tests {
    use super::*;
    use triage_core::{Loader, SideRequirement, Verdict};

    fn temp_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("modtriage_store_{}_{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sample() -> SavedResult {
        let profile = ModProfile {
            id: "abc".into(),
            file_name: "jei-1.0.jar".into(),
            file_path: "C:/mods/jei-1.0.jar".into(),
            file_size: 1024,
            loader: Loader::Fabric,
            descriptor_read: true,
            warnings: vec![],
            metadata_origin: Some("fabric.mod.json".into()),
            mod_id: "jei".into(),
            display_name: "Just Enough Items".into(),
            description: "物品查看".into(),
            version: "1.0".into(),
            declared_environment: None,
            entrypoints: vec![],
            dependency_sides: vec![],
            depends_on: vec![],
            provides: vec![],
            nested_jars: 0,
            readable: true,
            read_error: None,
            verdict: Verdict {
                requirement: SideRequirement::BothSides,
                supporting: vec![],
                dissenting: vec![],
                inconclusive: vec![],
            },
            overridden: false,
        };

        SavedResult {
            run_id: 7,
            profiles: vec![profile.clone()],
            summary: ScanSummary::tally(&[profile], 1234),
            cancelled: false,
            finished_at: "2026-10-30T10:00:00Z".into(),
            directory: "C:/mods".into(),
        }
    }

    #[test]
    fn 保存后可读回() {
        let dir = temp_dir("roundtrip");
        let store = Store::new(&dir);

        store.save_result(&sample()).unwrap();
        let back = store.load_result().expect("应能读回");

        assert_eq!(back.run_id, 7);
        assert_eq!(back.profiles.len(), 1);
        assert_eq!(back.profiles[0].mod_id, "jei");
        assert_eq!(back.directory, "C:/mods");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 没有文件时返回_none() {
        let dir = temp_dir("none");
        let store = Store::new(&dir);
        assert!(store.load_result().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 损坏文件返回_none_而不报错() {
        let dir = temp_dir("bad");
        let store = Store::new(&dir);
        std::fs::write(store.result_path(), "{ 这不是 json".as_bytes()).unwrap();

        assert!(
            store.load_result().is_none(),
            "损坏的结果应被忽略而不是让程序起不来"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 清空后读不到() {
        let dir = temp_dir("clear");
        let store = Store::new(&dir);
        store.save_result(&sample()).unwrap();
        assert!(store.load_result().is_some());

        store.clear_result().unwrap();
        assert!(store.load_result().is_none());

        // 再清一次不应报错
        store.clear_result().unwrap();

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 覆盖保存只留最新() {
        let dir = temp_dir("overwrite");
        let store = Store::new(&dir);

        let mut first = sample();
        first.run_id = 1;
        store.save_result(&first).unwrap();

        let mut second = sample();
        second.run_id = 2;
        store.save_result(&second).unwrap();

        assert_eq!(store.load_result().unwrap().run_id, 2);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 中文路径可正常保存() {
        let dir = temp_dir("中文路径");
        let store = Store::new(&dir);

        let mut r = sample();
        r.directory = "D:/我的世界/整合包/mods".into();
        store.save_result(&r).unwrap();

        assert_eq!(
            store.load_result().unwrap().directory,
            "D:/我的世界/整合包/mods"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
