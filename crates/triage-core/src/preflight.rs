//! 候选服务端输出的纯预检；只报告事实或待核对项，不改判、不删文件、不阻止生成。

#[cfg(test)]
mod tests;
mod version;

use crate::ModProfile;
use crate::dependency::{
    DependencyDetail, DependencyRelation, VersionRequirement, archive_providers, identity_key,
    is_platform_id,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
pub use version::{VersionMatch, check_version};

/// 一项预检发现。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PreflightKind {
    /// 找不到明确的硬依赖提供者。
    MissingRequired,
    /// 所有已知提供者版本都明确不满足。
    VersionMismatch,
    /// 不同文件提供相同真实模组 ID。
    DuplicateId,
    /// 明确的冲突关系命中。
    DeclaredConflict,
    /// 存在信息缺口，仅请用户核对。
    NeedsReview,
}

/// 预检发现及可追溯依据。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreflightFinding {
    /// 发现类型，不代表自动阻断。
    pub kind: PreflightKind,
    /// 声明方的档案 ID，重复 ID 时为其中第一个档案。
    pub profile_id: String,
    /// 声明方的模组 ID。
    pub mod_id: String,
    /// 涉及的依赖或重复 ID。
    pub dependency_id: String,
    /// 关联候选档案 ID。
    pub related_profiles: Vec<String>,
    /// 原始要求；重复 ID 时不存在。
    pub requirement: Option<VersionRequirement>,
    /// 给用户的中文说明。
    pub message: String,
}

/// 纯预检报告。所有项目均由调用方决定如何展示或确认。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreflightReport {
    /// 保持确定顺序的发现列表。
    pub findings: Vec<PreflightFinding>,
}

struct Provider<'a> {
    profile: &'a ModProfile,
    version: Option<&'a str>,
    alias: bool,
}

/// 只检查传入的实际候选输出，不读取原目录，也不按分类自行筛除。
///
/// 平台版本未传入、嵌套 JAR 未展开、未知语法和未知别名版本均只报告待核对。
#[must_use]
pub fn preflight(profiles: &[ModProfile]) -> PreflightReport {
    let mut providers: BTreeMap<String, Vec<Provider<'_>>> = BTreeMap::new();
    let mut actual_ids: BTreeMap<String, Vec<&ModProfile>> = BTreeMap::new();
    for profile in profiles {
        for (id, version) in archive_providers(profile) {
            let key = identity_key(id);
            if version.is_some() {
                actual_ids.entry(key.clone()).or_default().push(profile);
            }
            providers.entry(key).or_default().push(Provider {
                profile,
                version,
                alias: version.is_none(),
            });
        }
    }
    let mut report = PreflightReport::default();
    for (id, supplied) in actual_ids {
        if supplied.len() > 1
            && let Some(first) = supplied.first()
        {
            report.findings.push(PreflightFinding {
                kind: PreflightKind::DuplicateId,
                profile_id: first.id.clone(),
                mod_id: first.mod_id.clone(),
                dependency_id: id.clone(),
                related_profiles: supplied.iter().map(|p| p.id.clone()).collect(),
                requirement: None,
                message: format!(
                    "多个候选文件声明了相同模组 ID「{id}」，请核对重复版本；程序不会自动删除。"
                ),
            });
        }
    }
    let incomplete = profiles
        .iter()
        .any(|p| p.nested_jars > 0 || !p.readable || !p.descriptor_read);
    for profile in profiles {
        if profile.dependency_details.is_empty() && !profile.depends_on.is_empty() {
            report.findings.push(PreflightFinding {
                kind: PreflightKind::NeedsReview,
                profile_id: profile.id.clone(),
                mod_id: profile.mod_id.clone(),
                dependency_id: String::new(),
                related_profiles: vec![],
                requirement: None,
                message: "扫描结果没有依赖版本详情，请重新扫描后核对依赖；旧依赖救援仍然保留。"
                    .into(),
            });
        }
        for dep in &profile.dependency_details {
            inspect_dependency(profile, dep, &providers, incomplete, &mut report);
        }
    }
    report
}

fn finding(
    profile: &ModProfile,
    dep: &DependencyDetail,
    kind: PreflightKind,
    related: &[Provider<'_>],
    message: String,
) -> PreflightFinding {
    PreflightFinding {
        kind,
        profile_id: profile.id.clone(),
        mod_id: dep
            .owner_mod_id
            .clone()
            .unwrap_or_else(|| profile.mod_id.clone()),
        dependency_id: dep.mod_id.clone(),
        related_profiles: related
            .iter()
            .map(|p| p.profile.id.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect(),
        requirement: Some(dep.requirement.clone()),
        message,
    }
}

fn inspect_dependency(
    profile: &ModProfile,
    dep: &DependencyDetail,
    providers: &BTreeMap<String, Vec<Provider<'_>>>,
    incomplete: bool,
    report: &mut PreflightReport,
) {
    if !dep.applies_to_server()
        || matches!(
            dep.relation,
            DependencyRelation::Recommended | DependencyRelation::Suggested
        )
    {
        return;
    }
    let supplied = providers
        .get(&identity_key(&dep.mod_id))
        .map_or(&[][..], Vec::as_slice);
    let known_side = dep.side.as_deref().map(str::trim).is_none_or(|s| {
        s.eq_ignore_ascii_case("server") || s.eq_ignore_ascii_case("both") || s == "*"
    });
    let platform = is_platform_id(&dep.mod_id);
    let reason = if !known_side {
        Some("依赖侧别无法识别")
    } else if platform {
        Some("平台版本不在候选模组列表中")
    } else if dep.relation == DependencyRelation::Unknown {
        Some("依赖关系无法识别")
    } else {
        None
    };
    if let Some(reason) = reason {
        report.findings.push(finding(
            profile,
            dep,
            PreflightKind::NeedsReview,
            supplied,
            format!("「{}」需要核对：{reason}。", dep.mod_id),
        ));
        return;
    }
    let negative = matches!(
        dep.relation,
        DependencyRelation::Breaks | DependencyRelation::Conflicts
    );
    if supplied.is_empty() {
        if !negative {
            let uncertain = incomplete
                || check_version(&dep.requirement, dep.dialect, "0") == VersionMatch::Unknown;
            let kind = if uncertain {
                PreflightKind::NeedsReview
            } else {
                PreflightKind::MissingRequired
            };
            let message = if uncertain {
                format!(
                    "未在已知顶层模组中找到硬依赖「{}」；候选信息不完整或原生约束尚不能解释，请核对。",
                    dep.mod_id
                )
            } else {
                format!("候选输出未找到硬依赖「{}」，请核对后继续。", dep.mod_id)
            };
            report
                .findings
                .push(finding(profile, dep, kind, supplied, message));
        }
        return;
    }
    let matches: Vec<_> = supplied
        .iter()
        .map(|p| {
            if p.alias && !matches!(dep.requirement, VersionRequirement::Any) {
                VersionMatch::Unknown
            } else {
                check_version(&dep.requirement, dep.dialect, p.version.unwrap_or(""))
            }
        })
        .collect();
    if negative {
        if matches.contains(&VersionMatch::Satisfied) {
            report.findings.push(finding(
                profile,
                dep,
                PreflightKind::DeclaredConflict,
                supplied,
                format!(
                    "候选输出命中对「{}」的冲突声明，请核对；程序不会自动删除。",
                    dep.mod_id
                ),
            ));
        } else if matches.contains(&VersionMatch::Unknown) {
            report.findings.push(finding(
                profile,
                dep,
                PreflightKind::NeedsReview,
                supplied,
                format!("无法确定「{}」的冲突版本要求是否命中。", dep.mod_id),
            ));
        }
    } else if !matches.contains(&VersionMatch::Satisfied) {
        let uncertain = incomplete || matches.contains(&VersionMatch::Unknown);
        let kind = if uncertain {
            PreflightKind::NeedsReview
        } else {
            PreflightKind::VersionMismatch
        };
        report.findings.push(finding(
            profile,
            dep,
            kind,
            supplied,
            if uncertain {
                format!(
                    "「{}」的版本要求、别名版本或嵌套提供者仍需核对。",
                    dep.mod_id
                )
            } else {
                format!(
                    "「{}」的已知版本均不满足声明的硬依赖要求，请核对。",
                    dep.mod_id
                )
            },
        ));
    }
}
