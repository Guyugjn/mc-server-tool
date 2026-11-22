use super::*;
use crate::{CurseForgeSource, RemoteSource};
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

// 三个可解包的单文件 ZIP，各自的指纹及 SHA-1 由独立实现生成。
const SAMPLES: [(&str, u32, &str, &str); 3] = [
    (
        "8b9ed9d3",
        3_240_154_970,
        "7c837a84810b8fc180379f3211c0b47358614589",
        "dd756e946f4c6ca3bd117eca26b09ae37c3c1587e5d71c0210d0ef192cb1bb42",
    ),
    (
        "31cfd04a",
        544_553_424,
        "f7bdf86458aaf04bef82c117a336f840e14aa6e0",
        "326d38aae5caacf0da08beff81a0e46da4d6f593ca2cec91d0326db3baae4e14",
    ),
    (
        "a7ffd73d",
        3_044_155_605,
        "7cf9346645f4dfdfb0c38a0b33db08a858688331",
        "50cdaca679b4b7c0798ebdf734902cef9723f9a39bcaf31dabaa273bb5bea6db",
    ),
];
fn profile(path: &std::path::Path, sha256: &str) -> ModProfile {
    serde_json::from_value(json!({"id":"中文", "file_name":"测试.jar", "file_path":path, "file_size":113, "file_sha256":sha256,
        "loader":"unknown", "mod_id":"示例", "display_name":"示例", "description":"", "version":"1", "entrypoints":[], "dependency_sides":[], "readable":true,
        "verdict":{"requirement":"unresolved", "supporting":[], "dissenting":[], "inconclusive":[]}})).unwrap()
}
fn exact(project: u32, fprint: u32, sha1: &str) -> Value {
    json!({"id":project,"file":{"id":project+100,"gameId":432,"modId":project,"fileFingerprint":fprint,"fileLength":113,"hashes":[{"algo":1,"value":sha1}]}})
}
#[tokio::test]
async fn 官方协议批量匹配三个合成归档但不作为侧别() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let http = HttpClient::new_fingerprint_fixture(listener.local_addr().unwrap().port()).unwrap();
    let ctx = ProbeContext::new(&http, Arc::new(|| false))
        .with_curseforge_key("offline-fixture-only".into())
        .for_batch();
    let directory = std::env::temp_dir().join(format!(
        "cf-archive-{}-{}",
        std::process::id(),
        listener.local_addr().unwrap().port()
    ));
    std::fs::create_dir(&directory).unwrap();
    let mut profiles = Vec::new();
    let mut matches = Vec::new();
    for (index, (crc, fp, sha1, sha256)) in SAMPLES.into_iter().enumerate() {
        let octet = 65 + index;
        let encoded = format!(
            "504b030414000000000000002158{crc}0100000001000000070000006d6f642e747874{octet:02x}504b0102140014000000000000002158{crc}01000000010000000700000000000000000000008001000000006d6f642e747874504b0506000000000100010035000000260000000000"
        );
        let bytes: Vec<_> = (0..encoded.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&encoded[i..i + 2], 16).unwrap())
            .collect();
        let path = directory.join(format!("样本{index}.jar"));
        std::fs::write(&path, bytes).unwrap();
        profiles.push(profile(&path, sha256));
        matches.push(exact(20 + index as u32, fp, sha1));
    }
    matches.reverse();
    profiles.push(profiles[0].clone());
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut data = Vec::new();
        loop {
            let mut block = [0; 256];
            let n = stream.read(&mut block).await.unwrap();
            assert!(n > 0 && data.len() < 8192);
            data.extend_from_slice(&block[..n]);
            if let Some(pos) = data.windows(4).position(|b| b == b"\r\n\r\n")
                && let Ok(body) = serde_json::from_slice::<Value>(&data[pos + 4..])
            {
                let headers = std::str::from_utf8(&data[..pos])
                    .unwrap()
                    .to_ascii_lowercase();
                assert!(headers.starts_with("post /v1/fingerprints/432 http/1.1\r\n"));
                assert!(
                    headers
                        .lines()
                        .any(|l| l == "x-api-key: offline-fixture-only")
                );
                assert_eq!(
                    body,
                    json!({"fingerprints":[544_553_424_u32,3_044_155_605_u32,3_240_154_970_u32]})
                );
                break;
            }
        }
        let body = json!({"data":{"exactMatches":matches}}).to_string();
        stream
            .write_all(
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .as_bytes(),
            )
            .await
            .unwrap();
    });
    let result = CurseForgeSource
        .probe_batch_with_context(&profiles, &http, &ctx)
        .await;
    tokio::time::timeout(std::time::Duration::from_secs(2), server)
        .await
        .unwrap()
        .unwrap();
    for (row, project) in result.iter().zip([20, 21, 22, 20]) {
        let evidence = &row.as_ref().unwrap()[0];
        assert!(evidence.supports.is_none());
        assert_eq!(evidence.confidence, triage_core::Confidence::Hint);
        assert!(
            evidence
                .rationale
                .contains(&format!("项目 {project}，文件 {}", project + 100))
        );
    }
    for p in profiles.iter().take(3) {
        std::fs::remove_file(&p.file_path).unwrap();
    }
    std::fs::remove_dir(directory).unwrap();
}

#[tokio::test]
async fn 未授权不读取指纹且超限取消不发请求() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let http = HttpClient::new_fingerprint_fixture(listener.local_addr().unwrap().port()).unwrap();
    let no_key = ProbeContext::new(&http, Arc::new(|| false));
    let mut p = profile(std::path::Path::new("不存在的归档.jar"), SAMPLES[0].3);
    assert!(lookup(std::slice::from_ref(&p), &http, &no_key).await[0].is_none());
    p.file_size = MAX_BYTES + 1;
    let ctx = no_key.with_curseforge_key("offline-fixture-only".into());
    let result = lookup(std::slice::from_ref(&p), &http, &ctx).await;
    assert!(result[0].as_ref().unwrap()[0].rationale.contains("上限"));
    let path = std::env::temp_dir().join(format!(
        "cf-sha256-mismatch-{}-{}.jar",
        std::process::id(),
        listener.local_addr().unwrap().port()
    ));
    std::fs::write(&path, [b'x'; 113]).unwrap();
    let wrong_hash = profile(&path, SAMPLES[0].3);
    let result = lookup(&[wrong_hash], &http, &ctx).await;
    std::fs::remove_file(path).unwrap();
    assert!(
        result[0].as_ref().unwrap()[0]
            .rationale
            .contains("摘要不符")
    );
    http.inflight().close();
    let result = lookup(std::slice::from_ref(&p), &http, &ctx).await;
    assert!(result[0].as_ref().unwrap()[0].rationale.contains("取消"));
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(10), listener.accept())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn 官方拒绝后停止同轮指纹但保留无凭据网页核查() {
    for status in ["401 Unauthorized", "403 Forbidden"] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let http = HttpClient::new_fingerprint_fixture(address.port()).unwrap();
        let context = ProbeContext::new(&http, Arc::new(|| false))
            .with_curseforge_key("offline-fixture-only".into());
        let directory = std::env::temp_dir().join(format!(
            "cf-denied-{}-{}",
            std::process::id(),
            address.port()
        ));
        std::fs::create_dir(&directory).unwrap();
        let bytes = [b'x'; 113];
        let path = directory.join("样本.jar");
        std::fs::write(&path, bytes).unwrap();
        let mut profile = profile(&path, &crate::file_identity::hex(Sha256::digest(bytes)));
        profile.mod_id = "embeddium".into();
        profile.display_name = "Embeddium".into();
        profile.file_name = "embeddium.jar".into();
        let first_batch = context.for_batch();
        let respond = async {
            let (mut stream, _) =
                tokio::time::timeout(std::time::Duration::from_secs(3), listener.accept())
                    .await
                    .unwrap()
                    .unwrap();
            let mut request = Vec::new();
            loop {
                let mut buffer = [0; 1024];
                let received = stream.read(&mut buffer).await.unwrap();
                assert!(received > 0 && request.len() < 8192);
                request.extend_from_slice(&buffer[..received]);
                if let Some(end) = request.windows(4).position(|part| part == b"\r\n\r\n")
                    && serde_json::from_slice::<Value>(&request[end + 4..]).is_ok()
                {
                    break;
                }
            }
            assert!(request.starts_with(b"POST /v1/fingerprints/432 "));
            stream
                .write_all(
                    format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .as_bytes(),
                )
                .await
                .unwrap();
        };
        let (match_result, ()) = tokio::join!(
            lookup(std::slice::from_ref(&profile), &http, &first_batch),
            respond
        );
        assert!(match_result[0].is_none());
        assert!(context.curseforge_api_denied());
        assert!(!context.curseforge_web_denied());
        let next_batch = context.for_batch();
        assert!(lookup(std::slice::from_ref(&profile), &http, &next_batch).await[0].is_none());
        let search_base = format!("http://{address}/minecraft/search?search=");
        let serve_page = async {
            let (mut stream, _) =
                tokio::time::timeout(std::time::Duration::from_secs(3), listener.accept())
                    .await
                    .unwrap()
                    .unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                let mut buffer = [0; 1024];
                let received = stream.read(&mut buffer).await.unwrap();
                assert!(received > 0 && request.len() < 8192);
                request.extend_from_slice(&buffer[..received]);
            }
            assert!(request.starts_with(b"GET /minecraft/search?search="));
            assert!(
                !String::from_utf8_lossy(&request)
                    .to_ascii_lowercase()
                    .contains("x-api-key:")
            );
            let body = r#"<a href="/minecraft/mc-mods/embeddium">Embeddium</a>"#;
            stream
                .write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
        };
        let (evidence, ()) = tokio::join!(
            CurseForgeSource.probe_with_search_base(&profile, &http, &next_batch, &search_base),
            serve_page
        );
        assert_eq!(
            evidence[0].reference.as_deref(),
            Some("https://www.curseforge.com/minecraft/mc-mods/embeddium")
        );
        assert!(evidence[1].rationale.contains("官方接口拒绝"));
        assert!(
            evidence
                .iter()
                .all(|item| item.supports.is_none() && !item.kind.is_retryable())
        );
        assert!(!ProbeContext::new(&http, Arc::new(|| false)).curseforge_api_denied());
        std::fs::remove_dir_all(directory).unwrap();
    }
}

struct CountingReader<'a> {
    source: std::io::Cursor<&'a [u8]>,
    bytes_read: usize,
    rewinds: usize,
    max_read: usize,
}

impl<'a> CountingReader<'a> {
    fn new(bytes: &'a [u8], max_read: usize) -> Self {
        Self {
            source: std::io::Cursor::new(bytes),
            bytes_read: 0,
            rewinds: 0,
            max_read,
        }
    }
}

impl Read for CountingReader<'_> {
    fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
        let len = bytes.len().min(self.max_read);
        let count = Read::read(&mut self.source, &mut bytes[..len])?;
        self.bytes_read += count;
        Ok(count)
    }
}

impl Seek for CountingReader<'_> {
    fn seek(&mut self, position: std::io::SeekFrom) -> std::io::Result<u64> {
        self.rewinds += 1;
        self.source.seek(position)
    }
}

#[test]
fn 跨块短读小文件省一遍且大文件和缓冲竞争保留流式回退() {
    let slots = tokio::sync::Semaphore::new(1);
    let mut first_batch = ReadBuffers::new(&slots);
    let mut second_batch = ReadBuffers::new(&slots);
    let sample = b"abc\t \n\rxyz\x0b0".repeat(BUFFERED_BYTES / 11 + 2);
    for size in [BUFFERED_BYTES, 3, BLOCK_BYTES + 7, 0, BUFFERED_BYTES + 1] {
        let bytes = &sample[..size];
        let sha256 = crate::file_identity::hex(Sha256::digest(bytes));
        let sha1 = crate::file_identity::hex(Sha1::digest(bytes));
        let mut input = CountingReader::new(bytes, 8191);
        let result =
            read_content(&mut input, size as u64, &sha256, &mut first_batch, || false).unwrap();
        let mut streamed = CountingReader::new(bytes, 8191);
        let baseline = read_content(
            &mut streamed,
            size as u64,
            &sha256,
            &mut second_batch,
            || false,
        )
        .unwrap();
        assert_eq!(slots.available_permits(), 0);
        assert!(second_batch.buffered.is_none());
        let passes = if size > BUFFERED_BYTES { 2 } else { 1 };
        assert_eq!(
            (input.bytes_read, input.rewinds),
            (passes * size, passes - 1)
        );
        assert_eq!((streamed.bytes_read, streamed.rewinds), (2 * size, 1));
        assert_eq!(result.fingerprint, baseline.fingerprint);
        assert_eq!(result.sha1, sha1);
        assert_eq!(result.sha1, baseline.sha1);
        assert_eq!(result.length, size as u64);
    }
    drop(first_batch);
    assert_eq!(slots.available_permits(), 1);
}

#[test]
fn 流式与缓冲路径都拒绝取消长度变化和错误完整摘要() {
    let bytes = vec![b'a'; BLOCK_BYTES + 7];
    let size = bytes.len() as u64;
    let expected = crate::file_identity::hex(Sha256::digest(&bytes));
    for slots in [0, 1] {
        let limiter = tokio::sync::Semaphore::new(slots);
        let mut buffers = ReadBuffers::new(&limiter);
        let mut reader = CountingReader::new(&bytes, BLOCK_BYTES);
        let checks = std::cell::Cell::new(0);
        let error = read_content(&mut reader, size, &expected, &mut buffers, || {
            checks.set(checks.get() + 1);
            checks.get() > 1
        });
        assert_eq!(error.unwrap_err(), CANCELLED);
        assert_eq!((reader.bytes_read, reader.rewinds), (BLOCK_BYTES, 0));
        for (claimed_size, claimed_hash, expected_error) in [
            (size - 1, expected.as_str(), GREW),
            (size + 1, expected.as_str(), SHRANK),
            (
                size,
                "错误的完整摘要",
                "文件内容与扫描摘要不符，未查询官方指纹",
            ),
        ] {
            let mut reader = CountingReader::new(&bytes, BLOCK_BYTES);
            assert_eq!(
                read_content(
                    &mut reader,
                    claimed_size,
                    claimed_hash,
                    &mut buffers,
                    || false
                )
                .unwrap_err(),
                expected_error
            );
            assert!(reader.bytes_read <= 2 * bytes.len());
        }
    }
}

#[test]
fn 冲突摘要错误游戏和重复项目身份不强行命中() {
    let id = Identity {
        fingerprint: SAMPLES[0].1,
        length: 113,
        sha1: SAMPLES[0].2.into(),
    };
    let good = exact(22, id.fingerprint, &id.sha1);
    for (path, val) in [
        ("/file/gameId", json!(1)),
        ("/file/modId", json!(33)),
        ("/file/fileLength", json!(114)),
        ("/file/hashes", json!([])),
        ("/file/hashes/0/value", json!(SAMPLES[1].2)),
    ] {
        let mut bad = good.clone();
        *bad.pointer_mut(path).unwrap() = val;
        let hits = serde_json::from_value(json!({"exactMatches":[bad]})).unwrap();
        assert!(match_file(&id, &hits).unwrap().reference.is_none());
    }
    let conflict =
        serde_json::from_value(json!({"exactMatches":[good,exact(23,id.fingerprint,&id.sha1)]}))
            .unwrap();
    assert!(match_file(&id, &conflict).unwrap().reference.is_none());
    let partial =
        serde_json::from_value(json!({"exactMatches":[],"partialMatches":[good]})).unwrap();
    assert!(match_file(&id, &partial).is_none());
}
