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
