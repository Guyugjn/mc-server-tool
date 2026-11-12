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
use std::sync::Mutex;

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
    #[serde(default)]
    pub jar_digests: Option<std::collections::BTreeMap<String, String>>,
}

/// 自动基线不进入扫描返回契约，旧结果文件没有此字段时保持兼容。
#[derive(Serialize, Deserialize)]
struct PersistedResult {
    #[serde(flatten)]
    result: SavedResult,
    #[serde(default)]
    automatic_profiles: Vec<ModProfile>,
}

fn has_manual_verdict(profile: &ModProfile) -> bool {
    profile.overridden
        || profile
            .verdict
            .supporting
            .iter()
            .chain(&profile.verdict.dissenting)
            .chain(&profile.verdict.inconclusive)
            .any(|evidence| evidence.provider == "manual")
}

fn normalized_path(path: &str) -> String {
    let normalized = path.replace('\\', "/");
    let normalized = normalized.trim_end_matches('/');
    if cfg!(windows) {
        normalized.to_lowercase()
    } else {
        normalized.to_owned()
    }
}

/// 同属性不是内容指纹，只允许沿用同位置、体积、版本及加载器的既有基线。
fn same_profile_snapshot(left: &ModProfile, right: &ModProfile) -> bool {
    left.id == right.id
        && left.mod_id == right.mod_id
        && normalized_path(&left.file_path) == normalized_path(&right.file_path)
        && left.file_size == right.file_size
        && left.version == right.version
        && left.loader == right.loader
}

/// 结果存储。
pub struct Store {
    result_path: PathBuf,
    result_lock: Mutex<()>,
}

impl Store {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            result_path: data_dir.join("last-result.json"),
            result_lock: Mutex::new(()),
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
        let _guard = self.result_lock.lock().ok()?;
        self.load_persisted().map(|saved| saved.result)
    }

    fn load_persisted(&self) -> Option<PersistedResult> {
        let text = std::fs::read_to_string(&self.result_path).ok()?;
        match serde_json::from_str::<PersistedResult>(&text) {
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
        let _guard = self.result_lock.lock().map_err(|_| StoreError::Lock)?;
        let previous = self.load_persisted().filter(|saved| {
            normalized_path(&saved.result.directory) == normalized_path(&result.directory)
        });
        let old_digests = previous
            .as_ref()
            .and_then(|saved| saved.result.jar_digests.clone());
        let mut old = previous.map_or_else(Vec::new, |saved| {
            saved
                .automatic_profiles
                .into_iter()
                .chain(
                    saved
                        .result
                        .profiles
                        .into_iter()
                        .filter(|profile| !has_manual_verdict(profile)),
                )
                .collect()
        });
        old.retain(|profile| !has_manual_verdict(profile));
        let automatic_profiles = result
            .profiles
            .iter()
            .filter_map(|profile| {
                if !has_manual_verdict(profile) {
                    return Some(profile.clone());
                }
                let old_digest = old_digests.as_ref()?.get(&profile.file_name)?;
                let new_digest = result.jar_digests.as_ref()?.get(&profile.file_name)?;
                if old_digest != new_digest {
                    return None;
                }
                old.iter()
                    .find(|automatic| same_profile_snapshot(profile, automatic))
                    .cloned()
            })
            .collect();
        self.write_persisted(&PersistedResult {
            result: result.clone(),
            automatic_profiles,
        })
    }

    /// 撤销时在同一把锁内读取、恢复并落盘，不能把旧扫描快照回填到新扫描上。
    pub fn restore_automatic_verdicts(&self, mod_ids: Option<&[String]>) -> Result<(), StoreError> {
        let _guard = self.result_lock.lock().map_err(|_| StoreError::Lock)?;
        let Some(mut saved) = self.load_persisted() else {
            return Ok(());
        };
        for profile in &mut saved.result.profiles {
            if !has_manual_verdict(profile)
                || mod_ids.is_some_and(|ids| !ids.contains(&profile.mod_id))
            {
                continue;
            }
            if let Some(automatic) = saved.automatic_profiles.iter().find(|automatic| {
                saved
                    .result
                    .jar_digests
                    .as_ref()
                    .is_some_and(|digests| digests.contains_key(&profile.file_name))
                    && !has_manual_verdict(automatic)
                    && same_profile_snapshot(profile, automatic)
            }) {
                profile.verdict = automatic.verdict.clone();
            } else {
                profile.verdict = triage_core::Verdict {
                    requirement: triage_core::SideRequirement::Unresolved,
                    supporting: Vec::new(),
                    dissenting: Vec::new(),
                    inconclusive: profile
                        .verdict
                        .supporting
                        .iter()
                        .chain(&profile.verdict.dissenting)
                        .chain(&profile.verdict.inconclusive)
                        .filter(|evidence| evidence.provider != "manual")
                        .cloned()
                        .collect(),
                };
            }
            profile.overridden = false;
        }
        saved.result.summary =
            ScanSummary::tally(&saved.result.profiles, saved.result.summary.elapsed_ms);
        self.write_persisted(&saved)
    }

    fn write_persisted(&self, saved: &PersistedResult) -> Result<(), StoreError> {
        if let Some(parent) = self.result_path.parent() {
            std::fs::create_dir_all(parent)?;
        }

        let text = serde_json::to_string(saved)?;
        let tmp = self.result_path.with_extension("json.tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, &self.result_path)?;
        Ok(())
    }

    /// 清空上次结果。
    pub fn clear_result(&self) -> Result<(), StoreError> {
        let _guard = self.result_lock.lock().map_err(|_| StoreError::Lock)?;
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
    #[error("结果存储锁不可用，请重启后重试")]
    Lock,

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
            jar_digests: Some(std::collections::BTreeMap::from([(
                "jei-1.0.jar".into(),
                "旧摘要".into(),
            )])),
        }
    }

    fn manual_result(mut result: SavedResult) -> SavedResult {
        result.run_id += 1;
        result.profiles[0].overridden = true;
        result.profiles[0].verdict = Verdict {
            requirement: SideRequirement::DisplayOnly,
            supporting: vec![triage_core::Evidence::new(
                "manual",
                "人工",
                Some(SideRequirement::DisplayOnly),
                triage_core::Confidence::Certain,
                "人工改判",
            )],
            dissenting: vec![],
            inconclusive: vec![],
        };
        result.summary = ScanSummary::tally(&result.profiles, 0);
        result
    }

    #[test]
    fn 同目录跨扫描撤销改判恢复自动基线且重启可读() {
        for all in [false, true] {
            let dir = temp_dir(if all { "restore_all" } else { "restore_one" });
            let store = Store::new(&dir);
            let automatic = sample();
            store.save_result(&automatic).unwrap();
            let manual = manual_result(automatic);
            store.save_result(&manual).unwrap();
            let reopened = Store::new(&dir);
            let ids = vec!["jei".to_string()];
            reopened
                .restore_automatic_verdicts(if all { None } else { Some(&ids) })
                .unwrap();
            let restored = reopened.load_result().unwrap();
            assert_eq!(restored.run_id, manual.run_id);
            assert_eq!(
                restored.profiles[0].verdict.requirement,
                SideRequirement::BothSides
            );
            assert!(!has_manual_verdict(&restored.profiles[0]));
            assert_eq!(restored.summary.unresolved, 0);
            assert_eq!(restored.summary.both_sides, 1);
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn 自动基线不能跨目录或文件属性复用且新自动结果优先() {
        for change in ["目录", "大小", "版本", "新自动"] {
            let dir = temp_dir(change);
            let store = Store::new(&dir);
            store.save_result(&sample()).unwrap();
            let mut next = sample();
            match change {
                "目录" => next.directory = "D:/其他/mods".into(),
                "大小" => next.profiles[0].file_size += 1,
                "版本" => next.profiles[0].version = "2".into(),
                "新自动" => {
                    next.profiles[0].verdict.requirement = SideRequirement::DisplayOnly;
                    store.save_result(&next).unwrap();
                }
                _ => unreachable!(),
            }
            store.save_result(&manual_result(next)).unwrap();
            store.restore_automatic_verdicts(None).unwrap();
            let restored = store.load_result().unwrap();
            assert_eq!(
                restored.profiles[0].verdict.requirement,
                if change == "新自动" {
                    SideRequirement::DisplayOnly
                } else {
                    SideRequirement::Unresolved
                }
            );
            assert!(!has_manual_verdict(&restored.profiles[0]));
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn 等长替换与缺失身份不得沿用自动基线() {
        for case in ["替换", "旧结果", "新结果"] {
            let dir = temp_dir(case);
            let store = Store::new(&dir);
            let mut original = sample();
            if case == "旧结果" {
                original.jar_digests = None;
            }
            store.save_result(&original).unwrap();
            let mut changed = manual_result(sample());
            if case == "替换" {
                changed
                    .jar_digests
                    .as_mut()
                    .unwrap()
                    .insert("jei-1.0.jar".into(), "新摘要".into());
            } else if case == "新结果" {
                changed.jar_digests = None;
            }
            store.save_result(&changed).unwrap();
            store.restore_automatic_verdicts(None).unwrap();
            assert_eq!(
                store.load_result().unwrap().profiles[0].verdict.requirement,
                SideRequirement::Unresolved,
                "{case}"
            );
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn 旧结果没有自动基线时撤销不捏造自动结论() {
        let dir = temp_dir("old_manual");
        let store = Store::new(&dir);
        let manual = manual_result(sample());
        std::fs::write(store.result_path(), serde_json::to_vec(&manual).unwrap()).unwrap();
        store.restore_automatic_verdicts(None).unwrap();
        let restored = store.load_result().unwrap();
        assert_eq!(
            restored.profiles[0].verdict.requirement,
            SideRequirement::Unresolved
        );
        assert!(!has_manual_verdict(&restored.profiles[0]));
        assert_eq!(restored.summary.unresolved, 1);
        std::fs::remove_dir_all(dir).unwrap();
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
