//! JarJar 提供者从真实内层描述符获得，外层分类和未列入索引的内容保持隔离。

use serde_json::json;
use std::io::{Cursor, Write};
use std::path::Path;
use triage_archive::{ParsedJar, default_probes, read_jar};
use triage_core::dependency::DependencyRelation;

const INDEX: &str = "META-INF/jarjar/metadata.json";
const LIB: &str = "META-INF/jarjar/library.jar";
const TOML: &str = "META-INF/mods.toml";
const DESCRIPTOR: &[u8] = b"clientSideOnly=true\n[[mods]]\nmodId='verified_lib'\nversion='2'\ndisplayTest='IGNORE_SERVER_VERSION'\n";

fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for &(name, data) in entries {
        writer
            .start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(data).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

fn index(paths: &[&str]) -> Vec<u8> {
    serde_json::to_vec(&json!({"jars": paths.iter().enumerate().map(|(i,path)|json!({"path":path,"identifier":{"group":"","artifact":format!("coordinate-{i}")},"version":{"range":"[1,)","artifactVersion":"1"}})).collect::<Vec<_>>() })).unwrap()
}

fn parse(data: &[u8]) -> ParsedJar {
    let temp = std::env::temp_dir().join(format!(
        "jarjar-{}-{}.jar",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::write(&temp, data).unwrap();
    let parsed = read_jar(&temp, &default_probes()).unwrap();
    std::fs::remove_file(temp).unwrap();
    parsed
}

#[test]
fn 索引和描述符共同提供身份但不影响整包侧别() {
    let raw = parse(&zip(&[
        (INDEX, &index(&[LIB])),
        (LIB, &zip(&[(TOML, DESCRIPTOR)])),
        ("unlisted.jar", b"unread"),
    ]))
    .metadata;
    assert_eq!(raw.mod_id, "");
    assert_eq!(raw.bundled_mods.len(), 1);
    assert_eq!(
        (
            raw.bundled_mods[0].mod_id.as_str(),
            raw.bundled_mods[0].version.as_str()
        ),
        ("verified_lib", "2")
    );
    assert_eq!(
        raw.origin.as_deref(),
        Some("META-INF/jarjar/library.jar!/META-INF/mods.toml")
    );
    assert_eq!(raw.flags, ["multipleMods"]);
    assert!(raw.entrypoints.is_empty() && raw.environment.is_none() && raw.display_test.is_none());
    assert_eq!(raw.dependency_details, []);
}

#[test]
fn 没有可信索引或超限或含冲突身份时整批退回文件名() {
    let jar = zip(&[(TOML, DESCRIPTOR)]);
    let nested = zip(&[(INDEX, &index(&[LIB])), (LIB, &jar)]);
    let different = zip(&[
        (TOML, DESCRIPTOR),
        (
            "META-INF/neoforge.mods.toml",
            b"[[mods]]\nmodId='different'\nversion='1'",
        ),
    ]);
    let large_desc = zip(&[(TOML, &vec![b' '; 128 * 1024 + 1])]);
    for (idx, bytes) in [
        (None, jar.as_slice()),
        (Some(b"{}".to_vec()), jar.as_slice()),
        (Some(index(&["META-INF/jarjar/other.jar"])), jar.as_slice()),
        (Some(index(&[LIB, LIB])), jar.as_slice()),
        (Some(index(&[LIB])), nested.as_slice()),
        (Some(index(&[LIB])), different.as_slice()),
        (Some(index(&[LIB])), large_desc.as_slice()),
        (Some(index(&[LIB])), b"bad".as_slice()),
        (Some(index(&[LIB; 33])), jar.as_slice()),
        (
            Some(index(&["META-INF/jarjar/../library.jar"])),
            jar.as_slice(),
        ),
    ] {
        let mut entries = vec![(LIB, bytes)];
        if let Some(data) = &idx {
            entries.push((INDEX, data));
        }
        let parsed = parse(&zip(&entries));
        assert!(parsed.metadata.origin.is_none() && parsed.metadata.bundled_mods.is_empty());
    }
}

#[test]
fn 外层描述符优先而损坏的外层不接受内层代替() {
    let children = zip(&[(TOML, DESCRIPTOR)]);
    for (top, known) in [
        (b"[[mods]]\nmodId='outer'".as_slice(), true),
        (b"<not toml>", false),
    ] {
        let raw = parse(&zip(&[
            (INDEX, &index(&[LIB])),
            (LIB, &children),
            (TOML, top),
        ]))
        .metadata;
        assert_eq!(raw.origin.is_some(), known);
        assert_eq!(raw.mod_id, if known { "outer" } else { "" });
        assert_eq!(raw.bundled_mods, []);
    }
}

#[test]
#[ignore = "需要通过环境变量提供真实 Fzzy Config 和 KotlinForForge 文件"]
fn 实包依赖与容器提供者相符() {
    let load = |var| {
        read_jar(
            Path::new(&std::env::var_os(var).expect("缺少样本路径")),
            &default_probes(),
        )
        .unwrap()
        .metadata
    };
    let fzzy = load("TRIAGE_FZZY_SAMPLE");
    let kotlin = load("TRIAGE_KFF_SAMPLE");
    let dep = fzzy
        .dependency_details
        .iter()
        .find(|d| d.mod_id == "kotlinforforge")
        .unwrap();
    assert_eq!(dep.relation, DependencyRelation::Required);
    assert!(dep.applies_to_server());
    assert!(
        kotlin.origin.is_some() && kotlin.mod_id.is_empty(),
        "未验证容器身份：{kotlin:?}"
    );
    assert!(
        kotlin
            .bundled_mods
            .iter()
            .any(|p| p.mod_id == dep.mod_id && p.version == "5.12.0")
    );
    assert_eq!(kotlin.flags, ["multipleMods"]);
}
