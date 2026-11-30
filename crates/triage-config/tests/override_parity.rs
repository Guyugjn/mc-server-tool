//! 前后端改判优先级对照测试。
//!
//! 输入固定在同目录的 `fixtures/override_parity.json`，前端 `override-scope.parity.test.ts`
//! 读取同一份夹具并断言相同结论；任何一侧改动优先级规则都会让这组用例失败。

use serde::Deserialize;
use triage_config::{OverrideEntry, OverrideTable};
use triage_core::Loader;

#[derive(Deserialize)]
struct Fixture {
    cases: Vec<Case>,
}

#[derive(Deserialize)]
struct Case {
    name: String,
    entries: Vec<OverrideEntry>,
    profile: Profile,
    expected_record_key: String,
}

#[derive(Deserialize)]
struct Profile {
    mod_id: String,
    version: String,
    loader: Loader,
    file_sha256: Option<String>,
}

#[test]
fn 改判优先级前后端使用同一份夹具给出同一结论() {
    let fixture: Fixture = serde_json::from_str(include_str!("fixtures/override_parity.json"))
        .expect("夹具 JSON 可解析");
    assert!(!fixture.cases.is_empty(), "夹具不能为空");

    for case in fixture.cases {
        let mut table = OverrideTable::default();
        for entry in case.entries {
            entry.validate_scope().unwrap_or_else(|error| {
                panic!("用例 {} 的输入记录非法：{error}", case.name);
            });
            table.insert(entry);
        }
        let resolved = table
            .resolve(
                &case.profile.mod_id,
                &case.profile.version,
                case.profile.loader,
                case.profile.file_sha256.as_deref(),
            )
            .unwrap_or_else(|| panic!("用例 {} 应有生效改判", case.name));
        assert_eq!(
            resolved.record_key(),
            case.expected_record_key,
            "用例 {} 的 Rust 解析结果与夹具不一致",
            case.name
        );
    }
}
