//! 麦块（Minekuai）数据源。
//!
//! 这是目前最省事的一个来源：公开 REST 接口，直接返回结构化的
//! `server_side` / `client_side` 字段，不需要解析 HTML，也不需要
//! 人工过验证码。中文标题与描述都带，对国内模组识别率明显更好。
//!
//! 接口形态（实测确认）：
//! - 列表/搜索：`GET /panel/public/mc-mods?q={关键词}&limit={n}`
//! - 详情：`GET /panel/public/mc-mods/detail/{slug}`
//!
//! 返回的 `items` 数组里每项含 `slug` / `title` / `title_zh` /
//! `client_side` / `server_side`；其余字段不参与身份或侧别判定。
//!
//! 侧别取值与 Modrinth 一致：`required` / `optional` / `unsupported`。

use async_trait::async_trait;
use serde::Deserialize;
use triage_core::{Confidence, Evidence, EvidenceKind, ModProfile, SideRequirement, text};
use triage_net::{FetchOutcome, HttpClient};

use crate::{
    FetchFailure, ProbeEndpoint, RemoteSource, fetch_failure, inconclusive, inconclusive_kind,
};

const BASE: &str = "https://api.minekuai.cn";
const SEARCH_PATH: &str = "/panel/public/mc-mods";
const SITE: &str = "minekuai";

/// 最多按顺序试几个查询词。
///
/// ⚠ 只试第一个是错的：显示名常带后缀（`Cloth Config v4 API`），
/// 站点上可能只有 `Cloth Config` 或 `cloth_config` 能命中。
/// 这里的 6 次与其它来源各自独立（Modrinth 3–4 次、MC百科另有一套），
/// 不存在跨来源的「统一上限」；不再往上加是因为收益递减，
/// 而每个词都是一次真实请求。
const QUERY_ATTEMPTS: usize = 6;

pub struct MinekuaiSource;

impl MinekuaiSource {
    pub const PROBE_ENDPOINTS: &'static [ProbeEndpoint] = &[ProbeEndpoint {
        site: SITE,
        base: BASE,
        path: SEARCH_PATH,
        query: "?q=jei&limit=1",
        label: "",
    }];
}

/// 列表接口的响应。
#[derive(Debug, Deserialize)]
struct ListResponse {
    items: Vec<Item>,
}

#[derive(Debug, Deserialize)]
struct Item {
    #[serde(default)]
    slug: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    title_zh: String,
    /// 客户端需求程度
    #[serde(default)]
    client_side: SideTag,
    /// 服务端需求程度
    #[serde(default)]
    server_side: SideTag,
}

/// 侧别取值。与 Modrinth 同义，未知值统一落到 `Unknown`，
/// 这样接口将来新增枚举值也不会让解析失败。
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

#[async_trait]
impl RemoteSource for MinekuaiSource {
    fn id(&self) -> &'static str {
        "minekuai"
    }

    fn label(&self) -> &'static str {
        "麦块"
    }

    async fn probe(&self, profile: &ModProfile, http: &HttpClient) -> Vec<Evidence> {
        let queries = text::query_candidates(
            &profile.display_name,
            &profile.mod_id,
            &profile.file_name,
            &[],
        );

        if queries.is_empty() {
            return vec![inconclusive("minekuai", "麦块", "没有可用的查询词")];
        }

        // ⚠ 只试第一个是错的。第一个候选往往是显示名的「可搜索形态」
        // （`Cloth Config`），而站点收录的条目可能只对 `cloth_config`
        // 这种 ID 形态有反应。试几个词的成本远低于「明明收录却报没有」。
        let mut tried: Vec<&str> = Vec::new();

        for query in queries.iter().take(QUERY_ATTEMPTS) {
            tried.push(query);
            let url = format!("{BASE}{SEARCH_PATH}?q={}&limit=5", percent_query(query));

            let list = match http
                .get_json_versioned::<ListResponse>(SITE, "minekuai", &url, &profile.version)
                .await
            {
                Ok(FetchOutcome::Ok(l)) => l,
                // 明确未收录才换词；不可解析的缓存不代表搜索成功。
                Ok(FetchOutcome::NotFound) => continue,
                Ok(FetchOutcome::FromCache(_)) => {
                    return vec![inconclusive_kind(
                        SITE,
                        "麦块",
                        EvidenceKind::NetworkError,
                        "查询缓存不是有效的麦块列表响应",
                    )];
                }
                other => {
                    let Some(failure) = fetch_failure(&other) else {
                        continue;
                    };
                    let reason = match &failure {
                        // 站点明确说没有这条记录：换下一个查询词
                        FetchFailure::NotFound => continue,
                        FetchFailure::RateLimited { reason } => reason.clone(),
                        FetchFailure::Failed { reason } => format!("查询失败：{reason}"),
                        FetchFailure::Error { message } => format!("请求异常：{message}"),
                    };
                    return vec![inconclusive_kind(
                        "minekuai",
                        "麦块",
                        failure.kind(),
                        reason,
                    )];
                }
            };

            // 从候选里挑名称最贴合的一条
            if let Some(best) = pick_best(&list.items, query)
                && item_matches_identity(best, &profile.display_name, &profile.mod_id)
            {
                return vec![from_item(best, &url, query)];
            }
        }

        // 站点每次都答了话，只是没有一条对得上
        vec![inconclusive_kind(
            "minekuai",
            "麦块",
            EvidenceKind::NotFound,
            format!("试过「{}」，都没有名字匹配的条目", tried.join("」「")),
        )]
    }
}

/// 对中英文标题及项目标识做精确匹配；多个不同项目同时命中则不选择。
fn pick_best<'a>(items: &'a [Item], query: &str) -> Option<&'a Item> {
    let mut matching = items.iter().filter(|item| identity_matches(item, query));
    let first = matching.next()?;
    if first.slug.is_empty() || matching.any(|item| item.slug != first.slug) {
        None
    } else {
        Some(first)
    }
}

fn identity_matches(item: &Item, query: &str) -> bool {
    [&item.title, &item.title_zh, &item.slug]
        .iter()
        .any(|name| text::name_relation(query, name) == text::NameMatch::Exact)
}

fn item_matches_identity(item: &Item, display_name: &str, mod_id: &str) -> bool {
    [display_name, mod_id]
        .iter()
        .any(|identity| text::is_searchable(identity) && identity_matches(item, identity))
}

/// 把一条条目翻译成证据。
fn from_item(item: &Item, url: &str, matched_query: &str) -> Evidence {
    if !identity_matches(item, matched_query) || item.slug.is_empty() {
        return inconclusive("minekuai", "麦块", "项目身份无法确认")
            .with_reference(url.to_string());
    }
    let requirement = match item.server_side {
        SideTag::Required => Some(SideRequirement::BothSides),
        SideTag::Optional => Some(SideRequirement::ServerOptional),
        SideTag::Unsupported if item.client_side != SideTag::Unsupported => {
            Some(SideRequirement::DisplayOnly)
        }
        _ => None,
    };

    let name = display_name(item);
    let rationale = match requirement {
        Some(SideRequirement::BothSides | SideRequirement::ServerOptional) => {
            format!("麦块标记服务端为{}（{name}）", side_label(item.server_side))
        }
        Some(SideRequirement::DisplayOnly) => {
            format!("麦块标记服务端{}（{name}）", side_label(item.server_side))
        }
        _ => format!("麦块未给出明确的服务端需求（{name}）"),
    };

    let confidence = if requirement.is_some() {
        Confidence::Curated
    } else {
        Confidence::Hint
    };
    Evidence::new(
        "minekuai",
        "麦块",
        requirement,
        confidence,
        format!("{rationale}；这是项目级声明，未核实当前文件版本"),
    )
    .with_reference(url.to_string())
}

/// 优先用中文标题展示，没有就退回英文。
fn display_name(item: &Item) -> String {
    if !item.title_zh.trim().is_empty() {
        item.title_zh.clone()
    } else if !item.title.trim().is_empty() {
        item.title.clone()
    } else {
        item.slug.clone()
    }
}

fn side_label(tag: SideTag) -> &'static str {
    match tag {
        SideTag::Required => "必需",
        SideTag::Optional => "可选",
        SideTag::Unsupported => "不支持",
        SideTag::Unknown => "未标注",
    }
}

use crate::url_encoding::percent_query;

#[cfg(test)]
mod tests {
    use super::*;

    fn item(slug: &str, title: &str, title_zh: &str, server: SideTag, client: SideTag) -> Item {
        Item {
            slug: slug.into(),
            title: title.into(),
            title_zh: title_zh.into(),
            client_side: client,
            server_side: server,
        }
    }

    #[test]
    fn 解析列表响应() {
        let raw = r#"{"items":[{"project_id":"x","slug":"jei","title":"Just Enough Items (JEI)",
            "title_zh":"应有尽有","client_side":"optional","server_side":"optional",
            "loaders":["fabric"],"game_versions":["1.20.1"]}]}"#;
        let resp: ListResponse = serde_json::from_str(raw).unwrap();
        assert_eq!(resp.items.len(), 1);
        assert_eq!(resp.items[0].server_side, SideTag::Optional);
        assert_eq!(resp.items[0].title_zh, "应有尽有");
    }

    #[test]
    fn 明确空列表有效而缺失或错误的列表不是未收录() {
        assert!(
            serde_json::from_str::<ListResponse>(r#"{"items":[]}"#)
                .unwrap()
                .items
                .is_empty()
        );
        for raw in ["{}", r#"{"items":null}"#, r#"{"items":{}}"#] {
            assert!(serde_json::from_str::<ListResponse>(raw).is_err());
        }
    }

    #[test]
    fn 未使用的附加字段变动不影响身份与侧别判定() {
        let raw = r#"{"items":[{"slug":"create","title":"Create","title_zh":"机械动力",
            "client_side":"optional","server_side":"required","description_zh":null,
            "description_en":[],"loaders":{"fabric":true},"game_versions":"1.20.1"}]}"#;
        let response: ListResponse = serde_json::from_str(raw).unwrap();
        let item = pick_best(&response.items, "机械动力").unwrap();
        let result = from_item(item, "u", "机械动力");
        assert_eq!(result.supports, Some(SideRequirement::BothSides));
        assert_eq!(result.confidence, Confidence::Curated);
        assert!(serde_json::from_str::<ListResponse>(r#"{"items":[{"slug":0}]}"#).is_err());
        assert!(serde_json::from_str::<ListResponse>(r#"{"items":[{"server_side":0}]}"#).is_err());
    }

    #[test]
    fn 未知枚举值不导致解析失败() {
        let raw =
            r#"{"items":[{"slug":"x","server_side":"some_new_value","client_side":"required"}]}"#;
        let resp: ListResponse = serde_json::from_str(raw).unwrap();
        assert_eq!(resp.items[0].server_side, SideTag::Unknown);
    }

    #[test]
    fn 服务端必需判为两端都要() {
        let it = item(
            "create",
            "Create",
            "机械动力",
            SideTag::Required,
            SideTag::Optional,
        );
        let e = from_item(&it, "u", "create");
        assert_eq!(e.supports, Some(SideRequirement::BothSides));
    }

    #[test]
    fn 中文名匹配也仅为项目级较可信证据() {
        let it = item(
            "create",
            "Create",
            "机械动力",
            SideTag::Required,
            SideTag::Optional,
        );
        let e = from_item(&it, "u", "机械动力");
        assert_eq!(e.supports, Some(SideRequirement::BothSides));
        assert_eq!(e.confidence, Confidence::Curated);
    }

    #[test]
    fn 服务端不支持判为仅客户端() {
        let it = item("jei", "JEI", "", SideTag::Unsupported, SideTag::Required);
        let e = from_item(&it, "u", "jei");
        assert_eq!(e.supports, Some(SideRequirement::DisplayOnly));
    }

    #[test]
    fn 服务端可选不等于必需() {
        let it = item("x", "X", "", SideTag::Optional, SideTag::Required);
        let e = from_item(&it, "u", "x");
        assert_eq!(e.supports, Some(SideRequirement::ServerOptional));
    }

    #[test]
    fn 独立可选有明确结论且身份不符不投票() {
        let it = item("jei", "JEI", "", SideTag::Optional, SideTag::Optional);
        let e = from_item(&it, "u", "jei");
        assert_eq!(e.supports, Some(SideRequirement::ServerOptional));
        assert_eq!(e.confidence, Confidence::Curated);
        assert!(from_item(&it, "u", "其他模组").supports.is_none());
    }

    #[test]
    fn 优先展示中文标题() {
        let it = item(
            "create",
            "Create",
            "机械动力",
            SideTag::Required,
            SideTag::Required,
        );
        assert_eq!(display_name(&it), "机械动力");
    }

    #[test]
    fn 无中文标题时退回英文() {
        let it = item("jei", "JEI", "", SideTag::Required, SideTag::Required);
        assert_eq!(display_name(&it), "JEI");
    }

    #[test]
    fn 挑选最匹配的候选() {
        let items = vec![
            item(
                "cobblemon-create-industries",
                "Cobblemon: Create Industries",
                "",
                SideTag::Required,
                SideTag::Required,
            ),
            item(
                "create",
                "Create",
                "机械动力",
                SideTag::Required,
                SideTag::Optional,
            ),
        ];
        let best = pick_best(&items, "Create").unwrap();
        assert_eq!(best.slug, "create", "应挑精确匹配的那条而不是衍生模组");
    }

    #[test]
    fn 中文查询词也能命中() {
        let items = vec![item(
            "create",
            "Create",
            "机械动力",
            SideTag::Required,
            SideTag::Optional,
        )];
        assert!(pick_best(&items, "机械动力").is_some());
    }

    #[test]
    fn 完全不匹配时不选() {
        let items = vec![item(
            "create",
            "Create",
            "机械动力",
            SideTag::Required,
            SideTag::Required,
        )];
        assert!(pick_best(&items, "完全不同某的名字").is_none());
    }

    #[test]
    fn 近似名称或不同项目同名不得直接采用() {
        let fuzzy = vec![item(
            "create-api",
            "Create API",
            "",
            SideTag::Required,
            SideTag::Required,
        )];
        assert!(pick_best(&fuzzy, "Create").is_none());
        let same_name = vec![
            item("one", "Create", "", SideTag::Required, SideTag::Required),
            item("two", "Create", "", SideTag::Unsupported, SideTag::Required),
        ];
        assert!(pick_best(&same_name, "Create").is_none());
        assert!(from_item(&fuzzy[0], "u", "Create").supports.is_none());
    }

    #[test]
    fn 简化查询词不能代替模组真实身份() {
        let it = item(
            "create",
            "Create",
            "机械动力",
            SideTag::Required,
            SideTag::Required,
        );
        assert!(identity_matches(&it, "Create"));
        assert!(!item_matches_identity(&it, "Create API", "create_api"));
        assert!(item_matches_identity(&it, "机械动力", "create"));
    }

    #[test]
    fn 两侧均不支持时不给结论() {
        let it = item("x", "X", "", SideTag::Unsupported, SideTag::Unsupported);
        assert!(from_item(&it, "u", "x").supports.is_none());
    }

    #[test]
    fn url_编码中文() {
        let encoded = percent_query("机械动力");
        assert!(!encoded.contains('机'));
        assert!(encoded.starts_with('%'));
    }
}
