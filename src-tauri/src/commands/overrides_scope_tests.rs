//! 改判命令从真实扫描档案提取作用域上下文。
use super::*;

fn entry(scope: OverrideScope) -> OverrideEntry {
    OverrideEntry {
        mod_id: "example".into(),
        requirement: SideRequirement::BothSides,
        scope,
        mod_version: None,
        loader: None,
        file_sha256: None,
        note: String::new(),
        created_at: String::new(),
        last_used_at: None,
    }
}

fn profile() -> ModProfile {
    serde_json::from_value(serde_json::json!({
        "id":"file-1", "file_name":"example.jar", "file_path":"example.jar", "file_size":1,
        "loader":"fabric", "metadata_origin":"fabric.mod.json", "descriptor_read":true,
        "warnings":[], "mod_id":"example", "display_name":"示例", "description":"", "version":"1.2.0",
        "declared_environment":null, "entrypoints":[], "dependency_sides":[], "nested_jars":0,
        "readable":true, "read_error":null, "overridden":false,
        "verdict":{"requirement":"unresolved","supporting":[],"dissenting":[],"inconclusive":[]}
    })).unwrap()
}

#[test]
fn 默认版本作用域从唯一档案提取且不补成全版本() {
    let record = scoped_entry(
        entry(OverrideScope::default()),
        &[profile()],
        Some("file-1"),
    )
    .unwrap();
    assert_eq!(record.mod_version.as_deref(), Some("1.2.0"));
    assert_eq!(record.loader, Some(Loader::Fabric));
    assert_eq!(record.scope, OverrideScope::VersionLoader);
    assert!(scoped_entry(entry(OverrideScope::default()), &[], None).is_err());
}

#[test]
fn 版本加载器未知或同标识多文件必须明确补全() {
    let mut missing = profile();
    missing.version.clear();
    assert!(scoped_entry(entry(OverrideScope::VersionLoader), &[missing], None).is_err());
    let mut missing = profile();
    missing.loader = Loader::Unknown;
    assert!(scoped_entry(entry(OverrideScope::VersionLoader), &[missing], None).is_err());
    assert!(
        scoped_entry(
            entry(OverrideScope::VersionLoader),
            &[profile(), profile()],
            None
        )
        .is_err()
    );
}

#[test]
fn 文件作用域拒绝时间戳而显式全版本无需档案() {
    let mut file = entry(OverrideScope::File);
    file.file_sha256 = Some("mtime-123".into());
    assert!(scoped_entry(file, &[profile()], Some("file-1")).is_err());
    let all = scoped_entry(entry(OverrideScope::All), &[], None).unwrap();
    assert_eq!(all.scope, OverrideScope::All);
}
