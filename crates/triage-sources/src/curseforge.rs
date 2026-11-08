//! CurseForge 数据源。
//!
//! 定位是最后的兜底：收录最全（大量老模组只有这里有），但网页结构复杂、
//! 有反爬，且国内访问常需代理。所以默认不启用，由用户在设置里打开。
//!
//! 通过搜索页寻找身份匹配的项目；网页自由文本仅用于人工核查。

use async_trait::async_trait;
use triage_core::{Evidence, EvidenceKind, ModProfile, text};
use triage_net::{FetchOutcome, HttpClient, client::FetchError};

use crate::{RemoteSource, inconclusive, inconclusive_kind};

const SITE: &str = "curseforge";
const SEARCH_BASE: &str = "https://www.curseforge.com/minecraft/search?search=";
const PAGE_ORIGIN: &str = "https://www.curseforge.com";

pub struct CurseForgeSource;

/// 最多按顺序试几个查询词。
///
/// 只试第一个会让「显示名带后缀」的模组整条落空，理由与 MC百科 相同。
/// CurseForge 在国内需要代理、响应慢，所以这里**不调大**上限，
/// 只把它和另外三个来源对齐。
const QUERY_ATTEMPTS: usize = 6;

#[async_trait]
impl RemoteSource for CurseForgeSource {
    fn id(&self) -> &'static str {
        "curseforge"
    }

    fn label(&self) -> &'static str {
        "CurseForge"
    }

    fn prerequisite(&self) -> Option<&'static str> {
        Some("该站点在国内通常需要代理，且响应较慢")
    }

    async fn probe(&self, profile: &ModProfile, http: &HttpClient) -> Vec<Evidence> {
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
            tried.push(query);
            let search_url = format!("{SEARCH_BASE}{}", urlencode(query));

            let html = match http
                .get_text_versioned(SITE, "curseforge-search", &search_url, &profile.version)
                .await
            {
                Ok(FetchOutcome::Ok(h) | FetchOutcome::FromCache(h)) => h,
                Ok(FetchOutcome::RateLimited { .. }) => {
                    return vec![inconclusive_kind(
                        "curseforge",
                        "CurseForge",
                        EvidenceKind::RateLimited,
                        "请求被限流，本轮跳过",
                    )];
                }
                Ok(FetchOutcome::NotFound) => {
                    return vec![inconclusive_kind(
                        "curseforge",
                        "CurseForge",
                        EvidenceKind::NetworkError,
                        "搜索页面不可用（HTTP 404），无法确认是否收录",
                    )];
                }
                Ok(FetchOutcome::Failed(msg)) => {
                    return vec![inconclusive_kind(
                        "curseforge",
                        "CurseForge",
                        EvidenceKind::NetworkError,
                        format!("搜索失败：{msg}"),
                    )];
                }
                Err(e) => return vec![search_error_evidence(&e)],
            };

            let project_path = match classify_search_page(&html, query) {
                SearchPage::Challenge => {
                    return vec![inconclusive_kind(
                        "curseforge",
                        "CurseForge",
                        EvidenceKind::Captcha,
                        "搜索页面要求安全验证，请在浏览器查看站点访问条件后重试",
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

        vec![inconclusive_kind(
            "curseforge",
            "CurseForge",
            EvidenceKind::NetworkError,
            format!(
                "搜索「{}」的页面结构无法识别或没有可确认的精确项目，无法判断是否收录；请在浏览器手动核查",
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

fn search_error_evidence(error: &FetchError) -> Evidence {
    let message = match error {
        FetchError::Status { status: 403 } => {
            "搜索请求被站点拒绝（HTTP 403）；请在浏览器手动查看或检查网络访问条件".to_owned()
        }
        _ => format!("搜索请求异常：{error}（请检查网络访问条件）"),
    };
    inconclusive_kind(
        "curseforge",
        "CurseForge",
        EvidenceKind::NetworkError,
        message,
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
            "仅凭搜索结果无法验证当前文件侧别，请手动核对（{}）",
            truncate(query, 20)
        ),
    )
    .with_reference(url.to_string())
}

fn urlencode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char);
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn truncate(s: &str, max_chars: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max_chars {
        s.to_string()
    } else {
        format!("{}…", chars[..max_chars].iter().collect::<String>())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let denied = search_error_evidence(&FetchError::Status { status: 403 });
        assert_eq!(denied.kind, EvidenceKind::NetworkError);
        assert!(denied.rationale.contains("HTTP 403"));
        assert!(denied.supports.is_none());

        let failure = search_error_evidence(&FetchError::Status { status: 500 });
        assert!(failure.rationale.contains("500"));
        assert!(!failure.rationale.contains("HTTP 403"));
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
