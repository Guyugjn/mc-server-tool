//! 旧版 Forge 格式：`mcmod.info`。
//!
//! `mcmod.info` 是 1.12 及更早的格式，可使用数组、`modList` 包裹或单个对象。
//! 字段名以 `modid` / `name` / `description` 为主，格式本身已废弃，
//! 但存量模组很多，必须支持。

use triage_core::Loader;
use triage_core::dependency::BundledMod;

use super::json_fields::{first_non_empty, str_field};
use crate::{Probe, RawMetadata, sanitize};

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

/// 选取第一条主记录，并保留同一描述符中的次级身份。
///
/// 空数组、非法包裹或首条不是对象时不产出元数据；没有明确 ID 的后续记录跳过。
pub fn from_value(json: &serde_json::Value) -> Option<RawMetadata> {
    let records = match json {
        serde_json::Value::Array(items) => items.as_slice(),
        serde_json::Value::Object(fields) => match fields.get("modList") {
            Some(list) => list.as_array()?.as_slice(),
            None => std::slice::from_ref(json),
        },
        _ => return None,
    };
    let (node, secondary) = records.split_first()?;
    node.as_object()?;
    let mut meta = RawMetadata {
        loader: Loader::Forge,
        ..Default::default()
    };

    meta.mod_id = mod_id(node);
    meta.display_name = first_non_empty(&[
        str_field(node, "name"),
        str_field(node, "displayName"),
        meta.mod_id.clone(),
    ]);
    meta.description = str_field(node, "description");
    meta.version = str_field(node, "version");
    meta.bundled_mods = secondary
        .iter()
        .filter_map(|entry| {
            let mod_id = mod_id(entry);
            (!mod_id.is_empty()).then(|| BundledMod {
                mod_id,
                version: str_field(entry, "version"),
            })
        })
        .collect();

    Some(meta)
}

fn mod_id(node: &serde_json::Value) -> String {
    first_non_empty(&[str_field(node, "modid"), str_field(node, "modId")])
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
    fn 数组形式保留次级模组身份并跳过无身份记录() {
        let raw = r#"[
            {"modid":"oldmod","name":"主模组","version":"1.0"},
            {"modId":" secondary ","version":" 2.0 "},
            {"name":"没有身份"},
            {"modid":"without_version","name":"无版本模组"}
        ]"#;
        let metadata = LegacyForgeProbe.parse(raw).unwrap();
        assert_eq!(metadata.mod_id, "oldmod");
        let bundled: Vec<_> = metadata
            .bundled_mods
            .iter()
            .map(|m| (m.mod_id.as_str(), m.version.as_str()))
            .collect();
        assert_eq!(bundled, [("secondary", "2.0"), ("without_version", "")]);
    }

    #[test]
    fn 无效包裹不回退到外围字段或后续记录() {
        for raw in [
            r#"{"modid":"外围字段","modList":[]}"#,
            r#"{"modid":"外围字段","modList":{}}"#,
            r#"{"modList":[null,{"modid":"后续记录"}]}"#,
        ] {
            assert!(LegacyForgeProbe.parse(raw).is_none(), "{raw}");
        }
    }

    #[test]
    fn 损坏_json_仍可救回() {
        let raw = r#"[{"modid":"x","description":"路径 C:\mods"}]"#;
        let m = LegacyForgeProbe.parse(raw).unwrap();
        assert_eq!(m.mod_id, "x");
    }
}
