//! 运行环境自检。

use crate::{AppState, source_catalog::SourceDefinition};
use serde::Serialize;
use std::{future::Future, sync::Arc, time::Duration};
use tauri::State;
use tokio::{task::JoinSet, time::timeout};

/* ───────────────────────── 环境自检 ───────────────────────── */

#[derive(Serialize)]
pub struct SelfCheckItem {
    pub id: String,
    pub label: String,
    pub ok: bool,
    pub detail: String,
    pub advice: Option<String>,
}

#[derive(Serialize)]
pub struct SelfCheckReport {
    pub items: Vec<SelfCheckItem>,
    pub all_ok: bool,
}

#[tauri::command]
pub async fn run_self_check(state: State<'_, AppState>) -> Result<SelfCheckReport, String> {
    let mut items = Vec::new();

    // 1. 数据目录可写
    let data_dir = state.data_dir().to_path_buf();
    let directory = data_dir.clone();
    let writable =
        tokio::task::spawn_blocking(move || crate::data_dir::verify_writable(&directory))
            .await
            .is_ok_and(|result| result.is_ok());

    items.push(SelfCheckItem {
        id: "data-dir".into(),
        label: "配置目录可写".into(),
        ok: writable,
        detail: data_dir.display().to_string(),
        advice: if writable {
            None
        } else {
            Some("程序无法写入配置目录，设置将无法保存。请检查目录权限。".into())
        },
    });

    // 2. 至少有一个数据源启用
    let cfg = state.config();
    let enabled = cfg.enabled_sources();
    items.push(SelfCheckItem {
        id: "sources".into(),
        label: "已启用数据源".into(),
        ok: !enabled.is_empty(),
        detail: if enabled.is_empty() {
            "没有启用任何数据源".into()
        } else {
            enabled.join("、")
        },
        advice: if enabled.is_empty() {
            Some("去设置页启用至少一个来源，否则所有模组都会归入待确认。".into())
        } else {
            None
        },
    });

    let (network_sources, unavailable) = enabled_network_sources(&enabled);
    if network_sources.is_empty() && unavailable == 0 {
        items.push(SelfCheckItem {
            id: "network".into(),
            label: "数据源网络检查".into(),
            ok: true,
            detail: "没有启用网络来源，本次未发送探活请求。".into(),
            advice: None,
        });
    } else {
        if !network_sources.is_empty() {
            match state.http() {
                Ok(http) => {
                    items.extend(
                        check_network_sources(&network_sources, move |site, url| {
                            let http = Arc::clone(&http);
                            async move { http.check_endpoint(site, &url).await }
                        })
                        .await,
                    );
                }
                Err(reason) => items.extend(network_sources.iter().map(|source| {
                    network_not_checked(source, format!("未发送探活请求：{reason}"))
                })),
            }
        }
        if unavailable > 0 {
            items.push(SelfCheckItem {
                id: "network-unavailable".into(),
                label: "无法检查的数据源".into(),
                ok: false,
                detail: format!("有 {unavailable} 个已启用的来源未登记探活地址，未发送探活请求。"),
                advice: Some("请核对数据源设置。".into()),
            });
        }
    }

    // 4. 有可用 Java
    // 阻塞任务失败（panic/取消）不能折叠成「没装 Java」：那会把探测异常
    // 反向指引成重装 JDK，真正原因既不显示也不进日志。
    items.push(java_probe_item(crate::java::discover().await));

    let all_ok = items.iter().all(|i| i.ok);
    Ok(SelfCheckReport { items, all_ok })
}

fn java_probe_item(
    result: Result<Vec<crate::java::JavaRuntime>, tokio::task::JoinError>,
) -> SelfCheckItem {
    let (java, probe_error) = match result {
        Ok(java) => (java, None),
        Err(error) => {
            tracing::error!(error = %error, "Java 探测任务失败");
            (Vec::new(), Some(error.to_string()))
        }
    };
    SelfCheckItem {
        id: "java".into(),
        label: "找到 Java".into(),
        ok: probe_error.is_none() && !java.is_empty(),
        detail: if let Some(error) = &probe_error {
            format!("Java 探测任务异常：{error}")
        } else if java.is_empty() {
            "没有找到可用的 Java".into()
        } else {
            java.iter()
                .take(3)
                .map(|j| format!("Java {}（{}）", j.major, j.vendor))
                .collect::<Vec<_>>()
                .join("、")
        },
        advice: if probe_error.is_some() {
            Some(
                "这是自检程序内部异常，不是没有安装 Java。请查看日志后重试自检，不要据此重装 JDK。"
                    .into(),
            )
        } else if java.is_empty() {
            Some(
                "搭服务端需要 Java。装一个 21 或 17 的 64 位 JDK，或已有的话在搭服务端页手动指定。"
                    .into(),
            )
        } else {
            None
        },
    }
}

fn enabled_network_sources(enabled: &[String]) -> (Vec<&'static SourceDefinition>, usize) {
    let mut seen = std::collections::HashSet::new();
    let mut sources = Vec::new();
    let mut unavailable = 0;
    for id in enabled {
        if !seen.insert(id.as_str()) {
            continue;
        }
        match crate::source_catalog::source_definition(id) {
            Some(source) if source.is_local() => {}
            Some(source) if !source.probe_endpoints().is_empty() => sources.push(source),
            _ => unavailable += 1,
        }
    }
    (sources, unavailable)
}

fn network_not_checked(source: &SourceDefinition, detail: String) -> SelfCheckItem {
    SelfCheckItem {
        id: format!("network:{}", source.id),
        label: format!("{} · 未完成探活", source.label),
        ok: false,
        detail,
        advice: Some("请按上方原因检查设置或重试自检。".into()),
    }
}

/// 传输层为排队和网络各留 8 秒；此上限让异常端点不会拖住整个来源。
const ENDPOINT_CHECK_LIMIT: Duration = Duration::from_secs(17);

async fn check_network_sources<P, F>(
    sources: &[&'static SourceDefinition],
    probe: P,
) -> Vec<SelfCheckItem>
where
    P: Fn(&'static str, String) -> F + Clone + Send + 'static,
    F: Future<Output = (bool, String)> + Send,
{
    // 并发数不超过去重后的内置来源总数；回执仍按配置中的顺序返回。
    let mut tasks = JoinSet::new();
    let mut items: Vec<_> = sources
        .iter()
        .map(|source| network_not_checked(source, "探活任务未正常完成。".into()))
        .collect();
    for (index, &source) in sources.iter().enumerate() {
        let probe = probe.clone();
        tasks.spawn(async move {
            (
                index,
                check_network_source(source, ENDPOINT_CHECK_LIMIT, probe).await,
            )
        });
    }
    while let Some(result) = tasks.join_next().await {
        match result {
            Ok((index, item)) => items[index] = item,
            Err(error) => tracing::warn!(error = %error, "数据源探活任务未正常完成"),
        }
    }
    items
}

async fn check_network_source<P, F>(
    source: &SourceDefinition,
    endpoint_limit: Duration,
    probe: P,
) -> SelfCheckItem
where
    P: Fn(&'static str, String) -> F,
    F: Future<Output = (bool, String)>,
{
    let mut attempts = Vec::new();
    let mut status = "探活未通过";
    let mut reachable = false;
    for (index, endpoint) in source.probe_endpoints().iter().enumerate() {
        let (ok, detail) = timeout(endpoint_limit, probe(source.id, endpoint.url()))
            .await
            .unwrap_or_else(|_| (false, "探活超时，未确认端点是否可达。".into()));
        if endpoint.label.is_empty() {
            attempts.push(detail);
        } else {
            attempts.push(format!("{}：{detail}", endpoint.label));
        }
        if ok {
            reachable = true;
            status = if index == 0 {
                "探活可达"
            } else {
                "备用端点可达"
            };
            if index == 0 && source.probe_endpoints().len() > 1 {
                attempts.push("未检查备用端点".into());
            }
            break;
        }
    }

    SelfCheckItem {
        id: format!("network:{}", source.id),
        label: format!("{} · {status}", source.label),
        ok: reachable,
        detail: attempts.join("；"),
        advice: (!reachable).then(|| "请检查网络、代理或站点访问限制后重试。".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 自检保留启用顺序且跳过本地和关闭的来源() {
        let mut config = triage_config::Config::default();
        assert!(config.set_source_enabled("minekuai", false));
        assert!(config.set_source_enabled("curseforge", true));
        for source in &mut config.sources {
            if source.id == "curseforge" {
                source.order = 0;
            }
        }
        let mut enabled = config.enabled_sources();
        assert!(
            enabled
                .iter()
                .any(|id| id == triage_config::BUILTIN_CLIENT_LIST_SOURCE_ID)
        );
        enabled.extend(["未登记".into(), "modrinth".into(), "未登记".into()]);
        let (sources, unavailable) = enabled_network_sources(&enabled);
        let sources: Vec<_> = sources.into_iter().map(|source| source.id).collect();
        assert_eq!(sources, ["curseforge", "mcmod", "modrinth"]);
        assert_eq!(unavailable, 1);
    }

    #[tokio::test]
    async fn 首个来源成功仍探测其他来源并保留备用信息和局部失败() {
        let enabled = ["mcmod".into(), "modrinth".into(), "minekuai".into()];
        let (sources, unavailable) = enabled_network_sources(&enabled);
        assert_eq!(unavailable, 0);
        let modrinth_urls: Vec<_> = sources[1]
            .probe_endpoints()
            .iter()
            .map(triage_sources::ProbeEndpoint::url)
            .collect();
        let expected_fallbacks = modrinth_urls.clone();
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let calls = Arc::clone(&seen);
        let items = check_network_sources(&sources, move |site, url| {
            calls.lock().unwrap().push((site, url.clone()));
            let ok = site == "mcmod" || (site == "modrinth" && url == modrinth_urls[1]);
            async move {
                (
                    ok,
                    if ok {
                        "响应正常（200 OK）"
                    } else {
                        "探活测试失败"
                    }
                    .into(),
                )
            }
        })
        .await;

        assert_eq!(
            items
                .iter()
                .map(|item| item.id.as_str())
                .collect::<Vec<_>>(),
            ["network:mcmod", "network:modrinth", "network:minekuai"],
        );
        assert_eq!(
            items.iter().map(|item| item.ok).collect::<Vec<_>>(),
            [true, true, false]
        );
        assert_eq!(items[1].label, "Modrinth · 备用端点可达");
        assert!(items[1].detail.contains("MCIM 镜像：探活测试失败"));
        assert!(items[1].detail.contains("官方备用：响应正常"));
        assert!(items[2].detail.contains("探活测试失败"));
        assert!(items[2].advice.is_some());
        assert_eq!(
            seen.lock()
                .unwrap()
                .iter()
                .filter(|(site, _)| *site == "modrinth")
                .map(|(_, url)| url.clone())
                .collect::<Vec<_>>(),
            expected_fallbacks,
        );
    }

    #[tokio::test]
    async fn 主端点可达则如实标记未检查备用且仍保留其他任务异常() {
        let enabled = ["minekuai".into(), "modrinth".into()];
        let (sources, _) = enabled_network_sources(&enabled);
        let first_url = sources[1].probe_endpoints()[0].url();
        let items = check_network_sources(&sources, move |site, url| {
            let first_url = first_url.clone();
            async move {
                assert_ne!(site, "minekuai", "模拟来源探活任务异常");
                assert_eq!(url, first_url, "本站点主端点成功后不应再请求备用端点");
                (true, "响应正常".into())
            }
        })
        .await;
        assert!(!items[0].ok);
        assert_eq!(items[0].label, "麦块 · 未完成探活");
        assert!(items[1].ok);
        assert!(items[1].detail.contains("未检查备用端点"));
    }

    #[tokio::test]
    async fn 主端点达到时限后仍会在独立预算内检查备用端点() {
        let source = crate::source_catalog::source_definition("modrinth").unwrap();
        let mirror = source.probe_endpoints()[0].url();
        let item = timeout(
            Duration::from_secs(1),
            check_network_source(source, Duration::from_millis(10), |_, url| {
                let is_mirror = url == mirror;
                async move {
                    if is_mirror {
                        std::future::pending().await
                    } else {
                        (true, "响应正常".into())
                    }
                }
            }),
        )
        .await
        .expect("停滞的端点不得阻断整轮探活");
        assert!(item.ok);
        assert_eq!(item.label, "Modrinth · 备用端点可达");
        assert!(item.detail.contains("MCIM 镜像：探活超时"));
        assert!(item.detail.contains("官方备用：响应正常"));
    }

    #[tokio::test]
    async fn java探测任务失败不伪装成未安装() {
        let error = tokio::task::spawn_blocking(|| panic!("模拟探测崩溃"))
            .await
            .expect_err("阻塞任务应当以 JoinError 失败");
        let item = java_probe_item(Err(error));
        assert!(item.detail.contains("探测任务异常"), "{}", item.detail);
        assert!(
            !item.advice.unwrap_or_default().contains("装一个"),
            "任务异常不应给出重装 JDK 的建议"
        );
    }
}
