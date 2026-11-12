//! 固定公开仓库的按需版本检查，不下载、不执行远端内容。
use serde::{Deserialize, Serialize};
use std::time::Duration;

const ENDPOINT: &str = "https://api.github.com/repos/Guyugjn/mc-server-tool/releases/latest";
const MAX_BODY: usize = 256 * 1024;

#[derive(Debug, Serialize)]
pub struct UpdateCheck {
    current_version: String,
    latest_version: String,
    has_update: bool,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
}

/// 正式发布标签只接受三个非负整数，拒绝把未知格式当成已是最新。
fn version(value: &str) -> Result<[u64; 3], String> {
    let raw = value.strip_prefix('v').unwrap_or(value);
    let parts: Vec<_> = raw.split('.').collect();
    if parts.len() != 3 {
        return Err("版本标签格式不受支持，请打开发布页面人工核对。".into());
    }
    let mut result = [0; 3];
    for (index, part) in parts.iter().enumerate() {
        if part.is_empty()
            || !part.bytes().all(|b| b.is_ascii_digit())
            || (part.len() > 1 && part.starts_with('0'))
        {
            return Err("版本标签格式不受支持，请打开发布页面人工核对。".into());
        }
        result[index] = part
            .parse()
            .map_err(|_| "版本号超出支持范围，请打开发布页面人工核对。".to_string())?;
    }
    Ok(result)
}

fn report(body: &[u8], current: &str) -> Result<UpdateCheck, String> {
    let release: Release = serde_json::from_slice(body).map_err(|_| {
        "发布信息格式异常，无法判断是否有更新。请打开发布页面人工核对。".to_string()
    })?;
    if release.draft || release.prerelease {
        return Err("查询结果不是公开正式发布版本，无法判断是否有更新。".into());
    }
    let latest = version(&release.tag_name)?;
    let installed = version(current)?;
    Ok(UpdateCheck {
        current_version: current.to_string(),
        latest_version: release
            .tag_name
            .strip_prefix('v')
            .unwrap_or(&release.tag_name)
            .to_string(),
        has_update: latest > installed,
    })
}

async fn fetch(
    client: &reqwest::Client,
    endpoint: &str,
    current: &str,
) -> Result<UpdateCheck, String> {
    let mut response = client
        .get(endpoint)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| {
            format!("无法连接更新服务：{e}。请检查网络、代理和系统时间，或打开发布页面。")
        })?;
    match response.status().as_u16() {
        200 => {},
        404 => return Err("未找到可公开访问的正式发布版本：仓库可能为私有，或尚未创建正式 Release。无法判断是否有更新，请打开发布页面核对。".into()),
        403 | 429 => return Err("更新服务限制了当前请求，请稍后重试或打开发布页面。".into()),
        code => return Err(format!("更新服务返回 HTTP {code}，无法判断是否有更新。请稍后重试。")),
    }
    if response
        .content_length()
        .is_some_and(|size| size > MAX_BODY as u64)
    {
        return Err("发布信息过大，已停止读取，请打开发布页面人工核对。".into());
    }
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| format!("读取发布信息失败：{e}"))?
    {
        if body.len().saturating_add(chunk.len()) > MAX_BODY {
            return Err("发布信息过大，已停止读取，请打开发布页面人工核对。".into());
        }
        body.extend_from_slice(&chunk);
    }
    report(&body, current)
}

#[tauri::command]
pub async fn check_for_updates() -> Result<UpdateCheck, String> {
    let client = reqwest::Client::builder()
        .user_agent(format!("MCServerTool/{}", triage_core::VERSION))
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(6))
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| format!("无法初始化更新连接：{e}"))?;
    tokio::time::timeout(
        Duration::from_secs(16),
        fetch(&client, ENDPOINT, triage_core::VERSION),
    )
    .await
    .map_err(|_| "更新检查超时，请稍后重试或打开发布页面。".to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn 正式版本比较使用数值而不是字典序() {
        let newer = report(
            br#"{"tag_name":"v0.10.0","draft":false,"prerelease":false}"#,
            "0.9.0",
        )
        .unwrap();
        assert!(newer.has_update);
        assert_eq!(newer.latest_version, "0.10.0");
        let same = report(
            br#"{"tag_name":"0.1.0","draft":false,"prerelease":false}"#,
            "0.1.0",
        )
        .unwrap();
        assert!(!same.has_update);
        let older = report(
            br#"{"tag_name":"v0.1.0","draft":false,"prerelease":false}"#,
            "0.2.0",
        )
        .unwrap();
        assert!(!older.has_update);
    }
    #[test]
    fn 无效或非正式结果不能报告最新() {
        for data in [
            br#"{"tag_name":"v0.2.0","draft":true,"prerelease":false}"#.as_slice(),
            br#"{"tag_name":"v0.2.0","draft":false,"prerelease":true}"#,
            br#"{"tag_name":"v0.2.0-beta","draft":false,"prerelease":false}"#,
            br#"{"tag_name":"v00.2.0","draft":false,"prerelease":false}"#,
            b"{}",
            b"not json",
        ] {
            assert!(report(data, "0.1.0").is_err());
        }
        for value in [
            "",
            "1.2",
            "1.2.3.4",
            "1.2.-1",
            "v1.2.3+build",
            "18446744073709551616.0.0",
        ] {
            assert!(version(value).is_err(), "不支持的标签：{value}");
        }
    }
    async fn local(
        status: &str,
        body: &[u8],
        declared_length: Option<usize>,
    ) -> Result<UpdateCheck, String> {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let response = format!(
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            declared_length.unwrap_or(body.len())
        );
        let body = body.to_vec();
        let worker = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut request = [0; 4096];
            let _ = stream.read(&mut request);
            let _ = stream.write_all(response.as_bytes());
            let _ = stream.write_all(&body);
        });
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(4))
            .build()
            .unwrap();
        let result = fetch(&client, &format!("http://{address}/latest"), "0.1.0").await;
        worker.join().unwrap();
        result
    }
    #[tokio::test]
    async fn 真实本地_http状态与正文边界() {
        assert!(
            local(
                "200 OK",
                br#"{"tag_name":"v0.2.0","draft":false,"prerelease":false}"#,
                None
            )
            .await
            .unwrap()
            .has_update
        );
        for status in [
            "404 Not Found",
            "403 Forbidden",
            "429 Too Many Requests",
            "500 Internal Server Error",
        ] {
            let error = local(status, b"{}", None).await.unwrap_err();
            assert!(!error.contains("已是最新"));
        }
        assert!(
            local("200 OK", b"{}", Some(MAX_BODY + 1))
                .await
                .unwrap_err()
                .contains("过大")
        );
        assert!(
            local("200 OK", b"{", Some(50))
                .await
                .unwrap_err()
                .contains("读取")
        );
    }
}
