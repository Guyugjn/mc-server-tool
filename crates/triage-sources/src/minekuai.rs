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
//! `client_side` / `server_side` / `loaders` / `game_versions`。
//!
//! 侧别取值与 Modrinth 一致：`required` / `optional` / `unsupported`。

use async_trait::async_trait;
use serde::Deserialize;
use triage_core::{Confidence, Evidence, EvidenceKind, ModProfile, SideRequirement, text};
use triage_net::{FetchOutcome, HttpClient};

use crate::{RemoteSource, inconclusive, inconclusive_kind};

const BASE: &str = "https://api.minekuai.cn";
const SITE: &str = "minekuai";

/// 最多按顺序试几个查询词。
///
/// ⚠ 只试第一个是错的：显示名常带后缀（`Cloth Config v4 API`），
/// 站点上可能只有 `Cloth Config` 或 `cloth_config` 能命中。
/// 上限 3 与 MC百科、Modrinth 一致——再多收益递减，
/// 而每个词都是一次真实请求。
const QUERY_ATTEMPTS: usize = 3;

pub struct MinekuaiSource;

/// 列表接口的响应。
#[derive(Debug, Deserialize)]
struct ListResponse {
    #[serde(default)]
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
    /// 简介（中文）。接口会返回，但当前判定链用不到——见下方
    /// `# [allow(dead_code)]` 段落的说明。这里保留反序列化，
    /// 是为了将来要在证据里附简介时不必再改结构体。
    #[serde(default)]
    #[allow(dead_code)]
    description_zh: String,
    /// 简介（英文），同上
    #[serde(default)]
    #[allow(dead_code)]
    description_en: String,
    /// 客户端需求程度
    #[serde(default)]
    client_side: SideTag,
    /// 服务端需求程度
    #[serde(default)]
    server_side: SideTag,
    /// 支持的加载器列表。当前不参与判定（判定只看 client_side / server_side），
    /// 但接口有返回，保留字段便于排查「为什么这个模组没被识别」。
    #[serde(default)]
    #[allow(dead_code)]
    loaders: Vec<String>,
    /// 支持的游戏版本列表，同上
    #[serde(default)]
    #[allow(dead_code)]
    game_versions: Vec<String>,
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
            let url = format!("{BASE}/panel/public/mc-mods?q={}&limit=5", urlencode(query));

            let list = match http
                .get_json_versioned::<ListResponse>(SITE, "minekuai", &url, &profile.version)
                .await
            {
                Ok(FetchOutcome::Ok(l)) => l,
                // 缓存条目不是完整响应（`get_json` 的缓存分支本不该走到这里，
                // 但保持穷尽），接口返回空也一样——两种都只意味着「这个词没结果」，
                // 换下一个查询词再试。
                Ok(FetchOutcome::FromCache(_) | FetchOutcome::NotFound) => continue,
                Ok(FetchOutcome::RateLimited { .. }) => {
                    return vec![inconclusive_kind(
                        "minekuai",
                        "麦块",
                        EvidenceKind::RateLimited,
                        "请求过于频繁，本轮跳过",
                    )];
                }
                Ok(FetchOutcome::Failed(msg)) => {
                    return vec![inconclusive_kind(
                        "minekuai",
                        "麦块",
                        EvidenceKind::NetworkError,
                        format!("查询失败：{msg}"),
                    )];
                }
                Err(e) => {
                    return vec![inconclusive_kind(
                        "minekuai",
                        "麦块",
                        EvidenceKind::NetworkError,
                        format!("请求异常：{e}"),
                    )];
                }
            };

            // 从候选里挑名称最贴合的一条
            if let Some(best) = pick_best(&list.items, query) {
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

/// 在候选里挑一条最匹配的。
///
/// 用双向匹配度而不是单向覆盖率：`sodium` 对 `Sodium Extra` 的单向
/// 覆盖率是满分，但它们是两个模组。双向度量会把候选里的冗余词计入惩罚。
///
/// 同时比对英文标题与中文标题：国内模组的英文名常是空的，
/// 只看 `title` 会漏掉大量结果。
fn pick_best<'a>(items: &'a [Item], query: &str) -> Option<&'a Item> {
    items
        .iter()
        .filter_map(|item| {
            // 三个候选名各算一次，取最强的那个
            let names = [
                item.title.as_str(),
                item.title_zh.as_str(),
                item.slug.as_str(),
            ];
            let best = names
                .iter()
                .filter(|n| !n.is_empty())
                .map(|n| text::match_score(query, n))
                .fold(0.0f64, f64::max);

            // 低于这个线的不算命中，避免把「Create」匹配到
            // 「Cobblemon: Create Industries」这种衍生模组上。
            // 阈值与 triage_core::text::name_relation 保持一致，
            // 否则「选中了候选」和「置信度判定」会用两套标准。
            if best >= 0.9 {
                Some((best, item))
            } else {
                None
            }
        })
        .max_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal))
        .map(|(_, item)| item)
}

/// 把一条条目翻译成证据。
fn from_item(item: &Item, url: &str, matched_query: &str) -> Evidence {
    let requirement = match (item.server_side, item.client_side) {
        // 服务端必需 → 两端都要。
        // 与下一条合并成 or-模式：这两条的理由不同（一个是 server_side=required，
        // 一个是 server_side=optional 但 client_side=required），但结论一致——
        // 都是保守取向：宁可多装，不可漏装。
        (SideTag::Required, _) | (SideTag::Optional, SideTag::Required) => {
            Some(SideRequirement::BothSides)
        }
        // 服务端明确不支持：仅客户端
        (SideTag::Unsupported, _) => Some(SideRequirement::DisplayOnly),
        // 其余不构成判断
        _ => None,
    };

    let name = display_name(item);
    let rationale = match requirement {
        Some(SideRequirement::BothSides) => {
            format!("麦块标记服务端为{}（{name}）", side_label(item.server_side))
        }
        Some(SideRequirement::DisplayOnly) => {
            format!("麦块标记服务端{}（{name}）", side_label(item.server_side))
        }
        _ => format!("麦块未给出明确的服务端需求（{name}）"),
    };

    let confidence = if requirement.is_some() && item.server_side != SideTag::Unknown {
        Confidence::Certain
    } else if requirement.is_some() {
        Confidence::Probable
    } else {
        Confidence::Hint
    };

    let mut e = Evidence::new("minekuai", "麦块", requirement, confidence, rationale)
        .with_reference(url.to_string());

    // 名字不完全一致时降一档：说明可能是同系列但不是同一个模组。
    // 比对用展示名（中文优先），因为国内模组英文名常为空。
    if requirement.is_some() && text::name_relation(matched_query, &name) == text::NameMatch::None {
        e.confidence = Confidence::Probable;
    }

    e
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

fn urlencode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char);
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(slug: &str, title: &str, title_zh: &str, server: SideTag, client: SideTag) -> Item {
        Item {
            slug: slug.into(),
            title: title.into(),
            title_zh: title_zh.into(),
            description_zh: String::new(),
            description_en: String::new(),
            client_side: client,
            server_side: server,
            loaders: vec![],
            game_versions: vec![],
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
        // 用英文名查询时，中文展示名对不上，会降一档——这是预期行为
        let e = from_item(&it, "u", "create");
        assert_eq!(e.supports, Some(SideRequirement::BothSides));
    }

    #[test]
    fn 中文名匹配时保持确定() {
        let it = item(
            "create",
            "Create",
            "机械动力",
            SideTag::Required,
            SideTag::Optional,
        );
        let e = from_item(&it, "u", "机械动力");
        assert_eq!(e.supports, Some(SideRequirement::BothSides));
        assert_eq!(e.confidence, Confidence::Certain);
    }

    #[test]
    fn 服务端不支持判为仅客户端() {
        let it = item("jei", "JEI", "", SideTag::Unsupported, SideTag::Required);
        let e = from_item(&it, "u", "jei");
        assert_eq!(e.supports, Some(SideRequirement::DisplayOnly));
    }

    #[test]
    fn 服务端可选且客户端必需时保守处理() {
        let it = item("x", "X", "", SideTag::Optional, SideTag::Required);
        let e = from_item(&it, "u", "x");
        assert_eq!(e.supports, Some(SideRequirement::BothSides));
    }

    #[test]
    fn 两边都可选时不给结论() {
        let it = item("jei", "JEI", "", SideTag::Optional, SideTag::Optional);
        let e = from_item(&it, "u", "jei");
        assert!(e.supports.is_none());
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
    fn url_编码中文() {
        let encoded = urlencode("机械动力");
        assert!(!encoded.contains('机'));
        assert!(encoded.starts_with('%'));
    }
}
