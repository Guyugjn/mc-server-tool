//! 依赖的原始关系与版本要求；不把不同加载器的版本语法混为一谈。

use crate::ModProfile;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// 模组身份的比较键，保留原文供界面展示。
pub(crate) fn identity_key(id: &str) -> String {
    id.trim().to_lowercase()
}

/// 加载器和游戏提供的平台身份，不用归档满足。
#[must_use]
pub fn is_platform_id(id: &str) -> bool {
    matches!(
        identity_key(id).as_str(),
        "minecraft"
            | "java"
            | "forge"
            | "neoforge"
            | "fabricloader"
            | "quilt_loader"
            | "fabric-loader"
    )
}

/// 同一归档的真实身份和别名；别名不带宿主版本。
#[must_use]
pub fn archive_providers(profile: &ModProfile) -> Vec<(&str, Option<&str>)> {
    if !profile.readable || !profile.descriptor_read {
        return Vec::new();
    }
    let mut seen = BTreeSet::new();
    std::iter::once((profile.mod_id.as_str(), Some(profile.version.as_str())))
        .chain(
            profile
                .bundled_mods
                .iter()
                .map(|m| (m.mod_id.as_str(), Some(m.version.as_str()))),
        )
        .chain(profile.provides.iter().map(|alias| (alias.as_str(), None)))
        .filter(|(id, _)| !id.trim().is_empty() && seen.insert(identity_key(id)))
        .collect()
}

/// 投影服务端可能需要的正向依赖；保留软依赖的保守救援策略。
pub fn rescue_dependency_ids(details: &[DependencyDetail]) -> impl Iterator<Item = &str> {
    details
        .iter()
        .filter(|dep| dep.applies_to_server() && !is_platform_id(&dep.mod_id) && dep.is_positive())
        .map(|dep| dep.mod_id.as_str())
}

/// 旧档案没有逐依赖侧别，只能保守沿用有效模组 ID。
pub fn profile_rescue_dependencies(profile: &ModProfile) -> impl Iterator<Item = &str> {
    let old = profile.dependency_details.is_empty();
    profile
        .depends_on
        .iter()
        .filter(move |id| old && !id.trim().is_empty() && !is_platform_id(id))
        .map(String::as_str)
        .chain(rescue_dependency_ids(&profile.dependency_details))
}

/// 依赖关系；冲突声明不能进入正向依赖救援。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DependencyRelation {
    /// 必需依赖。
    Required,
    /// 推荐依赖。
    Recommended,
    /// 建议依赖。
    Suggested,
    /// 明确不兼容。
    Breaks,
    /// 潜在冲突。
    Conflicts,
    /// 未知或旧数据中未声明关系。
    #[default]
    Unknown,
}

/// 元数据采用的版本要求语法。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VersionDialect {
    /// Fabric 版本谓词。
    Fabric,
    /// Forge 与 NeoForge 的 Maven 范围。
    Maven,
    /// Quilt 原生约束；未实现的结构保留待核对。
    Quilt,
    /// 无法识别。
    #[default]
    Unknown,
}

/// 原始要求的组合方式；表达式内容始终保留加载器原文。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "kebab-case")]
pub enum VersionRequirement {
    /// 未限制版本。
    #[default]
    Any,
    /// 所有表达式都必须成立。
    All(Vec<String>),
    /// 任意表达式成立即可；例如 Fabric JSON 字符串数组。
    AnyOf(Vec<String>),
    /// 无法理解的原始结构，不能据此报告确定的版本错误。
    Unknown(String),
}

/// 完整依赖声明，独立于旧的依赖 ID 列表。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DependencyDetail {
    /// 目标模组 ID。
    pub mod_id: String,
    /// 声明者；同一个 JAR 内有多个模组时用于定位。
    #[serde(default)]
    pub owner_mod_id: Option<String>,
    /// 关系类型。
    #[serde(default)]
    pub relation: DependencyRelation,
    /// 原始版本要求。
    #[serde(default)]
    pub requirement: VersionRequirement,
    /// 原生语法。
    #[serde(default)]
    pub dialect: VersionDialect,
    /// 依赖生效的侧别，不表示声明者的侧别。
    #[serde(default)]
    pub side: Option<String>,
}

impl DependencyDetail {
    /// 复杂 Quilt 表达式和负向声明不作为单项正向关系。
    #[must_use]
    pub fn is_positive(&self) -> bool {
        match self.relation {
            DependencyRelation::Required
            | DependencyRelation::Recommended
            | DependencyRelation::Suggested => true,
            DependencyRelation::Unknown => self.dialect != VersionDialect::Quilt,
            DependencyRelation::Breaks | DependencyRelation::Conflicts => false,
        }
    }

    /// 未知侧别仍需核对，只有明确声明客户端时才排除。
    #[must_use]
    pub fn applies_to_server(&self) -> bool {
        !self.mod_id.trim().is_empty()
            && !self
                .side
                .as_deref()
                .is_some_and(|side| side.trim().eq_ignore_ascii_case("client"))
    }
}

/// 同一归档内明确声明的其他模组；不是具有未知版本的别名。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundledMod {
    /// 模组 ID。
    pub mod_id: String,
    /// 该条目自己的版本。
    pub version: String,
}
