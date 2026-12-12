//! 前后端通过共享的加载器线协议夹具验证真实序列化和界面标签。

use triage_core::Loader;

#[test]
fn 真实序列化与前端共用的加载器契约一致() {
    let contract = include_str!("../../../src/lib/loader-wire-contract.json");
    let loaders = [
        Loader::Fabric,
        Loader::Quilt,
        Loader::Forge,
        Loader::NeoForge,
        Loader::Unknown,
    ];
    assert_eq!(
        serde_json::to_value(loaders).unwrap(),
        serde_json::from_str::<serde_json::Value>(contract).unwrap(),
    );
    assert_eq!(
        serde_json::from_str::<Vec<Loader>>(contract).unwrap(),
        loaders
    );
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
