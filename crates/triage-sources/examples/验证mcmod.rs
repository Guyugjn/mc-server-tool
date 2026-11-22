//! 端到端验证：让修复后的 MC百科 数据源去查真实的模组。
//!
//! 用法：`cargo run -p triage-sources --example 验证mcmod -- Canary`
//!
//! 存在的理由：单元测试只能证明「限流页被正确识别」，证明不了
//! 「修复之后真的能查到 Canary」。这个例子走完整的 probe 路径——
//! 真发请求、真解析 HTML、真产出证据，所以它失败才说明修复没生效。

use triage_core::{Evidence, ModProfile};
use triage_net::{
    cache::Cache,
    client::HttpClient,
    throttle::{SiteLimiter, ThrottleConfig},
};
use triage_sources::{McModSource, RemoteSource};

#[tokio::main]
async fn main() {
    let name = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "Canary".to_string());

    let http = HttpClient::new(
        SiteLimiter::new(ThrottleConfig::scrape()),
        // 用纯内存缓存，且每次都是新实例：要验证的是「联网拿到的结果」，
        // 命中上一轮的缓存就测不出修复有没有生效。
        Cache::new(std::time::Duration::from_secs(1)),
    )
    .expect("构造 HTTP 客户端");

    let lower = name.to_lowercase();
    let mut profile = ModProfile {
        id: lower.clone(),
        file_name: format!("{lower}.jar"),
        file_path: format!("C:/mods/{lower}.jar"),
        file_size: 0,
        file_sha256: None,
        loader: triage_core::Loader::Forge,
        metadata_origin: None,
        descriptor_read: false,
        warnings: Vec::new(),
        mod_id: lower,
        display_name: name.clone(),
        description: String::new(),
        version: String::new(),
        declared_environment: None,
        entrypoints: Vec::new(),
        dependency_sides: Vec::new(),
        depends_on: Vec::new(),
        dependency_details: Vec::new(),
        bundled_mods: Vec::new(),
        provides: Vec::new(),
        nested_jars: 0,
        readable: true,
        read_error: None,
        overridden: false,
        verdict: triage_core::Verdict {
            requirement: triage_core::SideRequirement::Unresolved,
            supporting: Vec::new(),
            dissenting: Vec::new(),
            inconclusive: Vec::new(),
        },
    };
    // `display_name` 才是站点收录时用的名字；其余字段只影响降级查询词。
    profile.display_name = name.clone();

    let source = McModSource;
    let started = std::time::Instant::now();
    let evidence: Vec<Evidence> = source.probe(&profile, &http).await;
    let elapsed = started.elapsed();

    println!("查询：{name}");
    println!("耗时：{elapsed:?}");
    println!("证据 {} 条：", evidence.len());
    for e in &evidence {
        println!(
            "  · kind={:?} supports={:?} confidence={:?}\n    理由：{}\n    引用：{}",
            e.kind,
            e.supports,
            e.confidence,
            e.rationale,
            e.reference.as_deref().unwrap_or("（无）")
        );
    }

    // 明确给出判定，避免「看了一眼没报错」当成通过
    let decisive = evidence.iter().any(|e| e.supports.is_some());
    if decisive {
        println!("\n结论：拿到了可用的运行环境判定");
    } else {
        println!("\n结论：没有拿到判定——修复可能没生效，或站点确实没收录");
    }
}
