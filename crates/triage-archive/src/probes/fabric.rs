//! Fabric 格式：`fabric.mod.json`。
//!
//! 结构最规整的一种，所有字段都在根对象上。

use triage_core::Loader;

use crate::{Probe, RawMetadata, sanitize};

pub struct FabricProbe;

impl Probe for FabricProbe {
    fn name(&self) -> &'static str {
        "fabric"
    }

    fn entry_path(&self) -> &'static str {
        "fabric.mod.json"
    }

    fn parse(&self, raw: &str) -> Option<RawMetadata> {
        let json = sanitize::parse_lenient(raw)?;
        Some(from_value(&json))
    }
}

/// 从已解析的 JSON 里取值。独立出来便于单测不经过 zip。
pub fn from_value(json: &serde_json::Value) -> RawMetadata {
    let mut meta = RawMetadata {
        loader: Loader::Fabric,
        ..Default::default()
    };

    meta.mod_id = str_field(json, "id");
    meta.display_name = first_non_empty(&[str_field(json, "name"), str_field(json, "id")]);
    meta.description = str_field(json, "description");
    meta.version = str_field(json, "version");
    meta.environment = non_empty(str_field(json, "environment"));

    // `provides`：本模组对外声明的别名。
    // Fabric API 声明 `id: fabric-api` + `provides: ["fabric"]`，
    // 而别的模组写 `depends: {"fabric": "*"}`。只比 ID 会把 Fabric API
    // 剔出服务端——包能装、起不来。这是依赖救援必须看 provides 的原因。
    meta.provides = str_array(json, "provides");

    use triage_core::dependency::{DependencyDetail, DependencyRelation, VersionDialect};
    // 冲突只进入详情，不能被旧的正向依赖救援当成需要保留的依赖。
    for (key, relation) in [
        ("depends", DependencyRelation::Required),
        ("recommends", DependencyRelation::Recommended),
        ("suggests", DependencyRelation::Suggested),
        ("breaks", DependencyRelation::Breaks),
        ("conflicts", DependencyRelation::Conflicts),
    ] {
        if let Some(map) = json.get(key).and_then(|v| v.as_object()) {
            for (id, raw_requirement) in map {
                let id = id.trim();
                if id.is_empty() {
                    continue;
                }
                let requirement = version_requirement(raw_requirement);
                meta.dependency_details.push(DependencyDetail {
                    mod_id: id.to_string(),
                    owner_mod_id: Some(meta.mod_id.clone()),
                    relation,
                    requirement,
                    dialect: VersionDialect::Fabric,
                    side: None,
                });
            }
        }
    }

    // 入口点是个嵌套结构：{ "main": [...], "client": [...], "server": [...] }
    if let Some(entrypoints) = json.get("entrypoints").and_then(|v| v.as_object()) {
        for key in entrypoints.keys() {
            meta.entrypoints.push(key.clone());
        }
    }

    meta
}

/// Fabric 数组表示或；异常结构保留原文，不当作任意版本。
pub(crate) fn version_requirement(
    raw: &serde_json::Value,
) -> triage_core::dependency::VersionRequirement {
    use triage_core::dependency::VersionRequirement;
    if let Some(text) = raw.as_str() {
        return if text.trim() == "*" {
            VersionRequirement::Any
        } else {
            VersionRequirement::All(vec![text.to_string()])
        };
    }
    if let Some(parts) = raw.as_array() {
        let strings: Option<Vec<_>> = parts
            .iter()
            .map(|v| v.as_str().map(str::to_string))
            .collect();
        if let Some(strings) = strings.filter(|s| !s.is_empty()) {
            return VersionRequirement::AnyOf(strings);
        }
    }
    VersionRequirement::Unknown(raw.to_string())
}

pub(crate) fn str_field(json: &serde_json::Value, key: &str) -> String {
    json.get(key)
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .trim()
        .to_string()
}

/// 取一个字符串数组字段。非字符串项被跳过，缺失返回空数组。
pub(crate) fn str_array(json: &serde_json::Value, key: &str) -> Vec<String> {
    json.get(key)
        .and_then(|v| v.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn non_empty(value: String) -> Option<String> {
    if value.is_empty() { None } else { Some(value) }
}

/// 返回第一个非空的值，用于「主字段缺失时按备选顺序取」。
pub(crate) fn first_non_empty(values: &[String]) -> String {
    values
        .iter()
        .find(|v| !v.trim().is_empty())
        .cloned()
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 版本数组和冲突保留且冲突不进入救援() {
        use triage_core::dependency::{DependencyRelation, VersionRequirement};
        let meta = FabricProbe.parse(r#"{"id":"host","depends":{"lib":[">=1 <2",">=3"]},"recommends":{"soft":"*"},"breaks":{"bad":"1.x"}}"#).unwrap();
        assert_eq!(meta.dependency_details.len(), 3);
        let lib = meta
            .dependency_details
            .iter()
            .find(|d| d.mod_id == "lib")
            .unwrap();
        assert_eq!(
            lib.requirement,
            VersionRequirement::AnyOf(vec![">=1 <2".into(), ">=3".into()])
        );
        assert_eq!(lib.relation, DependencyRelation::Required);
        assert_eq!(
            triage_core::dependency::rescue_dependency_ids(&meta.dependency_details)
                .collect::<Vec<_>>(),
            ["lib", "soft"]
        );
        assert!(
            meta.dependency_details
                .iter()
                .any(|d| d.relation == DependencyRelation::Breaks)
        );
    }

    #[test]
    fn 解析基础字段() {
        let raw = r#"{
            "id": "jei",
            "name": "Just Enough Items",
            "description": "查看合成配方",
            "version": "15.2.0.27",
            "environment": "client",
            "entrypoints": { "client": ["mezz.jei.fabric.JEI"] }
        }"#;
        let m = FabricProbe.parse(raw).unwrap();
        assert_eq!(m.loader, Loader::Fabric);
        assert_eq!(m.mod_id, "jei");
        assert_eq!(m.display_name, "Just Enough Items");
        assert_eq!(m.environment.as_deref(), Some("client"));
        assert_eq!(m.entrypoints, vec!["client"]);
    }

    #[test]
    fn 名称缺失时退回_id() {
        let raw = r#"{"id": "sodium"}"#;
        let m = FabricProbe.parse(raw).unwrap();
        assert_eq!(m.display_name, "sodium");
    }

    #[test]
    fn 非标准_client_side_only_不作为正式标记() {
        let raw = r#"{"id": "x", "clientSideOnly": true}"#;
        let m = FabricProbe.parse(raw).unwrap();
        assert!(!m.flags.contains(&"clientSideOnly".to_string()));
    }

    #[test]
    fn 非法_json_经清洗后可解析() {
        let raw = r#"{"id":"x","description":"路径 C:\mods 下"}"#;
        let m = FabricProbe.parse(raw).unwrap();
        assert_eq!(m.mod_id, "x");
    }

    #[test]
    fn 完全无效返回_none() {
        assert!(FabricProbe.parse("not json at all").is_none());
    }

    #[test]
    fn 多入口点全部收集() {
        let raw = r#"{"id":"x","entrypoints":{"main":["a"],"client":["b"],"server":["c"]}}"#;
        let m = FabricProbe.parse(raw).unwrap();
        let mut eps = m.entrypoints.clone();
        eps.sort();
        assert_eq!(eps, vec!["client", "main", "server"]);
    }
}
