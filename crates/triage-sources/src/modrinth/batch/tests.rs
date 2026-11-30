use super::*;
use crate::{RemoteSource, modrinth::file_identity};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::time::Duration;
use triage_core::SideRequirement;
use triage_net::{Cache, SiteLimiter, ThrottleConfig};

static SEQ: AtomicU64 = AtomicU64::new(0);

#[tokio::test]
async fn 批量缺项单查重试同轮只读取一次完整摘要() {
    let fixture = Fixture::new(9001);
    let server = Server::new(|path, _| {
        if path.contains("version_files") {
            (200, json!({}))
        } else {
            (500, json!({"error":"离线故障"}))
        }
    });
    let source = source(&server, &server);
    let http = client();
    let context = crate::ProbeContext::new(&http, Arc::new(|| false));
    let profile = fixture.profile();
    assert!(
        source
            .probe_batch_with_context(std::slice::from_ref(&profile), &http, &context)
            .await[0]
            .is_none()
    );
    for _ in 0..3 {
        let evidence = source.probe_with_context(&profile, &http, &context).await;
        assert!(evidence.iter().any(|e| e.kind.is_retryable()));
    }
    assert_eq!(
        context.reads.load(Ordering::SeqCst),
        1,
        "批量缺项和三次单查共用一遍完整读取"
    );
    let next = crate::ProbeContext::new(&http, Arc::new(|| false));
    assert_eq!(next.sha512(&profile).await.unwrap(), fixture.hash);
    assert_eq!(
        next.reads.load(Ordering::SeqCst),
        1,
        "新扫描必须重新读取完整文件"
    );
}

#[tokio::test]
async fn 双端批量确证缺项直接名称查询且热查零新增请求() {
    let fixture = Fixture::new(9010);
    let mirror = Server::new(|path, _| {
        if path.starts_with("POST /version_files ") {
            (200, json!({}))
        } else if path.starts_with("GET /project/fixture ") {
            (
                200,
                json!({"slug":"fixture","title":"Fixture","environment":["client_or_server"]}),
            )
        } else {
            (500, json!({}))
        }
    });
    let official = Server::new(|_, _| (200, json!({})));
    let source = source(&mirror, &official);
    let http = client();
    let context = crate::ProbeContext::new(&http, Arc::new(|| false));
    let profile = fixture.profile();
    assert!(
        source
            .probe_batch_with_context(std::slice::from_ref(&profile), &http, &context)
            .await[0]
            .is_none()
    );
    assert_eq!((mirror.count(), official.count()), (1, 1));
    assert!(context.modrinth_missing(&fixture.hash));
    assert!(
        !context.for_batch().modrinth_missing(&fixture.hash),
        "下一分块不能继承缺项"
    );
    for _ in 0..2 {
        let e = source.probe_with_context(&profile, &http, &context).await;
        assert_eq!(e[0].kind, triage_core::EvidenceKind::NotFound);
        assert_eq!(e[1].supports, Some(SideRequirement::ServerOptional));
        assert_eq!(e[1].confidence, triage_core::Confidence::Probable);
        assert_eq!(
            (mirror.count(), official.count()),
            (2, 1),
            "两次批量、一条项目请求、零次逐文件哈希请求"
        );
    }
    assert_eq!(context.reads.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn 部分失败不完整或错配均不能证明双端缺项() {
    for (status, value) in [
        (503, json!({})),
        (404, json!({})),
        (200, json!({"error":"错误响应"})),
        (200, json!(null)),
    ] {
        let fixture = Fixture::new(12);
        let version = fixture.version();
        let hash = fixture.hash.clone();
        let mirror = Server::new(move |method, _| {
            if method.starts_with("POST ") {
                if value.is_null() {
                    (status, json!({hash.clone(): {"id":"坏项"}}))
                } else {
                    (status, value.clone())
                }
            } else {
                (200, version.clone())
            }
        });
        let official = Server::new(|_, _| (200, json!({})));
        let src = source(&mirror, &official);
        let http = client();
        let ctx = crate::ProbeContext::new(&http, Arc::new(|| false));
        let profile = fixture.profile();
        assert!(
            src.probe_batch_with_context(std::slice::from_ref(&profile), &http, &ctx)
                .await[0]
                .is_none()
        );
        assert!(!ctx.modrinth_missing(&fixture.hash));
        let e = src.probe_with_context(&profile, &http, &ctx).await;
        assert_eq!(e[0].supports, Some(SideRequirement::DisplayOnly));
        assert_eq!(
            mirror
                .requests
                .lock()
                .unwrap()
                .iter()
                .filter(|(path, _)| path.starts_with("GET /version_file/"))
                .count(),
            1
        );
    }
}

#[tokio::test]
async fn 同批坏记录不证明其他文件缺项且保留有效命中() {
    for bad_from_official in [false, true] {
        let valid = Fixture::new(21);
        let incomplete = Fixture::new(22);
        let omitted = Fixture::new(23);
        let valid_record = json!({valid.hash.clone(): valid.version()});
        let bad_record = json!({incomplete.hash.clone(): {"id":"不完整"}});
        let mut mirror_records = valid_record;
        let official_records = if bad_from_official {
            bad_record
        } else {
            mirror_records[&incomplete.hash] = bad_record[&incomplete.hash].clone();
            json!({})
        };
        let single = omitted.version();
        let mirror = Server::new(move |path, _| {
            if path.starts_with("POST /version_files ") {
                (200, mirror_records.clone())
            } else if path.starts_with("GET /version_file/") {
                (200, single.clone())
            } else {
                (500, json!({}))
            }
        });
        let official = Server::new(move |_, _| (200, official_records.clone()));
        let source = source(&mirror, &official);
        let http = client();
        let context = crate::ProbeContext::new(&http, Arc::new(|| false));
        let profiles = [valid.profile(), incomplete.profile(), omitted.profile()];
        let result = source
            .probe_batch_with_context(&profiles, &http, &context)
            .await;
        assert_eq!(
            result[0].as_ref().unwrap()[0].supports,
            Some(SideRequirement::DisplayOnly),
        );
        assert!(result[1].is_none());
        assert!(result[2].is_none());
        assert!(!context.modrinth_missing(&omitted.hash));
        let evidence = source
            .probe_with_context(&profiles[2], &http, &context)
            .await;
        assert_eq!(evidence[0].supports, Some(SideRequirement::DisplayOnly));
        assert_eq!(evidence[0].confidence, triage_core::Confidence::Verified);
        assert_eq!(
            mirror
                .requests
                .lock()
                .unwrap()
                .iter()
                .filter(|(path, _)| path.starts_with("GET /version_file/"))
                .count(),
            1,
        );
    }
}

#[tokio::test]
async fn 官方批量限流不得记录双端缺项() {
    let fixture = Fixture::new(13);
    let mirror = Server::new(|_, _| (200, json!({})));
    let official = Server::new(|_, _| (429, json!({})));
    let src = source(&mirror, &official);
    let http = client();
    let ctx = crate::ProbeContext::new(&http, Arc::new(|| false));
    let e = src
        .probe_batch_with_context(&[fixture.profile()], &http, &ctx)
        .await;
    assert_eq!(
        e[0].as_ref().unwrap()[0].kind,
        triage_core::EvidenceKind::RateLimited
    );
    assert!(!ctx.modrinth_missing(&fixture.hash));
    assert_eq!((mirror.count(), official.count()), (1, 1));
}

#[tokio::test]
async fn 三种可选环境按当前文件高可信输出并保留安装建议() {
    for (environment, reason) in [
        ("client_only_server_optional", "客户端使用"),
        ("client_or_server", "独立使用"),
        ("client_or_server_prefers_both", "推荐双端安装"),
    ] {
        let fixture = Fixture::new(4);
        let mut version = fixture.version();
        version["environment"] = json!(environment);
        let records = json!({fixture.hash.clone():version.clone()});
        let mirror = Server::new(move |method, _| {
            if method.starts_with("POST ") {
                (200, records.clone())
            } else {
                (200, version.clone())
            }
        });
        let official = Server::new(|_, _| panic!("不需回退"));
        let src = source(&mirror, &official);
        let http = client();
        let profile = fixture.profile();
        let batch = src.probe_batch(std::slice::from_ref(&profile), &http).await;
        let single = src.probe(&profile, &http).await;
        for e in [&batch[0].as_ref().unwrap()[0], &single[0]] {
            assert_eq!(e.supports, Some(SideRequirement::ServerOptional));
            assert_eq!(e.confidence, triage_core::Confidence::Verified);
            assert_eq!(e.scope, triage_core::model::EvidenceScope::Archive);
            assert!(e.rationale.contains(reason));
        }
    }
}

#[tokio::test]
async fn 摘要绑定完整扫描身份且取消后不能借新代次复用() {
    let fixture = Fixture::new(9002);
    let http = client();
    let flag = Arc::new(AtomicBool::new(false));
    let cancel = Arc::clone(&flag);
    let context = crate::ProbeContext::new(&http, Arc::new(move || cancel.load(Ordering::SeqCst)));
    let mut profile = fixture.profile();
    context.sha512(&profile).await.unwrap();
    profile.file_sha256 = Some("0".repeat(64));
    assert!(
        context
            .sha512(&profile)
            .await
            .unwrap_err()
            .contains("身份已变化")
    );
    profile.file_sha256 = None;
    profile.file_size += 1;
    assert!(context.sha512(&profile).await.is_err());
    flag.store(true, Ordering::SeqCst);
    http.inflight().close();
    assert!(http.inflight().rebuild_if_closed());
    assert!(
        context
            .sha512(&fixture.profile())
            .await
            .unwrap_err()
            .contains("取消")
    );
    assert_eq!(context.reads.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn 新扫描拒绝沿用改写前完整身份() {
    let fixture = Fixture::new(9003);
    let http = client();
    let context = crate::ProbeContext::new(&http, Arc::new(|| false));
    let profile = fixture.profile();
    let old_hash = context.sha512(&profile).await.unwrap();
    #[cfg(windows)]
    assert!(
        std::fs::write(&fixture.path, b"changed").is_err(),
        "固定身份期间拒绝改写文件"
    );
    drop(context);
    std::fs::write(&fixture.path, b"changed").unwrap();
    let next = crate::ProbeContext::new(&http, Arc::new(|| false));
    let changed = fixture.profile();
    assert_ne!(next.sha512(&changed).await.unwrap(), old_hash);
    assert!(next.sha512(&profile).await.is_err());
}

struct Fixture {
    path: std::path::PathBuf,
    hash: String,
}
impl Fixture {
    fn new(number: usize) -> Self {
        let path = std::env::temp_dir().join(format!(
            "modtriage-batch-{}-{}.jar",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::SeqCst)
        ));
        let bytes = format!("离线批量夹具-{number}");
        std::fs::write(&path, bytes.as_bytes()).unwrap();
        let hash =
            file_identity::hash_file(path.to_str().unwrap(), bytes.len() as u64, || false).unwrap();
        Self { path, hash }
    }
    fn profile(&self) -> ModProfile {
        serde_json::from_value(json!({
            "id":self.hash,"file_name":"fixture.jar","file_path":self.path.to_str().unwrap(),
            "file_size":std::fs::metadata(&self.path).unwrap().len(),"loader":"fabric",
            "metadata_origin":"fabric.mod.json","mod_id":"fixture","display_name":"Fixture",
            "description":"","version":"1","declared_environment":null,"entrypoints":[],
            "dependency_sides":[],"readable":true,"read_error":null,
            "verdict":{"requirement":"unresolved","supporting":[],"dissenting":[],"inconclusive":[]}
        }))
        .unwrap()
    }
    fn version(&self) -> Value {
        json!({"id":"v1","project_id":"p1","version_number":"1","loaders":["fabric"],
            "files":[{"hashes":{"sha512":self.hash},"size":self.profile().file_size}],
            "environment":"client_only"})
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

struct Server {
    base: String,
    requests: Arc<Mutex<Vec<(String, Value)>>>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}
impl Server {
    fn new(reply: impl Fn(&str, &Value) -> (u16, Value) + Send + 'static) -> Self {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let records = Arc::clone(&requests);
        let stopping = Arc::clone(&stop);
        let thread = std::thread::spawn(move || {
            while !stopping.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        stream.set_nonblocking(false).unwrap();
                        stream
                            .set_read_timeout(Some(Duration::from_secs(2)))
                            .unwrap();
                        let mut bytes = Vec::new();
                        let (header_end, body_len) = loop {
                            let mut buffer = [0; 2048];
                            let count = stream.read(&mut buffer).unwrap_or(0);
                            if count == 0 {
                                break (bytes.len(), 0);
                            }
                            bytes.extend_from_slice(&buffer[..count]);
                            assert!(bytes.len() < 128 * 1024);
                            if let Some(start) =
                                bytes.windows(4).position(|part| part == b"\r\n\r\n")
                            {
                                let header_end = start + 4;
                                let header = String::from_utf8_lossy(&bytes[..header_end]);
                                let length = header
                                    .lines()
                                    .find_map(|line| {
                                        let (key, value) = line.split_once(':')?;
                                        key.eq_ignore_ascii_case("content-length")
                                            .then(|| value.trim().parse::<usize>().unwrap())
                                    })
                                    .unwrap_or(0);
                                break (header_end, length);
                            }
                        };
                        while bytes.len() < header_end + body_len {
                            let mut buffer = [0; 2048];
                            let count = stream.read(&mut buffer).unwrap_or(0);
                            if count == 0 {
                                break;
                            }
                            bytes.extend_from_slice(&buffer[..count]);
                        }
                        let header = String::from_utf8_lossy(&bytes[..header_end]);
                        let first = header.lines().next().unwrap_or("").to_owned();
                        let body =
                            serde_json::from_slice(&bytes[header_end..]).unwrap_or(Value::Null);
                        records.lock().unwrap().push((first.clone(), body.clone()));
                        let (status, value) = reply(&first, &body);
                        let body = value.to_string();
                        let _ = write!(
                            stream,
                            "HTTP/1.1 {status} Test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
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
            requests,
            stop,
            thread: Some(thread),
        }
    }
    fn count(&self) -> usize {
        self.requests.lock().unwrap().len()
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            thread.join().unwrap();
        }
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
fn all_records(fixtures: &[Fixture]) -> Value {
    Value::Object(
        fixtures
            .iter()
            .map(|fixture| (fixture.hash.clone(), fixture.version()))
            .collect(),
    )
}

#[tokio::test]
async fn 离线基线六十四文件单请求与热缓存零请求() {
    let fixtures: Vec<_> = (0..64).map(Fixture::new).collect();
    let records = all_records(&fixtures);
    let mirror = Server::new(move |method, body| {
        if method.starts_with("GET /version_file/") {
            let hash = method
                .trim_start_matches("GET /version_file/")
                .split('?')
                .next()
                .unwrap();
            return (200, records[hash].clone());
        }
        assert_eq!(method, "POST /version_files HTTP/1.1");
        assert_eq!(body["algorithm"], "sha512");
        assert_eq!(body["hashes"].as_array().unwrap().len(), 64);
        (200, records.clone())
    });
    let official = Server::new(|_, _| panic!("完整镜像不应访问官方"));
    let profiles: Vec<_> = fixtures.iter().map(Fixture::profile).collect();
    let http = client();
    let source = source(&mirror, &official);
    for profile in &profiles {
        assert_eq!(
            source.probe(profile, &client()).await[0].supports,
            Some(SideRequirement::DisplayOnly)
        );
    }
    assert_eq!(mirror.count(), 64, "同一离线夹具逐文件冷查询64次");
    let serial = crate::ProbeContext::new(&http, Arc::new(|| false));
    for (profile, fixture) in profiles.iter().zip(&fixtures) {
        assert_eq!(serial.sha512(profile).await.unwrap(), fixture.hash);
    }
    assert_eq!(serial.sha512_jobs.load(Ordering::SeqCst), 64);
    assert_eq!(serial.reads.load(Ordering::SeqCst), 64);
    for _ in 0..2 {
        let batch = crate::ProbeContext::new(&http, Arc::new(|| false));
        let result = source
            .probe_batch_with_context(&profiles, &http, &batch)
            .await;
        assert_eq!(batch.sha512_jobs.load(Ordering::SeqCst), 1);
        assert_eq!(batch.reads.load(Ordering::SeqCst), 64);
        assert_eq!(result.len(), 64);
        assert!(result.iter().all(|entry| {
            let evidence = &entry.as_ref().unwrap()[0];
            evidence.supports == Some(SideRequirement::DisplayOnly)
                && evidence.confidence == triage_core::Confidence::Verified
        }));
    }
    assert_eq!(
        mirror.count(),
        65,
        "逐文件冷64次，冷批量增加1次，热缓存增加0次"
    );
    assert_eq!(official.count(), 0);
}

#[tokio::test]
async fn 缺项与坏项仅官方补查且其他项保留() {
    let fixtures: Vec<_> = (0..3).map(Fixture::new).collect();
    let mut records = all_records(&fixtures);
    records.as_object_mut().unwrap().remove(&fixtures[1].hash);
    records[&fixtures[2].hash] = json!({"id":"坏项"});
    let mirror = Server::new(move |_, _| (200, records.clone()));
    let first_hash = fixtures[0].hash.clone();
    let records = all_records(&fixtures);
    let official = Server::new(move |_, body| {
        let requested = body["hashes"].as_array().unwrap();
        assert_eq!(requested.len(), 2);
        assert!(!requested.contains(&json!(first_hash)));
        (200, records.clone())
    });
    let result = source(&mirror, &official)
        .probe_batch(
            &fixtures.iter().map(Fixture::profile).collect::<Vec<_>>(),
            &client(),
        )
        .await;
    assert!(result.iter().all(Option::is_some));
    assert!(
        result[0].as_ref().unwrap()[0]
            .reference
            .as_ref()
            .unwrap()
            .starts_with(&mirror.base)
    );
    assert!(
        result[1].as_ref().unwrap()[0]
            .reference
            .as_ref()
            .unwrap()
            .starts_with(&official.base)
    );
}

#[tokio::test]
async fn 身份大小加载器及环境缺失逐条退回单文件() {
    for field in ["hash", "size", "loader", "environment"] {
        let fixture = Fixture::new(0);
        let mut version = fixture.version();
        match field {
            "hash" => version["files"][0]["hashes"]["sha512"] = json!("错误哈希"),
            "size" => version["files"][0]["size"] = json!(0),
            "loader" => version["loaders"] = json!(["forge"]),
            "environment" => {
                version.as_object_mut().unwrap().remove("environment");
            }
            _ => unreachable!(),
        }
        let records = json!({fixture.hash.clone():version});
        let official_records = records.clone();
        let mirror = Server::new(move |_, _| (200, records.clone()));
        let official = Server::new(move |_, _| (200, official_records.clone()));
        let result = source(&mirror, &official)
            .probe_batch(&[fixture.profile()], &client())
            .await;
        assert!(result[0].is_none(), "{field}未通过不可下结论");
    }
}

#[tokio::test]
async fn 可选未知及新旧环境冲突不得被名称回退升级() {
    for environment in [
        "client_only_server_optional",
        "future_environment",
        "client_only",
    ] {
        let fixture = Fixture::new(0);
        let mut version = fixture.version();
        version["environment"] = json!(environment);
        version["server_side"] = json!("required");
        let records = json!({fixture.hash.clone():version});
        let mirror = Server::new(move |_, _| (200, records.clone()));
        let official = Server::new(|_, _| panic!("完整环境无需回退"));
        let result = source(&mirror, &official)
            .probe_batch(&[fixture.profile()], &client())
            .await;
        assert_eq!(result[0].as_ref().unwrap()[0].supports, None);
    }
}

#[tokio::test]
async fn 空输入和取消均零网络且重复哈希只发一次() {
    let fixture = Fixture::new(0);
    let records = json!({fixture.hash.clone():fixture.version()});
    let mirror = Server::new(move |_, body| {
        assert_eq!(body["hashes"].as_array().unwrap().len(), 1);
        (200, records.clone())
    });
    let official = Server::new(|_, _| panic!("不应访问官方"));
    let source = source(&mirror, &official);
    let http = client();
    assert!(source.probe_batch(&[], &http).await.is_empty());
    http.inflight().close();
    let cancelled = source.probe_batch(&[fixture.profile()], &http).await;
    assert!(cancelled[0].is_some());
    assert_eq!(mirror.count(), 0);
    http.inflight().rebuild_if_closed();
    let result = source
        .probe_batch(&[fixture.profile(), fixture.profile()], &http)
        .await;
    assert!(result.iter().all(Option::is_some));
    assert_eq!(mirror.count(), 1);
}

#[tokio::test]
async fn 批量失败不掩盖逐文件回退() {
    let fixture = Fixture::new(0);
    let version = fixture.version();
    let mirror = Server::new(move |method, _| {
        if method.starts_with("POST ") {
            (503, json!({"error":"临时失败"}))
        } else {
            (200, version.clone())
        }
    });
    let official = Server::new(|_, _| (404, json!({})));
    let source = source(&mirror, &official);
    let http = client();
    assert!(source.probe_batch(&[fixture.profile()], &http).await[0].is_none());
    let single = source.probe(&fixture.profile(), &http).await;
    assert_eq!(single[0].supports, Some(SideRequirement::DisplayOnly));
}

#[tokio::test]
async fn 六十五文件分块且未请求返回项不参与裁决() {
    let fixtures: Vec<_> = (0..65).map(Fixture::new).collect();
    let records = all_records(&fixtures);
    let mirror = Server::new(move |_, body| {
        assert!(body["hashes"].as_array().unwrap().len() <= 64);
        (200, records.clone())
    });
    let official = Server::new(|_, _| panic!("完整镜像不应访问官方"));
    let http = client();
    let context = crate::ProbeContext::new(&http, Arc::new(|| false));
    let result = source(&mirror, &official)
        .probe_batch_with_context(
            &fixtures.iter().map(Fixture::profile).collect::<Vec<_>>(),
            &http,
            &context,
        )
        .await;
    assert_eq!(result.len(), 65);
    assert!(result.iter().all(Option::is_some));
    assert_eq!(mirror.count(), 2);
    assert_eq!(context.sha512_jobs.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn 在途取消跨重建不访问官方或新块() {
    let fixture = Fixture::new(0);
    let http = client();
    let limiter = http.inflight().clone();
    let records = json!({fixture.hash.clone():fixture.version()});
    let mirror = Server::new(move |_, _| {
        limiter.close();
        limiter.rebuild_if_closed();
        (200, records.clone())
    });
    let official = Server::new(|_, _| panic!("旧扫描取消后不得访问备用"));
    let result = source(&mirror, &official)
        .probe_batch(&[fixture.profile()], &http)
        .await;
    assert!(result[0].as_ref().unwrap()[0].supports.is_none());
    assert!(result[0].as_ref().unwrap()[0].rationale.contains("取消"));
    assert_eq!(official.count(), 0);
}

#[tokio::test]
async fn 未完成条目退回单条且成功项不丢失() {
    let fixtures: Vec<_> = (0..2).map(Fixture::new).collect();
    let records = json!({fixtures[0].hash.clone():fixtures[0].version()});
    let mirror = Server::new(move |_, _| (200, records.clone()));
    let official = Server::new(|_, body| {
        assert_eq!(body["hashes"].as_array().unwrap().len(), 1);
        (200, json!({}))
    });
    let result = source(&mirror, &official)
        .probe_batch(
            &fixtures.iter().map(Fixture::profile).collect::<Vec<_>>(),
            &client(),
        )
        .await;
    assert!(result[0].is_some());
    assert!(result[1].is_none());
}

#[tokio::test]
async fn 只读post缓存区分正文大小写并拒绝超长正文() {
    let server = Server::new(|_, body| (200, body.clone()));
    let http = client();
    let ticket = http.inflight().ticket();
    for body in [
        r#"{"hashes":["Abc"]}"#,
        r#"{"hashes":["abc"]}"#,
        r#"{"hashes":["Abc"]}"#,
    ] {
        let response = http
            .post_json_versioned_with_ticket::<Value>(SITE, "正文隔离", &server.base, body, &ticket)
            .await
            .unwrap();
        assert!(
            matches!(response, FetchOutcome::Ok(value) if value == serde_json::from_str::<Value>(body).unwrap())
        );
    }
    assert_eq!(server.count(), 2);
    assert!(
        http.post_json_versioned_with_ticket::<Value>(
            SITE,
            "正文隔离",
            &server.base,
            &"x".repeat(65 * 1024),
            &ticket
        )
        .await
        .is_err()
    );
    assert_eq!(server.count(), 2);
}

#[tokio::test]
#[ignore = "真实联网冒烟需显式运行；只发送固定虚构哈希，不读取用户模组"]
async fn 官方批量sha512契约真实联网冒烟() {
    let http = HttpClient::new(
        SiteLimiter::new(ThrottleConfig::api()),
        Cache::with_default_ttl(),
    )
    .unwrap();
    let ticket = http.inflight().ticket();
    let body = json!({"hashes":["0".repeat(128)],"algorithm":"sha512"}).to_string();
    let response = http
        .post_json_versioned_with_ticket::<BTreeMap<String, Value>>(
            SITE,
            "modrinth-batch-smoke",
            &format!("{}/version_files", super::super::OFFICIAL_API),
            &body,
            &ticket,
        )
        .await
        .unwrap();
    assert!(matches!(response, FetchOutcome::Ok(records) if records.is_empty()));
}
