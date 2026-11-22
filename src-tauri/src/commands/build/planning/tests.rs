use super::*;
use triage_core::dependency::{BundledMod, DependencyDetail, VersionDialect, VersionRequirement};

const CLIENT: &str = "java.lang.RuntimeException: Could not execute entrypoint stage 'main' due to errors, provided by 'clientmod' at 'example.Entry'!\n\tat example.Server.main(Main.java:12)\nCaused by: java.lang.NoClassDefFoundError: net/minecraft/client/Minecraft";
const MISSING: &str =
    "- Mod '宿主' (hostmod) 1.0 requires any version of missinglib, which is missing!";

fn profile(id: &str) -> ModProfile {
    serde_json::from_value(serde_json::json!({
        "id":id, "file_name": format!("{id}.jar"), "file_path": format!("mods/{id}.jar"),
        "file_size":8, "loader":"fabric", "metadata_origin":"fabric.mod.json", "descriptor_read":true,
        "mod_id":id, "display_name":id, "description":"", "version":"1.0",
        "entrypoints":["main"],"dependency_sides":[], "readable":true,
        "verdict":{"requirement":"both-sides","supporting":[],"dissenting":[],"inconclusive":[]}
    })).unwrap()
}
fn dep(id: &str, relation: DependencyRelation) -> DependencyDetail {
    DependencyDetail {
        mod_id: id.into(),
        relation,
        dialect: VersionDialect::Fabric,
        ..Default::default()
    }
}
fn active(profiles: &[ModProfile]) -> BTreeSet<String> {
    profiles.iter().map(|p| p.file_name.clone()).collect()
}
fn missing_case() -> ([ModProfile; 2], BTreeSet<String>) {
    let mut host = profile("hostmod");
    host.dependency_details
        .push(dep("missinglib", DependencyRelation::Required));
    let mut missing = profile("missinglib");
    missing.verdict.requirement = SideRequirement::DisplayOnly;
    ([host, missing], BTreeSet::from(["hostmod.jar".into()]))
}

#[test]
fn 原因链与唯一已分类独立文件匹配才建议旁置() {
    let p = [profile("clientmod")];
    let plan = decide(CLIENT, &p, &active(&p)).unwrap();
    assert!(!plan.restore);
    assert_eq!(plan.file_name, "clientmod.jar");
    assert!(plan.reason.contains("clientmod"));
    for bad in [
        CLIENT.replace("Caused by:", "[另一个线程] Caused by:"),
        CLIENT.replace("\tat example", "INFO 切断异常链\n\tat example"),
        CLIENT.replace("net/minecraft/client/", "other/client/"),
        CLIENT.replace("'clientmod'", "'myclientmod'"),
        format!("{CLIENT}\n{}", CLIENT.replace("'clientmod'", "'other'")),
        format!(
            "INFO clientmod.mixins.json\n{}",
            CLIENT.lines().last().unwrap()
        ),
    ] {
        assert!(decide(&bad, &p, &active(&p)).is_err(), "{bad}");
    }
}

#[test]
fn 反向硬依赖亦保护别名与旧关系而可选及仅客户端不阻止() {
    let mut p = [profile("clientmod"), profile("consumer")];
    p[0].provides.push("alias".into());
    let names = active(&p);
    for relation in [
        DependencyRelation::Required,
        DependencyRelation::Unknown,
        DependencyRelation::Recommended,
        DependencyRelation::Suggested,
    ] {
        p[1].dependency_details = vec![dep("alias", relation)];
        let result = decide(CLIENT, &p, &names);
        if matches!(
            relation,
            DependencyRelation::Required | DependencyRelation::Unknown
        ) {
            assert!(result.unwrap_err().contains("consumer.jar"));
        } else {
            assert!(result.is_ok());
        }
    }
    p[1].dependency_details = vec![dep("alias", DependencyRelation::Required)];
    p[1].dependency_details[0].side = Some("client".into());
    assert!(decide(CLIENT, &p, &names).is_ok());
    p[1].dependency_details.clear();
    p[1].depends_on.push("alias".into());
    assert!(
        decide(CLIENT, &p, &names)
            .unwrap_err()
            .contains("consumer.jar")
    );
}

#[test]
fn 单一缺失硬依赖只恢复未复制的源归档() {
    let (p, names) = missing_case();
    let plan = decide(MISSING, &p, &names).unwrap();
    assert!(plan.restore);
    assert_eq!(plan.file_name, "missinglib.jar");
    assert!(plan.reason.contains("hostmod"));
    assert!(decide(MISSING, &p, &active(&p)).is_err());
    for bad in [
        MISSING.replace("hostmod", "othermod"),
        MISSING.replace("missinglib,", "missinglib2,"),
        MISSING.replace("which is missing!", "but the wrong version is present!"),
        format!("{MISSING}\n{}", MISSING.replace("missinglib,", "otherlib,")),
        "Missing mod: missinglib".to_string(),
    ] {
        assert!(decide(&bad, &p, &names).is_err(), "{bad}");
    }
}

#[test]
fn 不绕过人工分类侧别或不兼容的版本与前置() {
    let (p, names) = missing_case();
    for reason in 0..9 {
        let mut p = p.clone();
        match reason {
            0 => {
                p[0].dependency_details[0].requirement =
                    VersionRequirement::All(vec![">=2".into()]);
            }
            1 => p[0].dependency_details[0].relation = DependencyRelation::Recommended,
            2 => p[0].dependency_details[0].side = Some("client".into()),
            3 => p[1].overridden = true,
            4 => p[1].declared_environment = Some("client".into()),
            5 => p[1].verdict.requirement = SideRequirement::Unresolved,
            6 => p[1]
                .dependency_details
                .push(dep("missingtoo", DependencyRelation::Required)),
            7 => p[1]
                .dependency_details
                .push(dep("hostmod", DependencyRelation::Conflicts)),
            _ => p[1].bundled_mods.push(BundledMod {
                mod_id: "another".into(),
                version: "1".into(),
            }),
        }
        assert!(decide(MISSING, &p, &names).is_err(), "拒绝条件 {reason}");
    }
}

#[test]
fn 别名歧义元数据不完整或嵌套归档不能作为修复身份() {
    let mut p = vec![profile("clientmod"), profile("consumer")];
    let names = active(&p);
    p[1].provides.push("clientmod".into());
    assert!(decide(CLIENT, &p, &names).is_err());
    p[1].provides.clear();
    p[1].descriptor_read = false;
    assert!(decide(CLIENT, &p, &names).is_err());
    p[1].descriptor_read = true;
    p[1].nested_jars = 1;
    assert!(decide(CLIENT, &p, &names).is_err());
    p.remove(1);
    assert!(decide(CLIENT, &p, &names).is_err());
}

#[test]
fn 非模组失败与混合证据不生成模组动作() {
    let (p, names) = missing_case();
    for log in [
        "java.lang.OutOfMemoryError",
        "java.lang.UnsupportedClassVersionError",
        "Duplicate mod",
        "startup_scripts:测试.js#11: TypeError: x",
        "启动超时",
        "无就绪信号",
    ] {
        assert!(decide(log, &p, &names).is_err(), "{log}");
    }
    assert!(
        decide(
            &format!("java.lang.OutOfMemoryError\n{MISSING}"),
            &p,
            &names
        )
        .is_err()
    );
    assert!(
        decide(
            &format!("（日志过长，以下只保留最后一部分）\n{MISSING}"),
            &p,
            &names
        )
        .is_err()
    );
}
