use super::*;
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::time::Duration;
use triage_net::{Cache, SiteLimiter, ThrottleConfig};

static SEQ: AtomicU64 = AtomicU64::new(0);

struct Server {
    base: String,
    paths: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl Server {
    fn new(reply: impl Fn(&str) -> (u16, Value) + Send + 'static) -> Self {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let paths = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let thread_paths = Arc::clone(&paths);
        let thread_stop = Arc::clone(&stop);
        let handle = std::thread::spawn(move || {
            while !thread_stop.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        stream.set_nonblocking(false).unwrap();
                        stream
                            .set_read_timeout(Some(Duration::from_secs(2)))
                            .unwrap();
                        let mut bytes = Vec::new();
                        let mut buffer = [0; 2048];
                        loop {
                            let count = stream.read(&mut buffer).unwrap_or(0);
                            if count == 0 {
                                break;
                            }
                            bytes.extend_from_slice(&buffer[..count]);
                            if bytes.windows(4).any(|part| part == b"\r\n\r\n")
                                || bytes.len() > 8192
                            {
                                break;
                            }
                        }
                        let request = String::from_utf8_lossy(&bytes);
                        let path = request.split_whitespace().nth(1).unwrap_or("");
                        thread_paths.lock().unwrap().push(path.to_string());
                        let (status, value) = reply(path);
                        let body = value.to_string();
                        let response = format!(
                            "HTTP/1.1 {status} Test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = stream.write_all(response.as_bytes());
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            base,
            paths,
            stop,
            handle: Some(handle),
        }
    }
    fn paths(&self) -> Vec<String> {
        self.paths.lock().unwrap().clone()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            handle.join().unwrap();
        }
    }
}

struct Sample {
    path: std::path::PathBuf,
    hash: String,
}
impl Sample {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "modtriage-identity-{}-{}.jar",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::SeqCst)
        ));
        let bytes = b"modtriage-test-file";
        std::fs::write(&path, bytes).unwrap();
        let hash =
            file_identity::hash_file(path.to_str().unwrap(), bytes.len() as u64, || false).unwrap();
        Self { path, hash }
    }
    fn profile(&self) -> ModProfile {
        serde_json::from_value(json!({
            "id":"测试", "file_name":"sample.jar", "file_path":self.path.to_str().unwrap(),
            "file_size":std::fs::metadata(&self.path).unwrap().len(), "loader":"fabric",
            "metadata_origin":"fabric.mod.json", "mod_id":"sample", "display_name":"Sample",
            "description":"", "version":"1", "declared_environment":null, "entrypoints":[],
            "dependency_sides":[], "readable":true, "read_error":null,
            "verdict":{"requirement":"unresolved","supporting":[],"dissenting":[],"inconclusive":[]}
        }))
        .unwrap()
    }
    fn version(&self, environment: &str) -> Value {
        json!({"id":"v1","project_id":"p1","version_number":"1","loaders":["fabric"],
            "files":[{"hashes":{"sha512":self.hash},"size":self.profile().file_size}],
            "environment":environment})
    }
}
impl Drop for Sample {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn client() -> HttpClient {
    HttpClient::new_loopback_fixture(
        SiteLimiter::new(ThrottleConfig {
            concurrency: 3,
            min_interval: Duration::ZERO,
        }),
        Cache::with_default_ttl(),
    )
    .unwrap()
}
fn source(mirror: &Server, official: &Server) -> ModrinthSource {
    ModrinthSource {
        bases: [mirror.base.clone(), official.base.clone()],
    }
}
#[test]
fn 生产查询与探活均按镜像再官方的顺序() {
    let source = ModrinthSource::default();
    assert_eq!(source.bases, [MIRROR_API, OFFICIAL_API]);
    assert_eq!(
        ModrinthSource::PROBE_ENDPOINTS
            .each_ref()
            .map(ProbeEndpoint::url),
        [
            "https://mod.mcimirror.top/modrinth/v2/search?query=jei&limit=1",
            "https://api.modrinth.com/v2/search?query=jei&limit=1",
        ],
    );
}

fn project(server: SideTag, client: SideTag) -> Project {
    Project {
        slug: "jei".into(),
        title: "Just Enough Items".into(),
        description: String::new(),
        environment: None,
        server_side: server,
        client_side: client,
    }
}

#[test]
fn 旧字段映射与项目级置信度保持保守() {
    assert_eq!(
        from_project(&project(SideTag::Required, SideTag::Required), "jei").supports,
        Some(SideRequirement::BothSides)
    );
    let evidence = from_project(&project(SideTag::Unsupported, SideTag::Required), "jei");
    assert_eq!(evidence.supports, Some(SideRequirement::DisplayOnly));
    assert_eq!(evidence.confidence, Confidence::Probable);
    for (server, expected) in [
        (SideTag::Optional, Some(SideRequirement::ServerOptional)),
        (SideTag::Unknown, None),
    ] {
        assert_eq!(
            from_project(&project(server, SideTag::Required), "jei").supports,
            expected
        );
    }
    assert_eq!(
        from_project(&project(SideTag::Unsupported, SideTag::Unsupported), "jei").supports,
        None
    );
    assert_eq!(
        from_project(&project(SideTag::Required, SideTag::Required), "另一个名字").supports,
        None
    );
}

#[test]
fn 新环境覆盖所有已知取值且可选未知不被旧值升级() {
    for (name, expected) in [
        ("client_only", Some(SideRequirement::DisplayOnly)),
        ("singleplayer_only", Some(SideRequirement::DisplayOnly)),
        ("server_only", Some(SideRequirement::BothSides)),
        ("dedicated_server_only", Some(SideRequirement::BothSides)),
        ("client_and_server", Some(SideRequirement::BothSides)),
        (
            "server_only_client_optional",
            Some(SideRequirement::BothSides),
        ),
        (
            "client_only_server_optional",
            Some(SideRequirement::ServerOptional),
        ),
        ("client_or_server", Some(SideRequirement::ServerOptional)),
        (
            "client_or_server_prefers_both",
            Some(SideRequirement::ServerOptional),
        ),
        ("unknown", None),
        ("future_value", None),
    ] {
        let environment: Environment = serde_json::from_value(json!(name)).unwrap();
        assert_eq!(environment.requirement(), expected, "环境 {name}");
    }
    assert_eq!(
        environment_requirement(
            Some(Environment::Unknown),
            SideTag::Required,
            SideTag::Required
        ),
        None
    );
    assert_eq!(
        environment_requirement(
            Some(Environment::ClientOnly),
            SideTag::Required,
            SideTag::Required
        ),
        None
    );
    assert_eq!(
        environment_requirement(
            Some(Environment::ClientOnlyServerOptional),
            SideTag::Unsupported,
            SideTag::Required
        ),
        None
    );
}

#[test]
fn 项目聚合环境混合未知空集合与冲突均不自动剔除() {
    let mut p = project(SideTag::Unknown, SideTag::Unknown);
    for environments in [
        vec![],
        vec![Environment::ClientOnly, Environment::ServerOnly],
        vec![Environment::ClientOnly, Environment::Unknown],
        vec![
            Environment::ClientOnlyServerOptional,
            Environment::ClientOnly,
        ],
    ] {
        p.environment = Some(environments);
        assert_eq!(aggregate_requirement(&p), None);
    }
    p.environment = Some(vec![Environment::ClientOnly]);
    assert_eq!(
        aggregate_requirement(&p),
        Some(SideRequirement::DisplayOnly)
    );
    p.server_side = SideTag::Required;
    assert_eq!(aggregate_requirement(&p), None);
    assert!(
        serde_json::from_value::<Project>(
            json!({"slug":"x","title":"X","environment":"client_only"})
        )
        .is_err()
    );
}

#[test]
fn 精确匹配不把本体与附属库混同() {
    let hit = |slug: &str, title: &str| SearchHit {
        slug: slug.into(),
        title: title.into(),
    };
    assert!(exact_search_hit(&[hit("create-api", "Create API")], "Create").is_none());
    let hits = [
        hit("jei", "Just Enough Items"),
        hit("jei-fork", "Just Enough Items"),
    ];
    assert!(exact_search_hit(&hits, "Just Enough Items").is_none());
    assert!(exact_search_hit(&hits, "jei").is_some());
    let p = Project {
        slug: "create".into(),
        title: "Create".into(),
        ..project(SideTag::Required, SideTag::Required)
    };
    assert!(!project_matches_identity(&p, "Create API", "create_api"));
    assert!(project_matches_identity(&p, "Create", "create"));
}

#[test]
fn 文件哈希流式一致且取消大小变化与超限不产生身份() {
    let sample = Sample::new();
    let expected = "54e25004934b49d34996d27f7abd1a5f6822cb7b9ad6620b6f77ca801e4fd8d4574720df159b82fd3d249431ece638117448692403c056eccca17e76b5dce1df";
    assert_eq!(sample.hash, expected);
    let path = sample.path.to_str().unwrap();
    assert!(file_identity::hash_file(path, sample.profile().file_size, || true).is_err());
    assert!(file_identity::hash_file(path, 0, || false).is_err());
    assert!(file_identity::hash_file(path, 513 * 1024 * 1024, || false).is_err());
}

#[tokio::test]
async fn 镜像版本身份吻合直接使用且不访问官方() {
    let sample = Sample::new();
    let version = sample.version("client_only");
    let mirror = Server::new(move |_| (200, version.clone()));
    let official = Server::new(|_| (500, json!({})));
    let evidence = source(&mirror, &official)
        .probe(&sample.profile(), &client())
        .await;
    assert_eq!(evidence.len(), 1);
    assert_eq!(evidence[0].supports, Some(SideRequirement::DisplayOnly));
    assert_eq!(evidence[0].provider, "modrinth");
    assert_eq!(
        evidence[0].scope,
        triage_core::model::EvidenceScope::Archive
    );
    assert!(
        evidence[0]
            .reference
            .as_ref()
            .unwrap()
            .starts_with(&mirror.base)
    );
    assert_eq!(official.paths().len(), 0, "镜像完整时不得访问官方");
    assert!(mirror.paths()[0].contains(&sample.hash));
}

#[tokio::test]
async fn 镜像缺环境时官方版本优先且不计双票() {
    let sample = Sample::new();
    let official_version = sample.version("server_only");
    let mut old = sample.version("client_only");
    old.as_object_mut().unwrap().remove("environment");
    old["server_side"] = json!("unsupported");
    old["client_side"] = json!("required");
    let mirror = Server::new(move |_| (200, old.clone()));
    let official = Server::new(move |_| (200, official_version.clone()));
    let evidence = source(&mirror, &official)
        .probe(&sample.profile(), &client())
        .await;
    assert_eq!(evidence.len(), 1);
    assert_eq!(
        evidence[0].supports,
        Some(SideRequirement::BothSides),
        "证据：{evidence:?}；镜像：{:?}；官方：{:?}",
        mirror.paths(),
        official.paths()
    );
    assert!(evidence[0].rationale.contains("官方备用"));
    assert_eq!(evidence[0].confidence, Confidence::Verified);
    assert!(
        evidence[0]
            .reference
            .as_ref()
            .unwrap()
            .starts_with(&official.base)
    );
}

#[tokio::test]
async fn 镜像故障回退官方且旧字段仍可兼容() {
    let sample = Sample::new();
    let mut version = sample.version("server_only");
    version.as_object_mut().unwrap().remove("environment");
    version["server_side"] = json!("required");
    let mirror = Server::new(|_| (503, json!({})));
    let official = Server::new(move |_| (200, version.clone()));
    let evidence = source(&mirror, &official)
        .probe(&sample.profile(), &client())
        .await;
    assert_eq!(
        evidence[0].supports,
        Some(SideRequirement::BothSides),
        "证据：{evidence:?}；镜像：{:?}；官方：{:?}",
        mirror.paths(),
        official.paths()
    );
    assert!(evidence[0].rationale.contains("503"));
}

#[tokio::test]
async fn 哈希大小或加载器错配不得采信也不降级名称误判() {
    let sample = Sample::new();
    for key in ["hash", "size", "loader"] {
        let mut version = sample.version("client_only");
        match key {
            "hash" => version["files"][0]["hashes"]["sha512"] = json!("wrong"),
            "size" => version["files"][0]["size"] = json!(0),
            _ => version["loaders"] = json!(["forge"]),
        }
        let mirror_value = version.clone();
        let mirror = Server::new(move |_| (200, mirror_value.clone()));
        let official = Server::new(move |_| (200, version.clone()));
        let evidence = source(&mirror, &official)
            .probe(&sample.profile(), &client())
            .await;
        assert!(evidence.iter().all(|item| item.supports.is_none()));
        assert!(
            mirror
                .paths()
                .iter()
                .all(|path| path.starts_with("/version_file/"))
        );
    }
}

#[tokio::test]
async fn 哈希未收录才退回项目数组并标明版本未核验() {
    let sample = Sample::new();
    let mirror = Server::new(|path| {
        if path.starts_with("/version_file/") {
            (404, json!({}))
        } else {
            (
                200,
                json!({"slug":"jei","title":"Just Enough Items","environment":["client_only"]}),
            )
        }
    });
    let official = Server::new(|_| (404, json!({})));
    let mut profile = sample.profile();
    profile.mod_id = "jei".into();
    profile.display_name = "Just Enough Items".into();
    let evidence = source(&mirror, &official).probe(&profile, &client()).await;
    assert_eq!(
        evidence.len(),
        2,
        "证据：{evidence:?}；镜像：{:?}；官方：{:?}",
        mirror.paths(),
        official.paths()
    );
    assert!(evidence[0].supports.is_none());
    assert_eq!(evidence[1].supports, Some(SideRequirement::DisplayOnly));
    assert!(evidence[1].rationale.contains("未核实当前文件版本"));
}

#[tokio::test]
async fn 相近首词不阻断后续精确词且提示不投票() {
    let mirror = Server::new(|path| {
        if path.starts_with("/search?query=Create&") {
            (
                200,
                json!({"hits":[{"slug":"create-api","title":"Create API"}]}),
            )
        } else if path.starts_with("/search?query=jei&") {
            (
                200,
                json!({"hits":[{"slug":"jei","title":"Just Enough Items"}]}),
            )
        } else {
            (
                200,
                json!({"slug":"jei","title":"Just Enough Items","environment":["client_and_server"]}),
            )
        }
    });
    let official = Server::new(|_| (500, json!({})));
    let sample = Sample::new();
    let mut profile = sample.profile();
    profile.mod_id = "jei".into();
    profile.display_name = "Just Enough Items".into();
    let http = client();
    let ticket = http.inflight().ticket();
    let evidence = source(&mirror, &official)
        .search(&http, &["Create".into(), "jei".into()], &profile, &ticket)
        .await;
    assert_eq!(
        evidence.len(),
        2,
        "证据：{evidence:?}；镜像：{:?}；官方：{:?}",
        mirror.paths(),
        official.paths()
    );
    assert!(evidence[0].supports.is_none());
    assert_eq!(evidence[1].supports, Some(SideRequirement::BothSides));
    assert_eq!(official.paths().len(), 0);
}

#[tokio::test]
async fn 取消后不读档也不访问任一端点() {
    let sample = Sample::new();
    let mirror = Server::new(|_| (200, json!({})));
    let official = Server::new(|_| (200, json!({})));
    let http = client();
    http.inflight().close();
    let evidence = source(&mirror, &official)
        .probe(&sample.profile(), &http)
        .await;
    assert!(evidence.iter().all(|item| item.supports.is_none()));
    assert_eq!(mirror.paths().len(), 0);
    assert_eq!(official.paths().len(), 0);
}

#[test]
fn 原始可选侧别与新环境冲突不产生剔除结论() {
    assert_eq!(
        environment_requirement(
            Some(Environment::ClientOnly),
            SideTag::Optional,
            SideTag::Required
        ),
        None
    );
    let future: SideTag = serde_json::from_value(json!("future_side")).unwrap();
    assert_eq!(
        environment_requirement(Some(Environment::ClientOrServer), future, SideTag::Optional),
        None
    );
    assert_eq!(
        environment_requirement(None, SideTag::Optional, future),
        None
    );
    let mut p = project(SideTag::Optional, SideTag::Required);
    p.environment = Some(vec![Environment::ClientOnly]);
    assert_eq!(aggregate_requirement(&p), None);
    assert_eq!(
        environment_requirement(
            Some(Environment::ClientAndServer),
            SideTag::Required,
            SideTag::Optional
        ),
        None
    );
}

#[tokio::test]
async fn 镜像项目身份不符时仍核查官方身份() {
    let mirror = Server::new(|_| {
        (
            200,
            json!({"slug":"jei-fork","title":"JEI Fork","environment":["client_only"]}),
        )
    });
    let official = Server::new(|_| {
        (
            200,
            json!({"slug":"jei","title":"Just Enough Items","environment":["client_and_server"]}),
        )
    });
    let sample = Sample::new();
    let mut profile = sample.profile();
    profile.mod_id = "jei".into();
    profile.display_name = "Just Enough Items".into();
    let http = client();
    let ticket = http.inflight().ticket();
    let evidence = source(&mirror, &official)
        .by_name(&http, &profile, &ticket)
        .await;
    assert_eq!(evidence[0].supports, Some(SideRequirement::BothSides));
    assert_ne!(official.paths(), Vec::<String>::new(), "应访问官方备用");
    assert!(
        evidence[0]
            .reference
            .as_ref()
            .unwrap()
            .starts_with(&official.base)
    );
}

#[tokio::test]
async fn 旧扫描票据在重建后仍禁止哈希及名称查询() {
    let mirror = Server::new(|_| (200, json!({})));
    let official = Server::new(|_| (200, json!({})));
    let sample = Sample::new();
    let http = client();
    let ticket = http.inflight().ticket();
    http.inflight().close();
    assert!(http.inflight().rebuild_if_closed());
    let src = source(&mirror, &official);
    assert!(
        src.version_by_hash(&http, &sample.profile(), &sample.hash, &ticket)
            .await
            .is_err()
    );
    let evidence = src.by_name(&http, &sample.profile(), &ticket).await;
    assert!(evidence.iter().all(|item| item.supports.is_none()));
    assert_eq!(mirror.paths().len(), 0);
    assert_eq!(official.paths().len(), 0);
}

#[test]
fn 查询词与中文截断不损坏文本() {
    assert_eq!(slugify("Just Enough Items"), "just-enough-items");
    assert_eq!(slugify("JEI"), "jei");
    assert!(!form_query("机械 动力").contains(' '));
    assert_eq!(text::truncate_chars("机械动力扩展", 3), "机械动…");
}
