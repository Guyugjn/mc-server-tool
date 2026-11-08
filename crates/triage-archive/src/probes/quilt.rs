//! Quilt 格式：`quilt.mod.json`。
//!
//! 与 Fabric 的差别在于字段嵌在 `quilt_loader` 下，且 environment
//! 挂在 `minecraft` 里。两者语义基本一致，所以复用 Fabric 的取值工具。

use triage_core::Loader;

use crate::{
    Probe, RawMetadata,
    probes::fabric::{first_non_empty, non_empty, str_array, str_field},
    sanitize,
};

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

    // environment 在 minecraft 节点下
    if let Some(env) = loader_node
        .and_then(|n| n.get("minecraft"))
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

    // 依赖表：`depends` 是硬依赖，`breaks` 是冲突声明（不是依赖，不收）。
    if let Some(depends) = loader_node
        .and_then(|n| n.get("depends"))
        .and_then(|v| v.as_array())
    {
        for entry in depends {
            let Some(dep_id) = entry.get("id").and_then(|v| v.as_str()) else {
                continue;
            };
            let dep_id = dep_id.trim();
            if dep_id.is_empty() {
                continue;
            }
            let mandatory = entry
                .get("optional")
                .and_then(serde_json::Value::as_bool)
                .is_none_or(|optional| !optional);
            let dep = crate::Dependency {
                mod_id: dep_id.to_string(),
                mandatory,
                side: None,
            };
            if !meta.dependencies.contains(&dep) {
                meta.dependencies.push(dep);
            }
        }
    }

    meta
}

#[cfg(test)]
mod tests {
    use super::*;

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
                "minecraft": { "environment": "client" },
                "entrypoints": { "client": ["com.example.Client"] }
            }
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
    fn 无效内容返回_none() {
        assert!(QuiltProbe.parse("").is_none());
    }
}
