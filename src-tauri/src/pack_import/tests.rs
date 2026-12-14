//! 安全导入固定夹具；不连接真实平台、不运行整合包代码。

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::archive;
use super::download::{UrlRole, trusted_url};
use super::safety::{self, ExpectedHash};
use super::{ImportCallbacks, ImportCredentials, ImportRequest};

pub(super) struct TestDir(pub(super) PathBuf);
impl TestDir {
    pub(super) fn new() -> Self {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("mc-import-test-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
    pub(super) fn pack(&self, files: &[(&str, &[u8])]) -> PathBuf {
        let path = self.0.join("fixture.mrpack");
        let mut writer = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        for (name, bytes) in files {
            writer
                .start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(bytes).unwrap();
        }
        writer.finish().unwrap();
        path
    }
}
impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(super) fn callbacks() -> ImportCallbacks {
    ImportCallbacks {
        cancel: Arc::new(|| false),
        progress: Arc::new(|_| {}),
    }
}
async fn import_fixture(
    path: &Path,
    data: &Path,
    callbacks: ImportCallbacks,
) -> Result<super::ImportResult, super::ImportFailure> {
    super::import_pack(
        ImportRequest {
            archive_path: path.display().to_string(),
        },
        data.to_path_buf(),
        triage_config::Config::default(),
        ImportCredentials::default(),
        callbacks,
    )
    .await
}

fn read_progress(workspace: &Path) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(workspace.join("progress.json")).unwrap()).unwrap()
}

fn extract(prepared: &archive::PreparedImport, instance: &Path) -> (usize, usize) {
    let staging = safety::Staging::begin(instance.parent().unwrap()).unwrap();
    let mut count = (0, 0);
    archive::extract_overrides(prepared, instance, &staging, &|| false, |_, reused| {
        count.0 += 1;
        count.1 += usize::from(reused);
        Ok(())
    })
    .unwrap();
    count
}

pub(super) const MR: &[u8] = include_bytes!("../../tests/fixtures/import/minimal-mrpack.json");
const CF: &[u8] = include_bytes!("../../tests/fixtures/import/minimal-curseforge.json");

#[test]
fn 两种清单均解析精确版本() {
    for (name, content) in [("modrinth.index.json", MR), ("manifest.json", CF)] {
        let temp = TestDir::new();
        let path = temp.pack(&[(name, content)]);
        let result = archive::prepare(&path, &|| false).unwrap();
        assert_eq!(result.plan.game_version, "1.20.1");
        assert_eq!(result.plan.loader, triage_core::Loader::Fabric);
        assert_eq!(result.plan.loader_version, "0.16.0");
    }
}

#[test]
fn 路径拒绝遍历盘符保留名和伪装分隔符() {
    for bad in [
        "../坏.jar",
        "/坏.jar",
        "C:/坏.jar",
        "mods\\坏.jar",
        "mods/../../坏.jar",
        "mods//a",
        "mods/a.",
        "mods/CON.jar",
        "mods/aux",
        "mods/CONIN$.jar",
        "mods/CONOUT$",
        "mods/COM¹.jar",
        "mods/LPT²",
        "a:stream",
        "mods/坏?.jar",
        ".mcservertool-instance.json",
    ] {
        assert!(safety::relative(bad).is_err(), "不安全路径未拒绝：{bad}");
    }
    assert!(safety::relative("mods/中文模组.jar").is_ok());
}

#[test]
fn 原包中的危险路径即使不提取也拒绝() {
    let temp = TestDir::new();
    let path = temp.pack(&[("modrinth.index.json", MR), ("../外部.txt", b"bad")]);
    assert!(archive::prepare(&path, &|| false).is_err());
    assert!(!temp.0.parent().unwrap().join("外部.txt").exists());
}

#[test]
fn 大小写重复路径不能覆写() {
    let temp = TestDir::new();
    let path = temp.pack(&[
        ("modrinth.index.json", MR),
        ("overrides/config/A.json", b"a"),
        ("overrides/config/a.json", b"b"),
    ]);
    assert!(archive::prepare(&path, &|| false).is_err());
}

#[test]
fn 混合格式清单拒绝猜测() {
    let temp = TestDir::new();
    let path = temp.pack(&[("modrinth.index.json", MR), ("manifest.json", CF)]);
    assert!(archive::prepare(&path, &|| false).is_err());
}

#[test]
fn 下载地址拒绝本地明文伪域和凭据() {
    for bad in [
        "http://cdn.modrinth.com/a.jar",
        "https://127.0.0.1/a",
        "https://localhost/a",
        "https://cdn.modrinth.com.evil.test/a",
        "https://cdn.modrinth.com@evil.test/a",
        "https://secret@cdn.modrinth.com/a",
        "https://cdn.modrinth.com:444/a",
        "https://cdn.modrinth.com/a?token=secret",
        "file:///C:/a",
    ] {
        assert!(
            trusted_url(bad, UrlRole::File).is_err(),
            "地址未拒绝：{bad}"
        );
    }
    assert!(trusted_url("https://cdn.modrinth.com/data/a.jar", UrlRole::File).is_ok());
    assert!(trusted_url("https://api.curseforge.com/v1/mods/1", UrlRole::OfficialApi).is_ok());
    assert!(
        trusted_url(
            "https://mod.mcimirror.top/curseforge/v1/mods/1",
            UrlRole::OfficialApi
        )
        .is_err()
    );
    assert!(trusted_url("https://api.curseforge.com/v1/mods/1", UrlRole::File).is_err());
}

#[test]
fn 已有同大小坏文件不能复用() {
    let temp = TestDir::new();
    let path = temp.0.join("file.bin");
    std::fs::write(&path, b"bad").unwrap();
    let expected = safety::hash_reader::<sha2::Sha256>(&b"yes"[..], 3, &|| false).unwrap();
    assert!(!safety::verified(&path, 3, &ExpectedHash::Sha256(expected), &|| false).unwrap());
}

#[test]
fn 摘要格式与文件大小边界拒绝异常() {
    assert!(ExpectedHash::parse("sha512", "a").is_err());
    assert!(ExpectedHash::parse("md5", &"a".repeat(32)).is_err());
    assert!(safety::hash_reader::<sha2::Sha256>(&b"1234"[..], 3, &|| false).is_err());
    assert!(safety::hash_reader::<sha2::Sha256>(&b"1"[..], 3, &|| true).is_err());
}

#[test]
fn 客户端覆盖目录优先且重试必须重新校验() {
    let temp = TestDir::new();
    let path = temp.pack(&[
        ("modrinth.index.json", MR),
        ("overrides/config/中文.json", b"old"),
        ("client-overrides/config/中文.json", b"new"),
    ]);
    let prepared = archive::prepare(&path, &|| false).unwrap();
    let instance = temp.0.join("instance");
    std::fs::create_dir(&instance).unwrap();
    let count = extract(&prepared, &instance);
    assert_eq!(count.0, 1);
    assert_eq!(
        std::fs::read(instance.join("config/中文.json")).unwrap(),
        b"new"
    );
    let count = extract(&prepared, &instance);
    assert_eq!(count.1, 1);
    std::fs::write(instance.join("config/中文.json"), b"bad").unwrap();
    let count = extract(&prepared, &instance);
    assert_eq!(count.1, 0);
    assert_eq!(
        std::fs::read(instance.join("config/中文.json")).unwrap(),
        b"new"
    );
}

#[test]
fn 下载目标与覆盖文件冲突拒绝() {
    let mut value: serde_json::Value = serde_json::from_slice(MR).unwrap();
    value["files"] = serde_json::json!([{"path":"mods/a.jar","hashes":{"sha1":"a".repeat(40)},"downloads":["https://cdn.modrinth.com/a.jar"],"fileSize":1}]);
    let bytes = serde_json::to_vec(&value).unwrap();
    let temp = TestDir::new();
    let path = temp.pack(&[
        ("modrinth.index.json", &bytes),
        ("overrides/mods/a.jar", b"a"),
    ]);
    assert!(archive::prepare(&path, &|| false).is_err());
}

#[test]
fn 未知环境保守保留且不直接排除客户端模组() {
    let mut value: serde_json::Value = serde_json::from_slice(MR).unwrap();
    value["files"] = serde_json::json!([{"path":"mods/a.jar","hashes":{"sha1":"a".repeat(40)},"downloads":["https://cdn.modrinth.com/a.jar"],"fileSize":1,"env":{"server":"unsupported","client":"未来值"}}]);
    let bytes = serde_json::to_vec(&value).unwrap();
    let temp = TestDir::new();
    let path = temp.pack(&[("modrinth.index.json", &bytes)]);
    let prepared = archive::prepare(&path, &|| false).unwrap();
    assert_eq!(prepared.plan.files.len(), 1);
    assert_eq!(prepared.plan.warnings.len(), 1);
}

#[tokio::test]
async fn 来源关闭零访问且不创建工作区() {
    let temp = TestDir::new();
    let path = temp.pack(&[("manifest.json", CF)]);
    let config = triage_config::Config::default();
    let data = temp.0.join("data");
    let error = super::import_pack(
        ImportRequest {
            archive_path: path.display().to_string(),
        },
        data.clone(),
        config,
        ImportCredentials::default(),
        callbacks(),
    )
    .await
    .unwrap_err();
    assert!(error.message.contains("来源已关闭"));
    assert!(!data.exists());
}

#[tokio::test]
async fn 无下载清单成功描述生成且原包不变() {
    let temp = TestDir::new();
    let path = temp.pack(&[
        ("modrinth.index.json", MR),
        ("overrides/config/a.json", b"{}"),
    ]);
    let before = std::fs::read(&path).unwrap();
    let result = super::import_pack(
        ImportRequest {
            archive_path: path.display().to_string(),
        },
        temp.0.join("data"),
        triage_config::Config::default(),
        ImportCredentials::default(),
        callbacks(),
    )
    .await
    .unwrap();
    assert_eq!(result.files, 1);
    let descriptor: super::InstanceDescriptor = serde_json::from_slice(
        &std::fs::read(Path::new(&result.instance_root).join(super::INSTANCE_DESCRIPTOR)).unwrap(),
    )
    .unwrap();
    assert!(descriptor.complete);
    assert_eq!(descriptor.game_version, "1.20.1");
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn 清单体积超限无需下载即拒绝() {
    let mut value: serde_json::Value = serde_json::from_slice(MR).unwrap();
    value["files"] = serde_json::json!([{"path":"mods/a.jar","hashes":{"sha1":"a".repeat(40)},"downloads":["https://cdn.modrinth.com/a.jar"],"fileSize":safety::MAX_FILE + 1}]);
    let bytes = serde_json::to_vec(&value).unwrap();
    let temp = TestDir::new();
    let path = temp.pack(&[("modrinth.index.json", &bytes)]);
    assert!(archive::prepare(&path, &|| false).is_err());
}

#[tokio::test]
async fn 缺少清单或同时带两种清单时必须换包() {
    for entries in [
        vec![("说明.txt", b"test".as_slice())],
        vec![
            ("modrinth.index.json", MR),
            ("manifest.json", b"{}".as_slice()),
        ],
    ] {
        let temp = TestDir::new();
        let path = temp.pack(&entries);
        let data = temp.0.join("data");
        let failure = super::import_pack(
            ImportRequest {
                archive_path: path.display().to_string(),
            },
            data.clone(),
            triage_config::Config::default(),
            ImportCredentials::default(),
            callbacks(),
        )
        .await
        .unwrap_err();
        assert!(!failure.retryable && !failure.cancelled);
        assert!(failure.message.contains("选择另一份"));
        assert!(!data.exists());
    }
}

#[test]
fn 逐跳来源边界不允许跨来源() {
    assert!(
        super::download::source_url(
            "https://mediafilez.forgecdn.net/a",
            super::ImportFormat::Mrpack
        )
        .is_err()
    );
    assert!(
        super::download::source_url(
            "https://cdn.modrinth.com/a",
            super::ImportFormat::Curseforge
        )
        .is_err()
    );
    assert!(
        super::download::source_url(
            "https://mod.mcimirror.top/a",
            super::ImportFormat::Curseforge
        )
        .is_err()
    );
    for host in [
        "edge.forgecdn.net",
        "media.forgecdn.net",
        "mediafilez.forgecdn.net",
    ] {
        assert!(
            super::download::source_url(
                &format!("https://{host}/a"),
                super::ImportFormat::Curseforge
            )
            .is_ok()
        );
    }
}

#[test]
fn 官方工件身份固定项目文件分发与官方地址() {
    let file = serde_json::json!({"data": {
        "id": 21, "gameId": 432, "modId": 12, "isAvailable": true, "fileName": "测试模组.jar",
        "fileLength": 3, "downloadUrl": "https://edge.forgecdn.net/files/21/fixture.jar",
        "hashes": [{"algo": 1, "value": "A".repeat(40)}]
    }});
    let project = serde_json::json!({"data": {"id": 12, "gameId": 432, "classId": 6, "allowModDistribution": true}});
    let parse = |file: &serde_json::Value, project: &serde_json::Value| {
        super::download::parse_official_file(
            &serde_json::to_vec(file).unwrap(),
            &serde_json::to_vec(project).unwrap(),
            12,
            21,
        )
    };
    let resolved = parse(&file, &project).unwrap();
    assert_eq!(resolved.path, "mods/测试模组.jar");
    assert_eq!(resolved.size, 3);
    assert_eq!(resolved.hash, ExpectedHash::Sha1("a".repeat(40)));
    for (field, value) in [
        ("id", serde_json::json!(22)),
        ("modId", serde_json::json!(13)),
        ("gameId", serde_json::json!(1)),
        ("isAvailable", serde_json::json!(false)),
        ("isAvailable", serde_json::json!(null)),
        ("downloadUrl", serde_json::json!(null)),
        (
            "downloadUrl",
            serde_json::json!("https://mod.mcimirror.top/a"),
        ),
        ("hashes", serde_json::json!([])),
        ("fileLength", serde_json::json!(0)),
        (
            "hashes",
            serde_json::json!([{"algo": 2, "value": "a".repeat(32)}]),
        ),
        (
            "hashes",
            serde_json::json!([{"algo": 1, "value": "a".repeat(40)}, {"algo": 1, "value": "b".repeat(40)}]),
        ),
    ] {
        let mut changed = file.clone();
        changed["data"][field] = value;
        assert!(parse(&changed, &project).is_err(), "应拒绝 {field}");
    }
    for (field, value) in [
        ("id", serde_json::json!(13)),
        ("gameId", serde_json::json!(1)),
        ("allowModDistribution", serde_json::json!(false)),
        ("allowModDistribution", serde_json::json!(null)),
        ("classId", serde_json::json!(null)),
    ] {
        let mut changed = project.clone();
        changed["data"][field] = value;
        assert!(parse(&file, &changed).is_err(), "应拒绝 {field}");
    }
}

#[test]
fn 官方下载计划明确告知弱摘要限制() {
    let temp = TestDir::new();
    let mut manifest: serde_json::Value = serde_json::from_slice(CF).unwrap();
    manifest["files"] = serde_json::json!([{"projectID": 12, "fileID": 21, "required": true}]);
    let bytes = serde_json::to_vec(&manifest).unwrap();
    let path = temp.pack(&[("manifest.json", &bytes)]);
    let prepared = archive::prepare(&path, &|| false).unwrap();
    assert_eq!(
        prepared.plan.warnings,
        [super::download::CURSEFORGE_INTEGRITY_NOTICE],
    );
}

#[tokio::test]
async fn 无官方凭据不会发布遗留的未完成实例() {
    let temp = TestDir::new();
    let mut manifest: serde_json::Value = serde_json::from_slice(CF).unwrap();
    manifest["files"] = serde_json::json!([{"projectID": 12, "fileID": 21, "required": true}]);
    let bytes = serde_json::to_vec(&manifest).unwrap();
    let path = temp.pack(&[("manifest.json", &bytes)]);
    let prepared = archive::prepare(&path, &|| false).unwrap();
    let data = temp.0.join("data");
    let workspace = safety::workspace(&data, &prepared.archive_sha256).unwrap();
    let instance = workspace.join("instance");
    let old_file = instance.join("mods/fixture.jar");
    std::fs::create_dir_all(old_file.parent().unwrap()).unwrap();
    std::fs::write(&old_file, b"old").unwrap();
    let mut config = triage_config::Config::default();
    assert!(config.set_source_enabled("curseforge", true));
    let error = super::import_pack(
        ImportRequest {
            archive_path: path.display().to_string(),
        },
        data,
        config,
        ImportCredentials::default(),
        callbacks(),
    )
    .await
    .unwrap_err();
    assert!(error.message.contains("CurseForge 官方客户端"));
    assert_eq!(error.completed, 0);
    assert!(!instance.join(super::INSTANCE_DESCRIPTOR).exists());
    assert_eq!(std::fs::read(old_file).unwrap(), b"old");
    assert_eq!(read_progress(&workspace)["status"], "failed");
}

#[tokio::test]
async fn 不用官方弱摘要复用旧网络副本即使字节完全匹配() {
    let temp = TestDir::new();
    let old_file = temp.0.join("mods/fixture.jar");
    std::fs::create_dir_all(old_file.parent().unwrap()).unwrap();
    std::fs::write(&old_file, b"old").unwrap();
    let hash = safety::hash_reader::<sha1::Sha1>(&b"old"[..], 3, &|| false).unwrap();
    let file = archive::DownloadFile {
        source: super::ImportFormat::Curseforge,
        path: "mods/fixture.jar".into(),
        size: 3,
        hash: ExpectedHash::Sha1(hash),
        urls: Vec::new(),
    };
    let client = super::download::client().unwrap();
    let staging = safety::Staging::begin(&temp.0).unwrap();
    assert!(
        super::download::obtain(
            &client,
            &temp.0,
            &staging,
            &file,
            &callbacks(),
            tokio::time::Instant::now() + super::download::DOWNLOAD_BUDGET
        )
        .await
        .is_err()
    );
    assert_eq!(std::fs::read(old_file).unwrap(), b"old");
}

#[test]
fn 最终核验拒绝文件篡改和清单外文件() {
    let temp = TestDir::new();
    let path = temp.pack(&[
        ("modrinth.index.json", MR),
        ("overrides/config/a.json", b"yes"),
    ]);
    let prepared = archive::prepare(&path, &|| false).unwrap();
    let instance = temp.0.join("instance");
    std::fs::create_dir(&instance).unwrap();
    extract(&prepared, &instance);
    archive::verify_complete(&prepared, &instance, &[], &|| false).unwrap();
    std::fs::write(instance.join("config/a.json"), b"bad").unwrap();
    assert!(archive::verify_complete(&prepared, &instance, &[], &|| false).is_err());
    extract(&prepared, &instance);
    std::fs::write(instance.join("unknown.jar"), b"bad").unwrap();
    assert!(archive::verify_complete(&prepared, &instance, &[], &|| false).is_err());
}

#[test]
fn zip符号链接条目不能导入() {
    let temp = TestDir::new();
    let path = temp.0.join("link.zip");
    let mut writer = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    writer
        .start_file(
            "modrinth.index.json",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
    writer.write_all(MR).unwrap();
    writer
        .add_symlink(
            "overrides/坏链接",
            "../../outside",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
    writer.finish().unwrap();
    assert!(archive::prepare(&path, &|| false).is_err());
}

#[tokio::test]
async fn 已验证下载文件可离线复用而同大小坏文件不复用() {
    let temp = TestDir::new();
    let target = temp.0.join("mods/a.jar");
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::fs::write(&target, b"yes").unwrap();
    let expected = safety::hash_reader::<sha2::Sha256>(&b"yes"[..], 3, &|| false).unwrap();
    let file = archive::DownloadFile {
        source: super::ImportFormat::Mrpack,
        path: "mods/a.jar".into(),
        size: 3,
        hash: ExpectedHash::Sha256(expected),
        urls: Vec::new(),
    };
    let client = super::download::client().unwrap();
    let staging = safety::Staging::begin(&temp.0).unwrap();
    assert!(
        super::download::obtain(
            &client,
            &temp.0,
            &staging,
            &file,
            &callbacks(),
            tokio::time::Instant::now() + super::download::DOWNLOAD_BUDGET
        )
        .await
        .unwrap()
    );
    std::fs::write(&target, b"bad").unwrap();
    assert!(
        super::download::obtain(
            &client,
            &temp.0,
            &staging,
            &file,
            &callbacks(),
            tokio::time::Instant::now() + super::download::DOWNLOAD_BUDGET
        )
        .await
        .is_err()
    );
}

#[tokio::test]
async fn 必需文件失败保留覆盖进度且不写完成标记() {
    let mut value: serde_json::Value = serde_json::from_slice(MR).unwrap();
    value["files"] = serde_json::json!([{"path":"mods/a.jar","hashes":{"sha1":"a".repeat(40)},"downloads":["https://cdn.modrinth.com/a.jar"],"fileSize":1}]);
    let bytes = serde_json::to_vec(&value).unwrap();
    let temp = TestDir::new();
    let path = temp.pack(&[
        ("modrinth.index.json", &bytes),
        ("overrides/config/a.json", b"{}"),
    ]);
    let cancelled = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let cancel_read = cancelled.clone();
    let callbacks = ImportCallbacks {
        cancel: Arc::new(move || cancel_read.load(std::sync::atomic::Ordering::SeqCst)),
        progress: Arc::new(move |event| {
            if event.phase == super::ImportPhase::Extracting && event.completed == 1 {
                cancelled.store(true, std::sync::atomic::Ordering::SeqCst);
            }
        }),
    };
    let error = super::import_pack(
        ImportRequest {
            archive_path: path.display().to_string(),
        },
        temp.0.join("data"),
        triage_config::Config::default(),
        ImportCredentials::default(),
        callbacks,
    )
    .await
    .unwrap_err();
    assert!(error.cancelled);
    assert_eq!(error.completed, 1);
    let workspace = Path::new(error.workspace.as_ref().unwrap());
    let progress = read_progress(workspace);
    assert_eq!(progress["status"], "cancelled");
    assert_eq!(progress["completed"], 1);
    assert!(workspace.join("instance/config/a.json").is_file());
    assert!(
        !workspace
            .join("instance")
            .join(super::INSTANCE_DESCRIPTOR)
            .exists()
    );
}

#[tokio::test]
async fn 工作区锁互斥且释放后可立即重试() {
    let temp = TestDir::new();
    let first = super::WorkspaceGuard::acquire(&temp.0).await.unwrap();
    assert!(super::WorkspaceGuard::acquire(&temp.0).await.is_err());
    drop(first);
    assert!(super::WorkspaceGuard::acquire(&temp.0).await.is_ok());
}

#[tokio::test]
async fn 新版中断后自动清理固定暂存槽并按摘要复用() {
    let temp = TestDir::new();
    let pack = temp.pack(&[
        ("modrinth.index.json", MR),
        ("overrides/config/原样.json", b"{}"),
    ]);
    let data = temp.0.join("data");
    let first = import_fixture(&pack, &data, callbacks()).await.unwrap();
    let workspace = Path::new(&first.workspace);
    let guard = super::WorkspaceGuard::acquire(workspace).await.unwrap();
    let staging = safety::Staging::begin(workspace).unwrap();
    let (interrupted, mut file) = staging.new_temp().unwrap();
    file.write_all("未完成".as_bytes()).unwrap();
    drop(file);
    drop(guard);
    let unrelated = interrupted.with_file_name("用户文件.part");
    std::fs::write(&unrelated, b"keep").unwrap();
    let replay = import_fixture(&pack, &data, callbacks()).await.unwrap();
    assert_eq!((replay.files, replay.reused), (1, 1));
    assert!(!interrupted.exists());
    assert_eq!(std::fs::read(unrelated).unwrap(), b"keep");
    assert_eq!(read_progress(workspace)["status"], "success");
}

#[tokio::test]
async fn 旧版疑似暂存文件只提示外部备份且声明同名文件照常导入() {
    let temp = TestDir::new();
    let pack = temp.pack(&[
        ("modrinth.index.json", MR),
        ("overrides/config/.mc-import-12-12345-0.part", b"keep"),
    ]);
    let data = temp.0.join("data");
    let first = import_fixture(&pack, &data, callbacks()).await.unwrap();
    let workspace = Path::new(&first.workspace);
    let instance = Path::new(&first.instance_root);
    let pending = instance.join("config/.mc-import-12-12345-1.part");
    std::fs::write(&pending, b"unknown").unwrap();
    let error = import_fixture(&pack, &data, callbacks()).await.unwrap_err();
    assert!(
        error
            .message
            .contains("请先将该文件备份到导入工作区之外，再重试")
    );
    assert_eq!(std::fs::read(&pending).unwrap(), b"unknown");
    assert!(!instance.join(super::INSTANCE_DESCRIPTOR).exists());
    assert_eq!(read_progress(workspace)["status"], "failed");

    let backup = temp.0.join("外部备份.part");
    std::fs::rename(pending, &backup).unwrap();
    let replay = import_fixture(&pack, &data, callbacks()).await.unwrap();
    assert_eq!(replay.reused, 1);
    assert_eq!(std::fs::read(backup).unwrap(), b"unknown");
    assert_eq!(
        std::fs::read(instance.join("config/.mc-import-12-12345-0.part")).unwrap(),
        b"keep"
    );
}

#[tokio::test]
async fn 取消在最终复核时落盘且撤销旧完成描述() {
    let temp = TestDir::new();
    let pack = temp.pack(&[
        ("modrinth.index.json", MR),
        ("overrides/config/配置.json", b"{}"),
    ]);
    let data = temp.0.join("data");
    let first = import_fixture(&pack, &data, callbacks()).await.unwrap();
    let cancelled = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let read = cancelled.clone();
    let error = import_fixture(
        &pack,
        &data,
        ImportCallbacks {
            cancel: Arc::new(move || read.load(std::sync::atomic::Ordering::SeqCst)),
            progress: Arc::new(move |event| {
                if event.phase == super::ImportPhase::Verifying {
                    cancelled.store(true, std::sync::atomic::Ordering::SeqCst);
                }
            }),
        },
    )
    .await
    .unwrap_err();
    let workspace = Path::new(&first.workspace);
    assert!(error.cancelled);
    assert_eq!((error.completed, error.reused), (1, 1));
    assert_eq!(read_progress(workspace)["status"], "cancelled");
    assert!(
        !Path::new(&first.instance_root)
            .join(super::INSTANCE_DESCRIPTOR)
            .exists()
    );
}

#[tokio::test]
async fn 完成标记提交后即使进度无法更新仍报告成功() {
    let temp = TestDir::new();
    let pack = temp.pack(&[("modrinth.index.json", MR)]);
    let data = temp.0.join("data");
    let result = import_fixture(
        &pack,
        &data,
        ImportCallbacks {
            cancel: Arc::new(|| false),
            progress: Arc::new(|event| {
                if event.phase == super::ImportPhase::Verifying {
                    let progress = Path::new(&event.workspace.unwrap()).join("progress.json");
                    std::fs::rename(&progress, progress.with_extension("backup")).unwrap();
                    std::fs::create_dir(progress).unwrap();
                }
            }),
        },
    )
    .await
    .unwrap();
    assert!(
        Path::new(&result.instance_root)
            .join(super::INSTANCE_DESCRIPTOR)
            .is_file()
    );
    assert!(
        result
            .warnings
            .iter()
            .any(|warning| warning.contains("未能保存最终进度记录"))
    );
}

#[tokio::test]
async fn 完成描述提交失败返回失败且进度不先成功() {
    let temp = TestDir::new();
    let pack = temp.pack(&[("modrinth.index.json", MR)]);
    let data = temp.0.join("data");
    let error = import_fixture(
        &pack,
        &data,
        ImportCallbacks {
            cancel: Arc::new(|| false),
            progress: Arc::new(|event| {
                if event.phase == super::ImportPhase::Verifying {
                    let workspace = PathBuf::from(event.workspace.unwrap());
                    assert_eq!(read_progress(&workspace)["status"], "running");
                    // 空目录不触发文件清单核验；但完成标记必须是普通文件。
                    std::fs::create_dir(
                        workspace.join("instance").join(super::INSTANCE_DESCRIPTOR),
                    )
                    .unwrap();
                }
                assert_ne!(event.phase, super::ImportPhase::Finished);
            }),
        },
    )
    .await
    .unwrap_err();
    assert!(
        error.message.contains("无法提交导入完成标记"),
        "{}",
        error.message
    );
    assert!(!error.cancelled);
    let workspace = Path::new(error.workspace.as_ref().unwrap());
    assert_eq!(read_progress(workspace)["status"], "failed");
}

#[tokio::test]
async fn 准备阶段零计数事件可以在开始哈希前取消() {
    let temp = TestDir::new();
    let pack = temp.pack(&[("modrinth.index.json", MR)]);
    let data = temp.0.join("data");
    let cancelled = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let read = cancelled.clone();
    let error = import_fixture(
        &pack,
        &data,
        ImportCallbacks {
            cancel: Arc::new(move || read.load(std::sync::atomic::Ordering::SeqCst)),
            progress: Arc::new(move |event| {
                assert_eq!(event.phase, super::ImportPhase::Preparing);
                assert_eq!(event.total, 0);
                cancelled.store(true, std::sync::atomic::Ordering::SeqCst);
            }),
        },
    )
    .await
    .unwrap_err();
    assert!(error.cancelled);
    assert!(!data.exists());
}

#[test]
fn 后到的取消不改写已经取得的普通失败() {
    let mut state = super::ProgressState::new(callbacks());
    state.callbacks.cancel = Arc::new(|| true);
    let error = state.failure("受控文件核验失败");
    assert!(!error.cancelled);
    assert_eq!(error.message, "受控文件核验失败");
}

#[cfg(windows)]
#[test]
fn 工作区拒绝已有目录重解析点() {
    use std::os::windows::fs::symlink_dir;
    let temp = TestDir::new();
    let outside = temp.0.join("outside");
    std::fs::create_dir(&outside).unwrap();
    let data = temp.0.join("data");
    let hash = "a".repeat(64);
    let root = data.join("import-workspaces").join(&hash);
    std::fs::create_dir_all(&root).unwrap();
    if symlink_dir(&outside, root.join("instance")).is_err() {
        return;
    }
    assert!(safety::workspace(&data, &hash).is_err());
    assert!(!outside.join("mods").exists());
}
