use super::*;
use crate::installer::tests::{TestDirectory, http_response, simulate_http, simulated_jar};
use sha2::Digest;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

// 内容校验用例不测网络耗时；固定截止时间仅用于回收异常夹具。
const FIXTURE_TIMEOUT: Duration = Duration::from_mins(1);

fn client() -> Client {
    Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(FIXTURE_TIMEOUT)
        .build()
        .unwrap()
}
fn request_for<'a>(url: &'a str, expected: &'a ExpectedDigest) -> Download<'a> {
    Download {
        url,
        installer_mirror: false,
        expected,
        max_bytes: super::super::MAX_DOWNLOAD_BYTES,
        label: "测试安装器",
        cancel: &|| false,
        progress: &|_| {},
        on_bytes: &|_, _| {},
    }
}
fn digest(bytes: &[u8]) -> ExpectedDigest {
    ExpectedDigest::Sha256(crate::installer::digest_hex(&sha2::Sha256::digest(bytes)))
}

fn weak_digest(bytes: &[u8]) -> ExpectedDigest {
    ExpectedDigest::Sha1(crate::installer::digest_hex(&sha1::Sha1::digest(bytes)))
}

// 用同一测试任务响应回环请求，不另起需要竞争调度的线程。
async fn fixture_response(listener: tokio::net::TcpListener, response: &[u8]) {
    use tokio::io::AsyncBufReadExt as _;
    let (stream, _) = listener.accept().await.unwrap();
    let mut stream = tokio::io::BufReader::new(stream);
    let mut request = String::new();
    loop {
        request.clear();
        assert_ne!(stream.read_line(&mut request).await.unwrap(), 0);
        if request == "\r\n" {
            break;
        }
    }
    stream.write_all(response).await.unwrap();
}

#[test]
fn 只有显式开启且官方安装器坐标匹配时生成镜像地址() {
    for (url, expected) in [
        (
            crate::installer::forge_installer_url("1.20.1", "47.2.0"),
            "net/minecraftforge/forge/1.20.1-47.2.0/forge-1.20.1-47.2.0-installer.jar",
        ),
        (
            crate::installer::neoforge_installer_url("21.5.39-beta"),
            "net/neoforged/neoforge/21.5.39-beta/neoforge-21.5.39-beta-installer.jar",
        ),
    ] {
        assert_eq!(mirror_url(false, &url), None);
        assert_eq!(mirror_url(true, &url), Some(format!("{MIRROR}/{expected}")));
        for bad in [
            url.replacen("https://", "http://", 1),
            url.replacen(".net/", ".net.evil.test/", 1),
            format!("{url}.sha256"),
            format!("{url}?host=elsewhere"),
            url.replace("/net/", "/../net/"),
        ] {
            assert_eq!(mirror_url(true, &bad), None);
        }
    }
    assert!(
        mirror_url(
            true,
            "https://maven.fabricmc.net/net/fabricmc/fabric-installer/1.0/fabric-installer-1.0.jar"
        )
        .is_none()
    );
}

#[tokio::test]
async fn 镜像内容错误或跳转必须回官方重新完整校验() {
    let good = simulated_jar();
    let expected = digest(&good);
    for response in [
        http_response("200 OK", b"not the official jar"),
        b"HTTP/1.0 302 Found\r\nLocation: http://127.0.0.1:1/offsite\r\n\r\n".to_vec(),
        http_response("403 Forbidden", b"challenge"),
    ] {
        let (mirror, first) = simulate_http(vec![response]);
        let (url, second) = simulate_http(vec![http_response("200 OK", &good)]);
        let dir = TestDirectory::new();
        let dest = dir.0.join("安装器.jar");
        let msgs = std::sync::Mutex::new(Vec::new());
        let log = |s: &str| msgs.lock().unwrap().push(s.to_owned());
        let dl = Download {
            progress: &log,
            ..request_for(&url, &expected)
        };
        download_sources(&client(), &dl, &dest, Some(&mirror))
            .await
            .unwrap();
        first.join().unwrap();
        second.join().unwrap();
        assert!(
            msgs.into_inner()
                .unwrap()
                .iter()
                .any(|s| s.contains("将回到官方"))
        );
        assert_eq!(std::fs::read(&dest).unwrap(), good);
        assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 1);
    }
}

#[tokio::test]
async fn 安装器只有弱摘要时即使提供镜像也只访问官方() {
    let good = simulated_jar();
    let expected = weak_digest(&good);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let official = format!("http://{}/official", listener.local_addr().unwrap());
    let mirror = TcpListener::bind("127.0.0.1:0").unwrap();
    mirror.set_nonblocking(true).unwrap();
    let mirror_url = format!("http://{}/mirror", mirror.local_addr().unwrap());
    let dir = TestDirectory::new();
    let destination = dir.0.join("installer.jar");
    let client = client();
    let download = request_for(&official, &expected);
    let response = http_response("200 OK", &good);
    let (result, ()) = tokio::time::timeout(FIXTURE_TIMEOUT, async {
        tokio::join!(
            download_sources(&client, &download, &destination, Some(&mirror_url)),
            fixture_response(listener, &response),
        )
    })
    .await
    .unwrap();
    assert_eq!(result.unwrap(), good.len() as u64);
    assert_eq!(
        mirror.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    assert_eq!(std::fs::read(destination).unwrap(), good);
}

#[tokio::test]
async fn 运行资源拒绝跳转与不符内容并仅发布核验通过的官方文件() {
    let good = simulated_jar();
    let expected = weak_digest(&good);
    let dir = TestDirectory::new();
    let destination = dir.0.join("server.jar");
    let client = client();
    for (response, rejection) in [
        (
            b"HTTP/1.0 302 Found\r\nLocation: http://127.0.0.1:1/elsewhere\r\n\r\n".to_vec(),
            Some("不跟随跳转"),
        ),
        (
            http_response("200 OK", &good[..good.len() - 1]),
            Some("实际文件大小与官方元数据不一致"),
        ),
        (
            http_response("200 OK", &vec![b'x'; good.len()]),
            Some("与官方文件摘要不一致"),
        ),
        (http_response("200 OK", &good), None),
    ] {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let official = format!("http://{}/official", listener.local_addr().unwrap());
        let messages = std::sync::Mutex::new(Vec::new());
        let log = |line: &str| messages.lock().unwrap().push(line.to_owned());
        let asset = RuntimeDownload {
            url: &official,
            expected: &expected,
            size: good.len() as u64,
            label: "服务端本体",
            cancel: &|| false,
            progress: &log,
            deadline: tokio::time::Instant::now() + FIXTURE_TIMEOUT,
        };
        let cancelled = RuntimeDownload {
            cancel: &|| true,
            ..asset
        };
        assert!(
            download_runtime(&client, &cancelled, &destination)
                .await
                .unwrap_err()
                .is_cancelled()
        );
        let (result, ()) = tokio::time::timeout(FIXTURE_TIMEOUT, async {
            tokio::join!(
                download_runtime(&client, &asset, &destination),
                fixture_response(listener, &response),
            )
        })
        .await
        .unwrap();
        assert_eq!(result.unwrap(), rejection.is_none());
        let log = messages.into_inner().unwrap();
        assert!(
            log.iter()
                .any(|line| line.contains("不能独立证明文件真实性")),
            "{log:?}"
        );
        if let Some(rejection) = rejection {
            assert!(log.iter().any(|line| line.contains(rejection)), "{log:?}");
            assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 0);
        } else {
            assert_eq!(std::fs::read(&destination).unwrap(), good);
            assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 1);
        }
    }
}

#[tokio::test]
async fn 分片错误与缺损不得发布也不动已有文件() {
    let good = simulated_jar();
    let expected = digest(&good);
    for reply in [
        "Content-Range: bytes 1-1/10\r\n\r\na",
        "Content-Range: bytes 0-0/10\r\n\r\n",
        "Content-Range: bytes 0-0/10\r\n\r\nab",
        "Content-Range: bytes 0-0/9999999999\r\n\r\na",
    ] {
        let (url, server) = simulate_http(vec![
            format!("HTTP/1.0 206 Partial Content\r\n{reply}").into_bytes(),
        ]);
        let dir = TestDirectory::new();
        let dest = dir.0.join("安装器.jar");
        let foreign = dir.0.join("安装器.jar.part");
        std::fs::write(&dest, "已有文件".as_bytes()).unwrap();
        std::fs::write(&foreign, b"foreign").unwrap();
        assert!(
            download_to(&client(), &request_for(&url, &expected), &dest)
                .await
                .is_err()
        );
        server.join().unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), "已有文件".as_bytes());
        assert_eq!(std::fs::read(&foreign).unwrap(), b"foreign");
        assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 2);
    }
}

#[tokio::test]
async fn 瞬时错误重试一次而拒绝范围时整包回退() {
    let good = simulated_jar();
    let expected = digest(&good);
    for status in ["503 Unavailable", "416 Range Not Satisfiable"] {
        let (url, server) = simulate_http(vec![
            http_response(status, b""),
            http_response("200 OK", &good),
        ]);
        let dir = TestDirectory::new();
        let dest = dir.0.join("安装器.jar");
        download_to(&client(), &request_for(&url, &expected), &dest)
            .await
            .unwrap();
        server.join().unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), good);
    }
}

#[tokio::test]
async fn 校验成功也不覆盖下载期间出现的目标() {
    let good = simulated_jar();
    let expected = digest(&good);
    let (url, server) = simulate_http(vec![http_response("200 OK", &good)]);
    let dir = TestDirectory::new();
    let dest = dir.0.join("安装器.jar");
    let plant = |_: u64, _: u64| std::fs::write(&dest, b"already-owned").unwrap();
    let dl = Download {
        on_bytes: &plant,
        ..request_for(&url, &expected)
    };
    let err = download_to(&client(), &dl, &dest).await.unwrap_err();
    assert!(err.to_string().contains("未覆盖"));
    assert_eq!(std::fs::read(&dest).unwrap(), b"already-owned");
    assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 1);
    server.join().unwrap();
}

fn accept(listener: &TcpListener) -> (TcpStream, Option<(usize, usize)>) {
    let deadline = Instant::now() + Duration::from_secs(5);
    let stream = loop {
        match listener.accept() {
            Ok((s, _)) => break s,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline => {
                std::thread::park_timeout(Duration::from_millis(1));
            }
            Err(e) => panic!("等待测试请求失败：{e}"),
        }
    };
    stream.set_nonblocking(false).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let mut range = None;
    for line in BufReader::new(&stream).lines() {
        let line = line.unwrap().to_ascii_lowercase();
        if line.is_empty() {
            break;
        }
        if let Some(value) = line.strip_prefix("range: bytes=") {
            let (a, b) = value.split_once('-').unwrap();
            range = Some((a.parse().unwrap(), b.parse().unwrap()));
        }
    }
    (stream, range)
}
fn send_part(mut s: TcpStream, body: &[u8], (a, b): (usize, usize)) {
    write!(s,"HTTP/1.0 206 Partial Content\r\nContent-Range: bytes {a}-{b}/{}\r\nContent-Length: {}\r\n\r\n", body.len(),b-a+1).unwrap();
    s.write_all(&body[a..=b]).unwrap();
}
fn big_jar() -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    zip.start_file(
        "测试",
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored),
    )
    .unwrap();
    zip.write_all(&vec![b'a'; 3 * 1024 * 1024]).unwrap();
    zip.finish().unwrap().into_inner()
}

#[tokio::test]
async fn 两路并发乱序分片按范围合并并校验整个文件() {
    let body = Arc::new(big_jar());
    let expected = digest(&body);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}/安装器", listener.local_addr().unwrap());
    let data = Arc::clone(&body);
    let server = std::thread::spawn(move || {
        let (s, r) = accept(&listener);
        assert_eq!(r, Some((0, 0)));
        send_part(s, &data, (0, 0));
        let mut ranges = Vec::new();
        for _ in 0..2 {
            // 必须同时有两条请求，否则第一条永远不能收到响应。
            let (one, r1) = accept(&listener);
            let (two, r2) = accept(&listener);
            let (r1, r2) = (r1.unwrap(), r2.unwrap());
            send_part(two, &data, r2);
            send_part(one, &data, r1);
            ranges.extend([r1, r2]);
        }
        ranges.sort_unstable();
        let mut next = 0;
        for (start, end) in ranges {
            assert_eq!(start, next);
            assert!(end - start < 1024 * 1024);
            next = end + 1;
        }
        assert_eq!(next, data.len());
    });
    let dir = TestDirectory::new();
    let dest = dir.0.join("测试.jar");
    let dl = request_for(&url, &expected);
    assert_eq!(
        download_to(&client(), &dl, &dest).await.unwrap(),
        body.len() as u64
    );
    server.join().unwrap();
    assert_eq!(&std::fs::read(&dest).unwrap(), body.as_ref());
}

#[tokio::test]
async fn 分片中途不再支持范围会从零回退整包() {
    let body = Arc::new(big_jar());
    let expected = digest(&body);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}/installer", listener.local_addr().unwrap());
    let data = Arc::clone(&body);
    let server = std::thread::spawn(move || {
        let (s, r) = accept(&listener);
        assert_eq!(r, Some((0, 0)));
        send_part(s, &data, (0, 0));
        let (one, r1) = accept(&listener);
        let (two, r2) = accept(&listener);
        send_part(one, &data, r1.unwrap());
        send_part(two, &data, r2.unwrap());
        let (mut first, _) = accept(&listener);
        let (_second, _) = accept(&listener);
        first
            .write_all(b"HTTP/1.0 200 OK\r\nContent-Length: 0\r\n\r\n")
            .unwrap();
        let (mut full, r) = accept(&listener);
        assert!(r.is_none());
        full.write_all(&http_response("200 OK", &data)).unwrap();
    });
    let dir = TestDirectory::new();
    let dest = dir.0.join("测试.jar");
    download_to(&client(), &request_for(&url, &expected), &dest)
        .await
        .unwrap();
    server.join().unwrap();
    assert_eq!(&std::fs::read(&dest).unwrap(), body.as_ref());
}

#[tokio::test]
async fn 取消在途分片不访问备用源并清理临时文件() {
    let flag = Arc::new(AtomicBool::new(false));
    let toggle = Arc::clone(&flag);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let mirror = format!("http://{}/installer", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (mut s, r) = accept(&listener);
        assert_eq!(r, Some((0, 0)));
        s.write_all(b"HTTP/1.0 206 Partial Content\r\nContent-Range: bytes 0-0/2097152\r\nContent-Length: 1\r\n\r\nP").unwrap();
        drop(s);
        let _one = accept(&listener);
        let _two = accept(&listener);
        toggle.store(true, Ordering::SeqCst);
        std::thread::park_timeout(Duration::from_millis(250));
    });
    let official = TcpListener::bind("127.0.0.1:0").unwrap();
    official.set_nonblocking(true).unwrap();
    let url = format!("http://{}/official", official.local_addr().unwrap());
    let dir = TestDirectory::new();
    let dest = dir.0.join("安装器.jar");
    let expected = digest(b"unused");
    let cancel = || flag.load(Ordering::SeqCst);
    let dl = Download {
        cancel: &cancel,
        ..request_for(&url, &expected)
    };
    assert!(
        download_sources(&client(), &dl, &dest, Some(&mirror))
            .await
            .unwrap_err()
            .is_cancelled()
    );
    server.join().unwrap();
    assert_eq!(
        official.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 0);
}
