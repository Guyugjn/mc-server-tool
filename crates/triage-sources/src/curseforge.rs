//! CurseForge 数据源。
//!
//! 定位是最后的兜底：收录最全（大量老模组只有这里有），但网页结构复杂、
//! 有反爬，且国内访问常需代理。所以默认不启用，由用户在设置里打开。
//!
//! 经单独授权后按官方指纹匹配文件；网页名称核查不需要凭据，不能作为文件或侧别证明。

mod fingerprint;

use async_trait::async_trait;
use triage_core::{Evidence, EvidenceKind, ModProfile, text};
use triage_net::{FetchOutcome, HttpClient, client::FetchError};

use crate::{
    FetchFailure, ProbeEndpoint, RemoteSource, fetch_failure, inconclusive, inconclusive_kind,
};

const SITE: &str = "curseforge";
const PAGE_ORIGIN: &str = "https://www.curseforge.com";
const SEARCH_PATH: &str = "/minecraft/search?search=";
const WEB_PAUSED: &str = "本轮已暂停 CurseForge 网页查询；请按站点要求在浏览器中手动核查。";
/// 站点直接拒绝搜索请求时的说明。
const SEARCH_DENIED: &str =
    "搜索请求被站点拒绝（HTTP 403），本轮已暂停网页查询；请按站点要求在浏览器中手动核查。";
const API_DENIED: &str =
    "官方接口拒绝本轮指纹查询，请在设置中检查本机凭据和访问权限；网页核查不需要密钥。";

pub struct CurseForgeSource;

impl CurseForgeSource {
    pub const PROBE_ENDPOINTS: &'static [ProbeEndpoint] = &[ProbeEndpoint {
        site: SITE,
        base: PAGE_ORIGIN,
        path: "/",
        query: "",
        label: "",
    }];
}

/// 最多按顺序试几个查询词。
///
/// 只试第一个会让「显示名带后缀」的模组整条落空，理由与 MC百科 相同。
/// CurseForge 在国内需要代理、响应慢，所以这里**不调大**上限：
/// 6 次是本来源自己的取值，其它来源各不相同，没有统一上限可对齐。
const QUERY_ATTEMPTS: usize = 6;

#[async_trait]
impl RemoteSource for CurseForgeSource {
    fn id(&self) -> &'static str {
        "curseforge"
    }

    fn label(&self) -> &'static str {
        "CurseForge"
    }

    async fn probe_batch_with_context(
        &self,
        profiles: &[ModProfile],
        http: &HttpClient,
        context: &crate::ProbeContext,
    ) -> Vec<Option<Vec<Evidence>>> {
        fingerprint::lookup(profiles, http, context).await
    }

    async fn probe_with_context(
        &self,
        profile: &ModProfile,
        http: &HttpClient,
        context: &crate::ProbeContext,
    ) -> Vec<Evidence> {
        let search_base = format!("{PAGE_ORIGIN}{SEARCH_PATH}");
        self.probe_with_search_base(profile, http, context, &search_base)
            .await
    }

    async fn probe(&self, profile: &ModProfile, http: &HttpClient) -> Vec<Evidence> {
        let search_base = format!("{PAGE_ORIGIN}{SEARCH_PATH}");
        self.probe_web(profile, http, None, &search_base).await
    }
}

impl CurseForgeSource {
    async fn probe_with_search_base(
        &self,
        profile: &ModProfile,
        http: &HttpClient,
        context: &crate::ProbeContext,
        search_base: &str,
    ) -> Vec<Evidence> {
        if context.is_cancelled() {
            return vec![];
        }
        let mut api_evidence = Vec::new();
        let mut api_unavailable = false;
        let note = if context.curseforge_key().is_none() {
            "本轮未授权或未配置官方指纹查询；不影响无需密钥的网页核查。"
        } else {
            if !context.curseforge_api_denied()
                && !context.curseforge_missed(profile)
                && let Some(Some(evidence)) =
                    fingerprint::lookup(std::slice::from_ref(profile), http, context)
                        .await
                        .pop()
            {
                if is_verified_file_evidence(&evidence) {
                    return evidence;
                }
                api_unavailable = true;
                api_evidence = evidence;
            }
            if context.curseforge_api_denied() {
                API_DENIED
            } else if api_unavailable {
                "官方接口暂不可用，已回退网页核查；网页结果只能作为项目线索。"
            } else {
                "官方指纹未找到精确文件；网页结果只能作为项目线索。"
            }
        };
        if context.is_cancelled() {
            return vec![];
        }
        let mut result = self
            .probe_web(profile, http, Some(context), search_base)
            .await;
        if context.is_cancelled() {
            return vec![];
        }
        result.extend(api_evidence);
        result.push(inconclusive(SITE, "CurseForge", note));
        result
    }

    async fn probe_web(
        &self,
        profile: &ModProfile,
        http: &HttpClient,
        context: Option<&crate::ProbeContext>,
        search_base: &str,
    ) -> Vec<Evidence> {
        let queries = text::query_candidates(
            &profile.display_name,
            &profile.mod_id,
            &profile.file_name,
            &[],
        );

        if queries.is_empty() {
            return vec![inconclusive("curseforge", "CurseForge", "没有可用的查询词")];
        }

        let mut tried: Vec<&str> = Vec::new();

        for query in queries.iter().take(QUERY_ATTEMPTS) {
            if let Some(context) = context {
                if context.is_cancelled() {
                    return vec![];
                }
                if context.curseforge_web_denied() {
                    return vec![inconclusive(SITE, "CurseForge", WEB_PAUSED)];
                }
            }
            tried.push(query);
            let search_url = format!("{search_base}{}", form_query(query));

            let html = match http
                .get_text_versioned(SITE, "curseforge-search", &search_url, &profile.version)
                .await
            {
                Ok(FetchOutcome::Ok(h) | FetchOutcome::FromCache(h)) => h,
                // 403 是站点拒绝访问，不是网络故障：先暂停本轮网页查询，
                // 再把它记成无结论证据——既不可重试，也不代表来源不可用。
                Err(FetchError::Status { status: 403 }) => {
                    if let Some(context) = context {
                        context.deny_curseforge_web();
                    }
                    return vec![web_access_denied(SEARCH_DENIED)];
                }
                other => {
                    return vec![search_failure(
                        &fetch_failure(&other).expect("成功分支已在上方返回"),
                    )];
                }
            };

            let project_path = match classify_search_page(&html, query) {
                SearchPage::Challenge => {
                    if let Some(context) = context {
                        context.deny_curseforge_web();
                    }
                    return vec![web_access_denied(
                        "搜索页面要求安全验证，本轮已暂停网页查询；请按站点要求在浏览器中手动核查。",
                    )];
                }
                SearchPage::Project(path) => path,
                SearchPage::Unrecognized => continue,
            };
            let slug = project_path.trim_start_matches("/minecraft/mc-mods/");
            if ![profile.display_name.as_str(), profile.mod_id.as_str()]
                .iter()
                .any(|identity| {
                    text::is_searchable(identity)
                        && text::name_relation(identity, slug) == text::NameMatch::Exact
                })
            {
                continue;
            }

            let page_url = format!("{PAGE_ORIGIN}{project_path}");
            return vec![extract_side_evidence("", &page_url, query)];
        }

        vec![inconclusive(
            SITE,
            "CurseForge",
            format!(
                "搜索「{}」未确认精确项目；可能无匹配、存在歧义或页面结构无法识别，不代表未收录。",
                tried.join("」「")
            ),
        )]
    }
}

#[derive(Debug, PartialEq, Eq)]
enum SearchPage {
    Challenge,
    Project(String),
    Unrecognized,
}

fn classify_search_page(html: &str, query: &str) -> SearchPage {
    if is_verification_challenge(html) {
        SearchPage::Challenge
    } else if let Some(path) = find_matching_mod_link(html, query) {
        SearchPage::Project(path)
    } else {
        SearchPage::Unrecognized
    }
}

/// 仅对明确要求验证的页面特征标记验证，普通脚本外壳不作此判断。
fn is_verification_challenge(html: &str) -> bool {
    let lower = html.to_ascii_lowercase();
    [
        "<title>just a moment...</title>",
        "checking your browser before accessing",
        "verify you are human",
        "performing security verification",
        "请完成安全验证",
        "请先完成人机验证",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
}

fn web_access_denied(message: &str) -> Evidence {
    // 网页被拒绝时仅暂停网页查询；不让共享的来源阻断同时停掉官方指纹。
    inconclusive(SITE, "CurseForge", message)
}

/// 搜索失败的证据：公共归类 + CurseForge 自己的文案。
fn search_failure(failure: &FetchFailure) -> Evidence {
    let reason = match failure {
        // 搜索入口 404 只说明入口不可用，不能据此判成「未收录」
        FetchFailure::NotFound => "搜索入口不可用（HTTP 404），无法确认是否收录".to_string(),
        FetchFailure::RateLimited { reason } => reason.clone(),
        FetchFailure::Failed { reason } => format!("搜索失败：{reason}"),
        FetchFailure::Error { message } => {
            format!("搜索请求异常：{message}（请检查网络访问条件）")
        }
    };
    inconclusive_kind(
        SITE,
        "CurseForge",
        failure.kind_or(EvidenceKind::Data),
        reason,
    )
}

/// 从搜索结果里找 Minecraft 模组详情页。
///
/// CurseForge 的模组页形如 `/minecraft/mc-mods/<slug>`。
pub fn find_minecraft_mod_link(html: &str) -> Option<String> {
    let marker = "/minecraft/mc-mods/";
    let idx = html.find(marker)?;
    let start = idx;

    // 从起点向后取到引号或空白为止
    let tail = &html[start..];
    let end = tail
        .char_indices()
        .skip(1)
        .find(|(_, c)| matches!(c, '"' | '\'' | ' ' | '>' | '<' | '\n'))
        .map_or(tail.len(), |(i, _)| i);

    let path = &tail[..end];
    // 至少要有 slug 段
    let slug = path.trim_start_matches(marker);
    if slug.is_empty() || slug.contains("//") {
        return None;
    }
    Some(path.to_string())
}

fn find_matching_mod_link(html: &str, query: &str) -> Option<String> {
    const PREFIX: &str = "/minecraft/mc-mods/";
    let mut matched: Option<String> = None;
    for (index, _) in html.match_indices("href=") {
        let value = &html[index + 5..];
        let quote = value.chars().next()?;
        if !matches!(quote, '\'' | '"') {
            continue;
        }
        let rest = &value[1..];
        let Some(end) = rest.find(quote) else {
            continue;
        };
        let path = &rest[..end];
        let Some(slug) = path.strip_prefix(PREFIX) else {
            continue;
        };
        if slug.is_empty()
            || !slug
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
            || text::name_relation(query, slug) != text::NameMatch::Exact
        {
            continue;
        }
        if matched.as_deref().is_some_and(|previous| previous != path) {
            return None;
        }
        matched = Some(path.to_owned());
    }
    matched
}

/// 网页自由文本缺少可验证的字段来源与版本范围，不直接用于裁决。
pub fn extract_side_evidence(_html: &str, url: &str, query: &str) -> Evidence {
    inconclusive(
        "curseforge",
        "CurseForge",
        format!(
            "网页搜索命中可核查的项目（{}），未验证当前文件身份或侧别。",
            text::truncate_chars(query, 20)
        ),
    )
    .with_reference(url.to_string())
}

use crate::url_encoding::form_query;

/// 官方指纹只有“确实核实到文件”的 Data 证据才能直接返回。
/// RateLimited / NetworkError / LocalError 只是查询失败，不能替代网页线索。
fn is_verified_file_evidence(evidence: &[Evidence]) -> bool {
    !evidence.is_empty() && evidence.iter().all(|item| item.kind == EvidenceKind::Data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn 本机网页响应(listener: &TcpListener, status: &str, body: &str) {
        let (mut stream, _) = tokio::time::timeout(Duration::from_secs(3), listener.accept())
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
        stream
            .write_all(
                format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .as_bytes(),
            )
            .await
            .unwrap();
    }

    fn 网页档案() -> ModProfile {
        serde_json::from_value(serde_json::json!({
            "id":"embeddium", "file_name":"embeddium.jar", "file_path":"embeddium.jar", "file_size":0,
            "loader":"unknown", "mod_id":"embeddium", "display_name":"Embeddium", "description":"", "version":"1",
            "entrypoints":[], "dependency_sides":[], "readable":true,
            "verdict":{"requirement":"unresolved", "supporting":[], "dissenting":[], "inconclusive":[]}
        })).unwrap()
    }

    #[tokio::test]
    async fn 网页拒绝和验证只暂停同轮网页且新扫描恢复() {
        for (status, body, reason) in [
            ("403 Forbidden", "Access Denied", "HTTP 403"),
            ("200 OK", "<title>Just a moment...</title>", "安全验证"),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let search_base = format!(
                "http://{}/minecraft/search?search=",
                listener.local_addr().unwrap()
            );
            let http = HttpClient::new_loopback_fixture(
                triage_net::SiteLimiter::new(triage_net::ThrottleConfig {
                    concurrency: 1,
                    min_interval: Duration::ZERO,
                }),
                triage_net::Cache::with_default_ttl(),
            )
            .unwrap();
            let context = crate::ProbeContext::new(&http, Arc::new(|| false));
            let profile = 网页档案();
            let initial_batch = context.for_batch();
            let (evidence, ()) = tokio::join!(
                CurseForgeSource.probe_with_search_base(
                    &profile,
                    &http,
                    &initial_batch,
                    &search_base
                ),
                本机网页响应(&listener, status, body),
            );
            assert!(evidence[0].rationale.contains(reason));
            assert!(
                !evidence
                    .iter()
                    .any(|item| item.kind.is_retryable() || item.kind.is_source_blocking())
            );
            assert!(!context.curseforge_api_denied());
            let next_batch = context.for_batch();
            let paused = tokio::time::timeout(
                Duration::from_millis(200),
                CurseForgeSource.probe_with_search_base(&profile, &http, &next_batch, &search_base),
            )
            .await
            .unwrap();
            assert_eq!(paused[0].rationale, WEB_PAUSED);
            assert!(
                tokio::time::timeout(Duration::from_millis(20), listener.accept())
                    .await
                    .is_err()
            );
            let fresh = crate::ProbeContext::new(&http, Arc::new(|| false));
            let (miss, ()) = tokio::join!(
                CurseForgeSource.probe_with_search_base(&profile, &http, &fresh, &search_base),
                本机网页响应(&listener, "200 OK", "<html>没有精确结果</html>"),
            );
            assert!(miss[0].rationale.contains("未确认精确项目"));
            assert!(miss[0].rationale.contains("不代表未收录"));
            assert!(
                !miss
                    .iter()
                    .any(|item| item.kind.is_retryable() || item.kind.is_source_blocking())
            );
            assert!(!fresh.curseforge_web_denied());
        }
    }

    #[test]
    fn 指纹错误证据不当作命中且无证据也不命中() {
        let data = inconclusive(SITE, "CurseForge", "文件身份一致");
        assert!(is_verified_file_evidence(&[data]));
        for kind in [
            EvidenceKind::RateLimited,
            EvidenceKind::NetworkError,
            EvidenceKind::LocalError,
        ] {
            let evidence = inconclusive_kind(SITE, "CurseForge", kind, "接口错误");
            assert!(
                !is_verified_file_evidence(&[evidence]),
                "{kind:?} 不能被当作指纹命中"
            );
        }
        assert!(!is_verified_file_evidence(&[]));
    }

    #[tokio::test]
    async fn 官方接口五百时仍回退到无需密钥的网页核查() {
        use sha2::{Digest, Sha256};
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let http = HttpClient::new_fingerprint_fixture(address.port()).unwrap();
        let context = crate::ProbeContext::new(&http, Arc::new(|| false))
            .with_curseforge_key("offline-fixture-only".into());
        let directory = std::env::temp_dir().join(format!(
            "cf-api-500-{}-{}",
            std::process::id(),
            address.port()
        ));
        std::fs::create_dir(&directory).unwrap();
        let bytes = [b'x'; 113];
        let path = directory.join("embeddium.jar");
        std::fs::write(&path, bytes).unwrap();
        let profile: ModProfile = serde_json::from_value(serde_json::json!({
            "id": "embeddium",
            "file_name": "embeddium.jar",
            "file_path": path.display().to_string(),
            "file_size": bytes.len(),
            "file_sha256": crate::file_identity::hex(Sha256::digest(bytes)),
            "loader": "unknown",
            "mod_id": "embeddium",
            "display_name": "Embeddium",
            "description": "",
            "version": "1",
            "entrypoints": [],
            "dependency_sides": [],
            "readable": true,
            "verdict": {
                "requirement": "unresolved",
                "supporting": [],
                "dissenting": [],
                "inconclusive": []
            }
        }))
        .unwrap();
        let batch = context.for_batch();
        let search_base = format!("http://{address}/minecraft/search?search=");
        let serve = async {
            let mut stream = tokio::time::timeout(Duration::from_secs(3), listener.accept())
                .await
                .unwrap()
                .unwrap()
                .0;
            let mut request = Vec::new();
            loop {
                let mut buffer = [0; 1024];
                let received = stream.read(&mut buffer).await.unwrap();
                assert!(received > 0 && request.len() < 8192);
                request.extend_from_slice(&buffer[..received]);
                if let Some(end) = request.windows(4).position(|part| part == b"\r\n\r\n")
                    && serde_json::from_slice::<serde_json::Value>(&request[end + 4..]).is_ok()
                {
                    break;
                }
            }
            assert!(request.starts_with(b"POST /v1/fingerprints/432 "));
            stream
                .write_all(
                    b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .await
                .unwrap();
            let mut stream = tokio::time::timeout(Duration::from_secs(3), listener.accept())
                .await
                .unwrap()
                .unwrap()
                .0;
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
            CurseForgeSource.probe_with_search_base(&profile, &http, &batch, &search_base),
            serve
        );
        assert!(
            evidence.iter().any(|item| item.reference.as_deref()
                == Some("https://www.curseforge.com/minecraft/mc-mods/embeddium")),
            "官方接口 500 后仍应返回网页项目线索：{evidence:?}"
        );
        assert!(
            evidence
                .iter()
                .any(|item| item.rationale.contains("官方接口暂不可用"))
        );
        assert!(
            evidence
                .iter()
                .any(|item| item.kind == EvidenceKind::NetworkError)
        );
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn 找到模组详情页链接() {
        let html = r#"<a href="/minecraft/mc-mods/jei">JEI</a>"#;
        assert_eq!(
            find_minecraft_mod_link(html),
            Some("/minecraft/mc-mods/jei".to_string())
        );
    }

    #[test]
    fn 没有模组链接时返回_none() {
        assert_eq!(find_minecraft_mod_link("<a href=\"/other\">x</a>"), None);
    }

    #[test]
    fn 空_slug_不算命中() {
        let html = r#"<a href="/minecraft/mc-mods/">空</a>"#;
        assert_eq!(find_minecraft_mod_link(html), None);
    }

    #[test]
    fn 页面模糊文本或否定语句不作为分类依据() {
        for html in [
            "<div>Client-side only</div>",
            "<div>Not client-side only</div>",
            "<div>Requires on server-side</div>",
            "<div>不需要安装在服务端</div>",
            "<script>client-side only</script>",
        ] {
            let e = extract_side_evidence(html, "u", "x");
            assert_eq!(e.supports, None);
            assert_eq!(e.confidence, triage_core::Confidence::Hint);
        }
    }

    #[test]
    fn 搜索只采用精确项目标识而非首条结果() {
        let html = r#"<a href="/minecraft/mc-mods/sodium-extra">a</a><a href="/minecraft/mc-mods/sodium">b</a>"#;
        assert_eq!(
            find_matching_mod_link(html, "sodium"),
            Some("/minecraft/mc-mods/sodium".into())
        );
        assert_eq!(find_matching_mod_link(html, "other"), None);
        assert_eq!(
            find_matching_mod_link(
                r#"<a href="/minecraft/mc-mods/sodium/files">x</a>"#,
                "sodium"
            ),
            None
        );
    }

    #[test]
    fn 明确挑战优先于页面中的项目链接() {
        let html = r#"<title>Just a moment...</title><a href="/minecraft/mc-mods/sodium">x</a>"#;
        assert_eq!(classify_search_page(html, "sodium"), SearchPage::Challenge);
        assert_eq!(
            classify_search_page("<div>Verify you are human</div>", "sodium"),
            SearchPage::Challenge
        );
    }

    #[test]
    fn 脚本外壳与未知页面不视为未收录() {
        for html in [
            "<html><div id=\"__next\"></div><script src=\"app.js\"></script></html>",
            "<html><div>No results found</div></html>",
            "<html><script src=\"captcha-library.js\"></script></html>",
            "<html></html>",
        ] {
            assert_eq!(
                classify_search_page(html, "sodium"),
                SearchPage::Unrecognized
            );
        }
    }

    #[test]
    fn 精确匹配可返回项目但不接受相近项目() {
        let html = r#"<a href="/minecraft/mc-mods/sodium-extra">x</a><a href="/minecraft/mc-mods/sodium">y</a>"#;
        assert_eq!(
            classify_search_page(html, "sodium"),
            SearchPage::Project("/minecraft/mc-mods/sodium".into())
        );
        assert_eq!(
            classify_search_page(html, "other"),
            SearchPage::Unrecognized
        );
    }

    #[test]
    fn 站点拒绝访问与普通错误分别提示() {
        // 403 走「站点拒绝」文案：不判成可重试，也不算来源阻断
        let denied = web_access_denied(SEARCH_DENIED);
        assert!(!denied.kind.is_retryable());
        assert!(!denied.kind.is_source_blocking());
        assert!(denied.rationale.contains("HTTP 403"));
        assert!(denied.supports.is_none());

        // 其余错误只记网络故障
        let failure = search_failure(&FetchFailure::Error {
            message: FetchError::Status { status: 500 }.to_string(),
        });
        assert_eq!(failure.kind, EvidenceKind::NetworkError);
        assert!(failure.rationale.contains("500"));
        assert!(!failure.rationale.contains("HTTP 403"));
    }

    /// 搜索入口 404 只说明入口不可用，不能判成「站点未收录」。
    ///
    /// 判成未收录会被当成站点的明确答案缓存下来，于是「没查成」变成
    /// 「查过了，确实没有」——这正是旧的错误分类留下的坑。
    #[test]
    fn 搜索入口不可用不判成未收录() {
        let evidence = search_failure(&FetchFailure::NotFound);
        assert_eq!(evidence.kind, EvidenceKind::Data);
        assert!(evidence.rationale.contains("HTTP 404"));
    }

    #[test]
    fn 找到项目时无需详情页文本也保留链接且不推断侧别() {
        let url = "https://www.curseforge.com/minecraft/mc-mods/sodium";
        let e = extract_side_evidence("", url, "sodium");
        assert!(e.supports.is_none());
        assert_eq!(e.reference.as_deref(), Some(url));
    }

    #[test]
    fn 无标注时不给结论() {
        let e = extract_side_evidence("<div>一个模组</div>", "u", "x");
        assert!(e.supports.is_none());
        assert!(e.reference.is_some());
    }
}
