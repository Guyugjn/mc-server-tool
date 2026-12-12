//! 扫描结果的持久化。
//!
//! 只保留**最新一次**结果，不保留历史。这个决定是有意的：
//! 保留历史会引出「哪次是哪次」「怎么对比」一堆界面与交互问题，
//! 而实际使用中用户只关心「现在该怎么办」。
//!
//! 打开软件时展示上次结果，但不自动重扫——扫描要联网、要花时间，
//! 不该在用户没要求的时候发生。用户看到的是上次的结论加上
//! 「这份结果是几号跑的」这个提示，自己决定要不要重扫。

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use triage_config::OverrideTable;
use triage_core::{ModProfile, ScanSummary, SideRequirement, Verdict};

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
    /// 完整分类时确认的内容摘要。局部分类可沿用它，生成前仍必须逐文件复核。
    #[serde(default)]
    pub jar_digests: Option<std::collections::BTreeMap<String, String>>,
}

/// 历史及改判的界面视图。可信度提示不写入历史，也不参与生成凭据。
#[derive(Debug, Serialize)]
pub struct EffectiveSavedResult {
    #[serde(flatten)]
    pub result: SavedResult,
    pub warnings: Vec<String>,
}

/// 自动基线不进入扫描返回契约，旧结果文件没有此字段时保持兼容。
#[derive(Serialize, Deserialize)]
struct PersistedResult {
    #[serde(flatten)]
    result: SavedResult,
    /// 旧格式保存完整自动基线；新格式只保存与展示结果的差异，
    /// 由 `automatic_profile_diffs = true` 区分。
    #[serde(default)]
    automatic_profiles: Vec<ModProfile>,
    #[serde(default)]
    automatic_profile_diffs: bool,
    #[serde(default)]
    raw_automatic_baseline: bool,
}

/// 局部扫描开始时捕获的完整历史及其内容版本。
pub(crate) struct PartialBaseline {
    pub result: SavedResult,
    automatic_profiles: Vec<ModProfile>,
    revision: sha2::digest::Output<Sha256>,
}

fn has_rescue_verdict(profile: &ModProfile) -> bool {
    profile
        .verdict
        .supporting
        .iter()
        .chain(&profile.verdict.dissenting)
        .chain(&profile.verdict.inconclusive)
        .any(|item| item.provider == "dependency-rescue")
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
        && left.file_name == right.file_name
        && normalized_path(&left.file_path) == normalized_path(&right.file_path)
        && left.file_size == right.file_size
        && left.version == right.version
        && left.loader == right.loader
        && left.file_sha256 == right.file_sha256
}

fn apply_current_verdicts(result: &mut SavedResult, overrides: &OverrideTable) {
    for profile in &mut result.profiles {
        crate::scanner::apply_override(profile, overrides);
    }
    let no_event: crate::scanner::RowFn = Arc::new(|_, _, _| {});
    crate::scanner::Scanner::rescue_dependencies(&mut result.profiles, &no_event);
    result.summary = ScanSummary::tally(&result.profiles, result.summary.elapsed_ms);
}

impl PersistedResult {
    /// 旧版镜像侧别尚未独立核实，不能作为新一轮复制、复筛或生成凭据。
    fn needs_source_recheck(&self) -> bool {
        self.result
            .profiles
            .iter()
            .chain(&self.automatic_profiles)
            .any(|profile| {
                profile
                    .verdict
                    .supporting
                    .iter()
                    .chain(&profile.verdict.dissenting)
                    .chain(&profile.verdict.inconclusive)
                    .any(|evidence| {
                        evidence.provider == "modrinth"
                            && evidence.supports.is_some()
                            && !evidence.reference.as_deref().is_some_and(|reference| {
                                reference.starts_with("https://api.modrinth.com/")
                            })
                    })
            })
    }

    /// 只为需要旧记录回退的路径展开历史候选；可信基线可直接移动到结果。
    fn expand_legacy_baseline(mut self) -> Self {
        if !self.automatic_profile_diffs {
            return self;
        }
        let mut expanded = self.result.profiles.clone();
        let mut positions: std::collections::HashMap<String, usize> = expanded
            .iter()
            .enumerate()
            .map(|(index, profile)| (profile.id.clone(), index))
            .collect();
        for diff in std::mem::take(&mut self.automatic_profiles) {
            if let Some(&index) = positions.get(&diff.id) {
                expanded[index] = diff;
            } else {
                positions.insert(diff.id.clone(), expanded.len());
                expanded.push(diff);
            }
        }
        self.automatic_profiles = expanded;
        self
    }

    /// 验证成功后，按展示顺序用差异原位替换；失败时保持原样供旧记录回退。
    fn restore_raw_baseline(&mut self) -> bool {
        if !self.raw_automatic_baseline {
            return false;
        }
        let displayed = &self.result.profiles;
        if !self.automatic_profile_diffs {
            if self.automatic_profiles.len() != displayed.len()
                || !self
                    .automatic_profiles
                    .iter()
                    .zip(displayed)
                    .all(|(base, profile)| {
                        is_automatic(base) && same_profile_snapshot(base, profile)
                    })
            {
                return false;
            }
            self.result.profiles = std::mem::take(&mut self.automatic_profiles);
            return true;
        }
        if self.automatic_profiles.is_empty() {
            return displayed.iter().all(is_automatic);
        }

        // 和写盘一致：重复标识时以最后一个展示位置和最后一条差异为准。
        let positions: std::collections::HashMap<_, _> = displayed
            .iter()
            .enumerate()
            .map(|(index, profile)| (profile.id.as_str(), index))
            .collect();
        let mut replacements =
            std::collections::HashMap::with_capacity(self.automatic_profiles.len());
        for (index, diff) in self.automatic_profiles.iter().enumerate() {
            let Some(&position) = positions.get(diff.id.as_str()) else {
                return false;
            };
            replacements.insert(position, index);
        }
        if !displayed.iter().enumerate().all(|(position, profile)| {
            replacements.get(&position).map_or_else(
                || is_automatic(profile),
                |&index| {
                    let base = &self.automatic_profiles[index];
                    is_automatic(base) && same_profile_snapshot(base, profile)
                },
            )
        }) {
            return false;
        }
        drop(positions);
        for (position, index) in replacements {
            std::mem::swap(
                &mut self.result.profiles[position],
                &mut self.automatic_profiles[index],
            );
        }
        self.automatic_profiles.clear();
        true
    }

    fn effective_view(self, overrides: &OverrideTable) -> EffectiveSavedResult {
        let needs_source_recheck = self.needs_source_recheck();
        let (result, valid_baseline) = self.project_effective(overrides);
        let mut warnings = Vec::new();
        if needs_source_recheck {
            warnings.push("历史分类含未经官方核实的镜像侧别，请重新完整分类。".into());
        }
        if !valid_baseline {
            warnings.push("上次分类没有可信自动基线，请重新完整分类后再复筛。".into());
        }
        if result.jar_digests.is_none() {
            warnings.push("上次分类缺少可信文件摘要，请重新完整分类后再生成。".into());
        }
        EffectiveSavedResult { result, warnings }
    }

    fn effective(self, overrides: &OverrideTable) -> SavedResult {
        self.project_effective(overrides).0
    }

    fn project_effective(mut self, overrides: &OverrideTable) -> (SavedResult, bool) {
        if self.needs_source_recheck() {
            // 保留旧记录供用户查看，不删除原件，也不沿用旧生成确认。
            self.result.jar_digests = None;
        }
        let valid_baseline = self.restore_raw_baseline();
        if !valid_baseline {
            // 旧依赖救援记录没有原始裁决，不能作为供生成使用的完整基线。
            let legacy_rescue = self.result.profiles.iter().any(has_rescue_verdict);
            if legacy_rescue || self.raw_automatic_baseline {
                self.result.jar_digests = None;
            }
            let prior = if self.result.jar_digests.is_some() {
                if self.automatic_profile_diffs {
                    self = self.expand_legacy_baseline();
                }
                std::mem::take(&mut self.automatic_profiles)
            } else {
                Vec::new()
            };
            let prior: std::collections::HashMap<_, _> = prior
                .into_iter()
                .filter(is_automatic)
                .map(|base| (base.id.clone(), base))
                .collect();
            for profile in &mut self.result.profiles {
                if has_rescue_verdict(profile) || has_manual_verdict(profile) {
                    profile.verdict = prior
                        .get(&profile.id)
                        .filter(|base| {
                            self.result.jar_digests.as_ref().is_some_and(|digests| {
                                digests.get(&profile.file_name).is_some_and(|digest| {
                                    Some(digest.as_str()) == profile.file_sha256.as_deref()
                                })
                            }) && same_profile_snapshot(profile, base)
                        })
                        .map_or_else(
                            || Verdict {
                                requirement: SideRequirement::Unresolved,
                                supporting: Vec::new(),
                                dissenting: Vec::new(),
                                inconclusive: Vec::new(),
                            },
                            |base| base.verdict.clone(),
                        );
                    profile.overridden = false;
                }
            }
        }
        apply_current_verdicts(&mut self.result, overrides);
        (self.result, valid_baseline)
    }
}

fn is_automatic(profile: &ModProfile) -> bool {
    !has_manual_verdict(profile) && !has_rescue_verdict(profile)
}

#[cfg(test)]
pub(crate) fn effective_test_result(result: SavedResult, overrides: &OverrideTable) -> SavedResult {
    PersistedResult {
        result,
        automatic_profiles: Vec::new(),
        automatic_profile_diffs: false,
        raw_automatic_baseline: false,
    }
    .effective(overrides)
}

/// 结果存储。
pub struct Store {
    result_path: PathBuf,
    result_lock: Mutex<Option<CachedEffective>>,
}

struct CachedEffective {
    revision: sha2::digest::Output<Sha256>,
    overrides: OverrideTable,
    result: Arc<SavedResult>,
}

impl Store {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            result_path: data_dir.join("last-result.json"),
            result_lock: Mutex::new(None),
        }
    }

    pub fn result_path(&self) -> &Path {
        &self.result_path
    }

    fn read_result_bytes(&self) -> Result<Option<Vec<u8>>, StoreError> {
        match std::fs::read(&self.result_path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(StoreError::Io(error)),
        }
    }

    fn load_persisted(&self) -> Result<Option<(PersistedResult, Vec<u8>)>, StoreError> {
        let Some(bytes) = self.read_result_bytes()? else {
            return Ok(None);
        };
        let stored: PersistedResult = serde_json::from_slice(&bytes).map_err(StoreError::Parse)?;
        Ok(Some((stored, bytes)))
    }

    /// 每次核对历史完整字节。同一历史修订及改判可复用已解析的只读投影。
    pub(crate) fn load_effective_result(
        &self,
        overrides: &OverrideTable,
    ) -> Result<Option<Arc<SavedResult>>, StoreError> {
        let mut cache = self.result_lock.lock().map_err(|_| StoreError::Lock)?;
        let Some(bytes) = self.read_result_bytes()? else {
            *cache = None;
            return Ok(None);
        };
        let revision = Sha256::digest(&bytes);
        if let Some(value) = cache.as_ref()
            && value.revision == revision
            && value.overrides.list() == overrides.list()
        {
            return Ok(Some(Arc::clone(&value.result)));
        }
        let stored: PersistedResult = serde_json::from_slice(&bytes).map_err(StoreError::Parse)?;
        let result = Arc::new(stored.effective(overrides));
        *cache = Some(CachedEffective {
            revision,
            overrides: overrides.clone(),
            result: Arc::clone(&result),
        });
        Ok(Some(result))
    }

    pub(crate) fn load_effective_view(
        &self,
        overrides: &OverrideTable,
    ) -> Result<Option<EffectiveSavedResult>, StoreError> {
        let _guard = self.result_lock.lock().map_err(|_| StoreError::Lock)?;
        Ok(self
            .load_persisted()?
            .map(|(saved, _)| saved.effective_view(overrides)))
    }

    /// 在同一历史读锁内准备权威结果，再提交唯一持久状态（改判配置）。
    pub(crate) fn change_overrides<T>(
        &self,
        change: impl FnOnce(Option<&SavedResult>) -> Result<(T, OverrideTable), String>,
        commit: impl FnOnce(OverrideTable) -> Result<(), String>,
    ) -> Result<(T, Option<EffectiveSavedResult>), String> {
        let _guard = self
            .result_lock
            .lock()
            .map_err(|_| StoreError::Lock.to_string())?;
        let stored = self
            .load_persisted()
            .map_err(|error| error.to_string())?
            .map(|(saved, _)| saved);
        let (value, next) = change(stored.as_ref().map(|saved| &saved.result))?;
        let effective = stored.map(|saved| saved.effective_view(&next));
        commit(next)?;
        Ok((value, effective))
    }

    pub(crate) fn capture_partial_baseline(
        &self,
        overrides: &OverrideTable,
    ) -> Result<Option<PartialBaseline>, StoreError> {
        let _guard = self.result_lock.lock().map_err(|_| StoreError::Lock)?;
        let Some((mut stored, bytes)) = self.load_persisted()? else {
            return Ok(None);
        };
        if stored.result.cancelled
            || stored.needs_source_recheck()
            || !stored.restore_raw_baseline()
        {
            return Err(StoreError::IncompleteBaseline);
        }
        let mut result = stored.result;
        let automatic_profiles = result.profiles.clone();
        apply_current_verdicts(&mut result, overrides);
        Ok(Some(PartialBaseline {
            result,
            automatic_profiles,
            revision: Sha256::digest(&bytes),
        }))
    }

    pub(crate) fn save_scan(
        &self,
        result: SavedResult,
        automatic_profiles: Vec<ModProfile>,
    ) -> Result<(), StoreError> {
        let _guard = self.result_lock.lock().map_err(|_| StoreError::Lock)?;
        self.write_persisted(&PersistedResult {
            result,
            automatic_profiles,
            automatic_profile_diffs: false,
            raw_automatic_baseline: true,
        })
    }

    pub(crate) fn commit_partial(
        &self,
        baseline: PartialBaseline,
        mut update: SavedResult,
        fresh: Vec<ModProfile>,
        overrides: &OverrideTable,
    ) -> Result<SavedResult, StoreError> {
        let _guard = self.result_lock.lock().map_err(|_| StoreError::Lock)?;
        let current_bytes = std::fs::read(&self.result_path).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                StoreError::ChangedBaseline
            } else {
                StoreError::Io(error)
            }
        })?;
        if Sha256::digest(&current_bytes) != baseline.revision {
            return Err(StoreError::ChangedBaseline);
        }
        let mut automatic_profiles = baseline.automatic_profiles;
        let mut fresh: std::collections::HashMap<_, _> = fresh
            .into_iter()
            .map(|p| (p.file_name.clone(), p))
            .collect();
        for previous in &mut automatic_profiles {
            if let Some(profile) = fresh.remove(&previous.file_name) {
                if !same_profile_snapshot(previous, &profile) {
                    return Err(StoreError::ChangedBaseline);
                }
                *previous = profile;
            }
        }
        if !fresh.is_empty() {
            return Err(StoreError::ChangedBaseline);
        }
        update.directory = baseline.result.directory;
        update.jar_digests = baseline.result.jar_digests;
        update.profiles.clone_from(&automatic_profiles);
        apply_current_verdicts(&mut update, overrides);
        let persisted = PersistedResult {
            result: update,
            automatic_profiles,
            automatic_profile_diffs: false,
            raw_automatic_baseline: true,
        };
        self.write_persisted(&persisted)?;
        Ok(persisted.result)
    }

    fn write_persisted(&self, saved: &PersistedResult) -> Result<(), StoreError> {
        if let Some(parent) = self.result_path.parent() {
            std::fs::create_dir_all(parent)?;
        }

        let mut staged = crate::path_safety::StagedFile::create(&self.result_path, ".writing")?;
        {
            // 只写与展示结果不同的自动基线条目；相同档案在读取时从 result.profiles
            // 重建，磁盘占用与启动解析量不再翻倍。
            let displayed: std::collections::HashMap<&str, &ModProfile> = saved
                .result
                .profiles
                .iter()
                .map(|profile| (profile.id.as_str(), profile))
                .collect();
            let differences: Vec<&ModProfile> = saved
                .automatic_profiles
                .iter()
                .filter(|base| {
                    displayed.get(base.id.as_str()).is_none_or(|profile| {
                        !same_profile_snapshot(base, profile)
                            || base.overridden != profile.overridden
                            || serde_json::to_vec(&base.verdict).ok()
                                != serde_json::to_vec(&profile.verdict).ok()
                    })
                })
                .collect();
            #[derive(Serialize)]
            struct PersistedWire<'a> {
                #[serde(flatten)]
                result: &'a SavedResult,
                automatic_profiles: Vec<&'a ModProfile>,
                automatic_profile_diffs: bool,
                raw_automatic_baseline: bool,
            }
            let wire = PersistedWire {
                result: &saved.result,
                automatic_profiles: differences,
                automatic_profile_diffs: true,
                raw_automatic_baseline: saved.raw_automatic_baseline,
            };
            let mut writer = std::io::BufWriter::new(staged.file());
            serde_json::to_writer(&mut writer, &wire).map_err(std::io::Error::other)?;
            writer.flush()?;
        }
        staged
            .publish(&self.result_path, crate::path_safety::PublishMode::Replace)
            .map_err(StoreError::Io)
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

    #[error("上次分类记录无法解析，原件已保留：{0}")]
    Parse(serde_json::Error),

    #[error("上次分类缺少可信完整基线，请重新完整分类。")]
    IncompleteBaseline,

    #[error("局部重扫期间上次分类记录或文件身份发生变化，请重新完整分类。")]
    ChangedBaseline,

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
            dependency_details: Vec::new(),
            bundled_mods: Vec::new(),
            file_sha256: None,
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

    fn graph() -> SavedResult {
        let mut result = sample();
        let sample = result.profiles.remove(0);
        let mut identities = std::collections::BTreeMap::new();
        for (id, verdict, deps, hash) in [
            ("a", SideRequirement::Unresolved, &["b"][..], "a".repeat(64)),
            (
                "b",
                SideRequirement::DisplayOnly,
                &["c"][..],
                "b".repeat(64),
            ),
            ("c", SideRequirement::DisplayOnly, &[][..], "c".repeat(64)),
            ("x", SideRequirement::BothSides, &["y"][..], "d".repeat(64)),
            ("y", SideRequirement::DisplayOnly, &[][..], "e".repeat(64)),
        ] {
            let mut profile = sample.clone();
            profile.id = id.into();
            profile.mod_id = id.into();
            profile.file_name = format!("{id}.jar");
            profile.file_path = format!("C:/mods/{id}.jar");
            profile.file_sha256 = Some(hash.clone());
            profile.depends_on = deps.iter().map(|id| (*id).into()).collect();
            profile.verdict.requirement = verdict;
            identities.insert(profile.file_name.clone(), hash);
            result.profiles.push(profile);
        }
        result.jar_digests = Some(identities);
        result.summary = ScanSummary::tally(&result.profiles, 1234);
        result
    }

    #[test]
    fn 历史投影按完整字节和改判复用或失效() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path());
        let mut large = sample();
        let template = large.profiles.remove(0);
        large.profiles = (0..1500)
            .map(|index| {
                let mut profile = template.clone();
                profile.id = format!("id-{index}");
                profile.mod_id = profile.id.clone();
                profile.file_name = format!("{index}.jar");
                profile.file_path = format!("C:/mods/{index}.jar");
                profile
            })
            .collect();
        large.jar_digests = None;
        store
            .save_scan(large.clone(), large.profiles.clone())
            .unwrap();
        let original = store
            .load_effective_result(&OverrideTable::default())
            .unwrap()
            .unwrap();
        let repeated = store
            .load_effective_result(&OverrideTable::default())
            .unwrap()
            .unwrap();
        assert!(Arc::ptr_eq(&original, &repeated));
        assert_eq!(repeated.profiles.len(), 1500);

        let overrides: OverrideTable = serde_json::from_value(serde_json::json!([
            {"mod_id":"id-0","requirement":"display-only","scope":"all"}
        ]))
        .unwrap();
        let adjusted = store.load_effective_result(&overrides).unwrap().unwrap();
        assert!(!Arc::ptr_eq(&original, &adjusted));
        assert_eq!(
            adjusted.profiles[0].verdict.requirement,
            SideRequirement::DisplayOnly
        );

        let bytes = std::fs::read_to_string(store.result_path()).unwrap();
        let changed = bytes.replacen("\"run_id\":7", "\"run_id\":8", 1);
        assert_eq!(changed.len(), bytes.len());
        std::fs::write(store.result_path(), changed).unwrap();
        let current = store.load_effective_result(&overrides).unwrap().unwrap();
        assert_eq!(current.run_id, 8);
        assert!(!Arc::ptr_eq(&adjusted, &current));

        std::fs::write(store.result_path(), "{损坏").unwrap();
        assert!(matches!(
            store.load_effective_result(&overrides),
            Err(StoreError::Parse(_))
        ));
        store.clear_result().unwrap();
        assert!(store.load_effective_result(&overrides).unwrap().is_none());
    }

    fn manual_host() -> OverrideTable {
        vec![triage_config::OverrideEntry {
            mod_id: "a".into(),
            requirement: SideRequirement::BothSides,
            scope: triage_config::OverrideScope::All,
            mod_version: None,
            loader: None,
            file_sha256: None,
            note: "测试".into(),
            created_at: String::new(),
            last_used_at: None,
        }]
        .into()
    }

    fn scan_with_host(store: &Store) -> SavedResult {
        let mut displayed = graph();
        let automatic = displayed.profiles.clone();
        apply_current_verdicts(&mut displayed, &manual_host());
        store.save_scan(displayed.clone(), automatic).unwrap();
        displayed
    }

    #[test]
    fn 撤销后重算完整依赖图且不改写历史() {
        let dir = temp_dir("override-graph");
        let store = Store::new(&dir);
        assert_eq!(scan_with_host(&store).summary.both_sides, 5);
        let bytes = std::fs::read(store.result_path()).unwrap();
        let ((), changed) = store
            .change_overrides(|_| Ok(((), OverrideTable::default())), |_| Ok(()))
            .unwrap();
        let changed = changed.unwrap();
        assert_eq!(changed.warnings, Vec::<String>::new());
        let changed = changed.result;
        assert_eq!(changed.summary.both_sides, 2);
        assert_eq!(
            changed.profiles[0].verdict.requirement,
            SideRequirement::Unresolved
        );
        assert_eq!(
            changed.profiles[1].verdict.requirement,
            SideRequirement::DisplayOnly
        );
        assert_eq!(
            changed.profiles[2].verdict.requirement,
            SideRequirement::DisplayOnly
        );
        assert!(!has_rescue_verdict(&changed.profiles[1]));
        assert!(has_rescue_verdict(&changed.profiles[4]));
        assert_eq!(std::fs::read(store.result_path()).unwrap(), bytes);
        let reopened = Store::new(&dir)
            .load_effective_result(&OverrideTable::default())
            .unwrap()
            .unwrap();
        assert_eq!(reopened.summary.both_sides, changed.summary.both_sides);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn 配置提交失败或历史不可读不会产生半提交() {
        let dir = temp_dir("override-failure");
        let store = Store::new(&dir);
        scan_with_host(&store);
        let bytes = std::fs::read(store.result_path()).unwrap();
        let error = store
            .change_overrides(
                |_| Ok(((), OverrideTable::default())),
                |_| Err("配置不可写".into()),
            )
            .unwrap_err();
        assert_eq!(error, "配置不可写");
        assert_eq!(std::fs::read(store.result_path()).unwrap(), bytes);
        assert_eq!(
            store
                .load_effective_result(&manual_host())
                .unwrap()
                .unwrap()
                .summary
                .both_sides,
            5
        );
        std::fs::write(store.result_path(), "损坏记录").unwrap();
        let commit_called = std::cell::Cell::new(false);
        assert!(
            store
                .change_overrides(
                    |_| Ok(((), OverrideTable::default())),
                    |_| {
                        commit_called.set(true);
                        Ok(())
                    }
                )
                .is_err()
        );
        assert!(!commit_called.get());
        assert_eq!(
            std::fs::read_to_string(store.result_path()).unwrap(),
            "损坏记录"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn 局部提交重新推导旧救援并保留独立依赖链() {
        let dir = temp_dir("partial-graph");
        let store = Store::new(&dir);
        let mut update = scan_with_host(&store);
        let captured = store
            .capture_partial_baseline(&OverrideTable::default())
            .unwrap()
            .unwrap();
        update.run_id += 1;
        let mut updated = graph().profiles.remove(0);
        updated.verdict.requirement = SideRequirement::DisplayOnly;
        let after = store
            .commit_partial(captured, update, vec![updated], &OverrideTable::default())
            .unwrap();
        assert_eq!(after.summary.total, 5);
        assert_eq!(after.summary.display_only, 3);
        assert_eq!(after.summary.both_sides, 2);
        assert!(!has_rescue_verdict(&after.profiles[1]));
        assert!(!has_rescue_verdict(&after.profiles[2]));
        assert!(has_rescue_verdict(&after.profiles[4]));
        assert_eq!(after.jar_digests, graph().jar_digests);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn 局部期间历史消失损坏或同轮标识被替换均拒绝覆盖() {
        for scenario in ["消失", "损坏", "替换"] {
            let dir = temp_dir(scenario);
            let store = Store::new(&dir);
            let update = scan_with_host(&store);
            let captured = store
                .capture_partial_baseline(&OverrideTable::default())
                .unwrap()
                .unwrap();
            match scenario {
                "消失" => std::fs::remove_file(store.result_path()).unwrap(),
                "损坏" => std::fs::write(store.result_path(), "保留损坏原件").unwrap(),
                "替换" => {
                    let replacement = graph();
                    assert_eq!(replacement.run_id, update.run_id);
                    store
                        .save_scan(replacement.clone(), replacement.profiles)
                        .unwrap();
                }
                _ => unreachable!(),
            }
            let expected = std::fs::read(store.result_path()).ok();
            assert!(
                store
                    .commit_partial(
                        captured,
                        update,
                        vec![graph().profiles.remove(0)],
                        &OverrideTable::default()
                    )
                    .is_err()
            );
            assert_eq!(std::fs::read(store.result_path()).ok(), expected);
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn 旧派生结果失效且没有原始裁决不当根() {
        let dir = temp_dir("legacy-derived");
        let store = Store::new(&dir);
        let old = scan_with_host(&store);
        std::fs::write(store.result_path(), serde_json::to_vec(&old).unwrap()).unwrap();
        let view = store
            .load_effective_view(&OverrideTable::default())
            .unwrap()
            .unwrap();
        let response = serde_json::to_value(&view).unwrap();
        assert_eq!(response["run_id"], old.run_id);
        assert!(response.get("result").is_none());
        assert_eq!(view.warnings.len(), 2);
        let effective = view.result;
        assert!(effective.jar_digests.is_none());
        for profile in &effective.profiles[..3] {
            assert_eq!(profile.verdict.requirement, SideRequirement::Unresolved);
        }
        assert!(matches!(
            store.capture_partial_baseline(&OverrideTable::default()),
            Err(StoreError::IncompleteBaseline)
        ));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn 旧镜像侧别历史必须重新完整分类而不修改原件() {
        let dir = temp_dir("mirror-legacy");
        let store = Store::new(&dir);
        let mut saved = graph();
        saved.profiles[0].verdict.supporting.push(
            triage_core::Evidence::new(
                "modrinth",
                "Modrinth",
                Some(SideRequirement::BothSides),
                triage_core::Confidence::Verified,
                "旧镜像记录",
            )
            .with_reference("https://mod.mcimirror.top/modrinth/v2/project/example"),
        );
        store.save_scan(saved.clone(), saved.profiles).unwrap();
        let before = std::fs::read(store.result_path()).unwrap();
        let view = store
            .load_effective_view(&OverrideTable::default())
            .unwrap()
            .unwrap();
        assert!(view.result.jar_digests.is_none());
        assert!(
            view.warnings
                .iter()
                .any(|warning| warning.contains("镜像侧别"))
        );
        assert!(matches!(
            store.capture_partial_baseline(&OverrideTable::default()),
            Err(StoreError::IncompleteBaseline)
        ));
        assert_eq!(std::fs::read(store.result_path()).unwrap(), before);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn 历史缺失和解析失败分别处理且显式清除可恢复() {
        let dir = temp_dir("history-error");
        let store = Store::new(&dir);
        assert!(
            store
                .load_effective_result(&OverrideTable::default())
                .unwrap()
                .is_none()
        );
        std::fs::write(store.result_path(), "坏记录").unwrap();
        assert!(matches!(
            store.load_effective_result(&OverrideTable::default()),
            Err(StoreError::Parse(_))
        ));
        assert_eq!(
            std::fs::read_to_string(store.result_path()).unwrap(),
            "坏记录"
        );
        store.clear_result().unwrap();
        store.clear_result().unwrap();
        let mut replacement = graph();
        replacement.directory = "D:/我的世界/整合包/mods".into();
        store
            .save_scan(replacement.clone(), replacement.profiles)
            .unwrap();
        let restored = store
            .load_effective_result(&OverrideTable::default())
            .unwrap()
            .unwrap();
        assert_eq!(restored.directory, "D:/我的世界/整合包/mods");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn 自动基线只落盘差异且加载后完整还原() {
        let dir = temp_dir("baseline-diff");
        let store = Store::new(&dir);

        // 基线与展示结果完全一致时，不应再落第二份完整档案数组。
        let result = graph();
        let baseline = result.profiles.clone();
        store.save_scan(result, baseline.clone()).unwrap();
        let raw: serde_json::Value =
            serde_json::from_slice(&std::fs::read(store.result_path()).unwrap()).unwrap();
        assert_eq!(raw["automatic_profile_diffs"], true);
        assert_eq!(
            raw["automatic_profiles"].as_array().unwrap().len(),
            0,
            "完全相同的自动基线不应重复写盘"
        );
        let restored = store
            .load_effective_result(&OverrideTable::default())
            .unwrap()
            .unwrap();
        assert_eq!(restored.profiles.len(), baseline.len());
        assert_eq!(
            restored.profiles[0].verdict.requirement,
            SideRequirement::Unresolved
        );

        // 只有被改判的一个条目与基线不同，差异数组应只含它。
        let mut changed = graph();
        changed.profiles[0].verdict.requirement = SideRequirement::DisplayOnly;
        changed.profiles[0].overridden = true;
        store.save_scan(changed, baseline).unwrap();
        let raw: serde_json::Value =
            serde_json::from_slice(&std::fs::read(store.result_path()).unwrap()).unwrap();
        assert_eq!(
            raw["automatic_profiles"].as_array().unwrap().len(),
            1,
            "差异数组应只保存被改判的那一条"
        );
        let restored = store
            .load_effective_result(&OverrideTable::default())
            .unwrap()
            .unwrap();
        assert_eq!(
            restored.profiles[0].verdict.requirement,
            SideRequirement::Unresolved,
            "读取时必须以差异覆盖展示结果，还原改判前的自动基线"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn 差量基线保留未变化档案的原缓冲区和顺序() {
        let mut stored = PersistedResult {
            result: sample(),
            automatic_profiles: Vec::new(),
            automatic_profile_diffs: true,
            raw_automatic_baseline: true,
        };
        let template = stored.result.profiles.remove(0);
        for index in 0..1500 {
            let mut profile = template.clone();
            profile.id = format!("mod_{index}");
            profile.description = format!("{}：{index}", "合成说明".repeat(32));
            stored.result.profiles.push(profile);
        }
        for index in [1200, 500, 0] {
            let profile = &mut stored.result.profiles[index];
            stored.automatic_profiles.push(profile.clone());
            profile.overridden = true;
            profile.verdict.requirement = SideRequirement::Unresolved;
        }
        let unchanged = stored.result.profiles[999].description.as_ptr();
        let replacement = stored.automatic_profiles[1].description.as_ptr();
        let (restored, valid) = stored.project_effective(&OverrideTable::default());
        assert!(valid);
        assert_eq!(restored.profiles.len(), 1500);
        assert_eq!(restored.profiles[999].description.as_ptr(), unchanged);
        assert_eq!(restored.profiles[500].description.as_ptr(), replacement);
        for (index, profile) in restored.profiles.iter().enumerate() {
            assert_eq!(profile.id, format!("mod_{index}"));
            assert_eq!(profile.verdict.requirement, SideRequirement::BothSides);
            assert!(!profile.overridden);
        }
    }

    #[test]
    fn 差量身份不一致时保留不可信提示并作废摘要() {
        let mut stored = PersistedResult {
            result: sample(),
            automatic_profiles: Vec::new(),
            automatic_profile_diffs: true,
            raw_automatic_baseline: true,
        };
        let mut drifted = stored.result.profiles[0].clone();
        drifted.file_size += 1;
        drifted.display_name = "错配差异不应投影".into();
        stored.automatic_profiles.push(drifted);
        let view = stored.effective_view(&OverrideTable::default());
        assert_eq!(view.warnings.len(), 2);
        assert_eq!(view.result.profiles[0].display_name, "Just Enough Items");
        assert!(view.result.jar_digests.is_none());
    }
}
