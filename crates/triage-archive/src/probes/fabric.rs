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

    // 依赖表：`depends` 是硬依赖，`recommends` / `suggests` 是软依赖。
    // 三者都收，`mandatory` 按语义标注；救援时软依赖同样参与
    // （安全方向的过度包含：多救一个的代价远小于漏装）。
    for (key, mandatory) in [
        ("depends", true),
        ("recommends", false),
        ("suggests", false),
    ] {
        if let Some(map) = json.get(key).and_then(|v| v.as_object()) {
            for id in map.keys() {
                let id = id.trim();
                if id.is_empty() {
                    continue;
                }
                let dep = crate::Dependency {
                    mod_id: id.to_string(),
                    mandatory,
                    side: None,
                };
                if !meta.dependencies.contains(&dep) {
                    meta.dependencies.push(dep);
                }
            }
        }
    }

    // 入口点是个嵌套结构：{ "main": [...], "client": [...], "server": [...] }
    if let Some(entrypoints) = json.get("entrypoints").and_then(|v| v.as_object()) {
        for key in entrypoints.keys() {
            meta.entrypoints.push(key.clone());
        }
    }

    // clientSideOnly 不是 Fabric 规范字段，但社区模组会自行加入，
    // 见到就采信——模组作者自己声明的最准。
    if json
        .get("clientSideOnly")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
    {
        meta.flags.push("clientSideOnly".into());
    }

    meta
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
    fn 识别_client_side_only_标记() {
        let raw = r#"{"id": "x", "clientSideOnly": true}"#;
        let m = FabricProbe.parse(raw).unwrap();
        assert!(m.flags.contains(&"clientSideOnly".to_string()));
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
