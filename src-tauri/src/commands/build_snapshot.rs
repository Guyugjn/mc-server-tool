//! 生成与依赖预检共用的分类快照、按作用域推导的候选和确认标记。

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::{Path, PathBuf};

use serde::Serialize;
use sha2::{Digest, Sha256};
use triage_core::preflight::{PreflightKind, preflight};
use triage_core::{ModProfile, SideRequirement};

use crate::store::SavedResult;

#[derive(Debug, Serialize)]
pub struct DependencyPreflightFinding {
    pub kind: PreflightKind,
    pub severity: &'static str,
    pub mod_id: String,
    pub file_name: String,
    pub dependency_id: String,
    pub required_version: Option<String>,
    pub actual_version: Option<String>,
    pub message: String,
}

#[derive(Debug, Serialize)]
pub struct DependencyPreflightReport {
    pub token: String,
    pub checked_mods: usize,
    /// 关闭保留可选项时，仍因硬依赖进入候选集的文件。
    pub required_optional_files: Vec<String>,
    pub findings: Vec<DependencyPreflightFinding>,
}

#[derive(Clone, Copy)]
pub(super) enum SnapshotUse {
    Build,
    Dependencies,
}

impl SnapshotUse {
    fn purpose(self) -> &'static str {
        match self {
            Self::Build => "生成",
            Self::Dependencies => "核对依赖",
        }
    }
}

pub(super) fn load_effective(
    store: &crate::store::Store,
    overrides: &triage_config::OverrideTable,
) -> Result<SavedResult, String> {
    store
        .load_effective_result(overrides)
        .map_err(|error| format!("读取完整分类结果失败：{error}。请重新完整分类。"))?
        .ok_or_else(|| "没有可用的完整分类结果，请先完成当前实例的模组分类。".into())
}

pub(super) fn validate_source(
    client_root: &Path,
    saved: &SavedResult,
    latest_scan: u64,
    usage: SnapshotUse,
) -> Result<PathBuf, String> {
    if saved.cancelled || saved.profiles.is_empty() {
        return Err("分类结果不完整，请先完成当前实例的模组分类。".into());
    }
    let client = crate::path_probe::resolve_path(client_root)?;
    let mods = crate::path_probe::resolve_path(&client_root.join("mods"))?;
    let source = crate::path_probe::resolve_path(Path::new(&saved.directory))?;
    if source != client && source != mods {
        return Err(format!(
            "分类目录与当前实例不一致，请重新分类后再{}。",
            usage.purpose()
        ));
    }
    if latest_scan != 0 && latest_scan != saved.run_id {
        return Err(format!(
            "分类结果已失效，请完成本轮分类后重新{}。",
            usage.purpose()
        ));
    }
    Ok(client)
}

pub(super) struct Selection<'a> {
    pub has_unresolved: bool,
    pub candidates: Vec<&'a ModProfile>,
    include_optional: bool,
    include_unresolved: bool,
    required_optional_files: Vec<String>,
}

/// 仅选入必需、已授权待确认和按策略保留的可选文件，不修改任何档案的分类。
pub(super) fn select_profiles(
    saved: &SavedResult,
    include_unresolved: bool,
    include_optional: bool,
) -> Selection<'_> {
    let profiles = &saved.profiles;
    let mut selected: Vec<bool> = profiles
        .iter()
        .map(|p| match p.verdict.requirement {
            SideRequirement::BothSides => true,
            SideRequirement::ServerOptional => include_optional,
            SideRequirement::Unresolved => include_unresolved,
            SideRequirement::DisplayOnly => false,
        })
        .collect();
    if !include_optional {
        retain_required_optional(profiles, &mut selected);
    }
    let candidates: Vec<_> = profiles
        .iter()
        .zip(selected)
        .filter_map(|(p, keep)| keep.then_some(p))
        .collect();
    let required_optional_files = candidates
        .iter()
        .filter(|p| !include_optional && p.verdict.requirement == SideRequirement::ServerOptional)
        .map(|p| p.file_name.clone())
        .collect();
    Selection {
        has_unresolved: profiles
            .iter()
            .any(|p| p.verdict.requirement == SideRequirement::Unresolved),
        candidates,
        include_optional,
        include_unresolved,
        required_optional_files,
    }
}

/// 对实际将要复制的宿主展开服务端硬依赖。候选只来自可选项和已选项；
/// 待确认和仅客户端文件不会仅因为其他模组引用它就取得复制授权。
fn retain_required_optional(profiles: &[ModProfile], selected: &mut [bool]) {
    use triage_core::dependency::{DependencyRelation, archive_providers, is_platform_id};
    use triage_core::preflight::{VersionMatch, check_version};

    let mut providers: HashMap<String, Vec<(usize, Option<&str>)>> = HashMap::new();
    let mut pending = VecDeque::new();
    for (i, p) in profiles.iter().enumerate() {
        if selected[i] {
            pending.push_back(i);
        } else if p.verdict.requirement != SideRequirement::ServerOptional {
            continue;
        }
        for (id, version) in archive_providers(p) {
            providers
                .entry(id.trim().to_lowercase())
                .or_default()
                .push((i, version));
        }
    }
    while let Some(i) = pending.pop_front() {
        for dep in profiles[i].dependency_details.iter().filter(|d| {
            d.relation == DependencyRelation::Required
                && d.applies_to_server()
                && !is_platform_id(&d.mod_id)
        }) {
            let Some(group) = providers.get(&dep.mod_id.trim().to_lowercase()) else {
                continue;
            };
            let matches = |version: Option<&str>| {
                // 别名不继承宿主版本；没有版本约束时仍可明确满足。
                if version.is_none()
                    && dep.requirement != triage_core::dependency::VersionRequirement::Any
                {
                    VersionMatch::Unknown
                } else {
                    check_version(&dep.requirement, dep.dialect, version.unwrap_or_default())
                }
            };
            // 优先选匹配版本；只有未知时交还预检核对。所有版本都错时仍保留
            // 对应身份，让预检报告真实的版本不符，而不是误报缺少模组。
            let mut best = 0;
            let mut needed = Vec::new();
            for &(j, version) in group {
                let priority = match matches(version) {
                    VersionMatch::Satisfied if selected[j] => {
                        needed.clear();
                        break;
                    }
                    VersionMatch::Satisfied => 2,
                    VersionMatch::Unknown => 1,
                    VersionMatch::Unsatisfied => 0,
                };
                if priority > best {
                    needed.clear();
                    best = priority;
                }
                if priority == best && !selected[j] {
                    needed.push(j);
                }
            }
            for j in needed {
                selected[j] = true;
                pending.push_back(j);
            }
        }
    }
}

const MODS_CHANGED: &str = "客户端模组文件已变化，请重新分类后再生成。";

pub(super) fn snapshot_files(
    mods_dir: &Path,
    expected: &BTreeMap<String, String>,
) -> Result<Vec<PathBuf>, String> {
    let entries = crate::scanner::jar_file_names(mods_dir)?;
    if !entries.iter().eq(expected.keys()) {
        return Err(MODS_CHANGED.into());
    }
    Ok(entries
        .into_iter()
        .map(|name| mods_dir.join(name))
        .collect())
}

pub(super) fn validate_scanned_mods(
    mods_dir: &Path,
    profiles: &[ModProfile],
) -> Result<(), String> {
    let entries = crate::scanner::jar_file_names(mods_dir)?;
    let scanned: std::collections::BTreeMap<_, _> = profiles
        .iter()
        .map(|profile| (profile.file_name.as_str(), profile.file_size))
        .collect();
    if scanned.len() != profiles.len()
        || !entries
            .iter()
            .map(String::as_str)
            .eq(scanned.keys().copied())
    {
        return Err(MODS_CHANGED.into());
    }
    for (name, size) in scanned {
        let meta = std::fs::metadata(mods_dir.join(name))
            .map_err(|e| format!("无法检查模组 {name}，请重新分类：{e}"))?;
        if !meta.is_file() || meta.len() != size {
            return Err(MODS_CHANGED.into());
        }
    }
    Ok(())
}

pub(super) fn validate_current(
    mods_dir: &Path,
    profiles: &[ModProfile],
    expected: &BTreeMap<String, String>,
    cancel: &dyn Fn() -> bool,
) -> Result<(), String> {
    validate_scanned_mods(mods_dir, profiles)?;
    validate_snapshot(mods_dir, expected, cancel)
}

pub(super) fn saved_digests(
    saved: &SavedResult,
) -> Result<std::collections::BTreeMap<String, String>, String> {
    saved
        .jar_digests
        .clone()
        .ok_or_else(|| "旧分类结果缺少文件身份，请重新完整分类后再生成。".into())
}

pub(super) fn validate_snapshot(
    dir: &std::path::Path,
    expected: &std::collections::BTreeMap<String, String>,
    cancel: &dyn Fn() -> bool,
) -> Result<(), String> {
    if crate::scanner::jar_snapshot(dir, cancel)? != *expected {
        return Err("客户端模组文件已变化，请重新分类后再生成。".into());
    }
    Ok(())
}

/// token 是快照一致性标记而非授权秘密；所有输入仍由生成入口重新核验。
pub(super) fn report_for_selection(
    client: &Path,
    saved: &SavedResult,
    overrides: &triage_config::OverrideTable,
    selection: &Selection<'_>,
) -> Result<DependencyPreflightReport, String> {
    let profiles: Vec<_> = selection
        .candidates
        .iter()
        .map(|profile| (*profile).clone())
        .collect();
    let payload = serde_json::to_vec(&serde_json::json!({
        "format": 2,
        "client_root": client,
        "saved": saved,
        "overrides": overrides,
        "include_unresolved": selection.include_unresolved,
        "include_optional": selection.include_optional,
        "candidate_files": selection.candidates.iter().map(|profile| &profile.file_name).collect::<Vec<_>>(),
    }))
    .map_err(|error| format!("生成依赖预检快照失败：{error}"))?;
    let mut token = String::with_capacity(64);
    for byte in Sha256::digest(payload) {
        use std::fmt::Write as _;
        write!(&mut token, "{byte:02x}").expect("写入字符串不会失败");
    }
    let findings = preflight(&profiles)
        .findings
        .into_iter()
        .map(|finding| {
            let owner = profiles
                .iter()
                .find(|profile| profile.id == finding.profile_id);
            let versions: std::collections::BTreeSet<_> = profiles
                .iter()
                .filter(|profile| finding.related_profiles.contains(&profile.id))
                .filter_map(|profile| {
                    if profile.mod_id == finding.dependency_id {
                        return Some(profile.version.clone());
                    }
                    profile
                        .bundled_mods
                        .iter()
                        .find(|bundled| bundled.mod_id == finding.dependency_id)
                        .map(|bundled| bundled.version.clone())
                })
                .filter(|version| !version.is_empty())
                .collect();
            DependencyPreflightFinding {
                severity: if finding.kind == PreflightKind::NeedsReview {
                    "unknown"
                } else {
                    "warning"
                },
                kind: finding.kind,
                mod_id: finding.mod_id,
                file_name: owner.map_or_else(String::new, |profile| profile.file_name.clone()),
                dependency_id: finding.dependency_id,
                required_version: finding
                    .requirement
                    .and_then(|requirement| match requirement {
                        triage_core::dependency::VersionRequirement::Any => None,
                        other => serde_json::to_string(&other).ok(),
                    }),
                actual_version: (!versions.is_empty())
                    .then(|| versions.into_iter().collect::<Vec<_>>().join("、")),
                message: finding.message,
            }
        })
        .collect();
    Ok(DependencyPreflightReport {
        token,
        checked_mods: profiles.len(),
        required_optional_files: selection.required_optional_files.clone(),
        findings,
    })
}

pub(super) fn require_preflight_confirmation(
    report: &DependencyPreflightReport,
    supplied_token: Option<&str>,
) -> Result<(), String> {
    if !report.findings.is_empty() && supplied_token != Some(report.token.as_str()) {
        return Err("依赖预检发现需要核对的项目，请查看最新预检结果并明确确认后继续；扫描、文件或改判变化会使旧确认失效。".into());
    }
    Ok(())
}

#[cfg(test)]
pub(super) fn build_preflight_report(
    client_root: &Path,
    saved: &SavedResult,
    overrides: &triage_config::OverrideTable,
    include_unresolved: bool,
) -> Result<DependencyPreflightReport, String> {
    let client = validate_source(client_root, saved, 0, SnapshotUse::Dependencies)?;
    let effective = crate::store::effective_test_result(saved.clone(), overrides);
    let selection = select_profiles(&effective, include_unresolved, true);
    report_for_selection(&client, &effective, overrides, &selection)
}
