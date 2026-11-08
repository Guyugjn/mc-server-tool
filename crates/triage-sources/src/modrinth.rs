//! Modrinth 数据源。
//!
//! 公开 API 返回项目级侧别声明；项目身份和具体文件版本仍需独立核验。

use async_trait::async_trait;
use serde::Deserialize;
use triage_core::{Confidence, Evidence, EvidenceKind, ModProfile, SideRequirement, text};
use triage_net::{FetchOutcome, HttpClient};

use crate::{RemoteSource, inconclusive, inconclusive_kind};

const API_BASE: &str = "https://api.modrinth.com/v2";
const SITE: &str = "modrinth";

/// 搜索阶段最多试几个查询词。
///
/// 与直连阶段的 3 个分开计数：直连是「拿 slug 碰运气」，很便宜；
/// 搜索每个词都要一次列表请求 + 一次详情请求，所以上限更保守，
/// 但也必须大于 1——只试一个词正是「收录了却搜不到」的主因。
const SEARCH_ATTEMPTS: usize = 4;

pub struct ModrinthSource;

/// `/v2/project/{id}` 的响应里我们关心的字段。
#[derive(Debug, Deserialize)]
struct Project {
    /// 项目标识，用于核验搜索结果与详情是否对应。
    #[serde(default)]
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
                    if identity_matches(&project, query)
                        && project_matches_identity(
                            &project,
                            &profile.display_name,
                            &profile.mod_id,
                        )
                    {
                        evidence.push(from_project(&project, &url, query));
                        return evidence;
                    }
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
        match self.search(http, &queries, profile).await {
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
    /// 依次用多个查询词搜索，返回第一个能确认身份的结论。
    ///
    /// **必须逐个试，不能只看第一个。** 候选词的第一个往往是显示名的
    /// 「可搜索形态」，而站点收录用的可能是 ID 形态或中文译名；只试一个
    /// 就会出现「明明收录了却报未找到」。这也是原先文案在撒谎的地方：
    /// 它写着「试过」前三个词，实际只发了第一个。
    ///
    /// 三种结局分别处理，不混为一谈：
    /// - 某个词确认了身份 → 立即返回该结论；
    /// - 所有词都搜不到精确命中 → 返回 `None`（调用方据此记「未找到」）；
    /// - 限流 / 网络错误 → 立即返回该证据，**不再换词**：继续打只会更糟。
    async fn search(
        &self,
        http: &HttpClient,
        queries: &[String],
        profile: &ModProfile,
    ) -> Option<Evidence> {
        let mut tried: Vec<&str> = Vec::new();
        for query in queries.iter().take(SEARCH_ATTEMPTS) {
            tried.push(query);
            match self.search_once(http, query, profile).await {
                SearchAttempt::Found(evidence) => return Some(evidence),
                SearchAttempt::NoHit => continue,
                // 限流、网络错误、身份不一致：都是「这一轮到此为止」的结论
                SearchAttempt::Stop(evidence) => return Some(evidence),
            }
        }
        // 一个词都没命中。把试过的词写进证据，用户才知道程序到底发了什么。
        if tried.is_empty() {
            return None;
        }
        Some(inconclusive_kind(
            "modrinth",
            "Modrinth",
            EvidenceKind::NotFound,
            format!("试过「{}」，搜索都没有命中可信结果", tried.join("」「")),
        ))
    }

    /// 单个查询词的一次完整尝试：搜索 → 取唯一精确命中 → 核对项目详情。
    async fn search_once(
        &self,
        http: &HttpClient,
        query: &str,
        profile: &ModProfile,
    ) -> SearchAttempt {
        let version = &profile.version;
        let url = format!("{API_BASE}/search?query={}&limit=5", urlencode(query));

        let resp = match http
            .get_json_versioned::<SearchResponse>(SITE, "modrinth", &url, version)
            .await
        {
            Ok(FetchOutcome::Ok(resp)) => resp,
            Ok(FetchOutcome::NotFound | FetchOutcome::FromCache(_)) => {
                return SearchAttempt::NoHit;
            }
            Ok(FetchOutcome::RateLimited { .. }) => {
                return SearchAttempt::Stop(inconclusive_kind(
                    "modrinth",
                    "Modrinth",
                    EvidenceKind::RateLimited,
                    "搜索被限流",
                ));
            }
            Ok(FetchOutcome::Failed(msg)) => {
                return SearchAttempt::Stop(inconclusive_kind(
                    "modrinth",
                    "Modrinth",
                    EvidenceKind::NetworkError,
                    format!("搜索失败：{msg}"),
                ));
            }
            Err(e) => {
                return SearchAttempt::Stop(inconclusive_kind(
                    "modrinth",
                    "Modrinth",
                    EvidenceKind::NetworkError,
                    format!("搜索异常：{e}"),
                ));
            }
        };

        // 这个词没有唯一精确命中：换下一个词，而不是就此认定未收录。
        //
        // 若存在「名字相近但不完全相同」的唯一候选，把它作为**提示**带回去
        // （下面的调用方会把它记进日志），但不采信它的侧别声明——
        // `Create` 与 `Create API` 这类不同项目正是 Fuzzy 区分不开的。
        let Some(best) = exact_search_hit(&resp.hits, query) else {
            if let Some(near) = fuzzy_search_hit(&resp.hits, query) {
                return SearchAttempt::Stop(inconclusive(
                    "modrinth",
                    "Modrinth",
                    format!(
                        "搜索「{query}」只找到相近项目「{}」，无法确认是不是同一个模组；\
                         为免误删，未采信它的服务端声明，请在浏览器核对",
                        near.title
                    ),
                ));
            }
            return SearchAttempt::NoHit;
        };

        let project_url = format!("{API_BASE}/project/{}", best.slug);
        let detail = match http
            .get_json_versioned::<Project>(SITE, "modrinth", &project_url, version)
            .await
        {
            Ok(FetchOutcome::Ok(detail)) => detail,
            Ok(FetchOutcome::RateLimited { .. }) => {
                return SearchAttempt::Stop(inconclusive_kind(
                    "modrinth",
                    "Modrinth",
                    EvidenceKind::RateLimited,
                    "读取项目详情被限流",
                ));
            }
            Ok(FetchOutcome::NotFound) => {
                return SearchAttempt::Stop(inconclusive_kind(
                    "modrinth",
                    "Modrinth",
                    EvidenceKind::NotFound,
                    "项目详情不存在",
                ));
            }
            Ok(FetchOutcome::FromCache(_) | FetchOutcome::Failed(_)) | Err(_) => {
                return SearchAttempt::Stop(inconclusive_kind(
                    "modrinth",
                    "Modrinth",
                    EvidenceKind::NetworkError,
                    "读取项目详情失败",
                ));
            }
        };

        if detail.slug != best.slug
            || !identity_matches(&detail, query)
            || !project_matches_identity(&detail, &profile.display_name, &profile.mod_id)
        {
            return SearchAttempt::Stop(inconclusive(
                "modrinth",
                "Modrinth",
                "搜索结果与详情身份不一致",
            ));
        }
        SearchAttempt::Found(from_project(&detail, &project_url, query))
    }
}

/// 单个查询词的结局。
///
/// 分成三种而不是用 `Option`：`None` 无法区分「这个词没命中，可以换下一个」
/// 与「站点限流了，换词只会更糟」。把这两件事混在一起，就是「明明收录却报
/// 未找到」以及「被限流后还继续猛打」两个老问题的来源。
enum SearchAttempt {
    /// 确认了身份，可以直接产出证据
    Found(Evidence),
    /// 这个词没有唯一精确命中，换下一个词
    NoHit,
    /// 这一轮到此为止（限流 / 网络错误 / 身份冲突）
    Stop(Evidence),
}

fn exact_search_hit<'a>(hits: &'a [SearchHit], query: &str) -> Option<&'a SearchHit> {
    let mut matching = hits
        .iter()
        .filter(|hit| is_same_identity(query, [&hit.slug, &hit.title]));
    let first = matching.next()?;
    if first.slug.is_empty() || matching.any(|hit| hit.slug != first.slug) {
        None
    } else {
        Some(first)
    }
}

/// 两个名字是否指同一个项目。
///
/// 只接受 `Exact`。**刻意不接受 `Fuzzy`**：`name_relation` 的 Fuzzy 覆盖了
/// 「去掉 API/Lib 后缀后相同」这一整类，而它区分不了两种完全相反的情况：
///
/// - `Cloth Config v4 API` 与 `ClothConfig API` —— 同一个项目；
/// - `Create` 与 `Create API` —— **两个不同项目**（后者是前者的附属库）。
///
/// 后者的服务端声明与本体无关。若把 Fuzzy 当成身份确认，就会拿附属库的
/// 声明去判本体：一旦附属库是「仅客户端」，本体就会被误判成仅客户端而
/// **从服务端漏装**。按项目铁律「宁可多留，不可漏装」，这类不确定必须
/// 留给待确认，而不是由这里猜。
///
/// 那「搜到了却报没搜到」怎么办：由 [`fuzzy_search_hit`] 单独产出一条
/// 提示级证据，把疑似项目告诉用户，但**不采信它的侧别声明**。
fn is_same_identity<'a>(query: &str, names: impl IntoIterator<Item = &'a String>) -> bool {
    names
        .into_iter()
        .any(|name| text::name_relation(query, name) == text::NameMatch::Exact)
}

/// 找出唯一的「名字相近但不完全相同」的命中。
///
/// 用途是**报告疑似项目**，不是确认身份。多个候选同时相近时返回 `None`
/// （歧义比猜一个更该报告）。
fn fuzzy_search_hit<'a>(hits: &'a [SearchHit], query: &str) -> Option<&'a SearchHit> {
    let mut matching = hits.iter().filter(|hit| {
        [&hit.slug, &hit.title]
            .iter()
            .any(|name| text::name_relation(query, name) == text::NameMatch::Fuzzy)
    });
    let first = matching.next()?;
    if first.slug.is_empty() || matching.any(|hit| hit.slug != first.slug) {
        None
    } else {
        Some(first)
    }
}

fn identity_matches(project: &Project, query: &str) -> bool {
    is_same_identity(query, [&project.slug, &project.title])
}

fn project_matches_identity(project: &Project, display_name: &str, mod_id: &str) -> bool {
    [display_name, mod_id]
        .iter()
        .any(|identity| text::is_searchable(identity) && identity_matches(project, identity))
}

/// 把一个项目响应翻译成证据。
fn from_project(project: &Project, url: &str, matched_query: &str) -> Evidence {
    if !identity_matches(project, matched_query) {
        return inconclusive("modrinth", "Modrinth", "项目身份无法确认")
            .with_reference(url.to_string());
    }
    let requirement = match project.server_side {
        SideTag::Required => Some(SideRequirement::BothSides),
        SideTag::Unsupported if project.client_side != SideTag::Unsupported => {
            Some(SideRequirement::DisplayOnly)
        }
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

    let confidence = if requirement.is_some() {
        Confidence::Probable
    } else {
        Confidence::Hint
    };
    let rationale = format!("{rationale}；这是项目级声明，未核实当前文件版本");
    let mut e = Evidence::new("modrinth", "Modrinth", requirement, confidence, rationale)
        .with_reference(url.to_string());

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
    fn 标题完全匹配仍仅为项目级较可信证据() {
        let e = from_project(
            &project(SideTag::Required, SideTag::Required),
            "u",
            "Just Enough Items",
        );
        assert_eq!(e.confidence, Confidence::Probable);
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
    fn 服务端可选不等于必需() {
        let e = from_project(&project(SideTag::Optional, SideTag::Required), "u", "jei");
        assert_eq!(e.supports, None);
    }

    #[test]
    fn 两边都未知时不给结论() {
        let e = from_project(&project(SideTag::Unknown, SideTag::Unknown), "u", "jei");
        assert!(e.supports.is_none());
        assert_eq!(e.confidence, Confidence::Hint);
    }

    #[test]
    fn 名称不匹配时不能产生裁决证据() {
        let e = from_project(
            &project(SideTag::Required, SideTag::Required),
            "u",
            "完全不同某的名字",
        );
        assert_eq!(e.supports, None);
        assert_eq!(e.confidence, Confidence::Hint);
    }

    #[test]
    fn 搜索只接受唯一精确项目且排除衍生模组() {
        let hit = |slug: &str, title: &str| SearchHit {
            slug: slug.into(),
            title: title.into(),
            description: String::new(),
        };
        assert!(exact_search_hit(&[hit("create-api", "Create API")], "Create").is_none());
        let hits = [
            hit("jei", "Just Enough Items"),
            hit("jei-fork", "Just Enough Items"),
        ];
        assert!(exact_search_hit(&hits, "Just Enough Items").is_none());
        assert!(exact_search_hit(&hits, "jei").is_some());
    }

    #[test]
    fn 简化搜索词不得冒充原始项目身份() {
        let p = Project {
            slug: "create".into(),
            title: "Create".into(),
            description: String::new(),
            server_side: SideTag::Required,
            client_side: SideTag::Required,
        };
        assert!(identity_matches(&p, "Create"));
        assert!(!project_matches_identity(&p, "Create API", "create_api"));
        assert!(project_matches_identity(&p, "Create", "create"));
    }

    #[test]
    fn 两侧均不支持时无结论() {
        let e = from_project(
            &project(SideTag::Unsupported, SideTag::Unsupported),
            "u",
            "jei",
        );
        assert_eq!(e.supports, None);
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
