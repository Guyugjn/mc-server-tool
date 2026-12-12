//! 端到端集成测试：从真实 jar 文件走到最终裁决与报告。
//!
//! 这里刻意不 mock 任何东西——真的写 zip、真的读回来、真的跑判定。
//! 单元测试能保证每个环节正确，但环节之间的拼接只有这种测试能验证。
//!
//! 网络部分不参与：`source_ids` 传空数组，只验证本地判定链。

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use triage_archive::{default_probes, read_jar};
use triage_core::{SideRequirement, adjudicate, evaluate, rules::RuleSet};

/// 造一个临时 jar。
fn make_jar(dir: &Path, name: &str, entries: &[(&str, &str)]) -> PathBuf {
    let path = dir.join(name);
    let file = std::fs::File::create(&path).expect("创建 jar 失败");
    let mut zip = zip::ZipWriter::new(file);

    for (entry_name, content) in entries {
        // SimpleFileOptions 是 zip 9 为「不带额外字段」场景提供的别名，
        // 用它避免手写 FileOptions 的三个泛型参数
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        zip.start_file(*entry_name, opts).expect("写入条目失败");
        zip.write_all(content.as_bytes()).expect("写入内容失败");
    }
    zip.finish().expect("完成 zip 失败");
    path
}

/// 进程内单调递增的临时目录序号。
///
/// 时钟在 Windows 上的粒度只有毫秒级，同一 tag 的两条用例可能拿到同一路径
/// 并互相看到对方的夹具；序号保证并发下也互不干扰。
static NEXT_TEMP_DIR: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let seq = NEXT_TEMP_DIR.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "modtriage_e2e_{}_{}_{}",
        tag,
        std::process::id(),
        seq
    ));
    std::fs::create_dir_all(&dir).expect("创建临时目录失败");
    dir
}

/// 完整走一遍：读 jar → 本地判定 → 裁决。
fn classify(path: &Path) -> (triage_archive::RawMetadata, SideRequirement) {
    let probes = default_probes();
    let parsed = read_jar(path, &probes).expect("读取 jar 失败");
    let rules = RuleSet::default();
    let outcome = evaluate(&parsed.metadata.to_local_input(), &rules);

    // 模拟扫描器：把本地证据交给裁决器
    let verdict = adjudicate(vec![outcome.evidence]);

    (parsed.metadata, verdict.requirement)
}

#[test]
fn 损坏的显示名称回退但保留模组身份和依赖() {
    let dir = temp_dir("bad_metadata_encoding");
    let path = dir.join("乱码.jar");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    zip.start_file(
        "META-INF/mods.toml",
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    zip.write_all(b"[[mods]]\nmodId='example_mod'\nversion='1.0'\ndisplayName='???\xa8\xa8????'\ndescription='a\xffb'\n[[dependencies.example_mod]]\nmodId='lib'\nmandatory=true\n").unwrap();
    zip.finish().unwrap();
    let parsed = read_jar(&path, &default_probes()).unwrap();
    assert_eq!(parsed.metadata.display_name, "example_mod");
    assert_eq!(parsed.metadata.mod_id, "example_mod");
    assert_eq!(parsed.metadata.version, "1.0");
    assert_eq!(parsed.metadata.dependency_details[0].mod_id, "lib");
    assert_eq!(parsed.metadata.description, "");
    assert!(
        parsed
            .warnings
            .iter()
            .any(|message| message.contains("UTF-8"))
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn forge_正式根字段控制整个多模组包而非条目字段() {
    let dir = temp_dir("forge_root_flag");
    for (index, raw, expected) in [
        (
            0,
            "clientSideOnly=true\n[[mods]]\nmodId=\"a\"\n[[mods]]\nmodId=\"b\"\n",
            SideRequirement::DisplayOnly,
        ),
        (
            1,
            "clientSideOnly=false\n[[mods]]\nmodId=\"a\"\nclientSideOnly=true\n",
            SideRequirement::Unresolved,
        ),
        (
            2,
            "[[mods]]\nmodId=\"a\"\nclientSideOnly=true\n[[mods]]\nmodId=\"b\"\nclientSideOnly=true\n",
            SideRequirement::Unresolved,
        ),
    ] {
        let jar = make_jar(
            &dir,
            &format!("forge-{index}.jar"),
            &[("META-INF/mods.toml", raw)],
        );
        let (_, requirement) = classify(&jar);
        assert_eq!(requirement, expected);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn fabric_非标准旗标不能推翻正式服务端环境() {
    let dir = temp_dir("fabric_custom_flag");
    let jar = make_jar(
        &dir,
        "fabric.jar",
        &[(
            "fabric.mod.json",
            r#"{"id":"example","environment":"server","clientSideOnly":true}"#,
        )],
    );
    let (meta, requirement) = classify(&jar);
    assert!(!meta.flags.iter().any(|flag| flag == "clientSideOnly"));
    assert_eq!(requirement, SideRequirement::BothSides);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn quilt_非标准旗标不能推翻正式服务端环境() {
    let dir = temp_dir("quilt_custom_flag");
    let jar = make_jar(
        &dir,
        "quilt.jar",
        &[(
            "quilt.mod.json",
            r#"{"clientSideOnly":true,"quilt_loader":{"id":"example","clientSideOnly":true},"minecraft":{"environment":"dedicated_server"}}"#,
        )],
    );
    let (meta, requirement) = classify(&jar);
    assert!(!meta.flags.iter().any(|flag| flag == "clientSideOnly"));
    assert_eq!(requirement, SideRequirement::BothSides);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn fabric_声明客户端环境判为仅客户端() {
    let dir = temp_dir("fabric_client");
    let jar = make_jar(
        &dir,
        "jei-1.20.1-fabric-15.2.0.jar",
        &[(
            "fabric.mod.json",
            r#"{
                "id": "jei",
                "name": "Just Enough Items",
                "version": "15.2.0",
                "environment": "client",
                "entrypoints": {"client": ["mezz.jei.fabric.JEI"]}
            }"#,
        )],
    );

    let (meta, requirement) = classify(&jar);
    assert_eq!(meta.loader, triage_core::Loader::Fabric);
    assert_eq!(meta.mod_id, "jei");
    assert_eq!(meta.display_name, "Just Enough Items");
    assert_eq!(requirement, SideRequirement::DisplayOnly);

    let _ = std::fs::remove_dir_all(&dir);
}

/// 没有目标 ID 的复合依赖不能占用 `mod_id`，也不能在预检里静默消失。
#[test]
fn 无法识别的依赖目标只作为原始声明待核对() {
    use triage_core::{
        dependency::{VersionRequirement, profile_rescue_dependencies},
        preflight::{PreflightKind, preflight},
    };

    let dir = temp_dir("quilt_unresolved_target");
    const COMPOSITE: &str = r#"{"unless":"server_alt"}"#;
    let raw = format!(
        r#"{{"schema_version":1,"quilt_loader":{{"group":"org.example","id":"host","version":"1.0.0","depends":[{COMPOSITE}]}},"minecraft":{{"environment":"dedicated_server"}}}}"#
    );
    let jar = make_jar(&dir, "host.jar", &[("quilt.mod.json", &raw)]);
    let profile = read_profile(&jar);
    std::fs::remove_dir_all(&dir).unwrap();

    let [detail] = profile.dependency_details.as_slice() else {
        panic!(
            "复合依赖必须保留一条原始声明：{:?}",
            profile.dependency_details
        );
    };
    assert_eq!(detail.mod_id, "", "目标模组 ID 位置不得放中文说明");
    assert_eq!(
        detail.requirement,
        VersionRequirement::Unknown(COMPOSITE.into()),
        "原始声明必须完整保留"
    );
    assert_eq!(
        profile_rescue_dependencies(&profile).count(),
        0,
        "无法识别的目标不能参与依赖救援"
    );

    let report = preflight(std::slice::from_ref(&profile));
    let [finding] = report.findings.as_slice() else {
        panic!("必须保留一条待核对项：{report:?}");
    };
    assert_eq!(finding.kind, PreflightKind::NeedsReview);
    assert_eq!(finding.dependency_id, "");
    assert!(finding.message.contains("原始声明"), "{}", finding.message);
    assert_eq!(
        finding.requirement,
        Some(VersionRequirement::Unknown(COMPOSITE.into()))
    );
}

#[test]
fn fabric_声明服务端环境判为两端都需要() {
    let dir = temp_dir("fabric_server");
    let jar = make_jar(
        &dir,
        "lithium-0.11.0.jar",
        &[(
            "fabric.mod.json",
            r#"{"id":"lithium","name":"Lithium","environment":"server"}"#,
        )],
    );

    let (_, requirement) = classify(&jar);
    assert_eq!(requirement, SideRequirement::BothSides);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn forge_依赖侧别不能判定模组服务端需求() {
    let dir = temp_dir("forge_server");
    let jar = make_jar(
        &dir,
        "create-1.20.1-forge-0.5.1.jar",
        &[(
            "META-INF/mods.toml",
            r#"
[[mods]]
modId = "create"
displayName = "Create"
version = "0.5.1"

[[dependencies.create]]
    modId = "minecraft"
    side = "SERVER"
"#,
        )],
    );

    let (meta, requirement) = classify(&jar);
    assert_eq!(meta.loader, triage_core::Loader::Forge);
    assert_eq!(meta.mod_id, "create");
    assert!(meta.dependency_sides.contains(&"SERVER".to_string()));
    assert_eq!(requirement, SideRequirement::Unresolved);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn neoforge_身份有效时优先于信息更丰富的_forge_兼容描述符() {
    let dir = temp_dir("neoforge");
    let jar = make_jar(
        &dir,
        "neotest-1.21.jar",
        &[
            (
                "META-INF/neoforge.mods.toml",
                "[[mods]]\nmodId = 'neotest'\n",
            ),
            (
                "META-INF/mods.toml",
                "clientSideOnly = true\n[[mods]]\nmodId = 'oldtest'\nversion = '2.0'\ndescription = 'Forge 兼容描述'\n",
            ),
        ],
    );
    let before = std::fs::read(&jar).unwrap();
    let mut probes = default_probes();
    for _ in 0..2 {
        let parsed = read_jar(&jar, &probes).expect("读取合成档案");
        let meta = parsed.metadata;
        assert_eq!(meta.loader, triage_core::Loader::NeoForge);
        assert_eq!(meta.origin.as_deref(), Some("META-INF/neoforge.mods.toml"));
        assert_eq!(meta.mod_id, "neotest");
        assert!(meta.version.is_empty() && meta.description.is_empty() && meta.flags.is_empty());
        assert_eq!(parsed.warnings, [] as [String; 0]);
        probes.reverse();
    }
    assert_eq!(std::fs::read(&jar).unwrap(), before);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn neoforge_主身份不可用时回退_forge_且保留诊断() {
    let dir = temp_dir("neoforge_fallback");
    for (index, neo, warning) in [
        (0, "[[mods]", Some("无法解析")),
        (1, "license = 'MIT'", Some("残桩")),
        (2, "[[mods]]\ndisplayName = '没有主 ID'", None),
        (
            3,
            "[[mods]]\nmodId = 'Neo 假名'\nversion = '2.0'\ndescription = '信息更丰富'",
            None,
        ),
    ] {
        let jar = make_jar(
            &dir,
            &format!("neo-{index}.jar"),
            &[
                ("META-INF/neoforge.mods.toml", neo),
                ("META-INF/mods.toml", "[[mods]]\nmodId = 'oldtest'"),
            ],
        );
        let parsed = read_jar(&jar, &default_probes()).expect("读取合成档案");
        assert_eq!(
            parsed.metadata.loader,
            triage_core::Loader::Forge,
            "样本 {index}"
        );
        assert_eq!(
            parsed.metadata.origin.as_deref(),
            Some("META-INF/mods.toml")
        );
        assert_eq!(parsed.metadata.mod_id, "oldtest");
        if let Some(expected_warning) = warning {
            assert!(parsed.warnings.iter().any(|w| w.contains(expected_warning)));
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn neoforge_优先不改变其他格式的评分择优() {
    let dir = temp_dir("neoforge_other_formats");
    let neo = (
        "META-INF/neoforge.mods.toml",
        "[[mods]]\nmodId = 'neo_test'\n",
    );
    let forge = (
        "META-INF/mods.toml",
        "[[mods]]\nmodId = 'forge_test'\nversion = '2.0'\ndescription = 'Forge 兼容描述'\n",
    );
    let fabric = (
        "fabric.mod.json",
        r#"{"id":"fabric_test","version":"1.0","environment":"server"}"#,
    );
    let quilt = (
        "quilt.mod.json",
        r#"{"quilt_loader":{"id":"quilt_test","version":"1.0","metadata":{"description":"Quilt 描述"}},"minecraft":{"environment":"client"}}"#,
    );
    let probes = default_probes();
    for (index, entries, loader, origin) in [
        (
            0,
            [neo, forge, fabric],
            triage_core::Loader::NeoForge,
            neo.0,
        ),
        (1, [neo, forge, quilt], triage_core::Loader::Quilt, quilt.0),
    ] {
        let jar = make_jar(&dir, &format!("mix-{index}.jar"), &entries);
        let parsed = read_jar(&jar, &probes).expect("读取合成档案");
        assert_eq!(parsed.metadata.loader, loader);
        assert_eq!(parsed.metadata.origin.as_deref(), Some(origin));
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn neoforge_展示字段损坏时保留有效主身份() {
    let dir = temp_dir("neoforge_damaged_name");
    let jar = make_jar(
        &dir,
        "neo-damaged.jar",
        &[
            (
                "META-INF/neoforge.mods.toml",
                "[[mods]]\nmodId = 'neo_test'\ndisplayName = '？？？'\ndescription = '？？？'",
            ),
            (
                "META-INF/mods.toml",
                "[[mods]]\nmodId = 'forge_test'\nversion = '2.0'\n",
            ),
        ],
    );
    let parsed = read_jar(&jar, &default_probes()).expect("读取合成档案");
    assert_eq!(parsed.metadata.loader, triage_core::Loader::NeoForge);
    assert_eq!(parsed.metadata.mod_id, "neo_test");
    assert_eq!(parsed.metadata.display_name, "neo_test");
    assert_eq!(parsed.metadata.description, "");
    assert!(parsed.warnings.iter().any(|w| w.contains("损坏字符")));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn 共用_json_字段保持各探测器的回退与清洗规则() {
    let dir = temp_dir("json_field_contract");
    let probes = default_probes();
    for (index, path, content, name, provides, environment) in [
        (
            0,
            "fabric.mod.json",
            r#"{"id":" sample_mod ","name":42,"provides":[" 备用 ",false," ","other"],"environment":" "}"#,
            "sample_mod",
            &["备用", "other"][..],
            None,
        ),
        (
            1,
            "quilt.mod.json",
            r#"{"quilt_loader":{"id":" sample_mod ","metadata":{"name":"  显示名  "},"provides":[" 备用 ",false," ","other"]},"minecraft":{"environment":" client "}}"#,
            "显示名",
            &["备用", "other"][..],
            Some("client"),
        ),
        (
            2,
            "mcmod.info",
            r#"[{"modid":42,"modId":" sample_mod ","name":" ","displayName":"  旧名字  "}]"#,
            "旧名字",
            &[][..],
            None,
        ),
    ] {
        let jar = make_jar(&dir, &format!("json-{index}.jar"), &[(path, content)]);
        let parsed = read_jar(&jar, &probes).expect("读取合成档案");
        assert_eq!(parsed.metadata.origin.as_deref(), Some(path));
        assert_eq!(parsed.metadata.mod_id, "sample_mod");
        assert_eq!(parsed.metadata.display_name, name);
        assert_eq!(parsed.metadata.provides, provides);
        assert_eq!(parsed.metadata.environment.as_deref(), environment);
        assert_eq!(parsed.warnings, [] as [String; 0]);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn 旧版_mcmod_info_识别为_forge() {
    let dir = temp_dir("legacy");
    let jar = make_jar(
        &dir,
        "oldmod-1.12.2.jar",
        &[(
            "mcmod.info",
            r#"[{"modid":"oldmod","name":"Old Mod","version":"1.0"}]"#,
        )],
    );

    let (meta, _) = classify(&jar);
    assert_eq!(meta.loader, triage_core::Loader::Forge);
    assert_eq!(meta.mod_id, "oldmod");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn 旧forge包裹格式保留主身份和预检所需的次级身份() {
    use triage_core::preflight::{PreflightKind, preflight};

    let dir = temp_dir("legacy-wrapper");
    let jar = make_jar(
        &dir,
        "展示文件名.jar",
        &[(
            "mcmod.info",
            r#"{"modListVersion":"2","modList":[{"modid":"oldmod","name":"旧版模组","version":"1.0"},{"modid":"secondary","version":"2.0"}]}"#,
        )],
    );
    let parsed = read_jar(&jar, &default_probes()).unwrap();
    assert_eq!(parsed.metadata.loader, triage_core::Loader::Forge);
    assert_eq!(parsed.metadata.mod_id, "oldmod");
    assert_eq!(parsed.metadata.display_name, "旧版模组");
    assert_eq!(parsed.metadata.version, "1.0");
    assert_eq!(parsed.metadata.bundled_mods.len(), 1);
    assert_eq!(parsed.metadata.bundled_mods[0].mod_id, "secondary");
    assert_eq!(parsed.metadata.bundled_mods[0].version, "2.0");
    assert_eq!(parsed.metadata.origin.as_deref(), Some("mcmod.info"));

    let consumer = make_jar(
        &dir,
        "consumer.jar",
        &[(
            "META-INF/mods.toml",
            r#"
[[mods]]
modId = "consumer"
version = "1.0"

[[dependencies.consumer]]
modId = "secondary"
versionRange = "[2.0,3.0)"
mandatory = true
side = "BOTH"
"#,
        )],
    );
    let consumer = read_profile(&consumer);
    let missing = preflight(std::slice::from_ref(&consumer));
    assert_eq!(missing.findings.len(), 1);
    assert_eq!(missing.findings[0].kind, PreflightKind::MissingRequired);
    assert_eq!(missing.findings[0].dependency_id, "secondary");
    assert_eq!(preflight(&[consumer, read_profile(&jar)]).findings, []);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn quilt_格式被正确识别() {
    let dir = temp_dir("quilt");
    let jar = make_jar(
        &dir,
        "quilt-1.0.jar",
        &[(
            "quilt.mod.json",
            r#"{
                "quilt_loader": {
                    "id": "quilt_test",
                    "metadata": {"name": "Quilt 测试"}
                },
                "minecraft": {"environment": "client"}
            }"#,
        )],
    );

    let (meta, requirement) = classify(&jar);
    assert_eq!(meta.loader, triage_core::Loader::Quilt);
    assert_eq!(meta.display_name, "Quilt 测试");
    assert_eq!(requirement, SideRequirement::DisplayOnly);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn quilt_环境正式值与适配边界() {
    let dir = temp_dir("quilt_environment");
    for (index, raw, environment, expected) in [
        (
            0,
            r#"{"quilt_loader":{"id":"测试"},"minecraft":{"environment":"client"}}"#,
            Some("client"),
            SideRequirement::DisplayOnly,
        ),
        (
            1,
            r#"{"quilt_loader":{"id":"测试"},"minecraft":{"environment":"dedicated_server"}}"#,
            Some("dedicated_server"),
            SideRequirement::BothSides,
        ),
        (
            2,
            r#"{"quilt_loader":{"id":"测试"},"minecraft":{"environment":"*"}}"#,
            Some("*"),
            SideRequirement::Unresolved,
        ),
        (
            3,
            r#"{"quilt_loader":{"id":"测试"}}"#,
            None,
            SideRequirement::Unresolved,
        ),
        (
            4,
            r#"{"quilt_loader":{"id":"测试","minecraft":{"environment":"client"}}}"#,
            None,
            SideRequirement::Unresolved,
        ),
    ] {
        let jar = make_jar(
            &dir,
            &format!("quilt-{index}.jar"),
            &[("quilt.mod.json", raw)],
        );
        let (metadata, requirement) = classify(&jar);
        assert_eq!(metadata.environment.as_deref(), environment);
        assert_eq!(requirement, expected);
    }
    let fabric = make_jar(
        &dir,
        "fabric.jar",
        &[(
            "fabric.mod.json",
            r#"{"id":"测试","environment":"dedicated_server"}"#,
        )],
    );
    let (metadata, requirement) = classify(&fabric);
    assert_eq!(
        metadata.to_local_input().environment.as_deref(),
        Some("dedicated_server")
    );
    assert_eq!(requirement, SideRequirement::Unresolved);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn quilt_专用服务端适配沿用用户环境规则() {
    use triage_core::{
        Loader,
        rules::{Rule, Trigger},
    };
    let metadata = triage_archive::RawMetadata {
        loader: Loader::Quilt,
        environment: Some("dedicated_server".into()),
        ..Default::default()
    };
    let rules = RuleSet {
        rules: vec![Rule {
            id: "用户服务端规则".into(),
            description: "正式服务端环境".into(),
            when: Trigger::EnvironmentEquals {
                value: "server".into(),
            },
            verdict: SideRequirement::BothSides,
            enabled: true,
        }],
        ..Default::default()
    };
    assert_eq!(
        evaluate(&metadata.to_local_input(), &rules)
            .evidence
            .supports,
        Some(SideRequirement::BothSides)
    );
    assert_eq!(metadata.environment.as_deref(), Some("dedicated_server"));
}

#[test]
fn quilt_条件依赖不会把仅客户端模组错误救回() {
    use triage_core::{
        RescueCandidate,
        dependency::{VersionRequirement, profile_rescue_dependencies},
        preflight::{PreflightKind, preflight},
        rescue_dependents,
    };

    let dir = temp_dir("quilt_conditional_dependency");
    let mut profiles = Vec::new();
    const CONDITIONAL: &str = r#"{"id":"client_lib","unless":"server_alt"}"#;
    for (id, environment, dependencies) in [
        (
            "host",
            "dedicated_server",
            format!(r#"[{CONDITIONAL},{{"id":"required_lib"}}]"#),
        ),
        ("server_alt", "dedicated_server", "[]".into()),
        ("client_lib", "client", "[]".into()),
        ("required_lib", "client", "[]".into()),
    ] {
        let raw = format!(
            r#"{{"schema_version":1,"quilt_loader":{{"group":"org.example","id":"{id}","version":"1.0.0","intermediate_mappings":"net.fabricmc:intermediary","depends":{dependencies}}},"minecraft":{{"environment":"{environment}"}}}}"#
        );
        let jar = make_jar(&dir, &format!("{id}.jar"), &[("quilt.mod.json", &raw)]);
        profiles.push(read_profile(&jar));
    }
    std::fs::remove_dir_all(dir).unwrap();
    let kept: Vec<_> = profiles
        .iter()
        .enumerate()
        .filter(|(_, profile)| profile.verdict.requirement == SideRequirement::BothSides)
        .map(|(index, _)| index)
        .collect();
    assert_eq!(kept, [0, 1]);
    assert_eq!(
        profiles[2].verdict.requirement,
        SideRequirement::DisplayOnly
    );
    assert_eq!(
        profiles[3].verdict.requirement,
        SideRequirement::DisplayOnly
    );
    let candidates: Vec<_> = profiles
        .iter()
        .map(|profile| RescueCandidate {
            identities: vec![profile.mod_id.clone()],
            display_name: profile.display_name.clone(),
            depends_on: profile_rescue_dependencies(profile)
                .map(str::to_owned)
                .collect(),
        })
        .collect();
    assert_eq!(
        rescue_dependents(&kept, &candidates).rescued,
        [3],
        "只救回无条件依赖，不把声明了 unless 的目标当成必需项"
    );

    let report = preflight(&[
        profiles[0].clone(),
        profiles[1].clone(),
        profiles[3].clone(),
    ]);
    let [finding] = report.findings.as_slice() else {
        panic!("预检必须保留一条条件依赖的待核对项：{report:?}");
    };
    assert_eq!(finding.kind, PreflightKind::NeedsReview);
    assert_eq!(finding.mod_id, "host");
    assert_eq!(finding.dependency_id, "client_lib");
    assert_eq!(
        finding.requirement,
        Some(VersionRequirement::Unknown(CONDITIONAL.into()))
    );
}

#[test]
fn 无元数据时降级为文件名且不猜结论() {
    let dir = temp_dir("no_meta");
    let jar = make_jar(&dir, "mystery-mod-1.0.jar", &[("readme.txt", "没有元数据")]);

    let (meta, requirement) = classify(&jar);
    assert_eq!(meta.loader, triage_core::Loader::Unknown);
    assert!(meta.origin.is_none(), "应标记为文件名降级");
    assert_eq!(
        requirement,
        SideRequirement::Unresolved,
        "元数据不足时必须交给人，不能猜"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn 损坏文件返回错误而不是崩溃() {
    let dir = temp_dir("broken");
    let path = dir.join("broken.jar");
    std::fs::write(&path, b"not a zip").expect("写入失败");

    let probes = default_probes();
    let result = read_jar(&path, &probes);
    assert!(result.is_err(), "损坏的 jar 应返回错误");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn 内容套了一层目录的_jar_仍能读取() {
    let dir = temp_dir("nested");
    // 有些打包工具会把内容放进一层子目录
    let jar = make_jar(
        &dir,
        "nested-1.0.jar",
        &[(
            "wrapper/fabric.mod.json",
            r#"{"id":"nested","name":"套目录"}"#,
        )],
    );

    let (meta, _) = classify(&jar);
    assert_eq!(meta.mod_id, "nested", "应能穿透外层目录找到元数据");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn 非法_json_经清洗后仍能解析出名称() {
    let dir = temp_dir("dirty_json");
    // 老模组常见：描述里有未转义的 Windows 路径
    let jar = make_jar(
        &dir,
        "dirty-1.0.jar",
        &[(
            "fabric.mod.json",
            r#"{"id":"dirty","name":"脏数据","description":"位于 C:\mods 目录"}"#,
        )],
    );

    let (meta, _) = classify(&jar);
    assert_eq!(meta.mod_id, "dirty");
    assert_eq!(meta.display_name, "脏数据");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn 报告能从真实结果导出() {
    let dir = temp_dir("report");
    let jar = make_jar(
        &dir,
        "jei-1.20.1.jar",
        &[(
            "fabric.mod.json",
            r#"{"id":"jei","name":"JEI","environment":"client"}"#,
        )],
    );

    let profile = read_profile(&jar);
    let summary = triage_core::ScanSummary::tally(std::slice::from_ref(&profile), 42);
    assert_eq!(summary.total, 1);
    assert_eq!(summary.display_only, 1);

    let _ = std::fs::remove_dir_all(&dir);
}

fn read_profile(jar: &Path) -> triage_core::ModProfile {
    let parsed = read_jar(jar, &default_probes()).expect("读取合成 JAR");
    let outcome = evaluate(&parsed.metadata.to_local_input(), &RuleSet::default());
    let verdict = adjudicate(vec![outcome.evidence]);
    let file_name = jar.file_name().unwrap().to_str().unwrap().to_owned();

    triage_core::ModProfile {
        id: file_name.clone(),
        file_name,
        file_path: jar.display().to_string(),
        file_size: std::fs::metadata(jar).unwrap().len(),
        file_sha256: None,
        dependency_details: parsed.metadata.dependency_details.clone(),
        bundled_mods: parsed.metadata.bundled_mods.clone(),
        loader: parsed.metadata.loader,
        descriptor_read: parsed.metadata.origin.is_some(),
        warnings: parsed.warnings.clone(),
        metadata_origin: parsed.metadata.origin.clone(),
        mod_id: parsed.metadata.mod_id.clone(),
        display_name: parsed.metadata.display_name.clone(),
        description: String::new(),
        version: String::new(),
        declared_environment: parsed.metadata.environment.clone(),
        entrypoints: parsed.metadata.entrypoints.clone(),
        dependency_sides: parsed.metadata.dependency_sides.clone(),
        depends_on: triage_core::dependency::rescue_dependency_ids(
            &parsed.metadata.dependency_details,
        )
        .map(str::to_owned)
        .collect(),
        provides: parsed.metadata.provides.clone(),
        nested_jars: parsed.metadata.nested_jars,
        readable: true,
        read_error: None,
        overridden: false,
        verdict,
    }
}

/// P0-2：必须能区分「读不到描述符」与「读到了但没声明任何东西」。
///
/// 这两种情况的 `mod_id`、`loader`、依赖列表会回退成同一组默认值，
/// 只看结论数据完全不可区分——正是这个不可区分性让 SPC 出过合并 bug。
#[test]
fn 无描述符的_jar_会带上降级警告() {
    let dir = temp_dir("nodescriptor");
    // 一个只有 class 文件、没有元数据的 jar
    let jar = make_jar(
        &dir,
        "mystery-1.0.jar",
        &[("com/example/Main.class", "not really a class")],
    );

    let parsed = read_jar(&jar, &default_probes()).expect("jar 能打开");
    assert!(
        parsed.metadata.origin.is_none(),
        "没有描述符时 origin 必须是 None，这是 descriptor_read 的推导依据"
    );
    assert!(
        parsed.warnings.iter().any(|w| w.contains("改用文件名推断")),
        "必须留下「降级为文件名推断」的现场证据，实际警告：{:?}",
        parsed.warnings
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// 有描述符时 `origin` 必须存在，且**不该**带降级警告。
///
/// 两条一起断言才叫「可区分」：只断言一个有 origin、不断言另一个没有警告，
/// 就可能出现「两者都带警告」的假可区分。
#[test]
fn 有描述符的_jar_不带降级警告() {
    let dir = temp_dir("withdescriptor");
    let jar = make_jar(
        &dir,
        "jei-1.20.1.jar",
        &[(
            "fabric.mod.json",
            r#"{"id":"jei","name":"JEI","environment":"client"}"#,
        )],
    );

    let parsed = read_jar(&jar, &default_probes()).expect("jar 能打开");
    assert_eq!(parsed.metadata.origin.as_deref(), Some("fabric.mod.json"));
    assert!(
        !parsed.warnings.iter().any(|w| w.contains("改用文件名推断")),
        "读到描述符时不该出现降级警告，实际：{:?}",
        parsed.warnings
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// P3-13：嵌套模组只计数，不展开判定。
#[test]
fn 统计任意路径嵌套jar以保守预检依赖() {
    let dir = temp_dir("nested");
    let jar = make_jar(
        &dir,
        "host.jar",
        &[
            ("fabric.mod.json", r#"{"id":"host"}"#),
            ("META-INF/jars/lib-a.jar", "inner a"),
            ("META-INF/jars/lib-b.jar", "inner b"),
            // 未展开时无法判断用途，任意路径 JAR 都保守视为可能的内嵌提供者。
            ("assets/other.jar", "not parsed"),
        ],
    );

    let parsed = read_jar(&jar, &default_probes()).expect("jar 能打开");
    assert_eq!(
        parsed.metadata.nested_jars, 3,
        "保守统计任意路径 JAR，且不展开内部内容"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// 大写扩展名也要算进嵌套模组（真实 jar 里确实存在 `.JAR`）。
#[test]
fn 嵌套模组统计不区分大小写() {
    let dir = temp_dir("nestedcase");
    let jar = make_jar(
        &dir,
        "host2.jar",
        &[
            ("fabric.mod.json", r#"{"id":"host2"}"#),
            ("META-INF/jars/LIB.JAR", "upper"),
        ],
    );

    let parsed = read_jar(&jar, &default_probes()).expect("jar 能打开");
    assert_eq!(parsed.metadata.nested_jars, 1);

    let _ = std::fs::remove_dir_all(&dir);
}

/// 残桩元数据不能遮蔽同 jar 里内容齐全的另一份。
///
/// 「混血 jar」在真实整合包里很常见：打包工具合并、模组作者从 Forge 迁到
/// Fabric 时保留旧文件、以及大量 `mcmod.info` + `fabric.mod.json` 并存的老包。
///
/// 曾经的实现是「第一个 parse 返回 Some 就 return」，而四个探测器对空壳内容
/// 都返回 Some。于是这个 jar 会被判成 Forge + 空 mod_id：
/// - 用户对该模组的改判彻底失效（scanner 见空 ID 就跳过）
/// - 加载器判错污染底座投票
/// - `descriptor_read = true` 把「读到一个空壳」伪装成「读到了但没声明」
#[test]
fn 残桩元数据不会遮蔽真实元数据() {
    let dir = temp_dir("stub");
    let jar = make_jar(
        &dir,
        "hybrid.jar",
        &[
            // 只有 license，没有 [[mods]]——探测器仍会返回 Some（空壳）
            (
                "META-INF/mods.toml",
                "modLoader = \"javafml\"\nloaderVersion = \"[47,)\"\nlicense = \"MIT\"\n",
            ),
            // 真正的内容在这里
            (
                "fabric.mod.json",
                r#"{"id":"realmod","name":"真正的名字","environment":"client"}"#,
            ),
        ],
    );

    let parsed = read_jar(&jar, &default_probes()).expect("jar 能打开");
    assert_eq!(
        parsed.metadata.mod_id, "realmod",
        "残桩 mods.toml 不能遮蔽内容齐全的 fabric.mod.json"
    );
    assert_eq!(
        parsed.metadata.loader,
        triage_core::Loader::Fabric,
        "加载器要跟着真实元数据走，不能跟着残桩走"
    );
    assert!(
        parsed
            .warnings
            .iter()
            .any(|w| w.contains("残桩") || w.contains("没有任何标识字段")),
        "跳过残桩时要留下警告，否则排查时没有任何线索：{:?}",
        parsed.warnings
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// 两份元数据都有效时，按信息量择优（有 ID 的胜出）。
#[test]
fn 多份有效元数据按信息量择优() {
    let dir = temp_dir("pick");
    let jar = make_jar(
        &dir,
        "multi.jar",
        &[
            // 有 id 但只有 id
            ("fabric.mod.json", r#"{"id":"fabric-side"}"#),
            // 有 id + 名字 + 版本 + 描述，信息量更大
            (
                "META-INF/neoforge.mods.toml",
                "modLoader = \"javafml\"\nloaderVersion = \"[1,)\"\nlicense = \"MIT\"\n\
                 [[mods]]\nmodId = \"neo-side\"\ndisplayName = \"NEO\"\nversion = \"2.0\"\n\
                 description = \"描述\"\n",
            ),
        ],
    );

    let parsed = read_jar(&jar, &default_probes()).expect("jar 能打开");
    assert_eq!(
        parsed.metadata.mod_id, "neo-side",
        "信息量更大的那份应当胜出（有 ID + 名字 + 版本 + 描述）"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
