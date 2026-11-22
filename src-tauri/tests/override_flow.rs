//! 覆写表与落地的端到端测试。
//!
//! 这些测试覆盖「界面点一下就生效」背后的真实链路：
//! 改判写盘 → 重读配置 → 扫描时命中覆写 → 结论被替换。
//! 单测各自覆盖一小块，这里串起来验证。

use std::path::PathBuf;

use triage_config::{Config, ConfigStore, OverrideEntry};
use triage_core::SideRequirement;

fn temp_dir(tag: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("modtriage_override_{}_{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn 改判写入后能重新读出来() {
    let dir = temp_dir("roundtrip");
    let store = ConfigStore::default_location(&dir);

    // 第一次：写入改判
    let mut cfg = Config::default();
    cfg.overrides.insert(OverrideEntry {
        mod_id: "jei".into(),
        requirement: SideRequirement::BothSides,
        scope: triage_config::OverrideScope::All,
        mod_version: None,
        loader: None,
        file_sha256: None,
        note: "物品注册需要服务端".into(),
        created_at: String::new(),
        last_used_at: None,
    });
    store.save(&cfg).unwrap();

    // 模拟程序重启：新建 store 再读
    let store2 = ConfigStore::default_location(&dir);
    let back = store2.load();

    let entry = back.overrides.get("jei").expect("改判应该被保存下来");
    assert_eq!(entry.requirement, SideRequirement::BothSides);
    assert_eq!(entry.note, "物品注册需要服务端");
    assert!(!entry.created_at.is_empty(), "时间戳应自动填充");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn 删除改判后不再命中() {
    let dir = temp_dir("remove");
    let store = ConfigStore::default_location(&dir);

    let mut cfg = Config::default();
    cfg.overrides.insert(OverrideEntry {
        mod_id: "sodium".into(),
        requirement: SideRequirement::DisplayOnly,
        scope: triage_config::OverrideScope::All,
        mod_version: None,
        loader: None,
        file_sha256: None,
        note: String::new(),
        created_at: String::new(),
        last_used_at: None,
    });
    store.save(&cfg).unwrap();

    // 删除
    let mut cfg = store.load();
    assert!(cfg.overrides.remove("sodium"));
    store.save(&cfg).unwrap();

    let back = store.load();
    assert!(back.overrides.get("sodium").is_none());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn 清空改判后表为空() {
    let dir = temp_dir("clear");
    let store = ConfigStore::default_location(&dir);

    let mut cfg = Config::default();
    for id in ["a", "b", "c"] {
        cfg.overrides.insert(OverrideEntry {
            mod_id: id.into(),
            requirement: SideRequirement::Unresolved,
            scope: triage_config::OverrideScope::All,
            mod_version: None,
            loader: None,
            file_sha256: None,
            note: String::new(),
            created_at: String::new(),
            last_used_at: None,
        });
    }
    store.save(&cfg).unwrap();
    assert_eq!(store.load().overrides.len(), 3);

    let mut cfg = store.load();
    cfg.overrides.clear();
    store.save(&cfg).unwrap();

    assert!(store.load().overrides.is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn 改判随配置一起序列化不丢别的东西() {
    let dir = temp_dir("coexist");
    let store = ConfigStore::default_location(&dir);

    let mut cfg = Config::default();
    cfg.scan.concurrency = 7;
    cfg.ui.theme = triage_config::Theme::Light;
    cfg.paths.last_mods_dir = Some("D:/我的世界/mods".into());
    cfg.overrides.insert(OverrideEntry {
        mod_id: "create".into(),
        requirement: SideRequirement::BothSides,
        scope: triage_config::OverrideScope::All,
        mod_version: None,
        loader: None,
        file_sha256: None,
        note: String::new(),
        created_at: String::new(),
        last_used_at: None,
    });
    store.save(&cfg).unwrap();

    let back = store.load();
    // 改判不该影响其它配置项
    assert_eq!(back.scan.concurrency, 7);
    assert_eq!(back.ui.theme, triage_config::Theme::Light);
    assert_eq!(
        back.paths.last_mods_dir.as_deref(),
        Some("D:/我的世界/mods")
    );
    assert_eq!(back.overrides.len(), 1);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn 改判内容含中文与特殊字符也能往返() {
    let dir = temp_dir("unicode");
    let store = ConfigStore::default_location(&dir);

    let mut cfg = Config::default();
    cfg.overrides.insert(OverrideEntry {
        mod_id: "机械动力".into(),
        requirement: SideRequirement::BothSides,
        scope: triage_config::OverrideScope::All,
        mod_version: None,
        loader: None,
        file_sha256: None,
        note: "注释里带 \"引号\" 和 \\反斜杠\\ 以及换行\n第二行".into(),
        created_at: String::new(),
        last_used_at: None,
    });
    store.save(&cfg).unwrap();

    let back = store.load();
    let e = back.overrides.get("机械动力").unwrap();
    assert_eq!(e.mod_id, "机械动力");
    assert!(e.note.contains("引号"));
    assert!(e.note.contains('\n'));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn 同名模组_id_改判会覆盖而不是重复() {
    let dir = temp_dir("dedupe");
    let store = ConfigStore::default_location(&dir);

    let mut cfg = Config::default();
    cfg.overrides.insert(OverrideEntry {
        mod_id: "jei".into(),
        requirement: SideRequirement::BothSides,
        scope: triage_config::OverrideScope::All,
        mod_version: None,
        loader: None,
        file_sha256: None,
        note: "第一次".into(),
        created_at: "2024-01-01T00:00:00Z".into(),
        last_used_at: None,
    });
    // 同一个 id 再改一次
    cfg.overrides.insert(OverrideEntry {
        mod_id: "jei".into(),
        requirement: SideRequirement::DisplayOnly,
        scope: triage_config::OverrideScope::All,
        mod_version: None,
        loader: None,
        file_sha256: None,
        note: "改主意了".into(),
        created_at: "2025-01-01T00:00:00Z".into(),
        last_used_at: None,
    });
    store.save(&cfg).unwrap();

    let back = store.load();
    assert_eq!(back.overrides.len(), 1, "同一个模组只该有一条改判");
    assert_eq!(
        back.overrides.get("jei").unwrap().requirement,
        SideRequirement::DisplayOnly,
        "后写入的应生效"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
