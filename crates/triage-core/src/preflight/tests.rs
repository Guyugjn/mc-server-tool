use super::*;
use crate::dependency::{BundledMod, DependencyRelation, VersionDialect, VersionRequirement};
use crate::{Loader, Verdict};

fn profile(id: &str, version: &str) -> ModProfile {
    ModProfile {
        id: format!("{id}.jar"),
        file_name: format!("{id}.jar"),
        file_path: format!("/{id}.jar"),
        file_size: 10,
        file_sha256: None,
        loader: Loader::Fabric,
        metadata_origin: Some("fabric.mod.json".into()),
        descriptor_read: true,
        warnings: vec![],
        mod_id: id.into(),
        display_name: id.into(),
        description: String::new(),
        version: version.into(),
        declared_environment: None,
        entrypoints: vec![],
        dependency_sides: vec![],
        depends_on: vec![],
        dependency_details: vec![],
        bundled_mods: vec![],
        provides: vec![],
        nested_jars: 0,
        readable: true,
        read_error: None,
        overridden: false,
        verdict: Verdict {
            requirement: crate::SideRequirement::Unresolved,
            supporting: vec![],
            dissenting: vec![],
            inconclusive: vec![],
        },
    }
}
fn required(id: &str, requirement: VersionRequirement) -> DependencyDetail {
    DependencyDetail {
        mod_id: id.into(),
        owner_mod_id: None,
        relation: DependencyRelation::Required,
        requirement,
        dialect: VersionDialect::Fabric,
        side: None,
    }
}
fn range(raw: &str) -> VersionRequirement {
    VersionRequirement::All(vec![raw.into()])
}

#[test]
fn 硬依赖缺失与明确版本错误可区分且不改输入() {
    let mut host = profile("host", "1");
    host.dependency_details = vec![
        required("absent", VersionRequirement::Any),
        required("lib", range(">=2")),
    ];
    let profiles = vec![host, profile("lib", "1")];
    let before = serde_json::to_value(&profiles).unwrap();
    let report = preflight(&profiles);
    assert_eq!(
        report.findings.iter().map(|f| &f.kind).collect::<Vec<_>>(),
        vec![
            &PreflightKind::MissingRequired,
            &PreflightKind::VersionMismatch
        ]
    );
    assert_eq!(serde_json::to_value(&profiles).unwrap(), before);
}
#[test]
fn fabric零主版本兼容范围不产生版本告警() {
    let mut host = profile("host", "1");
    host.dependency_details = vec![required("lib", range("^0.2.3"))];
    assert_eq!(
        preflight(&[host, profile("lib", "0.3.0")]).findings.len(),
        0
    );
}

#[test]
fn 软依赖及客户端依赖不报缺失() {
    let mut host = profile("host", "1");
    let mut soft = required("soft", VersionRequirement::Any);
    soft.relation = DependencyRelation::Recommended;
    let mut client = required("client", VersionRequirement::Any);
    client.side = Some("CLIENT".into());
    host.dependency_details = vec![soft, client];
    assert_eq!(preflight(&[host]).findings.len(), 0);
}
#[test]
fn 别名满足存在性但不能套用宿主版本() {
    let mut host = profile("host", "1");
    let mut library = profile("library", "99");
    library.provides.push("alias".into());
    host.dependency_details
        .push(required("alias", VersionRequirement::Any));
    assert_eq!(
        preflight(&[host.clone(), library.clone()]).findings.len(),
        0
    );
    host.dependency_details = vec![required("alias", range(">=2"))];
    assert_eq!(
        preflight(&[host, library]).findings[0].kind,
        PreflightKind::NeedsReview
    );
}
#[test]
fn 平台未知版本及嵌套jar均不报确定缺失() {
    let mut host = profile("host", "1");
    host.dependency_details = vec![
        required("minecraft", range(">=1.20")),
        required("inner", VersionRequirement::Any),
    ];
    host.nested_jars = 1;
    let report = preflight(&[host]);
    assert_eq!(report.findings.len(), 2);
    assert!(
        report
            .findings
            .iter()
            .all(|f| f.kind == PreflightKind::NeedsReview)
    );
    assert!(!report.findings[0].unconfirmed_provider_absence);
    assert!(report.findings[1].unconfirmed_provider_absence);
}

#[test]
fn 只标识未见提供者的必需服务端依赖为待核对缺口() {
    let mut host = profile("host", "1");
    let mut client = required("guide", VersionRequirement::Any);
    client.side = Some("CLIENT".into());
    let mut unknown_side = required("unknown", VersionRequirement::Any);
    unknown_side.side = Some("未知".into());
    let mut conflict = required("conflict", VersionRequirement::Any);
    conflict.relation = DependencyRelation::Conflicts;
    host.dependency_details = vec![
        required("guide", VersionRequirement::Any),
        client,
        unknown_side,
        conflict,
        required("mismatch", range(">2")),
    ];
    let profiles = vec![host, profile("mismatch", "1")];
    let known = preflight(&profiles);
    assert_eq!(known.findings[0].kind, PreflightKind::MissingRequired);
    assert!(
        known
            .findings
            .iter()
            .all(|f| !f.unconfirmed_provider_absence)
    );

    let mut incomplete = profile("unrelated", "1");
    incomplete.nested_jars = 1;
    let report = preflight(&[profiles[0].clone(), profiles[1].clone(), incomplete.clone()]);
    assert!(
        report
            .findings
            .iter()
            .all(|f| f.kind == PreflightKind::NeedsReview)
    );
    assert_eq!(
        report
            .findings
            .iter()
            .filter(|f| f.unconfirmed_provider_absence)
            .map(|f| f.dependency_id.as_str())
            .collect::<Vec<_>>(),
        ["guide"]
    );

    incomplete.provides.push("guide".into());
    let report = preflight(&[profiles[0].clone(), profiles[1].clone(), incomplete]);
    assert!(
        report
            .findings
            .iter()
            .all(|f| !f.unconfirmed_provider_absence)
    );
}

const SAMPLE_PLATFORM: PlatformVersions<'_> = PlatformVersions {
    game_version: Some("1.21.1"),
    loader: Some(Loader::NeoForge),
    loader_version: Some("21.1.241"),
};

fn maven_required(id: &str, expression: &str) -> DependencyDetail {
    DependencyDetail {
        dialect: VersionDialect::Maven,
        ..required(id, range(expression))
    }
}

#[test]
fn 平台仅消除已选游戏与同加载器的已证实满足项() {
    let mut host = profile("host", "1");
    host.nested_jars = 1;
    host.dependency_details = vec![
        maven_required("minecraft", "[1.21.1]"),
        maven_required("neoforge", "[21.1.169,)"),
        maven_required("minecraft", "1.21.1"),
        maven_required("neoforge", "[21.2,)"),
        required("fabricloader", VersionRequirement::Any),
        maven_required("forge", "[21.1.169,)"),
        required("java", range(">=21")),
    ];
    let mut misleading = profile("not_fabric", "99");
    misleading.provides.push("fabricloader".into());
    let report = preflight_with_platform(&[host, misleading], SAMPLE_PLATFORM);
    let found = report
        .findings
        .iter()
        .map(|f| {
            (
                f.dependency_id.as_str(),
                &f.kind,
                f.platform_version.as_deref(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        found,
        [
            ("minecraft", &PreflightKind::NeedsReview, Some("1.21.1")),
            (
                "neoforge",
                &PreflightKind::VersionMismatch,
                Some("21.1.241")
            ),
            ("fabricloader", &PreflightKind::NeedsReview, None),
            ("forge", &PreflightKind::NeedsReview, None),
            ("java", &PreflightKind::NeedsReview, None),
        ]
    );
    assert!(
        report
            .findings
            .iter()
            .all(|f| f.is_platform && f.related_profiles.is_empty())
    );
}

#[test]
fn 平台冲突只有证实未命中才可隐藏且未知侧别不能被吞掉() {
    let mut host = profile("host", "1");
    let mut known_conflict = maven_required("neoforge", "[21.1,21.2)");
    known_conflict.relation = DependencyRelation::Breaks;
    let mut irrelevant_conflict = maven_required("neoforge", "[21.2,)");
    irrelevant_conflict.relation = DependencyRelation::Conflicts;
    let mut unknown_conflict = maven_required("neoforge", "[21.2-beta,)");
    unknown_conflict.relation = DependencyRelation::Conflicts;
    let mut unknown_side = maven_required("minecraft", "[1.21.1]");
    unknown_side.side = Some("UNSPECIFIED".into());
    let mut unknown_relation = maven_required("minecraft", "[1.21.1]");
    unknown_relation.relation = DependencyRelation::Unknown;
    host.dependency_details = vec![
        known_conflict,
        irrelevant_conflict,
        unknown_conflict,
        unknown_side,
        unknown_relation,
    ];
    let report = preflight_with_platform(&[host], SAMPLE_PLATFORM);
    assert_eq!(
        report.findings.iter().map(|f| &f.kind).collect::<Vec<_>>(),
        [
            &PreflightKind::DeclaredConflict,
            &PreflightKind::NeedsReview,
            &PreflightKind::NeedsReview,
            &PreflightKind::NeedsReview,
        ]
    );
}

#[test]
fn 自动选择加载器版本和未选加载器均不冒充已知版本() {
    let mut host = profile("host", "1");
    host.dependency_details = vec![
        maven_required("minecraft", "[1.21.1]"),
        maven_required("neoforge", "[21.1.169,)"),
    ];
    for platform in [
        PlatformVersions {
            loader_version: None,
            ..SAMPLE_PLATFORM
        },
        PlatformVersions {
            loader: Some(Loader::Unknown),
            ..SAMPLE_PLATFORM
        },
        PlatformVersions {
            loader_version: Some("  "),
            ..SAMPLE_PLATFORM
        },
    ] {
        let report = preflight_with_platform(std::slice::from_ref(&host), platform);
        assert_eq!(report.findings.len(), 1);
        assert_eq!(report.findings[0].dependency_id, "neoforge");
        assert_eq!(report.findings[0].kind, PreflightKind::NeedsReview);
        assert_eq!(report.findings[0].platform_version, None);
    }
}
#[test]
fn 旧扫描与未知版本保持待核对() {
    let mut old = profile("old", "1");
    old.depends_on.push("lib".into());
    let mut value = serde_json::to_value(&old).unwrap();
    for field in ["dependency_details", "bundled_mods", "file_sha256"] {
        value.as_object_mut().unwrap().remove(field);
    }
    let old: ModProfile = serde_json::from_value(value).unwrap();
    assert_eq!(old.dependency_details.len(), 0);
    assert_eq!(old.bundled_mods.len(), 0);
    assert!(old.file_sha256.is_none());
    assert_eq!(
        preflight(&[old]).findings[0].kind,
        PreflightKind::NeedsReview
    );
    let mut host = profile("host", "1");
    host.dependency_details.push(required("lib", range(">=2")));
    assert_eq!(
        preflight(&[host, profile("lib", "${file.jarVersion}")]).findings[0].kind,
        PreflightKind::NeedsReview
    );
}
#[test]
fn 不同文件重复id与同jar多模组分别处理() {
    let mut first = profile("a", "1");
    let mut second = profile("a", "2");
    second.id = "a2.jar".into();
    assert_eq!(
        preflight(&[first.clone(), second]).findings[0].kind,
        PreflightKind::DuplicateId
    );
    first.bundled_mods.push(BundledMod {
        mod_id: "b".into(),
        version: "3".into(),
    });
    first.dependency_details.push(required("b", range(">=2")));
    assert_eq!(preflight(&[first]).findings.len(), 0);
}
#[test]
fn 冲突关系不等于缺依赖() {
    let mut host = profile("host", "1");
    let mut dep = required("bad", range("1.x"));
    dep.relation = DependencyRelation::Breaks;
    host.dependency_details.push(dep);
    assert_eq!(preflight(std::slice::from_ref(&host)).findings.len(), 0);
    assert_eq!(
        preflight(&[host, profile("bad", "1.2")]).findings[0].kind,
        PreflightKind::DeclaredConflict
    );
}
#[test]
fn 未识别约束绝不冒充版本不满足() {
    let mut host = profile("host", "1");
    host.dependency_details
        .push(required("lib", range(">=2-beta <1")));
    assert_eq!(
        preflight(&[host, profile("lib", "3")]).findings[0].kind,
        PreflightKind::NeedsReview
    );
}
