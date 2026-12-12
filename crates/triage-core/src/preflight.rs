//! 候选服务端输出的纯预检；只报告事实或待核对项，不改判、不删文件、不阻止生成。

#[cfg(test)]
mod tests;
mod version;

use crate::dependency::{
    DependencyDetail, DependencyRelation, VersionRequirement, archive_providers, identity_key,
    is_platform_id,
};
use crate::{Loader, ModProfile};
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
    /// 是否核对 Minecraft、Java 或加载器提供的平台依赖。
    #[serde(default)]
    pub is_platform: bool,
    /// 仅为同一平台提供者的已选版本；不会用其他加载器版本代替。
    #[serde(default)]
    pub platform_version: Option<String>,
    /// 已知候选中无提供者，但信息不完整或约束未知，尚不能断言缺失。
    #[serde(default)]
    pub unconfirmed_provider_absence: bool,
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

/// 本次生成将使用的平台值；自动选择但尚未解析的版本保留为空。
#[derive(Debug, Clone, Copy, Default, Serialize)]
pub struct PlatformVersions<'a> {
    /// 将要安装的 Minecraft 版本。
    pub game_version: Option<&'a str>,
    /// 将要安装的加载器，不从候选模组档案推断。
    pub loader: Option<Loader>,
    /// 明确选择的加载器版本；不填表示仍需安装器解析。
    pub loader_version: Option<&'a str>,
}

impl<'a> PlatformVersions<'a> {
    fn version_for(self, id: &str) -> Result<&'a str, &'static str> {
        let wanted_loader = match id {
            "minecraft" => return selected_version(self.game_version, "未明确选择 Minecraft 版本"),
            "java" => return Err("预检没有已核验的 Java 平台版本"),
            "forge" => Loader::Forge,
            "neoforge" => Loader::NeoForge,
            "fabricloader" | "fabric-loader" => Loader::Fabric,
            "quilt_loader" => Loader::Quilt,
            _ => return Err("无法识别平台提供者"),
        };
        match self.loader {
            None | Some(Loader::Unknown) => Err("未明确选择加载器"),
            Some(actual) if actual != wanted_loader => Err("依赖声明指向不同的加载器"),
            Some(_) => selected_version(self.loader_version, "加载器版本尚未明确选择"),
        }
    }
}

fn selected_version<'a>(
    value: Option<&'a str>,
    missing: &'static str,
) -> Result<&'a str, &'static str> {
    value
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .ok_or(missing)
}

/// 只检查传入的实际候选输出，不读取原目录，也不按分类自行筛除。
///
/// 平台版本未传入、嵌套 JAR 未展开、未知语法和未知别名版本均只报告待核对。
#[must_use]
pub fn preflight(profiles: &[ModProfile]) -> PreflightReport {
    preflight_with_platform(profiles, PlatformVersions::default())
}

/// 基于明确选择的平台版本核对可解释约束，无法证明的项目仍保留。
#[must_use]
pub fn preflight_with_platform(
    profiles: &[ModProfile],
    platform: PlatformVersions<'_>,
) -> PreflightReport {
    preflight_for_profiles(profiles.iter(), platform)
}

/// 以借用的档案检查实际候选，调用方无需复制档案或重排候选。
#[must_use]
pub fn preflight_for_profiles<'a>(
    profiles: impl Iterator<Item = &'a ModProfile> + Clone,
    platform: PlatformVersions<'_>,
) -> PreflightReport {
    let mut providers: BTreeMap<String, Vec<Provider<'_>>> = BTreeMap::new();
    let mut actual_ids: BTreeMap<String, Vec<&ModProfile>> = BTreeMap::new();
    for profile in profiles.clone() {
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
                is_platform: false,
                platform_version: None,
                unconfirmed_provider_absence: false,
                message: format!(
                    "多个候选文件声明了相同模组 ID「{id}」，请核对重复版本；程序不会自动删除。"
                ),
            });
        }
    }
    let incomplete = profiles
        .clone()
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
                is_platform: false,
                platform_version: None,
                unconfirmed_provider_absence: false,
                message: "扫描结果没有依赖版本详情，请重新扫描后核对依赖；旧依赖救援仍然保留。"
                    .into(),
            });
        }
        for dep in &profile.dependency_details {
            inspect_dependency(profile, dep, &providers, incomplete, platform, &mut report);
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
        is_platform: is_platform_id(&dep.mod_id),
        platform_version: None,
        unconfirmed_provider_absence: false,
        message,
    }
}

fn inspect_dependency(
    profile: &ModProfile,
    dep: &DependencyDetail,
    providers: &BTreeMap<String, Vec<Provider<'_>>>,
    incomplete: bool,
    platform: PlatformVersions<'_>,
    report: &mut PreflightReport,
) {
    // 目标模组 ID 无法识别的复合声明（例如 Quilt 的条件依赖）：不能凭空造一个
    // ID 参与匹配，也不能静默丢掉——原文已保存在 `requirement` 里，这里只报
    // 「需要人工核对」，界面上不带伪造的依赖 ID。
    if dep.mod_id.trim().is_empty() {
        let source = if dep.dialect == crate::dependency::VersionDialect::Quilt {
            "Quilt 复合依赖"
        } else {
            "依赖声明"
        };
        report.findings.push(finding(
            profile,
            dep,
            PreflightKind::NeedsReview,
            &[],
            format!("这条{source}没有可识别的目标模组 ID，需要人工核对原始声明。"),
        ));
        return;
    }
    if !dep.applies_to_server()
        || matches!(
            dep.relation,
            DependencyRelation::Recommended | DependencyRelation::Suggested
        )
    {
        return;
    }
    let key = identity_key(&dep.mod_id);
    let is_platform = is_platform_id(&key);
    // 平台提供者由选定的游戏和加载器决定，不采信同名归档或别名。
    let supplied = if is_platform {
        &[][..]
    } else {
        providers.get(&key).map_or(&[][..], Vec::as_slice)
    };
    let known_side = dep.side.as_deref().map(str::trim).is_none_or(|s| {
        s.eq_ignore_ascii_case("server") || s.eq_ignore_ascii_case("both") || s == "*"
    });
    let reason = if !known_side {
        Some("依赖侧别无法识别")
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
    if is_platform {
        if let Some(result) = inspect_platform(profile, dep, platform.version_for(&key), negative) {
            report.findings.push(result);
        }
        return;
    }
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
            let mut result = finding(profile, dep, kind, supplied, message);
            result.unconfirmed_provider_absence =
                uncertain && dep.relation == DependencyRelation::Required;
            report.findings.push(result);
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

fn inspect_platform(
    profile: &ModProfile,
    dep: &DependencyDetail,
    platform_version: Result<&str, &str>,
    negative: bool,
) -> Option<PreflightFinding> {
    let id = &dep.mod_id;
    let version = match platform_version {
        Ok(version) => version,
        Err(reason) => {
            return Some(finding(
                profile,
                dep,
                PreflightKind::NeedsReview,
                &[],
                format!("「{id}」需要核对：{reason}。"),
            ));
        }
    };
    let (kind, message) = match (
        check_version(&dep.requirement, dep.dialect, version),
        negative,
    ) {
        (VersionMatch::Satisfied, false) | (VersionMatch::Unsatisfied, true) => return None,
        (VersionMatch::Satisfied, true) => (
            PreflightKind::DeclaredConflict,
            format!("本次选择的「{id}」版本命中冲突声明。"),
        ),
        (VersionMatch::Unsatisfied, false) => (
            PreflightKind::VersionMismatch,
            format!("本次选择的「{id}」版本不满足硬依赖要求。"),
        ),
        (VersionMatch::Unknown, _) => (
            PreflightKind::NeedsReview,
            format!("无法确定本次选择的「{id}」版本是否符合声明，请核对原始约束。"),
        ),
    };
    let mut result = finding(profile, dep, kind, &[], message);
    result.platform_version = Some(version.to_owned());
    Some(result)
}
