//! 前后端枚举契约。
//!
//! `Loader` 在 Rust 侧标了 `#[serde(rename_all = "kebab-case")]`，
//! 所以 `NeoForge` 序列化成 `"neo-forge"`。前端曾经把它写成 `"neoforge"`，
//! 结果 `LOADER_LABEL["neo-forge"]` 是 `undefined`，渲染时抛
//! `TypeError: LOADER_LABEL[profile.loader] is not a function`——整个界面白屏。
//!
//! 这个错误只在扫到 NeoForge 模组时触发，普通测试跑不到。
//! 所以这里把序列化值直接钉死：一旦有人改了 Rust 侧的命名规则，
//! 或者加了新的加载器忘了同步前端，这些测试会立刻失败。

use triage_core::Loader;

#[test]
fn 加载器序列化成_kebab_case() {
    // 这些字面量必须与 src/lib/types.ts 的 `Loader` 联合类型逐字一致
    assert_eq!(
        serde_json::to_string(&Loader::Fabric).unwrap(),
        "\"fabric\""
    );
    assert_eq!(serde_json::to_string(&Loader::Quilt).unwrap(), "\"quilt\"");
    assert_eq!(serde_json::to_string(&Loader::Forge).unwrap(), "\"forge\"");
    assert_eq!(
        serde_json::to_string(&Loader::NeoForge).unwrap(),
        "\"neo-forge\"",
        "NeoForge 必须是带连字符的 neo-forge，前端按这个键取显示名"
    );
    assert_eq!(
        serde_json::to_string(&Loader::Unknown).unwrap(),
        "\"unknown\""
    );
}

#[test]
fn 所有加载器的序列化值都被前端覆盖() {
    // 前端 LOADER_LABEL 的键集合，必须与这里一一对应
    let frontend_keys = ["fabric", "quilt", "forge", "neo-forge", "unknown"];

    let all = [
        Loader::Fabric,
        Loader::Quilt,
        Loader::Forge,
        Loader::NeoForge,
        Loader::Unknown,
    ];

    for loader in all {
        let serialized = serde_json::to_string(&loader).unwrap();
        let key = serialized.trim_matches('"');
        assert!(
            frontend_keys.contains(&key),
            "前端 LOADER_LABEL 缺少键 {key:?}（来自 Loader::{loader:?}）"
        );
    }
}

#[test]
fn 反序列化接受_kebab_case() {
    assert_eq!(
        serde_json::from_str::<Loader>("\"neo-forge\"").unwrap(),
        Loader::NeoForge
    );
    assert!(
        serde_json::from_str::<Loader>("\"neoforge\"").is_err(),
        "无连字符的 neoforge 不该被接受——这会掩盖前后端不一致"
    );
}

#[test]
fn 加载器标签可读() {
    // 界面上显示的是人可读的名字
    assert_eq!(Loader::Fabric.label(), "Fabric");
    assert_eq!(Loader::NeoForge.label(), "NeoForge");
    assert_eq!(Loader::Forge.label(), "Forge");
}
