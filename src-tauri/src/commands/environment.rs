//! 运行环境自检。

use crate::AppState;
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
    let probe_file = data_dir.join(".write-test");
    let writable = std::fs::write(&probe_file, b"x").is_ok();
    let _ = std::fs::remove_file(&probe_file);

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

    // 3. 网络能否访问已启用的数据源
    //
    // 这里必须只看 `enabled_sources()`：用户关掉某个站点就是明确表示别去访问它。
    // 曾有一版自检无条件请求麦块的探活接口，即使该来源已被关闭。
    //
    // **标题与文案不能写死某个站点名**。曾经这一项固定叫「网络可访问麦块」，
    // 而用户只启用 Modrinth 时实际探的是 Modrinth——界面在说一件没发生过的事。
    // 现在标题是中性的，来源名由 `check_any_endpoint` 按**实际探过的**来源拼出来。
    let enabled_for_check = state.config().enabled_sources();
    let outcome = if enabled_for_check.is_empty() {
        NetworkCheck {
            ok: false,
            detail: "没有启用任何数据源，跳过网络检查".to_string(),
            checked: Vec::new(),
            failed: Vec::new(),
        }
    } else {
        check_any_endpoint(&enabled_for_check).await
    };

    items.push(SelfCheckItem {
        id: "network".into(),
        label: "已启用数据源网络可访问性".into(),
        ok: outcome.ok,
        detail: outcome.detail.clone(),
        advice: if outcome.ok {
            None
        } else if outcome.checked.is_empty() {
            // 一个都没探：说明启用列表里的 id 都不认识，这时给的建议该不同
            Some(format!(
                "已启用的来源（{}）没有可用的探活地址。请去设置页确认来源开关，或反馈这个问题。",
                outcome.checked.join("、")
            ))
        } else {
            // 只列**实际连不上**的来源名，不写死任何一个站
            Some(format!(
                "连不上：{}。检查网络或代理设置；也可以先只依赖本地判定，但待确认项会变多。",
                outcome.failed.join("、")
            ))
        },
    });

    // 4. 有可用 Java
    let java = tokio::task::spawn_blocking(crate::java::discover)
        .await
        .unwrap_or_default();
    items.push(SelfCheckItem {
        id: "java".into(),
        label: "找到 Java".into(),
        ok: !java.is_empty(),
        detail: if java.is_empty() {
            "没有找到可用的 Java".into()
        } else {
            java.iter()
                .take(3)
                .map(|j| format!("Java {}（{}）", j.major, j.vendor))
                .collect::<Vec<_>>()
                .join("、")
        },
        advice: if java.is_empty() {
            Some(
                "搭服务端需要 Java。装一个 21 或 17 的 64 位 JDK，或已有的话在搭服务端页手动指定。"
                    .into(),
            )
        } else {
            None
        },
    });

    let all_ok = items.iter().all(|i| i.ok);
    Ok(SelfCheckReport { items, all_ok })
}

/// 网络自检的结果。
///
/// 单独成结构体是因为失败时界面需要**两份不同的名单**：`detail` 里要写
/// 「实际通过了哪个来源」，`advice` 里要点名「具体哪几个连不上」。
/// 只返回一个 `(bool, String)` 时，调用方拿不到来源名，只能写死一个站名——
/// 那正是这个功能之前说谎的原因。
pub(super) struct NetworkCheck {
    ok: bool,
    /// 给用户看的一句话结论
    detail: String,
    /// 实际探过的来源名（含成功与失败）
    checked: Vec<String>,
    /// 连不上的来源名
    failed: Vec<String>,
}

/// 逐一探测已启用来源的探活地址，任意一个可达就算网络正常。
///
/// 只探测传入的来源——这里不维护「兜底多查几个」的逻辑，
/// 因为那等于绕过用户对来源开关的选择。
///
/// 成功时 `detail` 用 `"{label}：{detail}"` 的形式带上**实际通过的那个来源**，
/// 而不是一句泛泛的「网络正常」：用户看到「Modrinth：响应正常（200 OK）」
/// 才知道程序真的去敲了他选的那个站。
pub(super) async fn check_any_endpoint(source_ids: &[String]) -> NetworkCheck {
    let mut checked: Vec<String> = Vec::new();
    let mut failed: Vec<String> = Vec::new();
    let mut failures: Vec<String> = Vec::new();

    for id in source_ids {
        let Some((label, url)) = probe_endpoint_for(id) else {
            continue;
        };
        checked.push(label.to_string());

        let (mut ok, mut detail) = check_endpoint(url).await;
        if !ok && id == "modrinth" {
            let official = format!(
                "{}/search?query=jei&limit=1",
                triage_sources::modrinth::OFFICIAL_API
            );
            let (fallback_ok, fallback_detail) = check_endpoint(&official).await;
            ok = fallback_ok;
            detail = format!("MCIM 镜像：{detail}；官方备用：{fallback_detail}");
        }
        if ok {
            return NetworkCheck {
                ok: true,
                detail: format!("{label}：{detail}"),
                checked,
                failed,
            };
        }
        failures.push(format!("{label}：{detail}"));
        failed.push(label.to_string());
    }

    let detail = if failures.is_empty() {
        "已启用的来源没有可用的探活地址".to_string()
    } else {
        failures.join("；")
    };

    NetworkCheck {
        ok: false,
        detail,
        checked,
        failed,
    }
}

/// 每个来源的探活地址。
pub(super) fn probe_endpoint_for(id: &str) -> Option<(&'static str, &'static str)> {
    match id {
        "minekuai" => Some((
            "麦块",
            "https://api.minekuai.cn/panel/public/mc-mods?q=jei&limit=1",
        )),
        "modrinth" => Some((
            "Modrinth",
            "https://mod.mcimirror.top/modrinth/v2/search?query=jei&limit=1",
        )),
        "mcmod" => Some(("MC百科", "https://www.mcmod.cn/")),
        "curseforge" => Some(("CurseForge", "https://www.curseforge.com/")),
        _ => None,
    }
}

/// 检查一个 HTTP 端点是否可达。
///
/// **必须带与主客户端一致的 User-Agent**。之前这里用 `reqwest::Client::builder()`
/// 裸建一个客户端，UA 是默认的 `reqwest/x.y`——而自检会对用户已启用的站点
/// 各发一次请求。以「默认 reqwest UA + 无节流」的形态去敲门，与爬虫特征高度相似，
/// 等于自检本身在给站点留下坏印象。限流不适用于单次探活，但 UA 必须统一。
pub(super) async fn check_endpoint(url: &str) -> (bool, String) {
    let client = match reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(8))
        .user_agent(concat!("modtriage/", env!("CARGO_PKG_VERSION")))
        .build()
    {
        Ok(c) => c,
        Err(e) => return (false, format!("无法创建连接：{e}")),
    };

    match client.get(url).send().await {
        Ok(resp) => {
            let status = resp.status();
            if status.is_success() {
                (true, format!("响应正常（{status}）"))
            } else {
                (false, format!("返回状态码 {status}"))
            }
        }
        Err(e) => (false, format!("连接失败：{e}")),
    }
}
