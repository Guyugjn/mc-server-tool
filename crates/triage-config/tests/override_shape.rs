//! 覆写表的序列化形状。
//!
//! 这条测试是为一个真实 bug 加的：`OverrideTable` 内部是 `BTreeMap`，
//! 用 `#[serde(transparent)]` 时序列化成 JSON **对象**
//! `{"jei": {...}}`，而前端按 **数组** `[{...}]` 使用，
//! 于是 `overrides.map(...)` 在运行时抛 "not a function"。
//!
//! 这个错误只在「有覆写记录」时才触发——空表时前端读到的是 `{}`，
//! `.map` 依然不是函数，但因为很多地方对空数组有短路判断
//! （`if (arr.length === 0) return`），反而掩盖了问题。
//!
//! 现在改成 from/into Vec，形状固定为数组。

use triage_config::{Config, OverrideEntry};
use triage_core::SideRequirement;

fn entry(id: &str, req: SideRequirement) -> OverrideEntry {
    OverrideEntry {
        mod_id: id.into(),
        requirement: req,
        scope: triage_config::OverrideScope::All,
        mod_version: None,
        loader: None,
        file_sha256: None,
        note: String::new(),
        created_at: "2026-10-30T06:17:19Z".into(),
        // 新字段：最近一次扫描命中该改判的时刻。这里造的是「尚未命中」的状态
        last_used_at: None,
    }
}

#[test]
fn 有条目时序列化成数组() {
    let mut cfg = Config::default();
    cfg.overrides
        .insert(entry("sodium", SideRequirement::BothSides));

    let v: serde_json::Value = serde_json::to_value(&cfg).unwrap();
    let o = &v["overrides"];

    assert!(o.is_array(), "overrides 必须是数组，实际是 {o}");
    assert_eq!(o.as_array().unwrap().len(), 1);
    assert_eq!(o[0]["mod_id"], "sodium");
    assert_eq!(o[0]["requirement"], "both-sides");
}

#[test]
fn 空表序列化成空数组而不是空对象() {
    let cfg = Config::default();
    let v: serde_json::Value = serde_json::to_value(&cfg).unwrap();
    let o = &v["overrides"];

    assert!(o.is_array(), "空表也必须是数组，实际是 {o}");
    assert_eq!(o.as_array().unwrap().len(), 0);
}

#[test]
fn 数组能读回成覆写表() {
    let json = r#"[
      {"mod_id":"jei","requirement":"both-sides","note":"","created_at":"2026-01-01T00:00:00Z"},
      {"mod_id":"sodium","requirement":"display-only","note":"","created_at":"2026-01-02T00:00:00Z"}
    ]"#;

    let list: Vec<OverrideEntry> = serde_json::from_str(json).unwrap();
    let table: triage_config::OverrideTable = list.into();

    assert_eq!(table.len(), 2);
    assert_eq!(
        table.get("jei").unwrap().requirement,
        SideRequirement::BothSides
    );
    assert_eq!(
        table.get("sodium").unwrap().requirement,
        SideRequirement::DisplayOnly
    );
}

#[test]
fn 整个配置往返不丢覆写() {
    let mut cfg = Config::default();
    cfg.overrides
        .insert(entry("create", SideRequirement::BothSides));
    cfg.overrides
        .insert(entry("iris", SideRequirement::DisplayOnly));

    let text = serde_json::to_string(&cfg).unwrap();
    let back: Config = serde_json::from_str(&text).unwrap();

    assert_eq!(back.overrides.len(), 2);
    assert_eq!(
        back.overrides.get("create").unwrap().requirement,
        SideRequirement::BothSides
    );
}

#[test]
fn 空数组也能读回() {
    let table: triage_config::OverrideTable = Vec::<OverrideEntry>::new().into();
    assert_eq!(table.len(), 0, "空表不该含任何条目");
}

#[test]
fn 旧的空对象格式仍然能读() {
    // 兼容性：旧版本的配置文件里 overrides 可能是 `{}`。
    // 用 from/into Vec 后，`{}` 会解析失败——但 Config 带 #[serde(default)]，
    // 所以整个字段会回退到默认值（空表），不会让配置整体失效。
    let old = r#"{
      "version": 2,
      "overrides": {}
    }"#;

    let cfg: Config = serde_json::from_str(old).unwrap();
    // 关键：不 panic，且覆写表可用
    assert_eq!(cfg.overrides.len(), 0, "默认配置不该带覆写");
}
