//! CurseForge 数据源。
//!
//! 定位是最后的兜底：收录最全（大量老模组只有这里有），但网页结构复杂、
//! 有反爬，且国内访问常需代理。所以默认不启用，由用户在设置里打开。
//!
//! 实现方式与 MC百科类似：搜索页 → 取项目页 → 从文本里识别侧别信息。
//! CurseForge 的项目页有「Client-side only」这类标签，比自由文本可靠。

use async_trait::async_trait;
use triage_core::{Confidence, Evidence, EvidenceKind, ModProfile, SideRequirement, text};
use triage_net::{FetchOutcome, HttpClient};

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
const QUERY_ATTEMPTS: usize = 3;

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
        let mut not_found_query: Option<&str> = None;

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
                Ok(FetchOutcome::NotFound) => continue,
                Ok(FetchOutcome::Failed(msg)) => {
                    return vec![inconclusive_kind(
                        "curseforge",
                        "CurseForge",
                        EvidenceKind::NetworkError,
                        format!("搜索失败：{msg}"),
                    )];
                }
                Err(e) => {
                    return vec![inconclusive_kind(
                        "curseforge",
                        "CurseForge",
                        EvidenceKind::NetworkError,
                        format!("请求异常：{e}（可能需要代理）"),
                    )];
                }
            };

            let Some(project_path) = find_minecraft_mod_link(&html) else {
                not_found_query = Some(query);
                continue;
            };

            let page_url = format!("{PAGE_ORIGIN}{project_path}");
            // let-else 把「成功的一条路」与「其余全部当作失败」分开写，
            // 比 match + 通配失败分支更能表达意图：这里不区分失败的具体种类。
            let Ok(FetchOutcome::Ok(page) | FetchOutcome::FromCache(page)) = http
                .get_text_versioned(SITE, "curseforge-page", &page_url, &profile.version)
                .await
            else {
                return vec![inconclusive_kind(
                    "curseforge",
                    "CurseForge",
                    EvidenceKind::NetworkError,
                    "找到条目但详情页读取失败",
                )];
            };

            return vec![extract_side_evidence(&page, &page_url, query)];
        }

        vec![inconclusive_kind(
            "curseforge",
            "CurseForge",
            EvidenceKind::NotFound,
            match not_found_query {
                Some(q) => format!("搜索「{q}」未找到模组条目"),
                None => format!("试过「{}」，都没有结果", tried.join("」「")),
            },
        )]
    }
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

/// 从项目页文本里识别侧别。
pub fn extract_side_evidence(html: &str, url: &str, query: &str) -> Evidence {
    let plain = strip_tags(html);
    let lower = plain.to_lowercase();

    // CurseForge 有结构化的侧别标签，优先用
    if lower.contains("client-side only") || lower.contains("仅客户端") {
        return Evidence::new(
            "curseforge",
            "CurseForge",
            Some(SideRequirement::DisplayOnly),
            Confidence::Probable,
            "CurseForge 页面标注为仅客户端",
        )
        .with_reference(url.to_string());
    }

    if lower.contains("server-side") || lower.contains("服务端") {
        return Evidence::new(
            "curseforge",
            "CurseForge",
            Some(SideRequirement::BothSides),
            Confidence::Probable,
            "CurseForge 页面提到服务端需求",
        )
        .with_reference(url.to_string());
    }

    inconclusive(
        "curseforge",
        "CurseForge",
        format!("页面未标注侧别（{}）", truncate(query, 20)),
    )
    .with_reference(url.to_string())
}

fn strip_tags(html: &str) -> String {
    let mut out = String::with_capacity(html.len() / 2);
    let mut in_tag = false;
    for ch in html.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                if !out.ends_with(' ') {
                    out.push(' ');
                }
            }
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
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
    fn 识别仅客户端标注() {
        let html = "<div>Client-side only</div>";
        let e = extract_side_evidence(html, "u", "x");
        assert_eq!(e.supports, Some(SideRequirement::DisplayOnly));
    }

    #[test]
    fn 识别服务端需求() {
        let html = "<div>Requires on server-side</div>";
        let e = extract_side_evidence(html, "u", "x");
        assert_eq!(e.supports, Some(SideRequirement::BothSides));
    }

    #[test]
    fn 无标注时不给结论() {
        let e = extract_side_evidence("<div>一个模组</div>", "u", "x");
        assert!(e.supports.is_none());
        assert!(e.reference.is_some());
    }
}
