//! 运行环境自检。

use crate::{AppState, source_catalog::SourceDefinition};
use serde::Serialize;
use tauri::State;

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

    // 只探测已启用的远程来源，并保持配置顺序。
    let network_sources = enabled_network_sources(&enabled);
    let outcome = if network_sources.is_empty() {
        let has_remote_id = enabled
            .iter()
            .any(|id| id != triage_config::BUILTIN_CLIENT_LIST_SOURCE_ID);
        NetworkCheck {
            ok: !has_remote_id,
            detail: if has_remote_id {
                "已启用的来源没有可用的探活地址".into()
            } else {
                "没有启用网络来源，已跳过网络检查".into()
            },
            checked: Vec::new(),
            failed: Vec::new(),
        }
    } else {
        match state.http() {
            Ok(http) => check_any_endpoint(&network_sources, &http).await,
            Err(reason) => NetworkCheck {
                ok: false,
                detail: reason,
                checked: Vec::new(),
                failed: Vec::new(),
            },
        }
    };

    items.push(SelfCheckItem {
        id: "network".into(),
        label: "已启用数据源网络可访问性".into(),
        ok: outcome.ok,
        detail: outcome.detail.clone(),
        advice: if outcome.ok {
            None
        } else if outcome.checked.is_empty() {
            Some("本次没有发送来源网络自检请求，请按上方原因检查设置或重新初始化。".into())
        } else {
            // 只列**实际连不上**的来源名，不写死任何一个站
            Some(format!(
                "连不上：{}。检查网络或代理设置；也可以先只依赖本地判定，但待确认项会变多。",
                outcome.failed.join("、")
            ))
        },
    });

    // 4. 有可用 Java
    // 阻塞任务失败（panic/取消）不能折叠成「没装 Java」：那会把探测异常
    // 反向指引成重装 JDK，真正原因既不显示也不进日志。
    items.push(java_probe_item(
        tokio::task::spawn_blocking(crate::java::discover).await,
    ));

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

struct NetworkCheck {
    ok: bool,
    detail: String,
    checked: Vec<String>,
    failed: Vec<String>,
}

fn enabled_network_sources(enabled: &[String]) -> Vec<&'static SourceDefinition> {
    enabled
        .iter()
        .filter_map(|id| crate::source_catalog::source_definition(id))
        .filter(|source| !source.probe_endpoints().is_empty())
        .collect()
}

/// 按来源和端点的顺序探测，首次成功即停止。
async fn check_any_endpoint(
    sources: &[&SourceDefinition],
    http: &triage_net::HttpClient,
) -> NetworkCheck {
    let mut checked = Vec::new();
    let mut failed = Vec::new();
    let mut failures = Vec::new();

    for source in sources {
        checked.push(source.label.to_owned());
        let mut attempts = Vec::new();
        for endpoint in source.probe_endpoints() {
            let (ok, detail) = http.check_endpoint(source.id, &endpoint.url()).await;
            if endpoint.label.is_empty() {
                attempts.push(detail);
            } else {
                attempts.push(format!("{}：{detail}", endpoint.label));
            }
            if ok {
                return NetworkCheck {
                    ok: true,
                    detail: format!("{}：{}", source.label, attempts.join("；")),
                    checked,
                    failed,
                };
            }
        }
        failures.push(format!("{}：{}", source.label, attempts.join("；")));
        failed.push(source.label.to_owned());
    }

    NetworkCheck {
        ok: false,
        detail: failures.join("；"),
        checked,
        failed,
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
        enabled.push("未登记".into());
        let sources: Vec<_> = enabled_network_sources(&enabled)
            .into_iter()
            .map(|source| source.id)
            .collect();
        assert_eq!(sources, ["curseforge", "mcmod", "modrinth"]);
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
