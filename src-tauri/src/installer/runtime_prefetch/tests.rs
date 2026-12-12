use super::*;
use serde_json::{Value, json};
use sha1::{Digest, Sha1};
use std::io::Write;

const SHA: &str = "84194a2f286ef7c14ed7ce0090dba59902951553";
const GAME: &str = "1.20.1";
const ID: &str = "1.20.1-forge-47.2.0";

fn metadata_digest(bytes: &[u8]) -> String {
    super::super::digest_hex(&Sha1::digest(bytes))
}

#[test]
fn 服务端元数据绑定版本_摘要_地址和完整大小() {
    let version_url = VersionRef {
        id: GAME.into(),
        url: format!("https://piston-meta.mojang.com/v1/packages/{SHA}/{GAME}.json"),
        sha1: SHA.into(),
    };
    assert!(official_version_url(&version_url, GAME));
    assert!(!official_version_url(&version_url, "1.21.1"));
    let url = format!("https://piston-data.mojang.com/v1/objects/{SHA}/server.jar");
    let prepare = |id: &str, url: &str, sha: &str, size: u64| {
        json!({"id":id,"downloads":{"server":{"url":url,"sha1":sha,"size":size}}}).to_string()
    };
    let body = prepare(GAME, &url, SHA, 47_791_053);
    let result = server_asset(
        body.as_bytes(),
        &metadata_digest(body.as_bytes()),
        GAME,
        "server.jar".into(),
    )
    .unwrap();
    assert_eq!(result.url, url);
    assert_eq!(result.path, PathBuf::from("server.jar"));
    assert!(server_asset(body.as_bytes(), SHA, GAME, "server.jar".into()).is_err());
    for bad in [
        prepare("1.20.2", &url, SHA, 100),
        prepare(GAME, &format!("{url}?query"), SHA, 100),
        prepare(
            GAME,
            &url.replace("mojang.com", "mojang.com.example.org"),
            SHA,
            100,
        ),
        prepare(GAME, &url.replace(SHA, &"f".repeat(40)), SHA, 100),
        prepare(GAME, &url, SHA, 0),
        prepare(GAME, &url, SHA, MAX_DOWNLOAD_BYTES + 1),
    ] {
        assert!(
            server_asset(
                bad.as_bytes(),
                &metadata_digest(bad.as_bytes()),
                GAME,
                "server.jar".into()
            )
            .is_err()
        );
    }
}

fn profile(path: Option<&str>, libraries: Vec<Value>, processors: Vec<Value>) -> Value {
    json!({"spec":1,"profile":"forge","version":ID,"minecraft":GAME,"json":"/version.json",
        "serverJarPath":path,"libraries":libraries,"processors":processors})
}
fn version(libraries: Vec<Value>) -> Value {
    json!({"id":ID,"inheritsFrom":GAME,"libraries":libraries})
}
fn artifact(name: &str, path: &str, host: &str, sha: &str, size: u64) -> Value {
    json!({"name":name,"downloads":{"artifact":{"path":path,"url":format!("{host}{path}"),"sha1":sha,"size":size}}})
}
fn parsed(p: Value, v: Value, embedded: impl Fn(&str) -> bool) -> Result<Plan, String> {
    parse_plan(
        serde_json::from_value(p).unwrap(),
        serde_json::from_value(v).unwrap(),
        GAME,
        "forge",
        ID,
        embedded,
    )
}

#[test]
fn 安装模板必须匹配官方固定规则_且只接收无条件的可下载库() {
    let a = artifact(
        "org.test:a:1.0",
        "org/test/a/1.0/a-1.0.jar",
        FORGE_LIBRARIES,
        SHA,
        20,
    );
    let b = artifact(
        "net.neoforged:neoforge:1:universal",
        "net/neoforged/neoforge/1/neoforge-1-universal.jar",
        NEOFORGE_LIBRARIES,
        SHA,
        20,
    );
    let c = artifact(
        "com.mojang:brigadier:1.0",
        "com/mojang/brigadier/1.0/brigadier-1.0.jar",
        MINECRAFT_LIBRARIES,
        SHA,
        20,
    );
    let mut conditional = a.clone();
    conditional["rules"] = json!([{ "action":"allow", "os":{ "name":"osx" } }]);
    let plan = parsed(
        profile(
            Some(MODERN_SERVER_PATH),
            vec![b.clone()],
            vec![json!({"sides":["server"]})],
        ),
        version(vec![a.clone(), a.clone(), c.clone()]),
        |_| false,
    )
    .unwrap();
    assert_eq!(
        plan.server,
        PathBuf::from("libraries/net/minecraft/server/1.20.1/server-1.20.1.jar")
    );
    assert_eq!(plan.libraries.len(), 3);
    assert!(
        plan.libraries
            .first()
            .unwrap()
            .url
            .ends_with("neoforge-1-universal.jar")
    );
    assert!(
        plan.libraries.iter().any(|lib| lib.url
            == format!("{MINECRAFT_LIBRARIES}com/mojang/brigadier/1.0/brigadier-1.0.jar"))
    );
    let plan = parsed(
        profile(None, vec![b], vec![json!({"sides":["client"]})]),
        version(vec![conditional, c]),
        |path| path.contains("brigadier"),
    )
    .unwrap();
    assert_eq!(plan.server, PathBuf::from("minecraft_server.1.20.1.jar"));
    assert_eq!(plan.libraries.len(), 0);
    assert!(
        parsed(
            profile(Some("{ROOT}/../server.jar"), Vec::new(), Vec::new()),
            version(Vec::new()),
            |_| false
        )
        .is_err()
    );
    let b = artifact(
        "org.test:a:1.0",
        "org/test/a/1.0/a-1.0.jar",
        FORGE_LIBRARIES,
        &"b".repeat(40),
        20,
    );
    assert!(
        parsed(
            profile(None, Vec::new(), Vec::new()),
            version(vec![a, b]),
            |_| false
        )
        .is_err()
    );
}

#[test]
fn maven坐标路径及官方地址必须一致并拒绝穿越() {
    for bad in [
        "org..test:a:1",
        "org.test:../a:1",
        "org.test:a:C:\\temp",
        "org.test:a:1@exe",
        "org.test:a:1@zip@jar",
        "org.test:a:1@../zip",
        "org.test:a:1@ZIP",
        "org.test:CON:1",
        "org.test:a:1.",
        "org.test:a:1:%2e%2e",
        "org.test:a:1:..",
    ] {
        assert_eq!(maven_archive(bad), None, "{bad}");
    }
    let coordinate = "org.test:a:1.0";
    let path = maven_archive(coordinate).unwrap();
    assert_eq!(maven_archive("org.test:a:1.0@jar"), Some(path.clone()));
    let neoform_coordinate = "net.neoforged:neoform:1.21.1-20240808.144430@zip";
    let neoform_path =
        "net/neoforged/neoform/1.21.1-20240808.144430/neoform-1.21.1-20240808.144430.zip";
    assert_eq!(
        maven_archive(neoform_coordinate).as_deref(),
        Some(neoform_path)
    );
    let zip = artifact(
        neoform_coordinate,
        neoform_path,
        NEOFORGE_LIBRARIES,
        SHA,
        1_683_830,
    );
    let plan = parsed(
        profile(None, Vec::new(), Vec::new()),
        version(vec![zip]),
        |_| false,
    )
    .unwrap();
    assert_eq!(
        plan.libraries[0].path,
        Path::new("libraries").join(neoform_path)
    );
    for (url, artifact_path, sha, size) in [
        ("http://maven.minecraftforge.net/", path.as_str(), SHA, 100),
        (
            "https://maven.minecraftforge.net.example.org/",
            path.as_str(),
            SHA,
            100,
        ),
        (FORGE_LIBRARIES, "../a.jar", SHA, 100),
        (FORGE_LIBRARIES, path.as_str(), "", 100),
        (FORGE_LIBRARIES, path.as_str(), SHA, MAX_DOWNLOAD_BYTES + 1),
    ] {
        let lib = artifact(coordinate, artifact_path, url, sha, size);
        assert!(library_asset(serde_json::from_value(lib).unwrap(), &path).is_none());
    }
}

#[test]
fn 未支持类型和超过总字节预算的条目不预取() {
    let profile = || profile(None, Vec::new(), Vec::new());
    let path = "net/neoforged/library/1/library-1.jar";
    let valid = artifact(
        "net.neoforged:library:1",
        path,
        NEOFORGE_LIBRARIES,
        SHA,
        100,
    );
    let unsupported = artifact(
        "net.neoforged:other:1@exe",
        path,
        NEOFORGE_LIBRARIES,
        SHA,
        100,
    );
    let plan = parsed(profile(), version(vec![valid, unsupported]), |_| false).unwrap();
    assert_eq!(plan.libraries.len(), 1);
    let libraries = (0..10)
        .map(|index| {
            let name = format!("net.neoforged:library{index}:1");
            artifact(
                &name,
                &maven_archive(&name).unwrap(),
                NEOFORGE_LIBRARIES,
                SHA,
                64 * 1024 * 1024,
            )
        })
        .collect();
    let plan = parsed(profile(), version(libraries), |_| false).unwrap();
    assert_eq!(plan.libraries.len(), 8);
}

#[test]
fn 从已验证安装器布局读取真实工件身份而不解包到磁盘() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("测试安装器.jar");
    let mut writer = zip::ZipWriter::new(std::fs::File::create(&file).unwrap());
    let version = json!({"id":"neoforge-21.1.172","inheritsFrom":"1.21.1","libraries":[]});
    let profile = json!({"spec":1,"profile":"NeoForge","version":"neoforge-21.1.172","minecraft":"1.21.1","json":"/version.json","serverJarPath":MODERN_SERVER_PATH});
    for (name, data) in [("install_profile.json", profile), ("version.json", version)] {
        writer
            .start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(data.to_string().as_bytes()).unwrap();
    }
    writer.finish().unwrap();
    let plan = parse_installer(&file, "1.21.1", "NeoForge", "neoforge-21.1.172").unwrap();
    assert_eq!(
        plan.server,
        PathBuf::from("libraries/net/minecraft/server/1.21.1/server-1.21.1.jar")
    );
    assert!(parse_installer(&file, "1.21.1", "NeoForge", "neoforge-21.1.171").is_err());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn 现有用户文件不能被预取覆盖() {
    let dir = tempfile::tempdir().unwrap();
    let relative = Path::new("libraries/server.jar");
    let file = dir.path().join(relative);
    prepare_destination(dir.path(), relative).unwrap();
    std::fs::write(&file, b"user").unwrap();
    assert!(prepare_destination(dir.path(), relative).is_err());
    assert_eq!(std::fs::read(&file).unwrap(), b"user");
}

#[cfg(windows)]
#[test]
fn 下载时持有各级目录句柄且不允许转移到用户目录() {
    let output = tempfile::tempdir().unwrap();
    let user = tempfile::tempdir().unwrap();
    let relative = Path::new("libraries/nested/server.jar");
    let (_root, _subdirs, destination) = prepare_destination(output.path(), relative).unwrap();
    assert_eq!(destination, output.path().join(relative));
    assert!(std::fs::rename(output.path().join("libraries"), user.path().join("moved")).is_err());
    assert!(
        std::fs::rename(
            output.path().join("libraries/nested"),
            user.path().join("moved")
        )
        .is_err()
    );
    assert!(prepare_destination(output.path(), Path::new("libraries/../escape.jar")).is_err());
    assert_eq!(std::fs::read_dir(user.path()).unwrap().count(), 0);
}

#[cfg(unix)]
#[test]
fn 链接祖先不能引导预取写到别处() {
    let output = tempfile::tempdir().unwrap();
    let user = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(user.path(), output.path().join("libraries")).unwrap();
    assert!(prepare_destination(output.path(), Path::new("libraries/sub/file.jar")).is_err());
    assert_eq!(std::fs::read_dir(user.path()).unwrap().count(), 0);
}
