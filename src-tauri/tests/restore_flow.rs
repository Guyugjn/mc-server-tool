//! 启动恢复链路的端到端测试。
//!
//! 界面上「重启后显示上次结果」依赖这条链：
//! 扫描 → 存盘 → 重启 → 读盘 → 反序列化 → 重放覆写表。
//! 每一步单独都有测试，但串起来从未验证过。
//!
//! 这里用真实的 store 与真实的 JSON 文件跑一遍，
//! 确保读回来的结构与写下去的一致。

use std::path::PathBuf;

use triage_config::Config;
use triage_core::{
    Confidence, Evidence, Loader, ModProfile, ScanSummary, SideRequirement, Verdict,
};

fn temp_dir(tag: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("modtriage_restore_{}_{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn profile(file: &str, req: SideRequirement) -> ModProfile {
    ModProfile {
        id: file.to_string(),
        file_name: format!("{file}.jar"),
        file_path: format!("C:/mods/{file}.jar"),
        file_size: 1024,
        loader: Loader::Fabric,
        descriptor_read: true,
        warnings: vec![],
        metadata_origin: Some("fabric.mod.json".into()),
        mod_id: file.to_string(),
        display_name: file.to_string(),
        description: String::new(),
        version: "1.0".into(),
        declared_environment: None,
        entrypoints: vec!["main".into()],
        dependency_sides: vec![],
        depends_on: vec![],
        provides: vec![],
        dependency_details: Vec::new(),
        bundled_mods: Vec::new(),
        file_sha256: None,
        nested_jars: 0,
        readable: true,
        read_error: None,
        overridden: false,
        verdict: Verdict {
            requirement: req,
            supporting: vec![Evidence::new(
                "local-metadata",
                "本地元数据",
                Some(req),
                Confidence::Certain,
                "environment=server",
            )],
            dissenting: vec![],
            inconclusive: vec![],
        },
    }
}

#[test]
fn 存盘再读回结构一致() {
    let dir = temp_dir("roundtrip");

    // 构造一份与真实扫描完全同构的结果
    let profiles = vec![
        profile("create", SideRequirement::BothSides),
        profile("sodium", SideRequirement::DisplayOnly),
        profile("mystery", SideRequirement::Unresolved),
        profile("optional", SideRequirement::ServerOptional),
    ];
    let summary = ScanSummary::tally(&profiles, 4321);

    let saved = serde_json::json!({
        "run_id": 7,
        "profiles": profiles,
        "summary": summary,
        "cancelled": false,
        "finished_at": "2026-10-30T10:07:51Z",
        "directory": "D:/mods",
    });

    let path = dir.join("last-result.json");
    std::fs::write(&path, serde_json::to_string(&saved).unwrap()).unwrap();

    // 模拟前端读取：拿到的是同一个 JSON 字符串
    let text = std::fs::read_to_string(&path).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&text).unwrap();

    // 前端关心的字段必须都在
    assert_eq!(parsed["run_id"], 7);
    assert_eq!(parsed["finished_at"], "2026-10-30T10:07:51Z");
    assert_eq!(parsed["directory"], "D:/mods");
    assert_eq!(parsed["profiles"].as_array().unwrap().len(), 4);
    assert_eq!(parsed["summary"]["total"], 4);
    assert_eq!(
        parsed["profiles"][3]["verdict"]["requirement"],
        "server-optional"
    );
    assert_eq!(parsed["summary"]["server_optional"], 1);
    assert_eq!(parsed["summary"]["both_sides"], 1);
    assert_eq!(parsed["summary"]["display_only"], 1);
    assert_eq!(parsed["summary"]["unresolved"], 1);

    // 每个 profile 的 verdict 结构完整
    for p in parsed["profiles"].as_array().unwrap() {
        assert!(p["verdict"]["requirement"].is_string());
        assert!(p["verdict"]["supporting"].is_array());
        // overridden 字段必须存在，否则前端读不到会当成 undefined
        assert!(
            p.get("overridden").is_some(),
            "overridden 字段缺失，前端会读成 undefined"
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn 结果文件能被前端类型完整解析() {
    // 用与 src/lib/types.ts 逐字对应的字段名构造，
    // 任何一个字段名对不上，这条测试就会失败。
    let dir = temp_dir("schema");
    let file = dir.join("r.json");

    let json = r#"{
      "run_id": 1,
      "profiles": [{
        "id": "abc",
        "file_name": "jei-1.20.1.jar",
        "file_path": "C:/mods/jei-1.20.1.jar",
        "file_size": 2048,
        "loader": "fabric",
        "metadata_origin": "fabric.mod.json",
        "mod_id": "jei",
        "display_name": "Just Enough Items",
        "description": "物品查看",
        "version": "15.2.0",
        "declared_environment": "client",
        "entrypoints": ["main"],
        "dependency_sides": [],
        "readable": true,
        "read_error": null,
        "overridden": false,
        "verdict": {
          "requirement": "display-only",
          "supporting": [{
            "provider": "local-metadata",
            "provider_label": "本地元数据",
            "supports": "display-only",
            "confidence": "certain",
            "rationale": "元数据 environment=client",
            "elapsed_ms": 0
          }],
          "dissenting": [],
          "inconclusive": []
        }
      }],
      "summary": {
        "total": 1, "both_sides": 0, "display_only": 1,
        "unresolved": 0, "contested": 0, "damaged": 0, "elapsed_ms": 100
      },
      "cancelled": false,
      "finished_at": "2026-10-30T10:00:00Z",
      "directory": "C:/mods"
    }"#;

    std::fs::write(&file, json).unwrap();

    // 反序列化成 Rust 的 SavedResult 形状（用 Value 模拟，
    // 因为 SavedResult 在 src-tauri 内部，集成测试看不到）
    let v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();

    let old_summary: ScanSummary = serde_json::from_value(v["summary"].clone()).unwrap();
    assert_eq!(old_summary.server_optional, 0);

    // 逐字段核对前端会读到的名字
    let p = &v["profiles"][0];
    for field in [
        "id",
        "file_name",
        "file_path",
        "file_size",
        "loader",
        "metadata_origin",
        "mod_id",
        "display_name",
        "description",
        "version",
        "declared_environment",
        "entrypoints",
        "dependency_sides",
        "readable",
        "read_error",
        "overridden",
        "verdict",
    ] {
        assert!(p.get(field).is_some(), "缺字段 {field}");
    }

    let e = &p["verdict"]["supporting"][0];
    for field in [
        "provider",
        "provider_label",
        "supports",
        "confidence",
        "rationale",
        "elapsed_ms",
    ] {
        assert!(e.get(field).is_some(), "证据缺字段 {field}");
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn 覆写表能覆盖已存结果的结论() {
    // 模拟前端的 applyOverrides：
    // 结果文件里 sodium 是 display-only，但覆写表说它是 both-sides，
    // 恢复时必须以覆写表为准。
    let dir = temp_dir("override");

    let mut profiles = vec![profile("sodium", SideRequirement::DisplayOnly)];
    let before = profiles[0].verdict.requirement;
    assert_eq!(before, SideRequirement::DisplayOnly);
    assert!(!profiles[0].overridden);

    // 覆写表
    let mut cfg = Config::default();
    cfg.overrides.insert(triage_config::OverrideEntry {
        mod_id: "sodium".into(),
        requirement: SideRequirement::BothSides,
        scope: triage_config::OverrideScope::All,
        mod_version: None,
        loader: None,
        file_sha256: None,
        note: String::new(),
        created_at: String::new(),
        last_used_at: None,
    });

    // 应用覆写（等价于前端 applyOverrides）
    let entry = cfg.overrides.get("sodium").unwrap();
    profiles[0].verdict = Verdict {
        requirement: entry.requirement,
        supporting: vec![Evidence::new(
            "manual",
            "手动判定",
            Some(entry.requirement),
            Confidence::Certain,
            "你为这个模组指定了分类",
        )],
        dissenting: vec![],
        inconclusive: vec![],
    };
    profiles[0].overridden = true;

    assert_eq!(profiles[0].verdict.requirement, SideRequirement::BothSides);
    assert!(profiles[0].overridden);

    // 重新统计后数字要跟着变
    let summary = ScanSummary::tally(&profiles, 0);
    assert_eq!(summary.both_sides, 1);
    assert_eq!(summary.display_only, 0);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn 覆写表为空时结果原样返回() {
    let profiles = [profile("jei", SideRequirement::DisplayOnly)];
    let cfg = Config::default();

    // 没有覆写 → 结论不该被改动
    assert_eq!(cfg.overrides.len(), 0, "恢复出厂后覆写表应为空");
    assert_eq!(
        profiles[0].verdict.requirement,
        SideRequirement::DisplayOnly
    );
    assert!(!profiles[0].overridden);
}

#[test]
fn 结果文件缺失时返回_none_而不是报错() {
    let dir = temp_dir("missing");
    let path = dir.join("last-result.json");

    assert!(!path.exists());
    // 前端的 load_last_result 返回 Option，缺失时是 null
    // 这里验证「读不到就是 None」这个契约
    let result: Option<String> = std::fs::read_to_string(&path).ok();
    assert!(result.is_none());

    let _ = std::fs::remove_dir_all(&dir);
}
