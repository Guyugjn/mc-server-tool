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
mod url_encoding;
pub use probe_context::ProbeContext;

use std::time::Instant;

use async_trait::async_trait;
use triage_core::{Evidence, ModProfile};
use triage_net::HttpClient;

pub use curseforge::CurseForgeSource;
pub use mcmod::McModSource;
pub use minekuai::MinekuaiSource;
pub use modrinth::ModrinthSource;

/// 一个远程来源。
#[async_trait]
pub trait RemoteSource: Send + Sync {
    /// 稳定标识，用于配置、缓存键与证据来源字段
    fn id(&self) -> &'static str;

    /// 界面上显示的名字
    fn label(&self) -> &'static str;

    /// 这个来源需要用户先做什么才能用（比如过验证码），没有则为 `None`
    fn prerequisite(&self) -> Option<&'static str> {
        None
    }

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
    fn 无结论证据不指向任何分类() {
        let e = inconclusive("x", "测试", "没查到");
        assert!(e.supports.is_none());
        assert_eq!(e.provider, "x");
    }
}
