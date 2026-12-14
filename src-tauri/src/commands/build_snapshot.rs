//! 生成与依赖预检共用的分类快照、按作用域推导的候选和确认标记。

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Serialize;
use sha2::{Digest, Sha256};
use triage_core::dependency::VersionRequirement;
use triage_core::preflight::{
    PlatformVersions, PreflightFinding, PreflightKind, preflight_for_profiles,
};
use triage_core::{ModProfile, SideRequirement};

use crate::store::SavedResult;

#[derive(Default)]
struct DigestWriter(Sha256);

impl Write for DigestWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[derive(Debug, Serialize)]
pub struct DependencyPreflightFinding {
    pub kind: PreflightKind,
    pub severity: &'static str,
    pub mod_id: String,
    pub file_name: String,
    pub dependency_id: String,
    pub is_platform: bool,
    pub required_version: Option<VersionRequirement>,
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
) -> Result<Arc<SavedResult>, String> {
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
    root: &crate::scan_files::ScanDirectory,
    expected: &BTreeMap<String, String>,
) -> Result<Vec<PathBuf>, String> {
    let entries = crate::scan_files::scan_entries(mods_dir, root)
        .map_err(|error| error.to_string())?
        .jars;
    if entries.len() != expected.len() {
        return Err(MODS_CHANGED.into());
    }
    let mut names = std::collections::HashSet::with_capacity(entries.len());
    for path in &entries {
        let name = jar_name(path)?;
        if !names.insert(name) || !expected.contains_key(name) {
            return Err(MODS_CHANGED.into());
        }
    }
    Ok(entries)
}

fn jar_name(path: &Path) -> Result<&str, String> {
    path.file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| "模组文件名不是有效 UTF-8，请重命名后重试。".into())
}

pub(super) fn validate_scanned_mods(
    mods_dir: &Path,
    profiles: &[ModProfile],
) -> Result<(), String> {
    let entries = crate::scan_files::jar_file_names(mods_dir)?;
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
        let meta = std::fs::symlink_metadata(mods_dir.join(name))
            .map_err(|e| format!("无法检查模组 {name}，请重新分类：{e}"))?;
        if !meta.is_file() || crate::path_safety::is_link_or_reparse(&meta) || meta.len() != size {
            return Err(MODS_CHANGED.into());
        }
    }
    Ok(())
}

pub(super) fn validate_current(
    mods_dir: &Path,
    profiles: &[ModProfile],
    expected: &BTreeMap<String, String>,
    cancel: &(dyn Fn() -> bool + Sync),
) -> Result<u64, String> {
    let sizes: BTreeMap<_, _> = profiles
        .iter()
        .map(|profile| (profile.file_name.as_str(), profile.file_size))
        .collect();
    if sizes.len() != profiles.len()
        || !sizes
            .keys()
            .copied()
            .eq(expected.keys().map(String::as_str))
    {
        return Err(MODS_CHANGED.into());
    }
    verify_snapshot_contents(mods_dir, expected, Some(&sizes), cancel)
}

/// 预览不验证内容；只确认已保存的摘要清单与当前普通档案名称、大小相符。
pub(super) fn validate_preview(mods_dir: &Path, saved: &SavedResult) -> Result<(), String> {
    let expected = saved_digest_map(saved)?;
    if expected.len() != saved.profiles.len()
        || !saved
            .profiles
            .iter()
            .all(|p| expected.contains_key(&p.file_name))
    {
        return Err(MODS_CHANGED.into());
    }
    validate_scanned_mods(mods_dir, &saved.profiles)
}

fn saved_digest_map(saved: &SavedResult) -> Result<&BTreeMap<String, String>, String> {
    saved
        .jar_digests
        .as_ref()
        .ok_or_else(|| "旧分类结果缺少文件身份，请重新完整分类后再生成。".into())
}

pub(super) fn saved_digests(
    saved: &SavedResult,
) -> Result<std::collections::BTreeMap<String, String>, String> {
    saved_digest_map(saved).cloned()
}

pub(super) fn validate_snapshot(
    dir: &Path,
    expected: &BTreeMap<String, String>,
    cancel: &(dyn Fn() -> bool + Sync),
) -> Result<u64, String> {
    verify_snapshot_contents(dir, expected, None, cancel)
}

fn verify_snapshot_contents(
    dir: &Path,
    expected: &BTreeMap<String, String>,
    sizes: Option<&BTreeMap<&str, u64>>,
    cancel: &(dyn Fn() -> bool + Sync),
) -> Result<u64, String> {
    use crate::scan_files::{ScanDirectory, digest_open_file, with_verified_jar};
    use rayon::prelude::*;
    let root =
        ScanDirectory::open(dir).map_err(|error| format!("无法检查客户端模组目录：{error}"))?;
    let files = snapshot_files(dir, &root, expected)?;
    let rows = files
        .par_iter()
        .map(|path| {
            let name = jar_name(path)?;
            let expected_hash = expected.get(name).ok_or(MODS_CHANGED)?;
            with_verified_jar(&root, path, |file, size| {
                if sizes.is_some_and(|sizes| sizes.get(name) != Some(&size))
                    || digest_open_file(file, size, cancel)? != *expected_hash
                {
                    return Err(MODS_CHANGED.into());
                }
                Ok(size)
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    let bytes = rows.into_iter().try_fold(0_u64, |total, read| {
        total.checked_add(read).ok_or("模组读取量超出计数范围。")
    })?;
    Ok(bytes)
}

/// token 是快照一致性标记而非授权秘密；所有输入仍由生成入口重新核验。
#[cfg(test)]
pub(super) fn report_for_selection(
    client: &Path,
    saved: &SavedResult,
    overrides: &triage_config::OverrideTable,
    selection: &Selection<'_>,
) -> Result<DependencyPreflightReport, String> {
    report_for_selected_platform(
        client,
        saved,
        overrides,
        selection,
        PlatformVersions::default(),
    )
}

/// 本次游戏与加载器选择同时参与预检和确认身份。
pub(super) fn report_for_selected_platform(
    client: &Path,
    saved: &SavedResult,
    overrides: &triage_config::OverrideTable,
    selection: &Selection<'_>,
    platform: PlatformVersions<'_>,
) -> Result<DependencyPreflightReport, String> {
    let platform = PlatformVersions {
        game_version: platform.game_version.map(str::trim),
        loader_version: platform.loader_version.map(str::trim),
        ..platform
    };
    #[derive(Serialize)]
    struct TokenInput<'a> {
        format: u8,
        client_root: &'a Path,
        platform: PlatformVersions<'a>,
        saved: &'a SavedResult,
        overrides: &'a triage_config::OverrideTable,
        include_unresolved: bool,
        include_optional: bool,
        candidate_files: Vec<&'a str>,
    }
    let payload = TokenInput {
        format: 5,
        client_root: client,
        platform,
        saved,
        overrides,
        include_unresolved: selection.include_unresolved,
        include_optional: selection.include_optional,
        candidate_files: selection
            .candidates
            .iter()
            .map(|profile| profile.file_name.as_str())
            .collect(),
    };
    let digest = {
        let mut writer = io::BufWriter::new(DigestWriter::default());
        serde_json::to_writer(&mut writer, &payload)
            .map_err(|error| format!("生成依赖预检快照失败：{error}"))?;
        writer
            .into_inner()
            .map_err(|error| format!("完成依赖预检快照失败：{error}"))?
            .0
            .finalize()
    };
    let token = triage_core::digest_hex(&digest);
    let profiles = &selection.candidates;
    let raw_report = preflight_for_profiles(profiles.iter().copied(), platform);
    let findings = project_preflight_findings(profiles, raw_report.findings);
    Ok(DependencyPreflightReport {
        token,
        checked_mods: profiles.len(),
        required_optional_files: selection.required_optional_files.clone(),
        findings,
    })
}

fn project_preflight_findings(
    profiles: &[&ModProfile],
    findings: Vec<PreflightFinding>,
) -> Vec<DependencyPreflightFinding> {
    if findings.is_empty() {
        return Vec::new();
    }
    let mut by_id: HashMap<&str, Vec<&ModProfile>> = HashMap::with_capacity(profiles.len());
    for &profile in profiles {
        by_id.entry(&profile.id).or_default().push(profile);
    }
    let (mut combined, individual) = prioritize_unconfirmed_provider_absences(&by_id, findings);
    combined.extend(individual.into_iter().map(|finding| {
        let owner = by_id
            .get(finding.profile_id.as_str())
            .and_then(|profiles| profiles.first());
        let actual_version = finding.platform_version.or_else(|| {
            let versions: std::collections::BTreeSet<_> = finding
                .related_profiles
                .iter()
                .flat_map(|id| by_id.get(id.as_str()).map_or(&[][..], Vec::as_slice))
                .filter_map(|profile| {
                    if profile.mod_id == finding.dependency_id {
                        return Some(profile.version.as_str());
                    }
                    profile
                        .bundled_mods
                        .iter()
                        .find(|bundled| bundled.mod_id == finding.dependency_id)
                        .map(|bundled| bundled.version.as_str())
                })
                .filter(|version| !version.is_empty())
                .collect();
            (!versions.is_empty()).then(|| versions.into_iter().collect::<Vec<_>>().join("、"))
        });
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
            is_platform: finding.is_platform,
            required_version: finding.requirement,
            actual_version,
            message: finding.message,
        }
    }));
    combined
}

/// 多个档案都需要同一未见提供者时合并展示；告警是核对优先级，不表示确定缺失。
fn prioritize_unconfirmed_provider_absences(
    profiles: &HashMap<&str, Vec<&ModProfile>>,
    findings: Vec<PreflightFinding>,
) -> (Vec<DependencyPreflightFinding>, Vec<PreflightFinding>) {
    let mut by_dependency: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (index, finding) in findings.iter().enumerate() {
        if finding.unconfirmed_provider_absence {
            by_dependency
                .entry(finding.dependency_id.trim().to_lowercase())
                .or_default()
                .push(index);
        }
    }
    let mut combined = Vec::new();
    let mut summarized = vec![false; findings.len()];
    for (dependency, indices) in by_dependency {
        let entries = indices.iter().map(|&index| &findings[index]);
        let affected_count = entries
            .clone()
            .map(|f| f.profile_id.as_str())
            .collect::<std::collections::BTreeSet<_>>()
            .len();
        if affected_count < 2 {
            continue;
        }
        let mut message = format!(
            "优先核对：{affected_count} 个候选档案声明此硬依赖，但在已知候选中未找到提供者。未展开的内嵌归档、不可读档案或未知约束仍需核实，不能认定缺失。"
        );
        for finding in entries {
            use std::fmt::Write as _;
            let file = profiles
                .get(finding.profile_id.as_str())
                .and_then(|profiles| profiles.last())
                .map_or(finding.profile_id.as_str(), |profile| {
                    profile.file_name.as_str()
                });
            let requirement = match finding.requirement.as_ref() {
                Some(VersionRequirement::All(parts) | VersionRequirement::AnyOf(parts))
                    if parts.len() == 1 =>
                {
                    format!("要求：{:?}", parts[0])
                }
                Some(VersionRequirement::All(parts)) => format!("要求全部满足：{parts:?}"),
                Some(VersionRequirement::AnyOf(parts)) => format!("要求任一满足：{parts:?}"),
                Some(VersionRequirement::Unknown(raw)) => format!("未知要求：{raw:?}"),
                Some(VersionRequirement::Any) => "不限版本".into(),
                None => "未记录版本要求".into(),
            };
            write!(
                message,
                "\n• {file}（{}）→ {}；{requirement}",
                finding.mod_id, finding.dependency_id,
            )
            .expect("写入字符串不会失败");
        }
        for index in indices {
            summarized[index] = true;
        }
        combined.push(DependencyPreflightFinding {
            kind: PreflightKind::NeedsReview,
            severity: "warning",
            mod_id: dependency.clone(),
            file_name: String::new(),
            dependency_id: dependency,
            is_platform: false,
            required_version: None,
            actual_version: None,
            message,
        });
    }
    let individual = findings
        .into_iter()
        .zip(summarized)
        .filter_map(|(finding, was_summarized)| (!was_summarized).then_some(finding))
        .collect();
    (combined, individual)
}

pub(super) fn require_preflight_confirmation(
    report: &DependencyPreflightReport,
    supplied_token: Option<&str>,
) -> Result<(), String> {
    if supplied_token.is_some_and(|token| token != report.token)
        || (supplied_token.is_none() && !report.findings.is_empty())
    {
        return Err(
            "请查看最新依赖预检结果；扫描、文件、改判、Minecraft 或加载器选择变化会使旧确认失效。"
                .into(),
        );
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

#[cfg(test)]
mod tests {
    use super::*;
    use triage_core::dependency::{
        BundledMod, DependencyDetail, DependencyRelation, VersionDialect,
    };
    use triage_core::{Loader, ScanSummary};

    fn archive(id: &str, version: &str) -> ModProfile {
        serde_json::from_value(serde_json::json!({
            "id": id, "file_name": format!("{id}.jar"), "file_path": format!("mods/{id}.jar"),
            "file_size": 4, "loader": "fabric", "metadata_origin": "fabric.mod.json",
            "descriptor_read": true, "mod_id": id, "display_name": id, "description": "",
            "version": version, "declared_environment": null, "entrypoints": [],
            "dependency_sides": [], "readable": true, "read_error": null,
            "verdict": {"requirement": "both-sides", "supporting": [], "dissenting": [], "inconclusive": []}
        }))
        .unwrap()
    }

    fn saved_result(profiles: Vec<ModProfile>) -> SavedResult {
        SavedResult {
            run_id: 1,
            summary: ScanSummary::tally(&profiles, 0),
            profiles,
            cancelled: false,
            finished_at: "验收时间".into(),
            directory: "验收实例".into(),
            jar_digests: None,
        }
    }

    #[test]
    fn 生成初检完整读取选中和未选模组且只接受同一内容() {
        let dir = tempfile::tempdir().unwrap();
        let paths = [("选中.jar", b"aaaa"), ("未选.jar", b"bbbb")];
        for (name, bytes) in paths {
            std::fs::write(dir.path().join(name), bytes).unwrap();
        }
        let profiles = [archive("选中", "1"), archive("未选", "1")];
        let expected = crate::scan_files::jar_snapshot(dir.path(), &|| false).unwrap();
        assert_eq!(
            validate_current(dir.path(), &profiles, &expected, &|| false).unwrap(),
            8
        );
        std::fs::write(dir.path().join("未选.jar"), b"cccc").unwrap();
        assert_eq!(
            validate_current(dir.path(), &profiles, &expected, &|| false).unwrap_err(),
            MODS_CHANGED
        );
    }

    #[test]
    fn 依赖预览核对清单与大小但等长修改由权威生成拒绝() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("中文.jar");
        let mut saved = saved_result(vec![archive("中文", "1")]);
        std::fs::write(&file, b"abcd").unwrap();
        assert!(validate_preview(dir.path(), &saved).is_err());
        saved.jar_digests = Some(BTreeMap::from([("其他.jar".into(), "旧摘要".into())]));
        assert!(validate_preview(dir.path(), &saved).is_err());
        let expected = crate::scan_files::jar_snapshot(dir.path(), &|| false).unwrap();
        saved.jar_digests = Some(expected.clone());
        validate_preview(dir.path(), &saved).unwrap();
        assert_eq!(
            validate_current(dir.path(), &saved.profiles, &expected, &|| false).unwrap(),
            4
        );

        // 提示页停留期间，同名同尺寸不表示原件未变；强校验必须拒绝。
        std::fs::write(&file, b"wxyz").unwrap();
        validate_preview(dir.path(), &saved).unwrap();
        assert!(validate_current(dir.path(), &saved.profiles, &expected, &|| false).is_err());
        std::fs::write(&file, "尺寸不同").unwrap();
        assert!(validate_preview(dir.path(), &saved).is_err());
        std::fs::remove_file(&file).unwrap();
        assert!(validate_preview(dir.path(), &saved).is_err());
        std::fs::write(&file, b"abcd").unwrap();
        std::fs::write(dir.path().join("额外.jar"), b"extra").unwrap();
        assert!(validate_preview(dir.path(), &saved).is_err());
    }

    #[test]
    fn 依赖要求按原生组合和原文进行ipc序列化() {
        let versions = [
            (
                Some(VersionRequirement::Any),
                serde_json::json!({"kind": "any"}),
            ),
            (
                Some(VersionRequirement::All(vec![
                    "[21.1.169,)".into(),
                    "<22".into(),
                ])),
                serde_json::json!({"kind": "all", "value": ["[21.1.169,)", "<22"]}),
            ),
            (
                Some(VersionRequirement::AnyOf(vec!["1.x".into(), "2.x".into()])),
                serde_json::json!({"kind": "any-of", "value": ["1.x", "2.x"]}),
            ),
            (
                Some(VersionRequirement::Unknown(" 未知表达式 \"原文\" ".into())),
                serde_json::json!({"kind": "unknown", "value": " 未知表达式 \"原文\" "}),
            ),
            (None, serde_json::Value::Null),
        ];
        for (requirement, expected) in versions {
            let findings = project_preflight_findings(
                &[],
                vec![PreflightFinding {
                    kind: PreflightKind::NeedsReview,
                    profile_id: "测试文件".into(),
                    mod_id: "宿主".into(),
                    dependency_id: "依赖".into(),
                    related_profiles: Vec::new(),
                    requirement,
                    is_platform: false,
                    platform_version: None,
                    unconfirmed_provider_absence: false,
                    message: "原始核对".into(),
                }],
            );
            assert_eq!(
                serde_json::to_value(&findings[0]).unwrap()["required_version"],
                expected
            );
        }
    }

    #[test]
    fn 大候选报告保留告警顺序及版本含义() {
        let mut profiles: Vec<_> = (0..1500)
            .map(|index| archive(&format!("mod_{index}"), "1"))
            .collect();
        profiles[1499].bundled_mods.push(BundledMod {
            mod_id: "内置依赖".into(),
            version: "1.0".into(),
        });
        profiles[0].dependency_details = (0..300)
            .map(|index| DependencyDetail {
                mod_id: if index < 150 {
                    format!("mod_{}", 301 + index)
                } else if index == 299 {
                    "内置依赖".into()
                } else {
                    format!("未安装_{index}")
                },
                relation: DependencyRelation::Required,
                requirement: VersionRequirement::All(vec![">=2".into()]),
                dialect: VersionDialect::Fabric,
                ..DependencyDetail::default()
            })
            .collect();
        let saved = saved_result(profiles);
        let selection = select_profiles(&saved, false, true);
        let overrides = triage_config::OverrideTable::default();
        let report =
            report_for_selection(Path::new("验收实例"), &saved, &overrides, &selection).unwrap();
        assert_eq!(report.checked_mods, 1500);
        assert_eq!(report.findings.len(), 300);
        for (finding, dependency) in report
            .findings
            .iter()
            .zip(&saved.profiles[0].dependency_details)
        {
            assert_eq!(finding.dependency_id, dependency.mod_id);
            assert_eq!(finding.file_name, "mod_0.jar");
        }
        assert_eq!(report.findings[0].actual_version.as_deref(), Some("1"));
        assert_eq!(report.findings[150].actual_version, None);
        assert_eq!(report.findings[299].actual_version.as_deref(), Some("1.0"));
        assert!(require_preflight_confirmation(&report, Some(&report.token)).is_ok());
        assert!(require_preflight_confirmation(&report, None).is_err());
    }

    #[test]
    fn 重复档案标识使用首个所属文件且关联版本仍排序去重() {
        let first = archive("共同标识", "2");
        let mut second = archive("共同标识", "1");
        second.file_name = "第二个.jar".into();
        let third = archive("共同标识", "1");
        let findings = project_preflight_findings(
            &[&first, &second, &third],
            vec![PreflightFinding {
                kind: PreflightKind::DuplicateId,
                profile_id: first.id.clone(),
                mod_id: first.mod_id.clone(),
                dependency_id: first.mod_id.clone(),
                related_profiles: vec![first.id.clone(), first.id.clone()],
                requirement: None,
                is_platform: false,
                platform_version: None,
                unconfirmed_provider_absence: false,
                message: "重复".into(),
            }],
        );
        assert_eq!(findings[0].file_name, first.file_name);
        assert_eq!(findings[0].actual_version.as_deref(), Some("1、2"));
    }

    #[test]
    fn 同依赖多档案优先核对且保留每项原始声明() {
        let finding = |profile: &str, owner: &str, dependency: &str, kind, requirements, review| {
            PreflightFinding {
                kind,
                profile_id: profile.into(),
                mod_id: owner.into(),
                dependency_id: dependency.into(),
                related_profiles: Vec::new(),
                requirement: Some(requirements),
                is_platform: false,
                platform_version: None,
                unconfirmed_provider_absence: review,
                message: "原始核对".into(),
            }
        };
        let (prioritized, separate) = prioritize_unconfirmed_provider_absences(
            &HashMap::new(),
            vec![
                finding(
                    "a.jar",
                    "a",
                    "GuideMe",
                    PreflightKind::NeedsReview,
                    VersionRequirement::Any,
                    true,
                ),
                finding(
                    "b.jar",
                    "b",
                    "guideme",
                    PreflightKind::NeedsReview,
                    VersionRequirement::All(vec!["[1,2)".into()]),
                    true,
                ),
                finding(
                    "b.jar",
                    "bundled",
                    "guideme",
                    PreflightKind::NeedsReview,
                    VersionRequirement::AnyOf(vec!["1.x".into(), "2.x".into()]),
                    true,
                ),
                finding(
                    "c.jar",
                    "c",
                    "single",
                    PreflightKind::NeedsReview,
                    VersionRequirement::Any,
                    true,
                ),
                finding(
                    "c.jar",
                    "embedded",
                    "single",
                    PreflightKind::NeedsReview,
                    VersionRequirement::Any,
                    true,
                ),
                finding(
                    "d.jar",
                    "d",
                    "missing",
                    PreflightKind::MissingRequired,
                    VersionRequirement::Any,
                    false,
                ),
                finding(
                    "e.jar",
                    "e",
                    "guideme",
                    PreflightKind::NeedsReview,
                    VersionRequirement::Any,
                    false,
                ),
            ],
        );
        assert_eq!(prioritized.len(), 1);
        let summary = &prioritized[0];
        assert_eq!(summary.kind, PreflightKind::NeedsReview);
        assert_eq!(summary.severity, "warning");
        assert_eq!(summary.dependency_id, "guideme");
        for content in [
            "2 个候选档案",
            "不能认定缺失",
            "a.jar（a）→ GuideMe；不限版本",
            "b.jar（b）→ guideme；要求：\"[1,2)\"",
            "b.jar（bundled）",
            "1.x",
            "2.x",
        ] {
            assert!(summary.message.contains(content), "缺少：{content}");
        }
        assert_eq!(
            separate
                .iter()
                .map(|f| f.mod_id.as_str())
                .collect::<Vec<_>>(),
            ["c", "embedded", "d", "e"]
        );
        assert_eq!(separate[2].kind, PreflightKind::MissingRequired);
    }

    #[test]
    fn 变更实际平台不能重放旧依赖确认() {
        let saved = SavedResult {
            run_id: 1,
            profiles: Vec::new(),
            summary: ScanSummary::default(),
            cancelled: false,
            finished_at: "验收时间".into(),
            directory: "验收实例".into(),
            jar_digests: Some(BTreeMap::new()),
        };
        let selection = select_profiles(&saved, false, true);
        let overrides = triage_config::OverrideTable::default();
        let selected = PlatformVersions {
            game_version: Some("1.21.1"),
            loader: Some(Loader::NeoForge),
            loader_version: Some("21.1.241"),
        };
        let report = |platform| {
            report_for_selected_platform(
                Path::new("验收实例"),
                &saved,
                &overrides,
                &selection,
                platform,
            )
            .unwrap()
        };
        let first = report(selected);
        assert!(require_preflight_confirmation(&first, Some(&first.token)).is_ok());
        let trimmed = report(PlatformVersions {
            game_version: Some(" 1.21.1 "),
            loader_version: Some(" 21.1.241 "),
            ..selected
        });
        assert_eq!(first.token, trimmed.token);
        for changed in [
            PlatformVersions {
                game_version: Some("1.21.2"),
                ..selected
            },
            PlatformVersions {
                loader: Some(Loader::Fabric),
                ..selected
            },
            PlatformVersions {
                loader_version: Some("21.1.240"),
                ..selected
            },
            PlatformVersions {
                loader_version: None,
                ..selected
            },
        ] {
            let changed = report(changed);
            assert!(changed.findings.is_empty());
            assert!(require_preflight_confirmation(&changed, Some(&first.token)).is_err());
            assert!(require_preflight_confirmation(&changed, None).is_ok());
        }
    }
}
