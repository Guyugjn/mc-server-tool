//! 改判作用域兼容性与精确度优先级。

use std::collections::HashSet;
use std::sync::atomic::AtomicUsize;
use triage_config::{OverrideEntry, OverrideScope, OverrideTable};
use triage_core::{Loader, SideRequirement};

fn entry(scope: OverrideScope, requirement: SideRequirement) -> OverrideEntry {
    OverrideEntry {
        mod_id: "example".into(),
        requirement,
        scope,
        mod_version: Some("1.2.0".into()),
        loader: Some(Loader::Fabric),
        file_sha256: Some("a".repeat(64)),
        note: String::new(),
        created_at: String::new(),
        last_used_at: None,
    }
}

#[test]
fn 新建默认限定版本但旧记录按全版本读取() {
    assert_eq!(OverrideScope::default(), OverrideScope::VersionLoader);
    for json in [
        r#"[{"mod_id":"example","requirement":"both-sides"}]"#,
        r#"{"example":{"requirement":"both-sides"}}"#,
    ] {
        let table: OverrideTable = serde_json::from_str(json).unwrap();
        let record = table.get("example").unwrap();
        assert_eq!(record.scope, OverrideScope::All);
        assert_eq!(
            table.resolve("example", "9", Loader::Forge, None),
            Some(record)
        );
        assert!(serde_json::to_value(&table).unwrap().is_array());
    }
}

#[test]
fn 同标识多记录按文件版本加载器及全版本依次匹配() {
    let mut table = OverrideTable::default();
    table.insert(entry(OverrideScope::All, SideRequirement::BothSides));
    table.insert(entry(
        OverrideScope::VersionLoader,
        SideRequirement::Unresolved,
    ));
    table.insert(entry(OverrideScope::File, SideRequirement::DisplayOnly));
    assert_eq!(table.len(), 3);
    assert_eq!(
        table
            .resolve("example", "1.2.0", Loader::Fabric, Some(&"A".repeat(64)))
            .unwrap()
            .scope,
        OverrideScope::File
    );
    assert_eq!(
        table
            .resolve("example", "1.2.0", Loader::Fabric, Some(&"b".repeat(64)))
            .unwrap()
            .scope,
        OverrideScope::VersionLoader
    );
    assert_eq!(
        table
            .resolve("example", "2", Loader::Fabric, None)
            .unwrap()
            .scope,
        OverrideScope::All
    );
    assert_eq!(
        table
            .resolve("example", "1.2.0", Loader::Forge, None)
            .unwrap()
            .scope,
        OverrideScope::All
    );
    let back: OverrideTable =
        serde_json::from_value(serde_json::to_value(&table).unwrap()).unwrap();
    assert_eq!(back.len(), 3);
}

#[test]
fn 信息不足明确拒绝且绝不宽化() {
    let mut record = entry(OverrideScope::VersionLoader, SideRequirement::DisplayOnly);
    record.mod_version = None;
    assert!(record.validate_scope().is_err());
    let mut table = OverrideTable::default();
    table.insert(record.clone());
    assert!(table.resolve("example", "", Loader::Fabric, None).is_none());
    assert!(table.get("example").is_none());
    assert!(serde_json::from_value::<OverrideTable>(serde_json::json!([record])).is_err());
    record.mod_version = Some("1".into());
    record.loader = Some(Loader::Unknown);
    assert!(record.validate_scope().is_err());
    record.scope = OverrideScope::File;
    for hash in [None, Some("mtime-123".into()), Some("x".repeat(64))] {
        record.file_sha256 = hash;
        assert!(record.validate_scope().is_err());
    }
}

#[test]
fn 删除单记录后按剩余作用域回退且旧删除仍删除整个标识() {
    let mut table = OverrideTable::default();
    let file = entry(OverrideScope::File, SideRequirement::DisplayOnly);
    let key = file.record_key();
    table.insert(file);
    table.insert(entry(OverrideScope::All, SideRequirement::BothSides));
    assert!(table.remove_record(&key));
    assert_eq!(
        table
            .resolve("example", "1.2.0", Loader::Fabric, Some(&"a".repeat(64)))
            .unwrap()
            .scope,
        OverrideScope::All
    );
    assert!(table.remove("example"));
    assert!(table.is_empty());
}

#[test]
fn 备注与命中时间只在精确记录内保留() {
    let mut table = OverrideTable::default();
    let mut all = entry(OverrideScope::All, SideRequirement::BothSides);
    all.note = "全部版本依据".into();
    table.insert(all);
    let scoped = entry(OverrideScope::VersionLoader, SideRequirement::DisplayOnly);
    let scoped = table.upsert_keeping_note(scoped);
    assert_eq!(scoped.note, "", "精确记录不能继承全版本备注");
    let mut scoped = scoped;
    scoped.note = "当前版本依据".into();
    let key = scoped.record_key();
    table.upsert_keeping_note(scoped);
    let saved = table.upsert_keeping_note(entry(
        OverrideScope::VersionLoader,
        SideRequirement::BothSides,
    ));
    assert_eq!(saved.note, "当前版本依据");
    table.touch_records(&HashSet::from([key.as_str()]), "今天", &AtomicUsize::new(0));
    assert_eq!(
        table.get_record(&key).unwrap().last_used_at.as_deref(),
        Some("今天")
    );
    assert!(table.get("example").unwrap().last_used_at.is_none());
}

#[test]
fn 版本与标识包含分隔符不会碰撞() {
    let mut left = entry(OverrideScope::VersionLoader, SideRequirement::BothSides);
    let mut right = left.clone();
    left.mod_id = "a|b".into();
    left.mod_version = Some("c".into());
    right.mod_id = "a".into();
    right.mod_version = Some("b|c".into());
    assert_ne!(left.record_key(), right.record_key());
}
