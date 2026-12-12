//! Quilt 格式：`quilt.mod.json`。
//!
//! 加载器字段嵌在 `quilt_loader` 下；环境声明位于顶层
//! `minecraft.environment`。

use triage_core::Loader;

use super::json_fields::{first_non_empty, non_empty, str_array, str_field};
use crate::{Probe, RawMetadata, sanitize};

pub struct QuiltProbe;

impl Probe for QuiltProbe {
    fn name(&self) -> &'static str {
        "quilt"
    }

    fn entry_path(&self) -> &'static str {
        "quilt.mod.json"
    }

    fn parse(&self, raw: &str) -> Option<RawMetadata> {
        let json = sanitize::parse_lenient(raw)?;
        Some(from_value(&json))
    }
}

pub fn from_value(json: &serde_json::Value) -> RawMetadata {
    let mut meta = RawMetadata {
        loader: Loader::Quilt,
        ..Default::default()
    };

    let loader_node = json.get("quilt_loader");

    let id = loader_node.map(|n| str_field(n, "id")).unwrap_or_default();
    // clone_from 复用已有 String 的堆分配，而不是 clone() 新建一个再丢掉旧的。
    // 这里 id 后面还要用（下面 first_non_empty 的兜底），所以只能复制不能移动。
    meta.mod_id.clone_from(&id);

    meta.version = loader_node
        .map(|n| str_field(n, "version"))
        .unwrap_or_default();
    if let Some(metadata) = loader_node.and_then(|n| n.get("metadata")) {
        meta.display_name = first_non_empty(&[str_field(metadata, "name"), id.clone()]);
        meta.description = str_field(metadata, "description");
        if meta.version.is_empty() {
            meta.version = str_field(metadata, "version");
        }
    } else {
        meta.display_name = id;
    }

    // 正式环境声明位于顶层，加载器内的同名自定义字段不参与判定。
    if let Some(env) = json
        .get("minecraft")
        .and_then(|m| m.get("environment"))
        .and_then(|e| e.as_str())
    {
        meta.environment = non_empty(env.trim().to_string());
    }

    // 入口点同样是 { "main": [...], "client": [...] } 的形态
    if let Some(entrypoints) = loader_node
        .and_then(|n| n.get("entrypoints"))
        .and_then(|v| v.as_object())
    {
        for key in entrypoints.keys() {
            meta.entrypoints.push(key.clone());
        }
    }

    // provides：Quilt 允许一个模组对外提供别名
    if let Some(node) = loader_node {
        meta.provides = str_array(node, "provides");
    }

    // `depends` 允许声明可选或有条件的依赖。
    if let Some(depends) = loader_node
        .and_then(|n| n.get("depends"))
        .and_then(|v| v.as_array())
    {
        for entry in depends {
            let Some(dep_id) = entry.get("id").and_then(|v| v.as_str()) else {
                // 目标模组 ID 无法识别：不占用 `mod_id`（它的契约是「目标模组 ID」），
                // 原文留在 `requirement` 里，由预检作为「需要核对的原始声明」呈现。
                meta.dependency_details
                    .push(triage_core::dependency::DependencyDetail {
                        mod_id: String::new(),
                        owner_mod_id: Some(meta.mod_id.clone()),
                        relation: triage_core::dependency::DependencyRelation::Unknown,
                        requirement: triage_core::dependency::VersionRequirement::Unknown(
                            entry.to_string(),
                        ),
                        dialect: triage_core::dependency::VersionDialect::Quilt,
                        side: None,
                    });
                continue;
            };
            let dep_id = dep_id.trim();
            if dep_id.is_empty() {
                continue;
            }
            use triage_core::dependency::{
                DependencyDetail, DependencyRelation, VersionDialect, VersionRequirement,
            };
            let (relation, requirement) = if entry.get("unless").is_some() {
                (
                    DependencyRelation::Unknown,
                    VersionRequirement::Unknown(entry.to_string()),
                )
            } else {
                let relation =
                    if entry.get("optional").and_then(serde_json::Value::as_bool) == Some(true) {
                        DependencyRelation::Suggested
                    } else {
                        DependencyRelation::Required
                    };
                let requirement = entry
                    .get("versions")
                    .map_or(VersionRequirement::Any, |value| {
                        VersionRequirement::Unknown(value.to_string())
                    });
                (relation, requirement)
            };
            meta.dependency_details.push(DependencyDetail {
                mod_id: dep_id.to_string(),
                owner_mod_id: Some(meta.mod_id.clone()),
                relation,
                requirement,
                dialect: VersionDialect::Quilt,
                side: None,
            });
        }
    }

    // 冲突声明保留原文，不进入正向依赖救援。
    if let Some(breaks) = loader_node
        .and_then(|n| n.get("breaks"))
        .and_then(serde_json::Value::as_array)
    {
        for entry in breaks {
            if let Some(id) = entry.get("id").and_then(serde_json::Value::as_str) {
                meta.dependency_details
                    .push(triage_core::dependency::DependencyDetail {
                        mod_id: id.to_string(),
                        owner_mod_id: Some(meta.mod_id.clone()),
                        relation: triage_core::dependency::DependencyRelation::Breaks,
                        requirement: triage_core::dependency::VersionRequirement::Unknown(
                            entry.to_string(),
                        ),
                        dialect: triage_core::dependency::VersionDialect::Quilt,
                        side: None,
                    });
            }
        }
    }
    meta
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quilt原始结构只保留不冒充fabric要求() {
        use triage_core::dependency::{VersionDialect, VersionRequirement};
        let raw = r#"{"quilt_loader":{"id":"host","depends":[{"id":"lib","versions":{"any":[">=2","1.x"]}},[{"id":"choice"}]],"breaks":[{"id":"bad","versions":"*"}]}}"#;
        let meta = QuiltProbe.parse(raw).unwrap();
        assert_eq!(meta.dependency_details.len(), 3);
        assert_eq!(meta.dependency_details[0].dialect, VersionDialect::Quilt);
        assert!(matches!(
            meta.dependency_details[0].requirement,
            VersionRequirement::Unknown(_)
        ));
        assert_eq!(
            triage_core::dependency::rescue_dependency_ids(&meta.dependency_details)
                .collect::<Vec<_>>(),
            ["lib"]
        );
    }

    #[test]
    fn 条件依赖保留完整表达式且不假装确定关系() {
        use triage_core::dependency::{DependencyRelation, VersionDialect, VersionRequirement};

        for unless in [
            serde_json::json!("fallback"),
            serde_json::json!({"id":"fallback","versions":">=2"}),
            serde_json::json!(["fallback", {"id":"alternative","versions":"2.x"}]),
            serde_json::Value::Null,
        ] {
            let dependency = serde_json::json!({"id":"primary","versions":">=1","unless":unless});
            let raw = serde_json::json!({"quilt_loader":{"id":"host","depends":[dependency]}});
            let meta = QuiltProbe
                .parse(&raw.to_string())
                .expect("读取 Quilt 描述符");
            let [detail] = meta.dependency_details.as_slice() else {
                panic!("必须保留一条完整的条件依赖");
            };
            assert_eq!(detail.mod_id, "primary");
            assert_eq!(detail.owner_mod_id.as_deref(), Some("host"));
            assert_eq!(detail.relation, DependencyRelation::Unknown);
            assert_eq!(detail.dialect, VersionDialect::Quilt);
            assert_eq!(
                detail.requirement,
                VersionRequirement::Unknown(dependency.to_string())
            );
        }
    }

    #[test]
    fn 解析_quilt_loader_结构() {
        let raw = r#"{
            "schema_version": 1,
            "quilt_loader": {
                "group": "org.example",
                "id": "example_mod",
                "version": "1.0.0",
                "metadata": {
                    "name": "Example Mod",
                    "description": "一个示例"
                },
                "entrypoints": { "client": ["com.example.Client"] }
            },
            "minecraft": { "environment": "client" }
        }"#;
        let m = QuiltProbe.parse(raw).unwrap();
        assert_eq!(m.loader, Loader::Quilt);
        assert_eq!(m.mod_id, "example_mod");
        assert_eq!(m.display_name, "Example Mod");
        assert_eq!(m.version, "1.0.0");
        assert_eq!(m.environment.as_deref(), Some("client"));
        assert_eq!(m.entrypoints, vec!["client"]);
    }

    #[test]
    fn 缺_metadata_时退回_id() {
        let raw = r#"{"quilt_loader":{"id":"bare"}}"#;
        let m = QuiltProbe.parse(raw).unwrap();
        assert_eq!(m.display_name, "bare");
    }

    #[test]
    fn 没有环境声明时为_none() {
        let raw = r#"{"quilt_loader":{"id":"x"}}"#;
        let m = QuiltProbe.parse(raw).unwrap();
        assert!(m.environment.is_none());
    }

    #[test]
    fn 顶层正式环境保留原值且忽略错误嵌套声明() {
        for (raw, expected) in [
            (
                r#"{"quilt_loader":{"id":"测试","minecraft":{"environment":"client"}}}"#,
                None,
            ),
            (
                r#"{"quilt_loader":{"id":"测试"},"minecraft":{"environment":"dedicated_server"}}"#,
                Some("dedicated_server"),
            ),
            (
                r#"{"quilt_loader":{"id":"测试","minecraft":{"environment":"client"}},"minecraft":{"environment":"dedicated_server"}}"#,
                Some("dedicated_server"),
            ),
        ] {
            assert_eq!(
                QuiltProbe.parse(raw).unwrap().environment.as_deref(),
                expected
            );
        }
    }

    #[test]
    fn 无效内容返回_none() {
        assert!(QuiltProbe.parse("").is_none());
    }
}
