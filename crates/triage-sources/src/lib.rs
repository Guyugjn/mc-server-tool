//! 远程数据源。
//!
//! 每个来源实现 [`RemoteSource`]，只负责「根据模组信息，产出若干条证据」。
//! 它不决定最终结论——那是 [`triage_core::adjudicate`] 的事。
//!
//! 这个边界是刻意的。如果让数据源直接给出结论，就会出现「先查到的弱证据
//! 挡住后面更强的证据」的问题，而且没法在界面上解释为什么是这个结果。

pub mod curseforge;
mod file_identity;
pub mod mcmod;
pub mod minekuai;
pub mod modrinth;
mod probe_context;
pub mod stream_hash;
mod url_encoding;
pub use probe_context::ProbeContext;

use std::time::Instant;

use async_trait::async_trait;
use triage_core::{Evidence, EvidenceKind, ModProfile};
use triage_net::{FetchOutcome, HttpClient, client::FetchError};

pub use curseforge::CurseForgeSource;
pub use mcmod::McModSource;
pub use minekuai::MinekuaiSource;
pub use modrinth::ModrinthSource;

/// 来源声明的探活请求，连接许可仍由传输层校验。
pub struct ProbeEndpoint {
    site: &'static str,
    base: &'static str,
    path: &'static str,
    query: &'static str,
    pub label: &'static str,
}

impl ProbeEndpoint {
    pub fn site(&self) -> &'static str {
        self.site
    }

    pub fn url(&self) -> String {
        format!("{}{}{}", self.base, self.path, self.query)
    }
}

const SOURCE_PROBES: &[&[ProbeEndpoint]] = &[
    MinekuaiSource::PROBE_ENDPOINTS,
    ModrinthSource::PROBE_ENDPOINTS,
    McModSource::PROBE_ENDPOINTS,
    CurseForgeSource::PROBE_ENDPOINTS,
];

/// 获取来源按尝试顺序声明的端点；未登记的来源无可用端点。
pub fn probe_endpoints(site: &str) -> &'static [ProbeEndpoint] {
    SOURCE_PROBES
        .iter()
        .copied()
        .find(|endpoints| {
            endpoints
                .first()
                .is_some_and(|endpoint| endpoint.site() == site)
        })
        .unwrap_or_default()
}

/// 一个远程来源。
#[async_trait]
pub trait RemoteSource: Send + Sync {
    /// 稳定标识，用于配置、缓存键与证据来源字段
    fn id(&self) -> &'static str;

    /// 界面上显示的名字
    fn label(&self) -> &'static str;

    /// 查询一个模组，返回它掌握的证据。
    ///
    /// 返回空 `Vec` 表示「查过了，没查到」——这是正常结果，不是错误。
    /// 真正的错误也应当转成一条无结论的证据，而不是向上抛，因为
    /// 一个来源失败不该让整条判定链中断。
    async fn probe(&self, profile: &ModProfile, http: &HttpClient) -> Vec<Evidence>;

    /// 同轮上下文入口；既有来源无需实现新方法。
    async fn probe_with_context(
        &self,
        profile: &ModProfile,
        http: &HttpClient,
        _context: &ProbeContext,
    ) -> Vec<Evidence> {
        self.probe(profile, http).await
    }

    /// 同轮批量上下文入口，默认兼容原批量实现。
    async fn probe_batch_with_context(
        &self,
        profiles: &[ModProfile],
        http: &HttpClient,
        _context: &ProbeContext,
    ) -> Vec<Option<Vec<Evidence>>> {
        self.probe_batch(profiles, http).await
    }

    /// 批量预取，结果与输入逐项对应；`None` 交还现有单条查询及重试路径。
    /// 默认不读取文件、不访问网络，不支持批量的来源保持原有行为。
    async fn probe_batch(
        &self,
        profiles: &[ModProfile],
        _http: &HttpClient,
    ) -> Vec<Option<Vec<Evidence>>> {
        vec![None; profiles.len()]
    }
}

/// 给证据补上耗时。
///
/// 由调用方统一处理，避免每个来源都写一遍计时逻辑。
pub async fn timed<F, Fut>(source: &dyn RemoteSource, f: F) -> (Vec<Evidence>, u64)
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Vec<Evidence>>,
{
    let started = Instant::now();
    let mut evidence = f().await;
    let elapsed = started.elapsed().as_millis() as u64;

    // 只补充那些没自己设过耗时的条目
    for e in &mut evidence {
        if e.elapsed_ms == 0 {
            e.elapsed_ms = elapsed;
        }
        if e.provider.is_empty() {
            e.provider = source.id().to_string();
            e.provider_label = source.label().to_string();
        }
    }

    (evidence, elapsed)
}

/// 创建一个「本轮没有可用结论」的证据，用于说明某个来源查过但没结果。
///
/// 默认性质是 [`EvidenceKind::Data`]：表示「查到了，只是没有指向分类的信息」。
/// 网络失败、限流、验证码这类情况必须用 [`inconclusive_kind`] 显式标注，
/// 否则上层无法区分「站点没收录」与「网络挂了」——那正是重试逻辑失效的根源。
pub fn inconclusive(
    provider: &'static str,
    label: &'static str,
    rationale: impl Into<String>,
) -> Evidence {
    Evidence::new(
        provider,
        label,
        None,
        triage_core::Confidence::Hint,
        rationale,
    )
}

/// 带性质标注的「无结论证据」。
pub fn inconclusive_kind(
    provider: &'static str,
    label: &'static str,
    kind: triage_core::EvidenceKind,
    rationale: impl Into<String>,
) -> Evidence {
    inconclusive(provider, label, rationale).with_kind(kind)
}

/// 一次抓取失败在证据层的统一归类。
///
/// 四个来源原先各写一份 `FetchOutcome → EvidenceKind` 的 match。同一种网络
/// 故障落到哪个 `kind`，决定它会不会被重试、要不要暂停这个来源、缓存怎么
/// 记；四处各写一遍时，改一处漏一处就会让同一故障在不同来源得到不同结论。
///
/// 这里只收敛**性质**。站点文案、以及「404 对本站意味着什么」仍由来源补充：
/// CurseForge 的搜索入口 404 是「入口不可用、无法确认是否收录」，
/// MC百科的详情页 404 是「这条记录已经没了」。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchFailure {
    /// 站点限流，`reason` 是统一的等待说明
    RateLimited { reason: String },
    /// 站点明确回答内容不存在
    NotFound,
    /// 请求没有完成：连接失败、响应无法解析
    Failed { reason: String },
    /// 请求本身出错：状态码、目标被拒、超时
    Error { message: String },
}

impl FetchFailure {
    /// 证据应当携带的性质。
    pub fn kind(&self) -> EvidenceKind {
        match self {
            Self::RateLimited { .. } => EvidenceKind::RateLimited,
            Self::NotFound => EvidenceKind::NotFound,
            Self::Failed { .. } | Self::Error { .. } => EvidenceKind::NetworkError,
        }
    }

    /// 同上，但把「内容不存在」归到调用方指定的性质。
    ///
    /// 404 不是「没抓成」而是「站点没有这条数据」，它对不同来源意味着
    /// 不同的事——需要按站点语义覆盖时用这个入口。
    pub fn kind_or(&self, not_found: EvidenceKind) -> EvidenceKind {
        match self {
            Self::NotFound => not_found,
            other => other.kind(),
        }
    }
}

/// 把 `get_*` 的返回值归类成失败形态；成功与缓存命中返回 `None`。
///
/// 缓存命中是否算成功取决于调用方怎么读缓存内容（Modrinth 的 JSON 缓存
/// 可能解析不出来），所以这里一律按成功处理，缓存异常由来源自己判定。
pub fn fetch_failure<T>(result: &Result<FetchOutcome<T>, FetchError>) -> Option<FetchFailure> {
    match result {
        Ok(FetchOutcome::Ok(_) | FetchOutcome::FromCache(_)) => None,
        Ok(FetchOutcome::RateLimited { retry_after }) => Some(FetchFailure::RateLimited {
            reason: triage_net::rate_limit_reason(*retry_after),
        }),
        Ok(FetchOutcome::NotFound) => Some(FetchFailure::NotFound),
        Ok(FetchOutcome::Failed(reason)) => Some(FetchFailure::Failed {
            reason: reason.clone(),
        }),
        Err(error) => Some(FetchFailure::Error {
            message: error.to_string(),
        }),
    }
}

/// 只接受唯一命中的候选项：首个命中必须带非空 slug，
/// 且后续不得出现不同 slug 的命中。各来源只负责提供候选和“是否命中”的判定。
pub(crate) fn unique_hit<'a, T>(
    candidates: &'a [T],
    slug: impl Fn(&'a T) -> &'a str,
    matches: impl Fn(&'a T) -> bool,
) -> Option<&'a T> {
    let mut matching = candidates.iter().filter(|item| matches(*item));
    let first = matching.next()?;
    let first_slug = slug(first);
    if first_slug.is_empty() || matching.any(|item| slug(item) != first_slug) {
        None
    } else {
        Some(first)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct 默认来源;
    #[async_trait]
    impl RemoteSource for 默认来源 {
        fn id(&self) -> &'static str {
            "测试"
        }
        fn label(&self) -> &'static str {
            "测试"
        }
        async fn probe(&self, _: &ModProfile, _: &HttpClient) -> Vec<Evidence> {
            panic!("默认批量入口不得调用单条来源");
        }
    }

    #[tokio::test]
    async fn 默认批量入口零读档零查询() {
        let profile: ModProfile = serde_json::from_value(serde_json::json!({
            "id":"不存在", "file_name":"missing.jar", "file_path":"不存在的文件.jar", "file_size":1,
            "loader":"unknown", "metadata_origin":null, "mod_id":"测试", "display_name":"测试",
            "description":"", "version":"1", "declared_environment":null, "entrypoints":[],
            "dependency_sides":[], "readable":true, "read_error":null,
            "verdict":{"requirement":"unresolved","supporting":[],"dissenting":[],"inconclusive":[]}
        }))
        .unwrap();
        let http = HttpClient::new(
            triage_net::SiteLimiter::new(triage_net::ThrottleConfig::default()),
            triage_net::Cache::with_default_ttl(),
        )
        .unwrap();
        assert!(默认来源.probe_batch(&[profile], &http).await[0].is_none());
    }

    #[test]
    fn 所有来源的探活端点须获独立传输许可() {
        let mut registered = std::collections::BTreeSet::new();
        for endpoints in SOURCE_PROBES {
            let site = endpoints.first().expect("已登记的端点组不能为空").site();
            assert!(registered.insert(site), "{site} 重复登记探活端点组");
            for endpoint in *endpoints {
                assert_eq!(endpoint.site(), site);
                let url = endpoint.url();
                assert!(
                    triage_net::validate_source_destination(site, &url).is_ok(),
                    "{site} 的端点未获传输许可：{url}",
                );
            }
        }
    }

    #[test]
    fn 无结论证据不指向任何分类() {
        let e = inconclusive("x", "测试", "没查到");
        assert!(e.supports.is_none());
        assert_eq!(e.provider, "x");
    }

    #[test]
    fn 唯一命中出现多个不同标识时不选择() {
        let candidates = ["a", "b", "a"];
        assert_eq!(
            unique_hit(&candidates, |item| *item, |item| *item == "a"),
            Some(&"a")
        );
        let candidates = ["a", "b"];
        assert_eq!(
            unique_hit(&candidates, |item| *item, |_| true),
            None,
            "多个不同 slug 同时命中时不能猜测"
        );
        assert_eq!(
            unique_hit(&candidates, |item| *item, |item| *item == "missing"),
            None
        );
    }

    /// 四类抓取失败的归类只有一处定义。
    ///
    /// 这四条断言是四个来源共同遵守的规则：任何一个变体改归类，都会先在
    /// 这里失败，而不是让某个来源悄悄偏离。
    #[test]
    fn 抓取失败的归类统一() {
        let rate_limited: Result<FetchOutcome<()>, FetchError> =
            Ok(FetchOutcome::RateLimited { retry_after: None });
        let not_found: Result<FetchOutcome<()>, FetchError> = Ok(FetchOutcome::NotFound);
        let failed: Result<FetchOutcome<()>, FetchError> =
            Ok(FetchOutcome::Failed("连接被重置".into()));
        let error: Result<FetchOutcome<()>, FetchError> = Err(FetchError::Status { status: 500 });

        let table = [
            (&rate_limited, EvidenceKind::RateLimited),
            (&not_found, EvidenceKind::NotFound),
            (&failed, EvidenceKind::NetworkError),
            (&error, EvidenceKind::NetworkError),
        ];
        for (result, expected) in table {
            let failure = fetch_failure(result).expect("失败结果必须归类");
            assert_eq!(failure.kind(), expected, "归类不符：{failure:?}");
        }

        // 成功与缓存命中不是失败
        assert!(fetch_failure(&Ok::<FetchOutcome<()>, FetchError>(FetchOutcome::Ok(()))).is_none());
        assert!(
            fetch_failure(&Ok::<FetchOutcome<String>, FetchError>(
                FetchOutcome::FromCache(String::new())
            ))
            .is_none()
        );

        // 限流文案由公共层统一给出
        assert_eq!(
            fetch_failure(&rate_limited).expect("限流是失败"),
            FetchFailure::RateLimited {
                reason: triage_net::rate_limit_reason(None)
            }
        );

        // 404 的含义可以按站点覆盖：CurseForge 的搜索入口只记「无法确认」
        let missing = fetch_failure(&not_found).expect("404 是失败");
        assert_eq!(missing.kind_or(EvidenceKind::Data), EvidenceKind::Data);
        assert_eq!(
            missing.kind_or(EvidenceKind::NotFound),
            EvidenceKind::NotFound
        );
    }
}
