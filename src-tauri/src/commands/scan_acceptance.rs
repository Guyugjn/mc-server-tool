//! 显式启用的实包验收：只读输入模组，配置与缓存必须使用独立副本。

use std::{path::PathBuf, sync::Arc, time::Instant};

use crate::scanner::{ScanRequest, Scanner};
use triage_config::{BUILTIN_CLIENT_LIST_SOURCE_ID, ConfigStore, ScanMode};

#[tokio::test(flavor = "multi_thread")]
#[ignore = "需要指定真实模组目录和单独准备的缓存目录，可能联网"]
async fn 实包扫描对照() {
    let directory =
        PathBuf::from(std::env::var_os("TRIAGE_SAMPLE_MODS").expect("请指定样本模组目录"));
    let data = PathBuf::from(std::env::var_os("TRIAGE_SAMPLE_CACHE").expect("请指定隔离数据目录"));
    assert!(
        data.join(".scan-benchmark").is_file(),
        "只能使用标记过的验收副本"
    );
    let config = ConfigStore::default_location(&data).try_load().unwrap();
    let http = crate::make_http_client(&data, config.cache_ttl_secs).unwrap();
    let sources: Vec<_> = config
        .enabled_sources()
        .into_iter()
        .filter(|id| id != BUILTIN_CLIENT_LIST_SOURCE_ID)
        .collect();
    for source in &config.sources {
        if sources.contains(&source.id) {
            assert!(http.set_site_concurrency_if_idle(&source.id, source.effective_concurrency()));
        }
    }
    let mode = match std::env::var("TRIAGE_SAMPLE_MODE").as_deref() {
        Ok("fast") => ScanMode::Fast,
        Ok("full") => ScanMode::Full,
        _ => panic!("请指定 fast 或 full"),
    };
    for pass in 1..=2 {
        let cancel: crate::scanner::CancelFn = Arc::new(|| false);
        let context = triage_sources::ProbeContext::new(&http, cancel.clone());
        let stats = http.cache().stats().await;
        let start = Instant::now();
        let snapshot = crate::scanner::jar_snapshot_with_context(
            &directory,
            &context,
            sources.iter().any(|id| id == "modrinth"),
        )
        .unwrap();
        let outcome = Scanner::new(http.clone())
            .with_digest_context(context)
            .run(
                ScanRequest {
                    directory: directory.clone(),
                    source_ids: sources.clone(),
                    scan_mode: mode,
                    rules: config.rules.clone(),
                    recheck: config.recheck.enabled,
                    only_files: None,
                    concurrency: super::scan::scan_task_concurrency(&config, &sources),
                    retries: config.scan.retries,
                    client_list: config
                        .client_list_enabled()
                        .then(|| crate::clientlist::ClientModList::load_effective(&data).list),
                    overrides: config.overrides.clone(),
                },
                Arc::new(|_| {}),
                Arc::new(|_, _, _| {}),
                cancel.clone(),
                Arc::new(|_, _, _, _, _, _| {}),
            )
            .await
            .unwrap();
        assert!(!outcome.cancelled);
        assert_eq!(
            snapshot,
            crate::scan_files::jar_snapshot(&directory, cancel.as_ref()).unwrap()
        );
        let s = outcome.summary;
        assert_eq!(
            s.total,
            s.both_sides + s.display_only + s.server_optional + s.unresolved
        );
        let elapsed = start.elapsed().as_millis();
        let after = http.cache().stats().await;
        let unknown: Vec<_> = outcome
            .profiles
            .iter()
            .filter(|p| p.verdict.requirement == triage_core::SideRequirement::Unresolved)
            .map(|p| &p.display_name)
            .collect();
        println!(
            "实包验收 {}",
            serde_json::json!({"模式":mode,"轮次":pass,"分类汇总":s,"含前后校验毫秒":elapsed,"缓存命中":after.hits - stats.hits,"缓存未命中":after.misses - stats.misses,"待确认":unknown})
        );
    }
}
