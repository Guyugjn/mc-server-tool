//! 旧版 Forge 格式：`mcmod.info`，以及探测器注册表。
//!
//! `mcmod.info` 是 1.12 及更早的格式，内容是一个 JSON 数组（偶尔是单个对象）。
//! 字段名以 `modid` / `name` / `description` 为主，格式本身已废弃，
//! 但存量模组很多，必须支持。

use triage_core::Loader;

use crate::{
    Probe, RawMetadata,
    probes::fabric::{first_non_empty, str_field},
    sanitize,
};

pub struct LegacyForgeProbe;

impl Probe for LegacyForgeProbe {
    fn name(&self) -> &'static str {
        "forge-legacy"
    }

    fn entry_path(&self) -> &'static str {
        "mcmod.info"
    }

    fn parse(&self, raw: &str) -> Option<RawMetadata> {
        let json = sanitize::parse_lenient(raw)?;
        from_value(&json)
    }
}

/// 从已解析的 JSON 取值。返回 `Option` 是因为空数组属于「格式对但没内容」，
/// 应当让下一个探测器接手，而不是产出一份空元数据。
pub fn from_value(json: &serde_json::Value) -> Option<RawMetadata> {
    // 规范是数组，但存在单个对象的写法
    let node = match json {
        serde_json::Value::Array(items) => items.first()?,
        other => other,
    };
    let mut meta = RawMetadata {
        loader: Loader::Forge,
        ..Default::default()
    };

    meta.mod_id = first_non_empty(&[str_field(node, "modid"), str_field(node, "modId")]);
    meta.display_name = first_non_empty(&[
        str_field(node, "name"),
        str_field(node, "displayName"),
        meta.mod_id.clone(),
    ]);
    meta.description = str_field(node, "description");
    meta.version = str_field(node, "version");

    Some(meta)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 解析数组形式的_mcmod_info() {
        let raw = r#"[{
            "modid": "example",
            "name": "Example Mod",
            "description": "示例",
            "version": "1.0"
        }]"#;
        let m = LegacyForgeProbe.parse(raw).unwrap();
        assert_eq!(m.loader, Loader::Forge);
        assert_eq!(m.mod_id, "example");
        assert_eq!(m.display_name, "Example Mod");
    }

    #[test]
    fn 解析单对象形式() {
        let raw = r#"{"modid":"single","name":"单个"}"#;
        let m = LegacyForgeProbe.parse(raw).unwrap();
        assert_eq!(m.mod_id, "single");
    }

    #[test]
    fn 空数组返回_none() {
        assert!(LegacyForgeProbe.parse("[]").is_none());
    }

    #[test]
    fn 损坏_json_仍可救回() {
        let raw = r#"[{"modid":"x","description":"路径 C:\mods"}]"#;
        let m = LegacyForgeProbe.parse(raw).unwrap();
        assert_eq!(m.mod_id, "x");
    }
}
