//! Modrinth 数据源。
//!
//! 这是最可靠的来源：有正式的公开 API，返回结构化的字段，不需要解析网页。
//! 两条路径：
//! - 直连项目页：知道项目 ID 或 slug 时直接取，一次请求
//! - 搜索：只有名字时用搜索接口按相关度找候选，再取最匹配的
//!
//! 判定依据是 `server_side` / `client_side` 两个布尔字段——这是项目作者
//! 自己填的，比任何推断都准。

use async_trait::async_trait;
use serde::Deserialize;
use triage_core::{Confidence, Evidence, EvidenceKind, ModProfile, SideRequirement, text};
use triage_net::{FetchOutcome, HttpClient};

use crate::{RemoteSource, inconclusive, inconclusive_kind};

const API_BASE: &str = "https://api.modrinth.com/v2";
const SITE: &str = "modrinth";

pub struct ModrinthSource;

/// `/v2/project/{id}` 的响应里我们关心的字段。
#[derive(Debug, Deserialize)]
struct Project {
    /// 项目 slug。详情接口会返回，但判定不用它——
    /// 请求 URL 是拿 slug 拼的，此时 slug 已在手里。
    /// 保留反序列化是为了让结构体与接口对齐，读日志时能直接看到。
    #[serde(default)]
    #[allow(dead_code)]
    slug: String,
    title: String,
    #[serde(default)]
    description: String,
    /// 服务端是否需要
    #[serde(default)]
    server_side: SideTag,
    /// 客户端是否需要
    #[serde(default)]
    client_side: SideTag,
}

/// Modrinth 用这三种取值描述「需要/可选/不需要」。
#[derive(Debug, Default, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum SideTag {
    Required,
    Optional,
    Unsupported,
    #[default]
    #[serde(other)]
    Unknown,
}

/// 搜索结果的一条。
#[derive(Debug, Deserialize)]
struct SearchHit {
    slug: String,
    title: String,
    /// 简介。搜索接口会返回，但挑选候选中不用它
    /// （挑候选只按标题的 match_score），故允许未读。
    #[serde(default)]
    #[allow(dead_code)]
    description: String,
}

#[derive(Debug, Deserialize)]
struct SearchResponse {
    hits: Vec<SearchHit>,
}

#[async_trait]
impl RemoteSource for ModrinthSource {
    fn id(&self) -> &'static str {
        "modrinth"
    }

    fn label(&self) -> &'static str {
        "Modrinth"
    }

    async fn probe(&self, profile: &ModProfile, http: &HttpClient) -> Vec<Evidence> {
        let mut evidence = Vec::new();
        let queries = text::query_candidates(
            &profile.display_name,
            &profile.mod_id,
            &profile.file_name,
            &[],
        );

        if queries.is_empty() {
            evidence.push(inconclusive("modrinth", "Modrinth", "没有可用的查询词"));
            return evidence;
        }

        // 先用最可信的查询词试直连（slug 匹配），失败再走搜索
        for query in queries.iter().take(3) {
            let slug = slugify(query);
            if slug.is_empty() {
                continue;
            }

            let url = format!("{API_BASE}/project/{slug}");
            match http
                .get_json_versioned::<Project>(SITE, "modrinth", &url, &profile.version)
                .await
            {
                Ok(FetchOutcome::Ok(project)) => {
                    evidence.push(from_project(&project, &url, query));
                    return evidence;
                }
                // 缓存命中已被归一成 Ok，这里不再需要单独分支。
                // NotFound 与 FromCache 都是「这一轮没有可用于直连的数据，继续下一个」——
                // 合成一个 or-模式而不是写两个带 continue 的分支：continue 在 match 的
                // 末尾本身也是多余的（循环体到此结束）。
                Ok(FetchOutcome::NotFound | FetchOutcome::FromCache(_)) => (),
                Ok(FetchOutcome::RateLimited { .. }) => {
                    evidence.push(inconclusive_kind(
                        "modrinth",
                        "Modrinth",
                        EvidenceKind::RateLimited,
                        "请求过于频繁，本轮跳过",
                    ));
                    return evidence;
                }
                Ok(FetchOutcome::Failed(msg)) => {
                    evidence.push(inconclusive_kind(
                        "modrinth",
                        "Modrinth",
                        EvidenceKind::NetworkError,
                        format!("查询失败：{msg}"),
                    ));
                    return evidence;
                }
                Err(e) => {
                    evidence.push(inconclusive_kind(
                        "modrinth",
                        "Modrinth",
                        EvidenceKind::NetworkError,
                        format!("请求异常：{e}"),
                    ));
                    return evidence;
                }
            }
        }

        // 直连没命中，改用搜索
        match self.search(http, &queries, &profile.version).await {
            Some(e) => evidence.push(e),
            // 搜到但没匹配到可信结果：站点答了话，重试无用
            None => evidence.push(inconclusive_kind(
                "modrinth",
                "Modrinth",
                EvidenceKind::NotFound,
                format!(
                    "试过「{}」，搜索都没有命中可信结果",
                    queries
                        .iter()
                        .take(3)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join("」「")
                ),
            )),
        }

        evidence
    }
}

impl ModrinthSource {
    /// 用搜索接口找候选，取名称最接近的那条。
    ///
    /// `version` 只参与缓存键，不影响请求内容：同一个模组换了版本，
    /// 项目级的归属信息可能随之改变，必须让新版本走一次网络而不是命中旧条目。
    async fn search(
        &self,
        http: &HttpClient,
        queries: &[String],
        version: &str,
    ) -> Option<Evidence> {
        let query = queries.first()?;
        let url = format!("{API_BASE}/search?query={}&limit=5", urlencode(query));

        // let-else：成功时拿到响应，其余一切情况（限流、失败、缓存以外）
        // 都走同一个 `return None`。写成 match + `_ => return None` 也能工作，
        // 但把「不关心错误细节」这件事隐藏在一个通配分支里。
        let Ok(FetchOutcome::Ok(resp)) = http
            .get_json_versioned::<SearchResponse>(SITE, "modrinth", &url, version)
            .await
        else {
            return None;
        };

        // 按双向匹配度挑最匹配的。单向覆盖率会让 `sodium` 命中
        // `Sodium Extra` 这类衍生模组。阈值与 name_relation 保持一致。
        let best = resp
            .hits
            .iter()
            .filter_map(|h| {
                let score = text::match_score(query, &h.title);
                if score >= 0.9 { Some((score, h)) } else { None }
            })
            .max_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal))
            .map(|(_, h)| h)?;

        let project_url = format!("{API_BASE}/project/{}", best.slug);
        let Ok(FetchOutcome::Ok(detail)) = http
            .get_json_versioned::<Project>(SITE, "modrinth", &project_url, version)
            .await
        else {
            // 搜索命中了但取不到详情，只记录一条不指向分类的证据
            return Some(inconclusive(
                "modrinth",
                "Modrinth",
                format!("搜到「{}」但取详情失败", best.title),
            ));
        };

        Some(from_project(&detail, &project_url, query))
    }
}

/// 把一个项目响应翻译成证据。
fn from_project(project: &Project, url: &str, matched_query: &str) -> Evidence {
    let requirement = match (project.server_side, project.client_side) {
        // 服务端必需 → 两端都要。
        // 与第三条合并成 or-模式：理由不同（一个是 server_side=required，
        // 一个是 server_side=optional 但 client_side=required），结论一致。
        // 「可选」不代表装了会出问题，而漏装可能出问题——同样按保守取向处理。
        (SideTag::Required, _) | (SideTag::Optional, SideTag::Required) => {
            Some(SideRequirement::BothSides)
        }
        // 服务端明确不需要 → 仅客户端
        (SideTag::Unsupported, _) => Some(SideRequirement::DisplayOnly),
        // 两边都可选或都未知：不作判断
        _ => None,
    };

    let rationale = match requirement {
        Some(SideRequirement::BothSides) => format!(
            "Modrinth 标记服务端为{}（{}）",
            side_label(project.server_side),
            project.title
        ),
        Some(SideRequirement::DisplayOnly) => {
            format!("Modrinth 标记服务端不支持（{}）", project.title)
        }
        _ => format!("Modrinth 未给出明确的服务端需求（{}）", project.title),
    };

    let confidence = match requirement {
        Some(_) if project.server_side != SideTag::Unknown => Confidence::Certain,
        Some(_) => Confidence::Probable,
        None => Confidence::Hint,
    };

    let mut e = Evidence::new("modrinth", "Modrinth", requirement, confidence, rationale)
        .with_reference(url.to_string());

    // 匹配质量影响可信度：查询词和标题不是同一个模组时降级
    if text::name_relation(matched_query, &project.title) == text::NameMatch::None
        && confidence == Confidence::Certain
    {
        e.confidence = Confidence::Probable;
    }

    // 顺手把描述附上，界面里不用再请求一次
    if !project.description.is_empty() {
        e.rationale = format!(
            "{}；项目描述：{}",
            e.rationale,
            truncate(&project.description, 80)
        );
    }

    e
}

fn side_label(tag: SideTag) -> &'static str {
    match tag {
        SideTag::Required => "必需",
        SideTag::Optional => "可选",
        SideTag::Unsupported => "不支持",
        SideTag::Unknown => "未标注",
    }
}

/// 把名字转成 URL 片段。Modrinth 的 slug 是小写字母数字与连字符。
fn slugify(input: &str) -> String {
    let folded = text::fold(input);
    folded
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .to_string()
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

    fn project(server: SideTag, client: SideTag) -> Project {
        Project {
            slug: "jei".into(),
            title: "Just Enough Items".into(),
            description: String::new(),
            server_side: server,
            client_side: client,
        }
    }

    #[test]
    fn 服务端必需判为两端都要() {
        let e = from_project(&project(SideTag::Required, SideTag::Required), "u", "jei");
        assert_eq!(e.supports, Some(SideRequirement::BothSides));
    }

    #[test]
    fn 标题完全匹配时保持确定() {
        let e = from_project(
            &project(SideTag::Required, SideTag::Required),
            "u",
            "Just Enough Items",
        );
        assert_eq!(e.confidence, Confidence::Certain);
    }

    #[test]
    fn 服务端不支持判为仅客户端() {
        let e = from_project(
            &project(SideTag::Unsupported, SideTag::Required),
            "u",
            "jei",
        );
        assert_eq!(e.supports, Some(SideRequirement::DisplayOnly));
    }

    #[test]
    fn 服务端可选时保守判为两端都要() {
        let e = from_project(&project(SideTag::Optional, SideTag::Required), "u", "jei");
        assert_eq!(e.supports, Some(SideRequirement::BothSides));
    }

    #[test]
    fn 两边都未知时不给结论() {
        let e = from_project(&project(SideTag::Unknown, SideTag::Unknown), "u", "x");
        assert!(e.supports.is_none());
        assert_eq!(e.confidence, Confidence::Hint);
    }

    #[test]
    fn 名称不匹配时降低可信度() {
        let e = from_project(
            &project(SideTag::Required, SideTag::Required),
            "u",
            "完全不同某的名字",
        );
        assert_eq!(e.confidence, Confidence::Probable);
    }

    #[test]
    fn slug_规范化() {
        assert_eq!(slugify("Just Enough Items"), "just-enough-items");
        assert_eq!(slugify("JEI"), "jei");
    }

    #[test]
    fn url_编码处理中文与空格() {
        let encoded = urlencode("机械 动力");
        assert!(!encoded.contains(' '));
        assert!(encoded.starts_with('%'));
    }

    #[test]
    fn 截断不会切坏多字节字符() {
        let t = truncate("机械动力额外扩展模组", 3);
        assert!(t.ends_with('…'));
        assert_eq!(t.chars().count(), 4);
    }
}
