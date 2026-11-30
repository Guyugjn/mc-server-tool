//! MC百科数据源。
//!
//! 面向中文生态，很多国内整合包里的模组只有这里收录。代价是需要解析 HTML，
//! 且站点有反爬保护，可能要求人工过验证码。
//!
//! ## 为什么它是本项目的主判据
//!
//! MC百科的模组页有一个**结构化字段**「运行环境」，原文形如：
//!
//! ```text
//! 运行环境: 客户端需装, 服务端无效
//! ```
//!
//! 两侧各自取值于 `{需装, 可选, 无效}`，直接回答「服务端能不能装」。
//! 这正是用户最信任的那个说法，也是本项目最缺的那条证据——
//! jar 里的 `[[dependencies.X]] side=` 描述的是**被依赖方**要在哪一侧，
//! 根本不表达本模组属于哪一侧（见 `triage_core::rules` 的说明）。
//!
//! ## 反爬
//!
//! 这里的实现只做页面文本的启发式提取，不做浏览器自动化。

use async_trait::async_trait;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use triage_core::{Confidence, Evidence, EvidenceKind, ModProfile, SideRequirement, text};
use triage_net::{FetchOutcome, HttpClient};

use crate::{
    FetchFailure, ProbeEndpoint, RemoteSource, fetch_failure, inconclusive, inconclusive_kind,
};

const SITE: &str = "mcmod";
const SEARCH_BASE: &str = "https://search.mcmod.cn/s";
const PAGE_BASE: &str = "https://www.mcmod.cn";

/// 搜索结果里最多看几个候选。
///
/// 取第一个是错的：实测 15 个查询词里有 10 个第一条命中错误条目
/// （搜 `BetterF3` 命中「更好的F3 StationAPI」、搜 `Botania` 命中
/// 「Digital Botania」）。拿错条目的运行环境比拿不到更糟——
/// 它会以 `Certain` 的置信度把结论定反。
///
/// ⚠ **上限 6 也是错的**（2026-11-05 实测）：站点的相关度排序很粗，
/// 真条目经常排在后面——
///   搜 `starlight` 共 13 条，「星光 (Starlight)」排第 **11**；
///   搜 `embeddium` 共 18 条，「Embeddium」排第 **9**。
/// 前 6 条全是「Starlight with Create Fix」「钠/Embeddium：附属」这类衍生模组，
/// 于是名字明明完全一致却判成「候选里没有名字对得上的」。
///
/// 放大到整页并不增加请求数：搜索页只请求一次，多看的成本只是
/// **内存里的字符串比较**。真正花钱的是详情页请求，而那只对
/// **名字真正对得上**的候选发一次。
const MAX_CANDIDATES: usize = 30;

/// 最多按顺序试几个查询词。
///
/// ⚠ 只试第一个是错的。实测：`display_name` 常常是「Curios API」这种
/// 带后缀的形态，在 MC百科 上搜不到；而 `mod_id`（`curios`）能搜到。
/// 只试第一个词的后果是「明明收录了，却报未收录」。
///
/// 上限取 6：候选里现在包含「文件名方括号中的中文译名」与「首字母缩写」，
/// 这两类常常排在第 4 位之后；只试 3 个会让它们永远没有机会。
/// 仍然设上限——每个词都是一次真实请求，对站点是实实在在的负担。
const QUERY_ATTEMPTS: usize = 6;

/// 遇到搜索软限流时的最大尝试次数（含首次）。
const SEARCH_RETRIES: usize = 2;

/// 一条查询的结局，用于最后汇总成一句如实的话。
///
/// ⚠ 之前只保留「最后一次」的证据，于是**前面搜到了条目、只是没读到字段**的事实
/// 被后面某个词「未找到」覆盖掉，用户看到的是最没信息量的那句。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AttemptOutcome {
    /// 站点这一页就没有结果
    NoHits,
}

impl AttemptOutcome {
    fn describe(self) -> &'static str {
        match self {
            Self::NoHits => "站点没有结果",
        }
    }
}

/// 一次「取搜索页」的结局。
///
/// ⚠ 这里必须把「拿到 HTML」和「站点说太频繁」分开：
/// 旧实现只有 `Ok(html)` 一条路，于是「太频繁」页（HTTP 200、结构完整、
/// 只是结果区被换成一句提示）被当成正常页面解析，解析出 0 个候选，
/// 再被写成「站点没有结果」缓存 7 天。`Canary` 就是这么被误判成未收录的。
enum SearchPage {
    /// 拿到了可解析的 HTML
    Html(String),
    /// 站点软限流：「搜索太频繁，请稍后再试」（重试一次仍是它才算数）
    TooFrequent,
    /// HTTP 429 或仍在等待已记录的退避
    RateLimited(Option<std::time::Duration>),
    /// 404
    NotFound,
    /// 其他失败
    Failed(String),
}

/// 取搜索页；软限流时最多重试一次，等待由 HTTP 层的站点共享退避控制。
async fn fetch_search_page(http: &HttpClient, url: &str, version: &str) -> SearchPage {
    for _ in 0..SEARCH_RETRIES {
        let page = match http
            .get_text_versioned(SITE, "mcmod-search", url, version)
            .await
        {
            Ok(FetchOutcome::Ok(h) | FetchOutcome::FromCache(h)) => {
                // 缓存里的也可能是限流页——旧版本写进去的坏数据仍在磁盘上，
                // TTL 未到之前会一直被读到。这里照样要识别，而不是把它
                // 当成「站点没有结果」。
                if looks_like_too_frequent(&h) {
                    SearchPage::TooFrequent
                } else {
                    SearchPage::Html(h)
                }
            }
            Ok(FetchOutcome::RateLimited { retry_after }) => SearchPage::RateLimited(retry_after),
            Ok(FetchOutcome::NotFound) => SearchPage::NotFound,
            Ok(FetchOutcome::Failed(msg)) => SearchPage::Failed(format!("搜索失败：{msg}")),
            Err(e) => SearchPage::Failed(format!("请求异常：{e}")),
        };

        // 只有「太频繁」值得重试；429 / 404 / 网络错重试也无益——
        // 换个时刻再来都不能改变这三种结局，重试只是在给站点加压。
        if !matches!(page, SearchPage::TooFrequent) {
            return page;
        }
    }

    SearchPage::TooFrequent
}

pub struct McModSource;

impl McModSource {
    pub const PROBE_ENDPOINTS: &'static [ProbeEndpoint] = &[ProbeEndpoint {
        site: SITE,
        base: PAGE_BASE,
        path: "/",
        query: "",
        label: "",
    }];
}

#[async_trait]
impl RemoteSource for McModSource {
    fn id(&self) -> &'static str {
        "mcmod"
    }

    fn label(&self) -> &'static str {
        "MC百科"
    }

    async fn probe(&self, profile: &ModProfile, http: &HttpClient) -> Vec<Evidence> {
        let queries = text::query_candidates(
            &profile.display_name,
            &profile.mod_id,
            &profile.file_name,
            &[],
        );

        let Some(first_query) = queries.first() else {
            return vec![inconclusive("mcmod", "MC百科", "没有可用的查询词")];
        };

        let mut candidates: Vec<Candidate> = Vec::new();
        let mut tried: Vec<(&str, AttemptOutcome)> = Vec::new();
        let identity = SearchIdentity {
            display_name: &profile.display_name,
            mod_id: &profile.mod_id,
            descriptor_read: profile.descriptor_read,
            file_name: &profile.file_name,
        };
        for query in queries.iter().take(QUERY_ATTEMPTS) {
            if query.chars().count() <= 2
                && !exact_name(identity.display_name, query)
                && !exact_name(identity.mod_id, query)
                && candidates.iter().any(|candidate| {
                    candidate_rank(&candidate.title, identity) == Some(CandidateVerification::Exact)
                })
            {
                continue;
            }
            let search_url = format!("{SEARCH_BASE}?key={}&filter=1&mold=0", percent_query(query));
            let html = match fetch_search_page(http, &search_url, &profile.version).await {
                SearchPage::Html(h) => h,
                SearchPage::RateLimited(retry_after) => {
                    return vec![inconclusive_kind(
                        SITE,
                        "MC百科",
                        EvidenceKind::RateLimited,
                        triage_net::rate_limit_reason(retry_after),
                    )];
                }
                SearchPage::TooFrequent => {
                    return vec![inconclusive_kind(
                        "mcmod",
                        "MC百科",
                        EvidenceKind::RateLimited,
                        "站点提示搜索过于频繁，本轮无法完整核对候选",
                    )];
                }
                SearchPage::NotFound => {
                    return vec![inconclusive_kind(
                        "mcmod",
                        "MC百科",
                        EvidenceKind::NotFound,
                        "搜索页不可用，无法完整核对候选",
                    )];
                }
                SearchPage::Failed(msg) => {
                    return vec![inconclusive_kind(
                        "mcmod",
                        "MC百科",
                        EvidenceKind::NetworkError,
                        msg,
                    )];
                }
            };
            if looks_like_captcha(&html) {
                return vec![inconclusive_kind(
                    "mcmod",
                    "MC百科",
                    EvidenceKind::Captcha,
                    "遇到安全验证，需要人工通过后重试",
                )];
            }
            let found = find_class_candidates(&html, MAX_CANDIDATES);
            if found.is_empty() {
                tried.push((query, AttemptOutcome::NoHits));
            } else {
                for candidate in found {
                    if !candidates.iter().any(|old| old.url == candidate.url) {
                        candidates.push(candidate);
                    }
                }
            }
        }

        let selected = match select_candidate(&candidates, identity) {
            Ok(selected) => selected,
            Err(count) => {
                return vec![inconclusive(
                    "mcmod",
                    "MC百科",
                    format!("搜索发现 {count} 个同名或别名匹配的条目，无法确定模组身份"),
                )];
            }
        };
        let Some((candidate, verification)) = selected else {
            let detail = if candidates.is_empty() {
                tried
                    .iter()
                    .map(|(q, o)| format!("「{q}」{}", o.describe()))
                    .collect::<Vec<_>>()
                    .join("；")
            } else {
                "候选名称相似或不匹配，无法确认模组身份".to_string()
            };
            return vec![inconclusive(
                "mcmod",
                "MC百科",
                if detail.is_empty() {
                    format!("查询词「{first_query}」等都没有给出结论")
                } else {
                    detail
                },
            )];
        };
        let page = match fetch_detail_page(http, &candidate.url, &profile.version).await {
            Ok(page) => page,
            Err(evidence) => return vec![evidence],
        };
        if looks_like_captcha(&page) || looks_like_too_frequent(&page) {
            return vec![inconclusive_kind(
                "mcmod",
                "MC百科",
                EvidenceKind::Captcha,
                "条目页面需要验证或访问受限",
            )];
        }
        vec![candidate_environment_evidence(
            &page,
            candidate,
            verification,
            identity,
        )]
    }
}

async fn fetch_detail_page(
    http: &HttpClient,
    url: &str,
    version: &str,
) -> Result<String, Evidence> {
    let failure = match http
        .get_text_versioned(SITE, "mcmod-page", url, version)
        .await
    {
        Ok(FetchOutcome::Ok(page) | FetchOutcome::FromCache(page)) => return Ok(page),
        other => fetch_failure(&other).expect("成功分支已在上方返回"),
    };
    let reason = match &failure {
        // 条目在搜索结果里，但详情页已经不在了
        FetchFailure::NotFound => "找到条目但详情页已不存在".to_owned(),
        FetchFailure::RateLimited { reason } => format!("条目详情页：{reason}"),
        FetchFailure::Failed { reason } => format!("条目详情页读取失败：{reason}"),
        FetchFailure::Error { message } => format!("条目详情页请求异常：{message}"),
    };
    Err(inconclusive_kind("mcmod", "MC百科", failure.kind(), reason))
}

/// 一条搜索结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// 详情页地址，已补全为绝对 URL
    pub url: String,
    /// 条目标题（去掉 `<em>` 高亮标签后的纯文本）
    pub title: String,
}

/// 页面里是否出现了验证/拦截的迹象。
///
/// 标记分两类：中文标记没有大小写折叠，直接按字面量找；两条 ASCII 标记
/// 用逐字节的大小写无关比较。这样不必为每个抓取页整页折叠一次小写
/// （50–300 KB 的页面每次都要付一份等长 `String`）。
pub fn looks_like_captcha(html: &str) -> bool {
    const MARKERS: &[&str] = &["安全验证", "验证码", "访问过于频繁"];
    const ASCII_MARKERS: &[&str] = &["cf-challenge", "just a moment"];

    MARKERS.iter().any(|marker| html.contains(marker))
        || ASCII_MARKERS
            .iter()
            .any(|marker| contains_ignore_ascii_case(html, marker))
}

/// 大小写无关的 ASCII 子串查找，不分配。
///
/// 标记全是 ASCII，所以按字节窗口比较就够：非 ASCII 字节不可能等于 ASCII
/// 字节，不会误命中；在字节上滑动也不会切入半个字符。
fn contains_ignore_ascii_case(haystack: &str, needle: &str) -> bool {
    let (haystack, needle) = (haystack.as_bytes(), needle.as_bytes());
    needle.len() <= haystack.len()
        && haystack
            .windows(needle.len())
            .any(|window| window.eq_ignore_ascii_case(needle))
}

/// 页面是否是「搜索太频繁」的软限流页。
///
/// ⚠ **这类页面返回 HTTP 200、结构完整、标题也正确**，只是把结果区换成了
/// `<p class="warning">搜索太频繁，请稍后再试。</p>`。它既不是验证码，也不是
/// 真正的「没收录」，常规的 [`looks_like_captcha`] 也拦不住它——不含上面的
/// 任何标记（站点这里写的是「搜索太频繁」，不是「访问过于频繁」）。
///
/// 2026-11-05 实测：8 个并发请求同一个搜索页，5 个返回这种页；
/// 串行间隔 1.2 秒连打 6 次则 6 次全部正常。也就是说它是**并发触发的**。
///
/// 后果非常严重：旧实现把这种页当成「站点没有结果」写进缓存（TTL 7 天），
/// 于是 `Canary` 明明在 MC百科 上有条目，却在七天里稳定显示「未找到」。
/// 用户看到的就是「我明明能在浏览器搜到」。
pub fn looks_like_too_frequent(html: &str) -> bool {
    triage_net::looks_like_mcmod_soft_limit(html)
}

/// 真实「没有找到任何内容」的页面文案。
///
/// 与限流页不同，这是站点**确实**没有收录该查询词。两者都缺少
/// `search-result-list` 容器，所以只能靠文案区分。
pub fn looks_like_no_result(html: &str) -> bool {
    html.contains("没有找到与") || html.contains("请教度娘")
}

/// 从搜索结果里取出前 `limit` 个模组条目。
///
/// MC百科的模组详情页形如 `/class/12345.html`。只在 `search-result-list`
/// 容器内找，避免命中导航栏与分页里无关的链接。
///
/// ⚠ 同一个条目会出现两次（标题一次、页脚的「地址：」一次），按 URL 去重。
pub fn find_class_candidates(html: &str, limit: usize) -> Vec<Candidate> {
    // 找容器起点，缩小搜索范围
    let start = html.find("search-result-list").unwrap_or(0);
    let region = &html[start..];

    let mut out: Vec<Candidate> = Vec::new();
    let mut cursor = 0usize;

    while let Some(idx) = region[cursor..].find("href=\"") {
        let abs = cursor + idx + "href=\"".len();
        let Some(end_rel) = region[abs..].find('"') else {
            break;
        };
        let href = &region[abs..abs + end_rel];
        cursor = abs + end_rel;

        let Some(url) = canonical_class_url(href) else {
            continue;
        };
        if out.iter().any(|c| c.url == url) {
            continue;
        }

        // 标题取这个 `<a>` 之后、下一个 `<` 之前的文本，
        // 并剥掉搜索高亮用的 `<em>` / `</em>`。
        let title = extract_anchor_text(&region[abs + end_rel..]);
        out.push(Candidate { url, title });
        if out.len() >= limit {
            break;
        }
    }

    out
}

/// 取 `<a ...>` 结束之后到 `</a>` 之前的可见文本。
///
/// 搜索高亮用 `<em>` / `</em>` 包住命中的词（`MCSR <em>Sodium</em>`），
/// 这两种标签要剥掉但内容要留；其余标签出现即表示标题结束。
fn extract_anchor_text(after_href: &str) -> String {
    // 先跳到当前标签的 `>` 之后
    let Some(tag_end) = after_href.find('>') else {
        return String::new();
    };
    let tail = &after_href[tag_end + 1..];

    let mut text = String::new();
    let mut rest = tail;
    loop {
        let Some(lt) = rest.find('<') else {
            text.push_str(rest);
            break;
        };
        text.push_str(&rest[..lt]);
        let after = &rest[lt..];

        if let Some(rest_after) = after.strip_prefix("</em>") {
            rest = rest_after;
            continue;
        }
        // `<em>` 开标签：可能带属性，跳到它的 `>`
        if after
            .get(..3)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("<em"))
        {
            match after.find('>') {
                Some(gt) => {
                    rest = &after[gt + 1..];
                    continue;
                }
                None => break,
            }
        }
        break;
    }

    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 只提取条目 ID，详情地址由固定的 HTTPS 源构造。
fn canonical_class_url(href: &str) -> Option<String> {
    let path = [
        "https://www.mcmod.cn/",
        "http://www.mcmod.cn/",
        "//www.mcmod.cn/",
        "/",
    ]
    .into_iter()
    .find_map(|prefix| href.strip_prefix(prefix))?;
    let id = path.strip_prefix("class/")?.strip_suffix(".html")?;
    if id.is_empty() || !id.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    Some(format!("{PAGE_BASE}/class/{id}.html"))
}

/// 按名字关系给候选排序，返回 `(关系, 下标)`。
///
/// 整个标题的命中排在同档别名命中之前；同分保留搜索顺序。
/// 排序不打破精确命中的歧义，多个精确候选仍不能选取。
#[cfg(test)]
fn rank_candidates(
    candidates: &[Candidate],
    _queries: &[String],
    display_name: &str,
    mod_id: &str,
) -> Vec<(text::NameMatch, usize)> {
    // 查询词可能由文件名、缩写或删减词生成，不能作为身份凭据。
    let mut probes: Vec<&str> = vec![display_name, mod_id];
    probes.retain(|p| !p.trim().is_empty());

    let mut ranked: Vec<(text::NameMatch, usize, usize)> = Vec::new();

    for (idx, cand) in candidates.iter().enumerate() {
        if cand.title.trim().is_empty() {
            continue;
        }
        // 标题形如「中文名 (English Name)」，括号里的英文名也要参与比对。
        // `title_variants` 的第 0 项是原标题，其余是拆分出来的别名。
        let names = title_variants(&cand.title);
        let mut best: Option<(text::NameMatch, usize)> = None;
        for (pos, name) in names.iter().enumerate() {
            // 原标题记 0，括号里的别名记 1：值越小越强
            let weight = usize::from(pos > 0);
            for probe in &probes {
                let rel = text::name_relation(probe, name);
                if rel == text::NameMatch::None {
                    continue;
                }
                let better = match best {
                    None => true,
                    Some((cur_rel, cur_w)) => rel > cur_rel || (rel == cur_rel && weight < cur_w),
                };
                if better {
                    best = Some((rel, weight));
                }
            }
        }
        if let Some((rel, weight)) = best {
            ranked.push((rel, weight, idx));
        }
    }

    // 关系强的在前；同等关系下原标题命中优先；再同则保持原顺序
    ranked.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    ranked.into_iter().map(|(rel, _, idx)| (rel, idx)).collect()
}

#[derive(Clone, Copy)]
struct SearchIdentity<'a> {
    display_name: &'a str,
    mod_id: &'a str,
    descriptor_read: bool,
    file_name: &'a str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum CandidateVerification {
    LinkedRename,
    LinkedAlias,
    ExactId,
    FormalTitle,
    Exact,
}

fn select_candidate<'a>(
    candidates: &'a [Candidate],
    identity: SearchIdentity<'_>,
) -> Result<Option<(&'a Candidate, CandidateVerification)>, usize> {
    let mut best = None;
    let mut ties = 0;
    for candidate in candidates {
        let Some(rank) = candidate_rank(&candidate.title, identity) else {
            continue;
        };
        match best {
            Some((_, current)) if current > rank => (),
            Some((_, current)) if current == rank => ties += 1,
            _ => {
                best = Some((candidate, rank));
                ties = 1;
            }
        }
    }
    if ties > 1 { Err(ties) } else { Ok(best) }
}

fn exact_name(name: &str, other: &str) -> bool {
    text::is_searchable(name) && text::name_relation(name, other) == text::NameMatch::Exact
}

fn candidate_rank(title: &str, identity: SearchIdentity<'_>) -> Option<CandidateVerification> {
    use CandidateVerification as Rank;
    let names = title_variants(title);
    if names
        .iter()
        .any(|name| exact_name(identity.display_name, name))
    {
        return Some(Rank::Exact);
    }
    if identity.descriptor_read
        && abbreviated_title(title).is_some_and(|rest| {
            title_variants(rest)
                .iter()
                .any(|name| exact_name(identity.display_name, name))
        })
    {
        return Some(Rank::FormalTitle);
    }
    if names.iter().any(|name| exact_name(identity.mod_id, name)) {
        return Some(Rank::ExactId);
    }
    if !identity.descriptor_read || !is_project_slug(identity.mod_id) {
        return None;
    }
    if search_composite_alias(title)
        .is_some_and(|names| has_exact_alias(&names, identity.display_name))
    {
        return Some(Rank::LinkedAlias);
    }
    if names
        .iter()
        .any(|name| matches_rename(name, identity.display_name))
    {
        return Some(Rank::LinkedRename);
    }
    None
}

fn abbreviated_title(title: &str) -> Option<&str> {
    let (short, rest) = title.trim_start().strip_prefix('[')?.split_once(']')?;
    (!short.is_empty()
        && short.len() <= 12
        && short
            .bytes()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        && rest.starts_with(char::is_whitespace))
    .then(|| rest.trim())
}

fn matches_rename(name: &str, local_name: &str) -> bool {
    let website = text::fold(name);
    let local = text::fold(local_name);
    if !text::is_searchable(&local) || local.chars().count() < 4 {
        return false;
    }
    local
        .strip_suffix(" mod")
        .is_some_and(|base| exact_name(base, &website))
        || website.split_once("s ").is_some_and(|(owner, base)| {
            owner.len() >= 3
                && owner.bytes().all(|c| c.is_ascii_alphabetic())
                && name
                    .split_once(['\'', '’'])
                    .is_some_and(|(_, suffix)| suffix.starts_with("s "))
                && exact_name(&local, base)
        })
}

/// 只识别标题末尾单一、配平的圆括号内的组合名。
fn search_composite_alias(title: &str) -> Option<String> {
    let folded = text::fold(title);
    let (primary, alias) = folded.strip_suffix(')')?.split_once('(')?;
    if primary.trim().is_empty()
        || primary.contains([')', '[', ']', '【', '】'])
        || alias.contains(['(', ')', '[', ']', '【', '】'])
    {
        return None;
    }
    Some(alias.trim().to_owned())
}

fn has_exact_alias(composite: &str, name: &str) -> bool {
    if !composite.contains('/') || !text::is_searchable(name) || text::is_too_generic(name) {
        return false;
    }
    let mut found = false;
    for alias in composite.split('/') {
        let alias = alias.trim();
        if !text::is_searchable(alias) || text::is_too_generic(alias) {
            return false;
        }
        found |= text::name_relation(alias, name) == text::NameMatch::Exact;
    }
    found
}

fn candidate_environment_evidence(
    page: &str,
    candidate: &Candidate,
    verification: CandidateVerification,
    identity: SearchIdentity<'_>,
) -> Evidence {
    let confirmed = match verification {
        CandidateVerification::Exact | CandidateVerification::ExactId => true,
        CandidateVerification::FormalTitle => {
            formal_titles(page).any(|title| exact_name(identity.display_name, title.trim()))
        }
        CandidateVerification::LinkedAlias => {
            confirms_linked_alias(page, &candidate.title, identity)
        }
        CandidateVerification::LinkedRename => {
            confirms_linked_rename(page, &candidate.title, identity)
        }
    };
    if !confirmed {
        return inconclusive(
            SITE,
            "MC百科",
            "条目详情未证实正式标题或项目标识与本地模组一致",
        )
        .with_reference(candidate.url.clone());
    }
    extract_environment_evidence(
        page,
        &candidate.url,
        &candidate.title,
        text::NameMatch::Exact,
    )
}

fn formal_titles(html: &str) -> impl Iterator<Item = &str> {
    let block = html
        .split_once(r#"<div class="class-title">"#)
        .and_then(|(_, rest)| rest.split_once(r#"<div class="class-text-top"#))
        .map_or("", |(title, _)| title);
    [("<h3>", "</h3>"), ("<h4>", "</h4>")]
        .into_iter()
        .filter_map(move |(open, close)| {
            let (_, rest) = block.split_once(open)?;
            let (title, _) = rest.split_once(close)?;
            (!title.contains('<')).then_some(title)
        })
}

fn confirms_linked_rename(html: &str, search_title: &str, identity: SearchIdentity<'_>) -> bool {
    let local_file = text::name_from_filename(identity.file_name);
    formal_titles(html).any(|formal| {
        matches_rename(formal, identity.display_name)
            && title_variants(search_title)
                .iter()
                .any(|name| exact_name(formal, name))
    }) && curseforge_links(html).is_some_and(|links| {
        let mut links = links;
        let matches = |attrs| {
            curseforge_link_from_attrs(attrs).is_some_and(|slug| {
                exact_name(&local_file, &slug)
                    && (exact_name(identity.mod_id, &slug)
                        || text::fold(identity.display_name).ends_with(" mod")
                            && identity
                                .mod_id
                                .strip_suffix("mod")
                                .is_some_and(|base| exact_name(base, &slug)))
            })
        };
        links.next().is_some_and(matches) && links.all(matches)
    })
}

fn confirms_linked_alias(html: &str, search_title: &str, identity: SearchIdentity<'_>) -> bool {
    let Some(formal) =
        formal_titles(html).find(|title| has_exact_alias(title, identity.display_name))
    else {
        return false;
    };
    if search_composite_alias(search_title)
        .is_none_or(|composite| text::name_relation(&composite, formal) != text::NameMatch::Exact)
    {
        return false;
    }

    let expected = identity.mod_id.to_ascii_lowercase().replace('_', "-");
    curseforge_links(html).is_some_and(|mut links| {
        let matches =
            |attrs| curseforge_link_from_attrs(attrs).is_some_and(|slug| slug == expected);
        links.next().is_some_and(matches) && links.all(matches)
    })
}

fn curseforge_links(html: &str) -> Option<impl Iterator<Item = &str>> {
    let links = html
        .split_once(r#"<ul class="common-link-icon-frame "#)
        .and_then(|(_, rest)| rest.split_once('>'))
        .and_then(|(_, rest)| rest.split_once("</ul>"))
        .map(|(links, _)| links)?;
    Some(links.split("<a ").skip(1).filter_map(|anchor| {
        let (attrs, _) = anchor.split_once('>')?;
        attrs
            .split_once(r#"data-original-title="CurseForge"#)
            .filter(|(before, after)| {
                (before.is_empty() || before.ends_with(char::is_whitespace))
                    && after.split_once('"').is_some_and(|(suffix, rest)| {
                        (suffix.is_empty() || suffix.starts_with(char::is_whitespace))
                            && (rest.is_empty() || rest.starts_with(char::is_whitespace))
                    })
            })
            .map(|_| attrs)
    }))
}

fn curseforge_link_from_attrs(attrs: &str) -> Option<String> {
    attrs
        .split_once(r#" href=""#)
        .and_then(|(_, rest)| rest.split_once('"'))
        .and_then(|(href, _)| curseforge_project_slug(href))
}

/// 外部项目链接只用作字符串身份校验，不发送请求。
fn curseforge_project_slug(href: &str) -> Option<String> {
    let decoded;
    let target = if let Some(payload) = href
        .strip_prefix("//link.mcmod.cn/target/")
        .or_else(|| href.strip_prefix("https://link.mcmod.cn/target/"))
    {
        if payload.len() > 512 {
            return None;
        }
        decoded = STANDARD.decode(payload).ok()?;
        std::str::from_utf8(&decoded).ok()?
    } else {
        href
    };
    let slug = target
        .strip_prefix("https://www.curseforge.com/minecraft/mc-mods/")
        .or_else(|| target.strip_prefix("https://curseforge.com/minecraft/mc-mods/"))?;
    let slug = slug.strip_suffix('/').unwrap_or(slug);
    is_project_slug(slug).then(|| slug.to_ascii_lowercase())
}

fn is_project_slug(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value.bytes().any(|b| b.is_ascii_alphabetic())
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

/// 把「中文名 (English Name)」拆成若干可比较的名字。
///
/// ⚠ **第 0 项永远是完整原标题，后面才是拆分出来的别名**，顺序有意义：
/// [`rank_candidates`] 用位置区分「整个标题就叫这个名字」与「括号里的别名」。
/// 所以这里只能**保序去重**——排序会把原位次打乱，
/// 导致「更好的F3 StationAPI (Better F3)」排在「BetterF3」前面。
fn title_variants(title: &str) -> Vec<String> {
    let mut out = vec![title.trim().to_string()];

    // 括号内容单独算一个名字。
    //
    // ⚠ 必须**成对配平**，不能取「第一个开括号到下一个闭括号」：
    // 真实标题存在嵌套，「铷 · 扩展 (Embeddium (Rubidium) Extra)」那样取
    // 会得到 `Embeddium (Rubidium` 这种半截字符串。而半截字符串经过
    // `strip_brackets` 又会退化成 `Embeddium`，于是这个衍生模组被判成
    // 「名字一致」——比「没匹配上」危险得多。
    for (open, close) in [('(', ')'), ('（', '）'), ('[', ']'), ('【', '】')] {
        let chars: Vec<char> = title.chars().collect();
        let Some(start) = chars.iter().position(|c| *c == open) else {
            continue;
        };
        let mut depth = 0usize;
        let mut end = None;
        for (i, c) in chars.iter().enumerate().skip(start) {
            if *c == open {
                depth += 1;
            } else if *c == close {
                depth -= 1;
                if depth == 0 {
                    end = Some(i);
                    break;
                }
            }
        }
        let Some(end) = end else {
            continue; // 括号没闭合，整段不算别名
        };
        if chars[end + 1..].iter().any(|c| !c.is_whitespace()) {
            continue;
        }
        let inner: String = chars[start + 1..end].iter().collect();
        let inner = inner.trim();
        if !inner.is_empty() {
            out.push(inner.to_string());
        }
        // 括号外的部分也算一个名字
        let outer: String = chars[..start].iter().collect();
        let outer = outer.trim();
        if !outer.is_empty() {
            out.push(outer.to_string());
        }
    }

    // 保序去重：位置承载「更强」的语义，不能排序
    let mut seen = std::collections::HashSet::new();
    out.retain(|v| seen.insert(v.clone()));
    out
}

/// 从详情页提取「运行环境」并翻译成证据。
pub fn extract_environment_evidence(
    html: &str,
    url: &str,
    title: &str,
    relation: text::NameMatch,
) -> Evidence {
    let Some(env) = parse_environment(html) else {
        return inconclusive(
            "mcmod",
            "MC百科",
            format!("条目「{}」没有写运行环境", text::truncate_chars(title, 24)),
        )
        .with_reference(url.to_string());
    };

    let requirement = (relation == text::NameMatch::Exact)
        .then(|| env.requirement())
        .flatten();
    let shown = text::truncate_chars(title, 30);

    Evidence::new(
        "mcmod",
        "MC百科",
        requirement,
        if relation == text::NameMatch::Exact && requirement.is_some() {
            Confidence::Verified
        } else {
            Confidence::Hint
        },
        format!("MC百科「{shown}」运行环境：{}", env.raw),
    )
    .with_reference(url.to_string())
}

/// 从页面里读出结构化的「运行环境」字段。
pub fn parse_environment(html: &str) -> Option<Environment> {
    // 字段在 `<li class="col-lg-4">运行环境: 客户端需装, 服务端无效</li>` 里。
    // 直接按文本找，不依赖 class 名（站点改版时 class 会变，文案不会）。
    let idx = html.find("运行环境")?;
    let tail = &html[idx..];
    // 值到下一个标签为止
    let end = tail.find('<').unwrap_or_else(|| prefix_boundary(tail, 80));
    let raw = tail[..end].trim();

    // 去掉「运行环境:」前缀本身
    let value = raw
        .split_once('：')
        .or_else(|| raw.split_once(':'))
        .map_or(raw, |(_, v)| v)
        .trim();

    if value.is_empty() {
        return None;
    }

    Some(Environment {
        raw: value.to_string(),
        client: side_token(value, "客户端"),
        server: side_token(value, "服务端"),
    })
}

fn prefix_boundary(value: &str, max_bytes: usize) -> usize {
    if value.len() <= max_bytes {
        value.len()
    } else {
        value
            .char_indices()
            .map(|(i, _)| i)
            .take_while(|&i| i <= max_bytes)
            .last()
            .unwrap_or(0)
    }
}

/// 从「客户端需装, 服务端无效」里取出某一侧的取值。
fn side_token(text_value: &str, who: &str) -> Option<SideTag> {
    let pos = text_value.find(who)?;
    let rest = text_value[pos + who.len()..].trim_start();
    // 取值紧跟在侧别之后，形如「需装」「可选」「无效」。
    // 截到分隔符为止，避免「服务端可选」把后面的内容也吃进来。
    let cut = rest
        .find([',', '，', ';', '；'])
        .unwrap_or_else(|| prefix_boundary(rest, 6));
    let seg = rest[..cut].trim();

    if seg.starts_with("需装") || seg.starts_with("必须") || seg.starts_with("需要") {
        Some(SideTag::Required)
    } else if seg.starts_with("可选") {
        Some(SideTag::Optional)
    } else if seg.starts_with("无效") || seg.starts_with("不需") || seg.starts_with("无需") {
        Some(SideTag::Unsupported)
    } else {
        None
    }
}

/// 一侧的取值。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SideTag {
    /// 需装
    Required,
    /// 可选
    Optional,
    /// 无效（装了也没用 / 不能装）
    Unsupported,
}

/// MC百科「运行环境」字段的结构化形态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Environment {
    /// 字段原文，直接展示给用户核对
    pub raw: String,
    /// 客户端一侧
    pub client: Option<SideTag>,
    /// 服务端一侧
    pub server: Option<SideTag>,
}

impl Environment {
    /// 翻译成服务端装配要求。
    ///
    /// 映射规则与麦块 / Modrinth 保持一致，理由也一样：
    ///
    /// - 服务端**需装** → 两端都要（漏装会崩，这是本项目最怕的方向）；
    /// - 服务端**无效** → 仅客户端（作者明确说服务端装了没用）；
    /// - 服务端可选 → 服务端可选；未声明服务端 → 不给结论。
    pub fn requirement(&self) -> Option<SideRequirement> {
        match self.server {
            Some(SideTag::Required) => Some(SideRequirement::BothSides),
            Some(SideTag::Optional) => Some(SideRequirement::ServerOptional),
            Some(SideTag::Unsupported) if self.client != Some(SideTag::Unsupported) => {
                Some(SideRequirement::DisplayOnly)
            }
            _ => None,
        }
    }
}

use crate::url_encoding::percent_query;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 识别模组链接格式() {
        for link in [
            "/class/12345.html",
            "https://www.mcmod.cn/class/12345.html",
            "http://www.mcmod.cn/class/12345.html",
            "//www.mcmod.cn/class/12345.html",
        ] {
            assert_eq!(
                canonical_class_url(link).as_deref(),
                Some("https://www.mcmod.cn/class/12345.html")
            );
        }
        assert!(canonical_class_url("/class/abc.html").is_none());
        assert!(canonical_class_url("/post/123.html").is_none());
        assert!(canonical_class_url("/class/123.html?x=1").is_none());
    }

    #[test]
    fn 从搜索结果里取出多个候选并去重() {
        let html = r#"<div class="search-result-list">
            <div class="result-item"><a target="_blank" href="https://www.mcmod.cn/class/7180.html">铷 · 扩展 (Embeddium (Rubidium) Extra)</a>
            <div class="foot"><a href="https://www.mcmod.cn/class/7180.html">www.mcmod.cn/class/7180.html</a></div></div>
            <div class="result-item"><a href="https://www.mcmod.cn/class/5312.html">钠/Embeddium：附属</a></div>
        </div>"#;
        let got = find_class_candidates(html, 10);
        assert_eq!(got.len(), 2, "同一 URL 只能出现一次");
        assert_eq!(got[0].url, "https://www.mcmod.cn/class/7180.html");
        assert!(got[0].title.contains("铷 · 扩展"));
        assert_eq!(got[1].url, "https://www.mcmod.cn/class/5312.html");
    }

    #[test]
    fn 标题里的高亮标签被剥掉() {
        let html = r#"<div class="search-result-list">
            <a href="/class/22721.html">MCSR <em>Sodium</em></a>
        </div>"#;
        let got = find_class_candidates(html, 5);
        assert_eq!(got[0].title, "MCSR Sodium");
    }

    #[test]
    fn 非高亮多字节标签不会中断候选解析() {
        let html = r#"<div class="search-result-list"><a href="/class/1.html">名称<中>忽略</中></a></div>"#;
        let got = find_class_candidates(html, 5);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].title, "名称");
    }

    #[test]
    fn 没有结果时返回空() {
        assert_eq!(
            find_class_candidates("<div>无结果</div>", 5).len(),
            0,
            "无结果页不该给出候选"
        );
    }

    #[test]
    fn 检测验证码页() {
        assert!(looks_like_captcha("<title>安全验证</title>"));
        assert!(looks_like_captcha("请完成验证码"));
        assert!(!looks_like_captcha("<html>正常页面</html>"));
    }

    /// 改造后的判定必须与「整页折叠小写」的旧写法逐条一致。
    ///
    /// 旧写法每次抓取都把整页 `to_lowercase()`，再对每个标记各自折叠一次；
    /// 现在中文标记按字面量找、两条 ASCII 标记按大小写无关的字节比较。
    /// 这里把旧算法留在测试里当对照：任何一条样本判定不同就失败。
    #[test]
    fn 验证码嗅探与整页折叠的旧写法一致() {
        fn 旧写法(html: &str) -> bool {
            const MARKERS: &[&str] = &[
                "安全验证",
                "验证码",
                "访问过于频繁",
                "cf-challenge",
                "just a moment",
            ];
            let lower = html.to_lowercase();
            MARKERS.iter().any(|m| lower.contains(&m.to_lowercase()))
        }

        for (html, expected) in [
            // 中文标记没有大小写折叠，按字面量命中
            ("<title>安全验证</title>", true),
            ("请输入验证码", true),
            ("访问过于频繁，请稍后再试", true),
            ("<html>正常页面</html>", false),
            ("搜索太频繁，请稍后再试。", false),
            // 两条 ASCII 标记大小写无关
            ("<div class=\"cf-challenge\">", true),
            ("<div class=\"CF-CHALLENGE\">", true),
            ("<script>CF-Challenge-Platform</script>", true),
            ("<title>Just a moment...</title>", true),
            ("<title>JUST A MOMENT...</title>", true),
            // 少一个字符就不算
            ("cf-challeng", false),
            // 多字节字符混在页面里不影响判定
            ("模组页面 🐛 加载中", false),
        ] {
            assert_eq!(
                looks_like_captcha(html),
                旧写法(html),
                "与旧写法判定不一致：{html}"
            );
            assert_eq!(looks_like_captcha(html), expected, "判定不符：{html}");
        }
    }

    // ── 软限流页（2026-11-05 事故的根因）──

    /// ⚠ 这条是**事故回归测试**：`Canary` 明明在 MC百科 上有条目，
    /// 却连续显示「未找到」，因为一份「搜索太频繁」页被当成正常页面解析，
    /// 解析出 0 个候选，于是被判定为「站点没有结果」并缓存 7 天。
    ///
    /// 页面取自站点真实响应：HTTP 200、结构完整、标题正确，
    /// 只把结果区换成了 `<p class="warning">…</p>`。
    #[test]
    fn 识别搜索太频繁的软限流页() {
        let html = r#"<div class="search-result"><p class="info">小贴士</p>
            <p class="warning">搜索太频繁，请稍后再试。</p></div>"#;
        assert!(looks_like_too_frequent(html), "必须识别出软限流页");
        assert!(!looks_like_captcha(html), "它不是验证码页，走不到那条分支");
    }

    /// 限流页与「真的没收录」必须区分开——两者的 HTML 骨架一样，
    /// 都不含 `search-result-list` 容器，只能靠文案分辨。
    /// 分不开的后果：要么把「没收录」误判成限流而无限重试，
    /// 要么把「限流」误判成「没收录」并缓存（就是本次事故）。
    #[test]
    fn 限流页与真正的无结果页分得开() {
        let throttled = r#"<p class="warning">搜索太频繁，请稍后再试。</p>"#;
        let no_result = r#"<div class="search-empty">没有找到与「zzqq」有关的内容，请教度娘</div>"#;
        let normal =
            r#"<div class="search-result-list"><div class="result-item">Canary</div></div>"#;

        assert!(looks_like_too_frequent(throttled));
        assert!(!looks_like_too_frequent(no_result), "真无结果页不是限流");
        assert!(!looks_like_too_frequent(normal), "正常页不是限流");

        assert!(looks_like_no_result(no_result));
        assert!(!looks_like_no_result(throttled), "限流页不能说成没收录");
        assert!(!looks_like_no_result(normal));
    }

    /// 限流页解析出的候选必须是 0——这正是旧实现「静默吞掉」的那一步。
    /// 这个断言把「为什么它会走到 NoHits」钉在测试里，防止有人以为
    /// 解析器能救回限流页。
    #[test]
    fn 限流页解析出的候选为零() {
        let html = r#"<p class="warning">搜索太频繁，请稍后再试。</p>"#;
        assert_eq!(
            find_class_candidates(html, MAX_CANDIDATES).len(),
            0,
            "无结果页不该给出候选"
        );
    }

    /// 本机服务只接受指定的请求数，拒绝把多重试或缓存命中当成成功。
    fn 模拟搜索服务(responses: Vec<&'static str>) -> (String, tokio::task::JoinHandle<()>) {
        use std::io::{Read, Write};
        use std::time::{Duration, Instant};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let server = tokio::task::spawn_blocking(move || {
            for body in responses {
                let deadline = Instant::now() + Duration::from_secs(5);
                let mut stream = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            assert!(Instant::now() < deadline, "应收到预定的搜索请求");
                            std::thread::sleep(Duration::from_millis(2));
                        }
                        Err(error) => panic!("本机监听失败：{error}"),
                    }
                };
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut request = Vec::new();
                while !request.windows(4).any(|bytes| bytes == b"\r\n\r\n") {
                    let mut buffer = [0; 1024];
                    let count = stream.read(&mut buffer).unwrap();
                    assert!(count > 0 && request.len() + count <= 16 * 1024);
                    request.extend_from_slice(&buffer[..count]);
                }
                assert!(request.starts_with(b"GET / HTTP/1.1\r\n"));
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
        });
        (url, server)
    }

    fn 搜索测试客户端() -> HttpClient {
        HttpClient::new_loopback_fixture(
            triage_net::SiteLimiter::new(triage_net::ThrottleConfig {
                concurrency: 1,
                min_interval: std::time::Duration::ZERO,
            }),
            triage_net::Cache::with_default_ttl(),
        )
        .unwrap()
    }

    #[tokio::test]
    async fn 精确搜索命中后详情429保持来源阻断性质() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let details = format!("{base}/class/1.html");
        let html = "<div class=\"search-result-list\"><a href=\"/class/1.html\">Fixture</a></div>";
        let candidates = find_class_candidates(html, MAX_CANDIDATES);
        let identity = SearchIdentity {
            display_name: "Fixture",
            mod_id: "fixture",
            descriptor_read: true,
            file_name: "样本.jar",
        };
        assert_eq!(
            select_candidate(&candidates, identity),
            Ok(Some((&candidates[0], CandidateVerification::Exact)))
        );
        let server = tokio::task::spawn_blocking(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            let mut request = [0; 8192];
            let count = stream.read(&mut request).unwrap();
            assert!(String::from_utf8_lossy(&request[..count]).starts_with("GET /class/1.html"));
            write!(
                stream,
                "HTTP/1.1 429 Too Many Requests\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            )
            .unwrap();
        });
        let evidence = fetch_detail_page(&搜索测试客户端(), &details, "1")
            .await
            .unwrap_err();
        server.await.unwrap();
        assert_eq!(evidence.kind, EvidenceKind::RateLimited);
        assert!(evidence.kind.is_source_blocking());
    }

    #[tokio::test]
    async fn 两种软限流均实际重试后返回正常搜索页() {
        for body in ["搜索太频繁，请稍后再试", "搜索过于频繁"] {
            let (url, server) = 模拟搜索服务(vec![body, "正常搜索结果"]);
            let client = 搜索测试客户端();
            assert!(matches!(
                fetch_search_page(&client, &url, "测试版本").await,
                SearchPage::Html(value) if value == "正常搜索结果"
            ));
            server.await.unwrap();
            assert_eq!(
                client
                    .cache()
                    .get(&triage_net::CacheKey::with_version(
                        "mcmod-search",
                        &url,
                        "测试版本"
                    ))
                    .await
                    .as_deref(),
                Some("正常搜索结果")
            );
        }
    }

    #[tokio::test]
    async fn 两种持续软限流均在第二次后停止且不缓存() {
        for body in ["搜索太频繁，请稍后再试", "搜索过于频繁"] {
            let (url, server) = 模拟搜索服务(vec![body, body]);
            let client = 搜索测试客户端();
            assert!(matches!(
                fetch_search_page(&client, &url, "").await,
                SearchPage::TooFrequent
            ));
            server.await.unwrap();
            assert!(
                client
                    .cache()
                    .get(&triage_net::CacheKey::new("mcmod-search", &url))
                    .await
                    .is_none()
            );
        }
    }

    #[tokio::test]
    async fn 真无结果通用提示及挑战页都不触发软限流重试() {
        for body in [
            "没有找到与查询词有关的内容，请教度娘",
            "请稍后再试",
            "安全验证",
        ] {
            let (url, server) = 模拟搜索服务(vec![body]);
            let client = 搜索测试客户端();
            assert!(matches!(
                fetch_search_page(&client, &url, "").await,
                SearchPage::Html(value) if value == body
            ));
            server.await.unwrap();
        }
    }

    /// 重试参数是契约：多试一次就是多一次请求，改之前要重测命中率。
    #[test]
    fn 限流重试只多试一次() {
        assert_eq!(SEARCH_RETRIES, 2, "只允许「首次 + 重试一次」");
    }

    // ── 运行环境字段 ──

    #[test]
    fn 无标签结尾的长环境字段安全截断() {
        let html = format!("运行环境: x{}", "界".repeat(30));
        let env = parse_environment(&html).expect("应保留完整字符");
        assert_eq!(env.raw, format!("x{}", "界".repeat(21)));
    }

    #[test]
    fn 侧别值前后有空白或多字节字符时安全解析() {
        assert_eq!(
            side_token("服务端 无效", "服务端"),
            Some(SideTag::Unsupported)
        );
        assert_eq!(
            side_token("服务端　需装", "服务端"),
            Some(SideTag::Required)
        );
        assert_eq!(side_token("服务端😀未知", "服务端"), None);
        assert_eq!(side_token("服务端 ", "服务端"), None);
    }

    #[test]
    fn 解析服务端无效为仅客户端() {
        let html = r#"<li class="col-lg-4">运行环境: 客户端需装, 服务端无效</li>"#;
        let env = parse_environment(html).expect("应当能解析");
        assert_eq!(env.client, Some(SideTag::Required));
        assert_eq!(env.server, Some(SideTag::Unsupported));
        assert_eq!(env.requirement(), Some(SideRequirement::DisplayOnly));
    }

    #[test]
    fn 解析服务端需装为两端都要() {
        let html = "<li>运行环境: 客户端需装, 服务端需装</li>";
        let env = parse_environment(html).unwrap();
        assert_eq!(env.server, Some(SideTag::Required));
        assert_eq!(env.requirement(), Some(SideRequirement::BothSides));
    }

    /// 查询词上限是契约的一部分，不能被「顺手调大」。
    ///
    /// 实测依据：`display_name` 常是「Curios API」这种带后缀的形态，
    /// 在 MC百科 上搜不到；`mod_id`（`curios`）能搜到。所以必须试多个词。
    /// 但每多试一个词就是一轮真实请求，上限必须钉死。
    ///
    /// 从 3 调到 6 的理由：候选里新增了「文件名方括号中的中文译名」与
    /// 「首字母缩写」，这两类常常排在第 4 位之后；只试 3 个等于让它们
    /// 永远没有机会，而那正是「手动能搜到、软件搜不到」的成因之一。
    #[test]
    fn 查询词上限有明确契约() {
        assert_eq!(
            QUERY_ATTEMPTS, 6,
            "调大这个数等于给目标站点加压，改之前先测一遍命中率收益"
        );
    }

    /// 候选上限必须覆盖整页，否则真条目会被衍生模组挤出视野。
    ///
    /// 站点一页最多 30 条。放大上限**不增加请求数**（搜索页只请求一次，
    /// 多的只是内存里的字符串比较），真正的成本在详情页，
    /// 而那只对名字对得上的候选发一次。
    #[test]
    fn 候选上限覆盖整页() {
        assert_eq!(MAX_CANDIDATES, 30, "必须能看到站点一页的全部结果");
    }

    #[test]
    fn 服务端可选不等同客户端专用() {
        let html = "<li>运行环境: 客户端需装, 服务端可选</li>";
        let env = parse_environment(html).unwrap();
        assert_eq!(env.server, Some(SideTag::Optional));
        assert_eq!(env.requirement(), Some(SideRequirement::ServerOptional));
    }

    #[test]
    fn 两侧都可选也能解析() {
        let html = "<li>运行环境: 客户端可选, 服务端可选</li>";
        let env = parse_environment(html).unwrap();
        assert_eq!(env.client, Some(SideTag::Optional));
        assert_eq!(env.server, Some(SideTag::Optional));
    }

    #[test]
    fn 没有运行环境字段时返回_none() {
        assert!(parse_environment("<div>只有一点介绍</div>").is_none());
    }

    #[test]
    fn 半角冒号也认() {
        let html = "<li>运行环境: 客户端需装, 服务端无效</li>";
        assert_eq!(
            parse_environment(html).unwrap().server,
            Some(SideTag::Unsupported)
        );
    }

    /// 「服务端可选」里的「服务端」不能被后面的内容带偏，
    /// 反过来「服务端无效」也不能被读成「可选」。
    #[test]
    fn 侧别取值不会串位() {
        let env = parse_environment("<li>运行环境: 客户端需装, 服务端可选</li>").unwrap();
        assert_eq!(env.server, Some(SideTag::Optional));
        assert_ne!(env.server, Some(SideTag::Unsupported));

        let env = parse_environment("<li>运行环境: 客户端需装, 服务端无效</li>").unwrap();
        assert_eq!(env.server, Some(SideTag::Unsupported));
    }

    // ── 候选选择 ──

    /// 取最优一条。`probe` 走的是 [`rank_candidates`]：它要拿到**全部**
    /// 同分候选，以便逐个核对同名条目；这个包装只服务于测试。
    fn pick_candidate(
        candidates: &[Candidate],
        queries: &[String],
        display_name: &str,
        mod_id: &str,
    ) -> Option<(String, String, text::NameMatch)> {
        let ranked = rank_candidates(candidates, queries, display_name, mod_id);
        let (rel, idx) = *ranked.first()?;
        Some((
            candidates[idx].url.clone(),
            candidates[idx].title.clone(),
            rel,
        ))
    }

    #[test]
    fn 挑中名字完全一致的候选() {
        let cands = vec![
            Candidate {
                url: "u1".into(),
                title: "更好的F3 StationAPI (Better F3)".into(),
            },
            Candidate {
                url: "u2".into(),
                title: "BetterF3".into(),
            },
        ];
        let got = pick_candidate(&cands, &["BetterF3".to_string()], "BetterF3", "betterf3");
        let (url, _, rel) = got.expect("应当挑中");
        assert_eq!(url, "u2", "必须挑名字完全一致的那个，不能取第一个");
        assert_eq!(rel, text::NameMatch::Exact);
    }

    #[test]
    fn 名字全对不上时宁可不查() {
        let cands = vec![
            Candidate {
                url: "u1".into(),
                title: "Digital Botania".into(),
            },
            Candidate {
                url: "u2".into(),
                title: "IAP [Mekanism]".into(),
            },
        ];
        // 查询词用中文名，避免与候选里的英文单词意外重叠
        let got = pick_candidate(&cands, &["波塔尼亚".to_string()], "波塔尼亚", "botania_x");
        assert!(
            got.is_none(),
            "拿错条目的运行环境比拿不到更糟，这里必须放弃"
        );
    }

    #[test]
    fn 标题括号里的英文名参与比对() {
        let cands = vec![Candidate {
            url: "u1".into(),
            title: "机械动力 (Create)".into(),
        }];
        let (url, _, rel) = pick_candidate(&cands, &["机械动力".to_string()], "机械动力", "create")
            .expect("应当挑中");
        assert_eq!(url, "u1");
        assert!(rel >= text::NameMatch::Fuzzy);
    }

    /// ⚠ 真实数据回归：站点把真条目排在第 11 位，衍生模组占满前 10 条。
    ///
    /// 2026-11-05 实测存档页（搜 `starlight` 共 13 条）：
    /// 第 1 条起是「Starlight with Create Fix」「Starlight Legacy」
    /// 「Eternal Starlight Vanilla Ores」……真条目「星光 (Starlight)」在第 11。
    /// 当时 `MAX_CANDIDATES = 6`，于是判定「候选里没有名字对得上的」。
    #[test]
    fn 真条目排在第_11_位时仍然能找到() {
        let titles = [
            "Starlight with Create Fix",
            "Starlight Legacy",
            "Eternal Starlight Vanilla Ores",
            "Eternal Starlight's Delight",
            "星光与AE2修复 (GuideME Starlight Patch)",
            "Nature's Starlight",
            "永恒星光 (Eternal Starlight)",
            "Eternal Starlight Forge",
            "星光道具 (Starlight Magic Props)",
            "Starlight x Create",
            "星光 (Starlight)", // ← 真条目
            "Moonrise",
            "航空学：重力可视化 (Aeronautics:Gravity Visualization)",
        ];
        let cands: Vec<Candidate> = titles
            .iter()
            .enumerate()
            .map(|(i, t)| Candidate {
                url: format!("u{i}"),
                title: (*t).to_string(),
            })
            .collect();

        assert!(
            MAX_CANDIDATES >= titles.len(),
            "候选上限必须能看到整页，否则真条目会被截断"
        );

        let (url, _, rel) =
            pick_candidate(&cands, &["Starlight".to_string()], "Starlight", "starlight")
                .expect("必须命中第 11 条的真条目");
        assert_eq!(url, "u10", "必须落在索引 10（第 11 条）");
        assert_eq!(rel, text::NameMatch::Exact);
    }

    /// ⚠ 真实数据回归：`Embeddium` 的真条目排第 9，但第 1 条会被判成 Fuzzy。
    ///
    /// 「铷 · 扩展 (Embeddium (Rubidium) Extra)」是**另一个模组**（纯客户端的
    /// 光影扩展），与 `Embeddium` 本体不是同一个。旧实现把括号截成
    /// `Embeddium (Rubidium` 这种半截串，再被 `strip_brackets` 退化成
    /// `Embeddium`，于是第 1 条以 Fuzzy 抢在第 9 条 Exact 前面——
    /// **判错对象比查不到危险得多**。
    #[test]
    fn 嵌套括号不会把衍生模组当成同名() {
        let cands = vec![
            Candidate {
                url: "derived".into(),
                title: "铷 · 扩展 (Embeddium (Rubidium) Extra)".into(),
            },
            Candidate {
                url: "real".into(),
                title: "Embeddium".into(),
            },
        ];
        let (url, _, rel) =
            pick_candidate(&cands, &["Embeddium".to_string()], "Embeddium", "embeddium")
                .expect("应当命中");
        assert_eq!(
            url, "real",
            "必须选中本体，不能选中括号里带 Embeddium 的衍生模组"
        );
        assert_eq!(rel, text::NameMatch::Exact);
    }

    /// 括号必须成对配平：嵌套标题不能切出半截字符串。
    #[test]
    fn 嵌套括号只取最外层内容() {
        let v = title_variants("铷 · 扩展 (Embeddium (Rubidium) Extra)");
        assert!(
            v.iter()
                .all(|s| s.matches('(').count() == s.matches(')').count()),
            "不能出现括号不配平的半截串，实际：{v:?}"
        );
        assert!(
            v.iter().any(|s| s == "Embeddium (Rubidium) Extra"),
            "应当取到完整的外层内容，实际：{v:?}"
        );
    }

    /// 同分候选里，整个标题就叫这个名字的，强于「括号里的别名正好叫这个名字」。
    #[test]
    fn 原标题命中优先于括号别名() {
        let cands = vec![
            Candidate {
                url: "alias".into(),
                title: "更好的F3 StationAPI (Better F3)".into(),
            },
            Candidate {
                url: "exact".into(),
                title: "BetterF3".into(),
            },
        ];
        let (url, _, _) = pick_candidate(&cands, &["BetterF3".to_string()], "BetterF3", "betterf3")
            .expect("应当命中");
        assert_eq!(url, "exact");
    }

    #[test]
    fn 名字一致且字段明确才升到平台明确档() {
        let html = "<li>运行环境: 客户端需装, 服务端无效</li>";
        let e = extract_environment_evidence(
            html,
            "https://example/x",
            "BetterF3",
            text::NameMatch::Exact,
        );
        assert_eq!(e.supports, Some(SideRequirement::DisplayOnly));
        assert_eq!(e.confidence, Confidence::Verified);
        assert!(e.reference.is_some());

        // 名字只是相近 → 只作提示
        let e = extract_environment_evidence(
            html,
            "https://example/x",
            "BetterF3 附属",
            text::NameMatch::Fuzzy,
        );
        assert_eq!(e.confidence, Confidence::Hint);
    }

    #[test]
    fn 可选只在身份精确时投票并保留原文() {
        let html = "<li>运行环境: 客户端需装, 服务端可选</li>";
        let e = extract_environment_evidence(html, "u", "AppleSkin", text::NameMatch::Exact);
        assert_eq!(e.supports, Some(SideRequirement::ServerOptional));
        assert_eq!(e.confidence, Confidence::Verified);
        assert!(e.rationale.contains("服务端可选"));
        let near = extract_environment_evidence(html, "u", "苹果皮附属", text::NameMatch::Fuzzy);
        assert_eq!(near.supports, None);
        assert_eq!(near.confidence, Confidence::Hint);
    }

    #[test]
    fn 页面没有运行环境时证据无结论() {
        let e = extract_environment_evidence(
            "<div>只有一点介绍</div>",
            "u",
            "x",
            text::NameMatch::Exact,
        );
        assert!(e.supports.is_none());
    }

    #[test]
    fn 生成的搜索词不能冒充身份() {
        let candidates = vec![Candidate {
            url: "u".into(),
            title: "Create".into(),
        }];
        let ranked = rank_candidates(&candidates, &["Create".into()], "其他模组", "unrelated");
        assert_eq!(ranked.len(), 0, "生成的搜索词不该被当成身份命中");
    }

    const 随意传送搜索结果: &str = r#"<div class="search-result-list">
        <div class="result-item"><div class="head">
            <a target="_blank" href="https://www.mcmod.cn/class/18987.html">随意传送 (Freely/<em>Randomly</em><em>TP</em>)</a>
        </div><div class="foot"><a href="https://www.mcmod.cn/class/18987.html">www.mcmod.cn/class/18987.html</a></div></div>
        <div class="result-item"><a href="/class/21504.html">Random<em>TP</em></a></div>
        <div class="result-item"><a href="/class/11350.html">FastR<em>TP</em></a></div>
    </div>"#;

    const 随意传送身份: SearchIdentity<'_> = SearchIdentity {
        display_name: "Randomly TP",
        mod_id: "randomly_tp",
        descriptor_read: true,
        file_name: "randomly_tp-1.0.jar",
    };
    const 随意传送详情: &str = r#"<div class="class-title"><div class="class-status status-3">停更</div><h3>随意传送</h3><h4>Freely/Randomly TP</h4></div>
        <div class="class-text-top"><li class="col-lg-4">运行环境: 客户端可选, 服务端需装</li>
        <ul class="common-link-icon-frame common-link-icon-frame-style-3"><li><a data-original-title="CurseForge" target="_blank" href="//link.mcmod.cn/target/aHR0cHM6Ly93d3cuY3Vyc2Vmb3JnZS5jb20vbWluZWNyYWZ0L21jLW1vZHMvcmFuZG9tbHktdHA="><svg></svg></a><span class="name">CurseForge</span></li></ul></div>"#;

    #[test]
    fn 随意传送的搜索标题和详情共同确认别名() {
        let candidates = find_class_candidates(随意传送搜索结果, MAX_CANDIDATES);
        assert_eq!(candidates.len(), 3);
        assert_eq!(candidates[0].title, "随意传送 (Freely/RandomlyTP)");

        let (candidate, verification) = select_candidate(&candidates, 随意传送身份)
            .unwrap()
            .expect("完整别名应唯一进入详情核验");
        assert_eq!(verification, CandidateVerification::LinkedAlias);
        assert_eq!(candidate.url, "https://www.mcmod.cn/class/18987.html");
        let evidence =
            candidate_environment_evidence(随意传送详情, candidate, verification, 随意传送身份);
        assert_eq!(evidence.supports, Some(SideRequirement::BothSides));
        assert_eq!(evidence.confidence, Confidence::Verified);
    }

    #[tokio::test]
    async fn 随意传送离线探测用真实页面结构和描述符身份() {
        let profile: ModProfile = serde_json::from_value(serde_json::json!({
            "id": "测试档案", "file_name": "[随意传送] randomly_tp-1.20.1-forge-1.0.jar",
            "file_path": "夹具.jar", "file_size": 1, "loader": "forge",
            "mod_id": 随意传送身份.mod_id, "display_name": 随意传送身份.display_name,
            "descriptor_read": true, "metadata_origin": "META-INF/mods.toml",
            "description": "", "version": "1.0", "entrypoints": [], "dependency_sides": [],
            "readable": true, "verdict": {"requirement": "unresolved", "supporting": [],
                "dissenting": [], "inconclusive": []}
        }))
        .unwrap();
        let limiter = triage_net::SiteLimiter::new(triage_net::ThrottleConfig::api());
        limiter.defer(SITE, std::time::Duration::from_mins(10));
        let client = HttpClient::new(limiter, triage_net::Cache::with_default_ttl()).unwrap();
        for query in text::query_candidates(
            &profile.display_name,
            &profile.mod_id,
            &profile.file_name,
            &[],
        )
        .iter()
        .take(QUERY_ATTEMPTS)
        {
            let search_url = format!("{SEARCH_BASE}?key={}&filter=1&mold=0", percent_query(query));
            client
                .cache()
                .put(
                    triage_net::CacheKey::with_version(
                        "https-vetted-v1:mcmod-search",
                        search_url,
                        &profile.version,
                    ),
                    if query == "Randomly TP" {
                        随意传送搜索结果
                    } else {
                        "没有找到与查询词有关的内容"
                    }
                    .into(),
                )
                .await;
        }
        let url = "https://www.mcmod.cn/class/18987.html";
        client
            .cache()
            .put(
                triage_net::CacheKey::with_version(
                    "https-vetted-v1:mcmod-page",
                    url,
                    &profile.version,
                ),
                随意传送详情.into(),
            )
            .await;
        let evidence = McModSource.probe(&profile, &client).await;
        let [evidence] = evidence.as_slice() else {
            panic!("应当只返回一条证据：{evidence:?}");
        };
        assert_eq!(evidence.reference.as_deref(), Some(url));
        assert_eq!(evidence.supports, Some(SideRequirement::BothSides));
        assert_eq!(evidence.confidence, Confidence::Verified);
    }

    #[test]
    fn 随意传送别名与另一精确候选并存时不选详情页() {
        let mut candidates = find_class_candidates(随意传送搜索结果, MAX_CANDIDATES);
        for title in ["Randomly TP", "另一项目 (A Name/Randomly TP)"] {
            candidates.push(Candidate {
                url: "https://www.mcmod.cn/class/1.html".into(),
                title: title.into(),
            });
            if title == "Randomly TP" {
                assert_eq!(
                    select_candidate(&candidates, 随意传送身份),
                    Ok(Some((
                        candidates.last().unwrap(),
                        CandidateVerification::Exact
                    )))
                );
            } else {
                assert_eq!(select_candidate(&candidates, 随意传送身份), Err(2));
            }
            candidates.pop();
        }
    }

    #[test]
    fn 组合别名缺失正式名称或精确项目标识不投票() {
        let candidates = find_class_candidates(随意传送搜索结果, MAX_CANDIDATES);
        let (candidate, verification) = select_candidate(&candidates, 随意传送身份)
            .unwrap()
            .expect("需要先进入详情核验");
        for html in [
            随意传送详情.replace("Freely/Randomly TP", "Freely/Randomly TP Extra"),
            随意传送详情.replace("class-title", "unrelated-title"),
            随意传送详情.replace("common-link-icon-frame ", "unrelated-links "),
            随意传送详情.replace("data-original-title=\"CurseForge\"", "title=\"CurseForge\""),
            随意传送详情.replace("//link.mcmod.cn", "//other.example"),
            随意传送详情.replace("cmFuZG9tbHktdHA=", "cmFuZG9tLXRw"),
            随意传送详情.replace("cmFuZG9tbHktdHA=", "!"),
        ] {
            let evidence =
                candidate_environment_evidence(&html, candidate, verification, 随意传送身份);
            assert_eq!(evidence.supports, None, "{html}");
            assert_eq!(evidence.confidence, Confidence::Hint, "{html}");
        }
        let unrelated_id = SearchIdentity {
            mod_id: "randomtp",
            ..随意传送身份
        };
        assert_eq!(
            candidate_environment_evidence(随意传送详情, candidate, verification, unrelated_id)
                .supports,
            None
        );
    }

    #[test]
    fn 无本地真实描述符不尝试核验组合别名() {
        let candidates = find_class_candidates(随意传送搜索结果, MAX_CANDIDATES);
        let filename_only = SearchIdentity {
            descriptor_read: false,
            ..随意传送身份
        };
        assert_eq!(select_candidate(&candidates, filename_only), Ok(None));
    }

    #[test]
    fn 斜杠正文不被拆成精确别名() {
        for title in [
            "Freely/Randomly TP",
            "随意传送 (Freely/Randomly TP) 扩展",
            "随意传送 (Freely/(Randomly TP) Extra)",
            "随意传送 (Freely/Randomly TP Extra)",
            "随意传送 (Freely/Randomly TP/)",
        ] {
            let candidates = [Candidate {
                url: "https://www.mcmod.cn/class/1.html".into(),
                title: title.into(),
            }];
            assert_eq!(
                select_candidate(&candidates, 随意传送身份),
                Ok(None),
                "{title}"
            );
        }
    }

    #[test]
    fn 真实名称与别名的多个精确候选均视为歧义() {
        let candidates = vec![
            Candidate {
                url: "u1".into(),
                title: "BetterF3".into(),
            },
            Candidate {
                url: "u2".into(),
                title: "另一个模组 (BetterF3)".into(),
            },
            Candidate {
                url: "u3".into(),
                title: "另一个版本 (BetterF3)".into(),
            },
        ];
        let identity = SearchIdentity {
            display_name: "BetterF3",
            mod_id: "betterf3",
            descriptor_read: true,
            file_name: "样本.jar",
        };
        assert_eq!(select_candidate(&candidates, identity), Err(3));
        assert_eq!(
            select_candidate(&candidates[..1], identity),
            Ok(Some((&candidates[0], CandidateVerification::Exact)))
        );
    }

    #[test]
    fn 名称强证据压过泛标识和组合别名且不打破同档并列() {
        for (name, id, primary, weak) in [
            ("Advanced XRay", "xray", "高级透视 (AdvancedXRay)", "XRay"),
            (
                "FTB Chunks",
                "ftbchunks",
                "[FTBC] FTB 区块 (FTBChunks)",
                "Don't Claim our Structures ! (FTB Chunks/OPaC)",
            ),
        ] {
            let identity = SearchIdentity {
                display_name: name,
                mod_id: id,
                descriptor_read: true,
                file_name: "样本.jar",
            };
            let mut candidates = vec![
                Candidate {
                    url: "weak".into(),
                    title: weak.into(),
                },
                Candidate {
                    url: "main".into(),
                    title: primary.into(),
                },
            ];
            assert_eq!(
                select_candidate(&candidates, identity)
                    .unwrap()
                    .unwrap()
                    .0
                    .url,
                "main"
            );
            candidates.push(Candidate {
                url: "another".into(),
                title: primary.into(),
            });
            assert_eq!(select_candidate(&candidates, identity), Err(2));
        }
    }

    #[test]
    fn 缩写和项目改名须由详情及本地标识核实() {
        for (name, id, file, title, formal, links, side) in [
            (
                "FTB Essentials",
                "ftbessentials",
                "ftb-essentials-forge-2001.2.4.jar",
                "[FTBE] FTB Essentials",
                "FTB Essentials",
                "",
                SideRequirement::BothSides,
            ),
            (
                "RuOK Mod",
                "ruokmod",
                "RuOK-1.6.1_Forge-1.20.1.jar",
                "钌 (RuOK)",
                "RuOK",
                "https://curseforge.com/minecraft/mc-mods/ruok",
                SideRequirement::DisplayOnly,
            ),
            (
                "Sky Arena",
                "skyarena",
                "SkyArena-1.3.3.jar",
                "Demi's SkyArena",
                "Demi's Sky Arena",
                "https://www.curseforge.com/minecraft/mc-mods/sky-arena",
                SideRequirement::BothSides,
            ),
        ] {
            let identity = SearchIdentity {
                display_name: name,
                mod_id: id,
                descriptor_read: true,
                file_name: file,
            };
            let candidates = [Candidate {
                url: "u".into(),
                title: title.into(),
            }];
            let (candidate, rank) = select_candidate(&candidates, identity).unwrap().unwrap();
            let server = if side == SideRequirement::DisplayOnly {
                "无效"
            } else {
                "需装"
            };
            let page = format!(
                r#"<div class="class-title"><h3>{formal}</h3></div><div class="class-text-top"><li>运行环境: 客户端需装, 服务端{server}</li><ul class="common-link-icon-frame style"><li><a data-original-title="CurseForge" href="{links}">链接</a></li></ul></div>"#
            );
            let evidence = candidate_environment_evidence(&page, candidate, rank, identity);
            assert_eq!(evidence.supports, Some(side), "{name}: {evidence:?}");
            let unrelated = page.replace(formal, "另一个项目");
            assert!(
                candidate_environment_evidence(&unrelated, candidate, rank, identity)
                    .supports
                    .is_none()
            );
            if !links.is_empty() {
                let unrelated = page.replace(
                    links,
                    "https://www.curseforge.com/minecraft/mc-mods/unrelated",
                );
                assert!(
                    candidate_environment_evidence(&unrelated, candidate, rank, identity)
                        .supports
                        .is_none()
                );
            }
        }
    }

    #[test]
    fn 括号后缀不能当作独立名称() {
        let names = title_variants("Create (Forge) 扩展");
        assert!(!names.iter().any(|name| name == "Create" || name == "Forge"));
    }

    #[test]
    fn 模糊匹配的运行环境只作提示不参与裁决() {
        use triage_core::adjudicate::adjudicate;
        let evidence = extract_environment_evidence(
            "<li>运行环境: 客户端需装, 服务端无效</li>",
            "u",
            "相似名称",
            text::NameMatch::Fuzzy,
        );
        assert_eq!(evidence.confidence, Confidence::Hint);
        assert_eq!(
            adjudicate(vec![evidence]).requirement,
            SideRequirement::Unresolved
        );
    }
}
