//! Forge 系格式：`META-INF/mods.toml` 与 `META-INF/neoforge.mods.toml`。
//!
//! 两种格式的差异只在文件名与少数字段，结构一致，所以共用一套解析。
//! 判定相关的信息集中在两处：
//! - `[[mods]]` 数组表的第一项：ID、名、描述
//! - `[[dependencies.<modid>]]` 数组表里的 `side` 字段：`CLIENT` / `SERVER` / `BOTH`
//!
//! Forge 的 TOML 写法很宽松（键名大小写不统一、用 `modId` 而非 `modid`），
//! 所以取字段时做了多种写法的兼容。

use triage_core::Loader;

use crate::{Probe, RawMetadata};

pub(crate) const FORGE_ENTRY_PATH: &str = "META-INF/mods.toml";
pub(crate) const NEOFORGE_ENTRY_PATH: &str = "META-INF/neoforge.mods.toml";

/// 检查 Forge 系描述符的主模组或内包提供者 ID。
pub(crate) fn valid_mod_id(id: &str) -> bool {
    (2..=64).contains(&id.len())
        && id.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && id
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
}

pub struct ForgeProbe {
    neo: bool,
}

impl ForgeProbe {
    pub fn forge() -> Self {
        Self { neo: false }
    }

    pub fn neoforge() -> Self {
        Self { neo: true }
    }

    fn loader(&self) -> Loader {
        if self.neo {
            Loader::NeoForge
        } else {
            Loader::Forge
        }
    }
}

impl Probe for ForgeProbe {
    fn name(&self) -> &'static str {
        if self.neo { "neoforge" } else { "forge" }
    }

    fn entry_path(&self) -> &'static str {
        if self.neo {
            NEOFORGE_ENTRY_PATH
        } else {
            FORGE_ENTRY_PATH
        }
    }

    fn parse(&self, raw: &str) -> Option<RawMetadata> {
        // 用 toml::from_str 而不是 str::parse::<Value>()：
        // toml 1.x 里后者只接受单个值，不接受带表头的完整文档。
        let doc: toml::Value = toml::from_str(raw).ok()?;
        Some(from_value(&doc, self.loader()))
    }
}

pub fn from_value(doc: &toml::Value, loader: Loader) -> RawMetadata {
    let mut meta = RawMetadata {
        loader,
        ..Default::default()
    };

    // Forge 的根字段作用于整个 JAR；条目内同名字段不是正式声明。
    if loader == Loader::Forge
        && doc.get("clientSideOnly").and_then(toml::Value::as_bool) == Some(true)
    {
        meta.flags.push("clientSideOnly".into());
    }

    // [[mods]] 数组的第一项是主模组
    if let Some(mods) = doc.get("mods").and_then(|m| m.as_array())
        && let Some(first) = mods.first()
    {
        if mods.len() > 1 {
            meta.flags.push("multipleMods".into());
            meta.bundled_mods = mods
                .iter()
                .skip(1)
                .filter_map(|entry| {
                    let mod_id = pick_str(entry, &["modId", "modid", "id"]);
                    (!mod_id.is_empty()).then(|| triage_core::dependency::BundledMod {
                        mod_id,
                        version: pick_str(entry, &["version"]),
                    })
                })
                .collect();
        }
        // 键名在 Forge 各版本间不统一，按可能性依次尝试
        meta.mod_id = pick_str(first, &["modId", "modid", "id"]);
        meta.display_name = first_non_empty(&[
            pick_str(first, &["displayName", "display_name", "name"]),
            meta.mod_id.clone(),
        ]);
        meta.description = pick_str(first, &["description"]);
        meta.version = pick_str(first, &["version"]);
        // displayTest 是 Forge/NeoForge 的正式字段（`MATCH_VERSION` /
        // `IGNORE_SERVER_VERSION` / `IGNORE_ALL_VERSION`）。
        // `IGNORE_SERVER_VERSION` 是社区标记纯客户端模组的惯用写法，
        // 取到原文交给规则层判断，这里不做解释。
        let display_test = pick_str(first, &["displayTest"]);
        if !display_test.is_empty()
            && mods
                .iter()
                .all(|entry| pick_str(entry, &["displayTest"]) == display_test)
        {
            meta.display_test = Some(display_test);
        }
    }

    // dependencies 是「以模组 ID 为键」的表，每个键对应一个数组表。
    //
    // 所有依赖（包括平台）的 side 都只描述被依赖方，不表示自身侧别。
    // 平台侧别子集仍保留用于展示，但不送入裁决。
    if let Some(deps) = doc.get("dependencies").and_then(|d| d.as_table()) {
        for (owner, blocks) in deps {
            let Some(list) = blocks.as_array() else {
                continue;
            };
            for block in list {
                // side 可能是字符串，也可能被写成嵌套值
                let side = match block.get("side") {
                    Some(toml::Value::String(s)) => {
                        let trimmed = s.trim().to_uppercase();
                        if trimmed.is_empty() {
                            None
                        } else {
                            Some(trimmed)
                        }
                    }
                    // 有些工具生成 [sideClient] 这类子表，跳过非字符串
                    _ => None,
                };

                let dep_mod_id = pick_str(block, &["modId", "modid", "id"]);
                let is_platform = crate::is_platform_mod(&dep_mod_id);

                if let Some(side) = &side {
                    if !meta.dependency_sides.contains(side) {
                        meta.dependency_sides.push(side.clone());
                    }
                    // 只有平台依赖的 side 才进 platform_sides
                    if is_platform && !meta.platform_sides.contains(side) {
                        meta.platform_sides.push(side.clone());
                    }
                }

                // 依赖列表供救援使用：只记有 ID 的条目
                if !dep_mod_id.is_empty() {
                    // `mandatory` 缺失时按「硬依赖」处理：宁可多救，不可漏装
                    let mandatory = block
                        .get("mandatory")
                        .and_then(toml::Value::as_bool)
                        .unwrap_or(true);
                    use triage_core::dependency::{
                        DependencyDetail, DependencyRelation, VersionDialect, VersionRequirement,
                    };
                    // NeoForge 的 type 优先，不能把 incompatible 当作必需前置。
                    let relation = match block.get("type") {
                        Some(value) => match value.as_str().map(str::trim) {
                            Some(t) if t.eq_ignore_ascii_case("required") => {
                                DependencyRelation::Required
                            }
                            Some(t) if t.eq_ignore_ascii_case("optional") => {
                                DependencyRelation::Suggested
                            }
                            Some(t) if t.eq_ignore_ascii_case("discouraged") => {
                                DependencyRelation::Conflicts
                            }
                            Some(t) if t.eq_ignore_ascii_case("incompatible") => {
                                DependencyRelation::Breaks
                            }
                            _ => DependencyRelation::Unknown,
                        },
                        None if mandatory => DependencyRelation::Required,
                        None => DependencyRelation::Suggested,
                    };
                    let requirement = match block.get("versionRange") {
                        None => VersionRequirement::Any,
                        Some(toml::Value::String(raw)) => {
                            VersionRequirement::All(vec![raw.clone()])
                        }
                        Some(raw) => VersionRequirement::Unknown(raw.to_string()),
                    };
                    let dep = DependencyDetail {
                        mod_id: dep_mod_id,
                        owner_mod_id: Some(owner.clone()),
                        relation,
                        requirement,
                        dialect: VersionDialect::Maven,
                        side,
                    };
                    if !meta.dependency_details.contains(&dep) {
                        meta.dependency_details.push(dep);
                    }
                }
            }
        }
    }

    meta
}

fn pick_str(node: &toml::Value, keys: &[&str]) -> String {
    for key in keys {
        if let Some(v) = node.get(*key).and_then(|v| v.as_str()) {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
    }
    String::new()
}

fn first_non_empty(values: &[String]) -> String {
    values
        .iter()
        .find(|v| !v.trim().is_empty())
        .cloned()
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    const FORGE_TOML: &str = r#"
modLoader = "javafml"
loaderVersion = "[47,)"
license = "MIT"

[[mods]]
modId = "jei"
version = "15.2.0.27"
displayName = "Just Enough Items"
description = "查看配方"

[[dependencies.jei]]
    modId = "forge"
    mandatory = true
    side = "BOTH"

[[dependencies.jei]]
    modId = "minecraft"
    mandatory = true
    side = "SERVER"
"#;

    #[test]
    fn 原生区间及neoforge关系保留且多模组版本独立() {
        use triage_core::dependency::{DependencyRelation, VersionRequirement};
        let raw = r#"
            [[mods]]
            modId="host"
            version="1"
            [[mods]]
            modId="bundled"
            version="3"
            [[dependencies.host]]
            modId="lib"
            type="required"
            versionRange="[2,3)"
            side="SERVER"
            [[dependencies.host]]
            modId="bad"
            type="incompatible"
            versionRange="[1,2]"
        "#;
        let meta = ForgeProbe::neoforge().parse(raw).unwrap();
        assert_eq!(meta.bundled_mods[0].mod_id, "bundled");
        assert_eq!(meta.bundled_mods[0].version, "3");
        assert_eq!(
            triage_core::dependency::rescue_dependency_ids(&meta.dependency_details)
                .collect::<Vec<_>>(),
            ["lib"]
        );
        assert_eq!(
            meta.dependency_details[0].requirement,
            VersionRequirement::All(vec!["[2,3)".into()])
        );
        assert_eq!(
            meta.dependency_details[1].relation,
            DependencyRelation::Breaks
        );
        assert_eq!(
            meta.dependency_details[0].owner_mod_id.as_deref(),
            Some("host")
        );
    }

    #[test]
    fn 类型值不区分大小写且未知值不回退必需() {
        use triage_core::dependency::DependencyRelation as R;
        for (value, relation) in [
            ("'REQUIRED'", R::Required),
            ("'oPtIoNaL'", R::Suggested),
            ("'DISCOURAGED'", R::Conflicts),
            ("'INCOMPATIBLE'", R::Breaks),
            ("'other'", R::Unknown),
            ("42", R::Unknown),
        ] {
            let meta = ForgeProbe::neoforge().parse(&format!("[[dependencies.host]]\nmodId='target'\ntype={value}\nmandatory=false\nside='BOTH'" )).unwrap();
            assert_eq!(meta.dependency_details[0].relation, relation);
        }
    }

    #[test]
    fn 解析主模组字段() {
        let probe = ForgeProbe::forge();
        let m = probe.parse(FORGE_TOML).unwrap();
        assert_eq!(m.loader, Loader::Forge);
        assert_eq!(m.mod_id, "jei");
        assert_eq!(m.display_name, "Just Enough Items");
    }

    #[test]
    fn 收集依赖_side_并去重() {
        let probe = ForgeProbe::forge();
        let m = probe.parse(FORGE_TOML).unwrap();
        assert!(m.dependency_sides.contains(&"BOTH".to_string()));
        assert!(m.dependency_sides.contains(&"SERVER".to_string()));
        // 去重检查
        let count = m.dependency_sides.iter().filter(|s| *s == "SERVER").count();
        assert_eq!(count, 1);
    }

    #[test]
    fn neoforge_使用自己的加载器标识() {
        let probe = ForgeProbe::neoforge();
        assert_eq!(probe.entry_path(), "META-INF/neoforge.mods.toml");
        let m = probe.parse(FORGE_TOML).unwrap();
        assert_eq!(m.loader, Loader::NeoForge);
    }

    #[test]
    fn 兼容小写_modid_写法() {
        let raw = "[[mods]]\nmodid = \"lower\"\nname = \"小写\"\n";
        let m = ForgeProbe::forge().parse(raw).unwrap();
        assert_eq!(m.mod_id, "lower");
        assert_eq!(m.display_name, "小写");
    }

    #[test]
    fn 识别_client_side_only() {
        let raw = "clientSideOnly = true\n[[mods]]\nmodId = \"x\"\n";
        let m = ForgeProbe::forge().parse(raw).unwrap();
        assert!(m.flags.contains(&"clientSideOnly".to_string()));
    }

    #[test]
    fn 根字段适用于整个多模组包且条目不能覆盖它() {
        for raw in [
            "clientSideOnly=true\n[[mods]]\nmodId=\"a\"\n[[mods]]\nmodId=\"b\"\nclientSideOnly=false\n",
            "clientSideOnly=true\n[[mods]]\nmodId=\"a\"\nclientSideOnly=false\n",
        ] {
            let meta = ForgeProbe::forge().parse(raw).unwrap();
            assert!(meta.flags.iter().any(|flag| flag == "clientSideOnly"));
        }
    }

    #[test]
    fn 条目字段不能冒充根声明且不扩展到_neoforge() {
        for raw in [
            "[[mods]]\nmodId=\"a\"\nclientSideOnly=true\n",
            "clientSideOnly=false\n[[mods]]\nmodId=\"a\"\nclientSideOnly=true\n",
            "clientSideOnly=\"true\"\n[[mods]]\nmodId=\"a\"\n",
            "[[mods]]\nmodId=\"a\"\nclientSideOnly=true\n[[mods]]\nmodId=\"b\"\nclientSideOnly=true\n",
        ] {
            let meta = ForgeProbe::forge().parse(raw).unwrap();
            assert!(!meta.flags.iter().any(|flag| flag == "clientSideOnly"));
        }
        let meta = ForgeProbe::neoforge()
            .parse("clientSideOnly=true\n[[mods]]\nmodId=\"a\"\n")
            .unwrap();
        assert!(!meta.flags.iter().any(|flag| flag == "clientSideOnly"));
    }

    #[test]
    fn 多模组不能只按第一项声明判断客户端() {
        let raw = r#"
            [[mods]]
            modId = "client"
            clientSideOnly = true
            displayTest = "IGNORE_SERVER_VERSION"
            [[mods]]
            modId = "common"
        "#;
        let meta = ForgeProbe::forge().parse(raw).unwrap();
        assert!(!meta.flags.iter().any(|flag| flag == "clientSideOnly"));
        assert!(meta.display_test.is_none());
    }

    #[test]
    fn 无_mods_段时返回空元数据而非崩溃() {
        let m = ForgeProbe::forge().parse("license = \"MIT\"\n").unwrap();
        assert_eq!(m.mod_id, "");
        assert_eq!(m.loader, Loader::Forge);
    }

    #[test]
    fn 非法_toml_返回_none() {
        assert!(ForgeProbe::forge().parse("[[[ 这不是 toml").is_none());
    }

    #[test]
    fn side_统一为大写() {
        let raw = "[[mods]]\nmodId=\"x\"\n[[dependencies.x]]\nside = \"client\"\n";
        let m = ForgeProbe::forge().parse(raw).unwrap();
        assert!(m.dependency_sides.contains(&"CLIENT".to_string()));
    }

    /// 报告里复现的那个场景：服务端必需的模组 + 一个客户端可选依赖。
    ///
    /// `platform_sides` 只能含 `BOTH`（来自 minecraft 依赖）；
    /// `dependency_sides` 作为展示用的全集，仍含 `CLIENT`。
    #[test]
    fn 客户端可选依赖不污染平台_side() {
        let raw = r#"
[[mods]]
modId = "server_core_mod"

[[dependencies.server_core_mod]]
    modId = "minecraft"
    mandatory = true
    side = "BOTH"

[[dependencies.server_core_mod]]
    modId = "some_hud_mod"
    mandatory = false
    side = "CLIENT"
"#;
        let m = ForgeProbe::forge().parse(raw).unwrap();
        assert_eq!(m.platform_sides, vec!["BOTH".to_string()]);
        assert!(m.dependency_sides.contains(&"CLIENT".to_string()));
        assert!(m.dependency_sides.contains(&"BOTH".to_string()));
    }

    #[test]
    fn 平台依赖的_client_仍然进平台_side() {
        let raw = r#"
[[mods]]
modId = "x"

[[dependencies.x]]
    modId = "forge"
    side = "CLIENT"
"#;
        let m = ForgeProbe::forge().parse(raw).unwrap();
        assert_eq!(m.platform_sides, vec!["CLIENT".to_string()]);
    }

    #[test]
    fn 收集依赖列表并区分硬软依赖() {
        let raw = r#"
[[mods]]
modId = "x"

[[dependencies.x]]
    modId = "create"
    mandatory = true
    side = "BOTH"

[[dependencies.x]]
    modId = "jei"
    mandatory = false
    side = "BOTH"
"#;
        let m = ForgeProbe::forge().parse(raw).unwrap();
        let create = m
            .dependency_details
            .iter()
            .find(|d| d.mod_id == "create")
            .expect("应记录 create 依赖");
        assert_eq!(
            create.relation,
            triage_core::dependency::DependencyRelation::Required
        );
        let jei = m
            .dependency_details
            .iter()
            .find(|d| d.mod_id == "jei")
            .expect("应记录 jei 依赖");
        assert_eq!(
            jei.relation,
            triage_core::dependency::DependencyRelation::Suggested
        );
    }

    #[test]
    fn mandatory_缺失时按硬依赖处理() {
        // 宁可多救一个，不可漏装
        let raw = "[[mods]]\nmodId=\"x\"\n[[dependencies.x]]\nmodId=\"lib\"\n";
        let m = ForgeProbe::forge().parse(raw).unwrap();
        let dep = m
            .dependency_details
            .iter()
            .find(|d| d.mod_id == "lib")
            .unwrap();
        assert_eq!(
            dep.relation,
            triage_core::dependency::DependencyRelation::Required
        );
    }
}
