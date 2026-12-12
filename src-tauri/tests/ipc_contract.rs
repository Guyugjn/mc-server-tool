//! IPC 契约一致性测试：把「后端注册了什么」与「前端调用了什么」钉在一起。
//!
//! ## 为什么需要这个文件
//!
//! Tauri 的命令调用靠**字符串**匹配：Rust 侧 `generate_handler![start_scan]`
//! 与前端 `invoke("start_scan")` 之间没有任何编译期关联。改了一边的名字、
//! 忘了另一边，编译器一句都不会提醒——而这个项目是桌面程序，用户点下去
//! 只会看到「点了没反应」，排障时连日志都不一定有。
//!
//! 这个漏洞是真实存在过的：审计时发现后端注册了 `default_rules`，
//! 前端 26 个包装里没有它。那一次是「多注册了个没人用的命令」，无害；
//! 但只要方向反过来——前端调一个后端没注册的命令——就是一个静默的运行时失败。
//!
//! ## 它怎么工作
//!
//! 直接**读源码文本**，不依赖运行时，也不需要起 Tauri。两边各抽一次名单比对：
//! - Rust 侧：`src-tauri/src/lib.rs` 里 `generate_handler![...]` 之间的 `mod::name`
//! - 前端侧：`src/lib/bridge.ts` 里所有 `call<T>("name")` 与
//!   `listen("event-name")` 的字符串
//!
//! 好处是它连「注释掉一行」都能发现；代价是它依赖这两个文件的写法，
//! 所以下面把路径与提取规则写得尽量集中——真要重构这两处，改这个文件即可。
//!
//! ## 发现了不一致怎么办
//!
//! - 后端多、前端少：确认是不是预留接口。若是死代码，删掉（后端也会一起删）；
//!   若确有用途，在前端补上包装。
//! - 前端多、后端少：**这一定是 bug**，前端会调到不存在的命令。

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// 从项目根定位源码目录。
///
/// `cargo test` 的工作目录是 crate 根（`src-tauri/`），而源码在上一级。
/// 这里逐级向上找，找到一个同时含 `src/lib/bridge.ts` 与 `src-tauri/src/lib.rs`
/// 的目录为止——比硬编码 `../` 更耐得住将来目录结构调整。
fn project_root() -> Option<PathBuf> {
    let mut dir = std::env::current_dir().ok()?;
    for _ in 0..5 {
        let has_frontend = dir.join("src/lib/bridge.ts").is_file();
        let has_backend = dir.join("src-tauri/src/lib.rs").is_file();
        if has_frontend && has_backend {
            return Some(dir);
        }
        dir = dir.parent()?.to_path_buf();
    }
    None
}

fn read(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

/// 抽出后端在 `generate_handler![...]` 里注册的命令名（不含模块前缀）。
fn backend_commands(source: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let Some(start) = source.find("generate_handler![") else {
        return out;
    };
    let rest = &source[start..];
    let Some(end) = rest.find(']') else {
        return out;
    };

    for line in rest[..end].lines() {
        // 形如 `            commands::start_scan,`
        let Some((_, tail)) = line.rsplit_once("::") else {
            continue;
        };
        let name: String = tail
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        if !name.is_empty() {
            out.insert(name);
        }
    }
    out
}

#[test]
fn 后端命令提取支持领域嵌套模块() {
    let source = "generate_handler![\ncommands::scan::start_scan,\ncommands::cache::clear_query_cache,\nbackground::set_background,\n]";
    assert_eq!(
        backend_commands(source),
        BTreeSet::from([
            "start_scan".to_string(),
            "clear_query_cache".to_string(),
            "set_background".to_string(),
        ])
    );
}

/// 抽出前端 `call<T>("name")` 里的命令名。
fn frontend_commands(source: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for segment in source.split("call<").skip(1) {
        // 只接受首个实参是字符串字面量的调用，不把函数定义后面的类型声明当成命令。
        let Some(gt) = segment.find('>') else {
            continue;
        };
        let Some(args) = segment[gt + 1..].trim_start().strip_prefix('(') else {
            continue;
        };
        let Some(quoted) = args.trim_start().strip_prefix('"') else {
            continue;
        };
        let Some(close) = quoted.find('"') else {
            continue;
        };
        let name = &quoted[..close];
        if !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            out.insert(name.to_string());
        }
    }
    out
}

#[test]
fn 命令提取忽略函数声明并识别真实调用() {
    let source = r#"
        async function call<T>(cmd: string): Promise<T> { return invoke<T>(cmd); }
        type PathKind = "mods" | "client";
        call<PathProbeResult>("probe_path", { path });
        call<void>("start_scan");
    "#;
    assert_eq!(
        frontend_commands(source),
        BTreeSet::from(["probe_path".to_string(), "start_scan".to_string()])
    );
}

/// 抽前端 `listen<...>("event-name")` 里的事件名。
fn frontend_events(source: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for segment in source.split("listen<").skip(1) {
        let Some(gt) = segment.find('>') else {
            continue;
        };
        let after = &segment[gt + 1..];
        let Some(open) = after.find('"') else {
            continue;
        };
        let quoted = &after[open + 1..];
        let Some(close) = quoted.find('"') else {
            continue;
        };
        out.insert(quoted[..close].to_string());
    }
    out
}

/// 已知的「后端有、前端故意不用」的命令。
///
/// 每加一个都必须写清理由——这个名单会让对应命令**跳过**下面的检查，
/// 所以它只登记有明确兼容理由的接口：
///
/// - `default_rules`：与 `rule_set_view` 完全等价的兼容别名，前端只用后者。
/// - `set_cache_ttl`：保留旧调用方的入口；当前前端通过统一配置队列保存，避免双写。
/// - `preview_output`、`apply_output`、`cancel_apply`：供兼容调用方使用；当前界面由扫描命令自动归档。
/// - `except_client_mod`：兼容已有的本地名单单条例外调用；当前界面不提供逐条例外入口。
///
/// ⚠ `report_frontend_ready` / `init_status` / `retry_init` 曾在这份名单里，
/// 理由是「Lead 在前端统一接线，包装稍后补上」。现在 `bridge.ts` 已经接上
/// （`reportFrontendReady` / `initStatus` / `retryInit`），所以把它们移出——
/// **留在名单里就等于放弃校验这三个命令的双向一致**，而它们正是启动链路
/// 与初始化重试的唯一通路。
const BACKEND_ONLY_INTENTIONAL: &[&str] = &[
    "default_rules",
    "set_cache_ttl",
    "preview_output",
    "apply_output",
    "cancel_apply",
    "except_client_mod",
];

#[test]
fn 前端调用的每个命令后端都注册了() {
    let Some(root) = project_root() else {
        eprintln!("跳过：找不到项目根（测试可能不在 cargo 工作目录下运行）");
        return;
    };

    let backend_src =
        read(&root.join("src-tauri/src/lib.rs")).expect("读不到 src-tauri/src/lib.rs");
    let frontend_src = read(&root.join("src/lib/bridge.ts")).expect("读不到 src/lib/bridge.ts");

    let backend = backend_commands(&backend_src);
    let frontend = frontend_commands(&frontend_src);

    assert!(
        !backend.is_empty(),
        "没能从 lib.rs 抽出任何命令——提取规则可能已与源码写法脱节，请检查本文件的 backend_commands"
    );
    assert!(
        !frontend.is_empty(),
        "没能从 bridge.ts 抽出任何命令——提取规则可能已与源码写法脱节，请检查本文件的 frontend_commands"
    );

    // 这是最关键的一条：前端调了但后端没注册 = 运行时一定失败。
    let missing: Vec<&String> = frontend.difference(&backend).collect();
    assert!(
        missing.is_empty(),
        "前端调用了后端未注册的命令：{missing:?}\n\
         这些调用在运行时必然失败（用户只会看到「点了没反应」）。\n\
         修法：在 src-tauri/src/lib.rs 的 generate_handler! 里补上，或删掉前端的调用。"
    );
}

#[test]
fn 后端注册的命令都在前端有对应包装或已登记为例外() {
    let Some(root) = project_root() else {
        return;
    };

    let backend_src =
        read(&root.join("src-tauri/src/lib.rs")).expect("读不到 src-tauri/src/lib.rs");
    let frontend_src = read(&root.join("src/lib/bridge.ts")).expect("读不到 src/lib/bridge.ts");

    let backend = backend_commands(&backend_src);
    let frontend = frontend_commands(&frontend_src);

    for name in BACKEND_ONLY_INTENTIONAL {
        assert!(backend.contains(*name), "兼容命令 {name} 必须保持注册");
        assert!(
            !frontend.contains(*name),
            "仅后端命令 {name} 不应有前端包装"
        );
    }

    let unused: Vec<&String> = backend
        .difference(&frontend)
        .filter(|name| !BACKEND_ONLY_INTENTIONAL.contains(&name.as_str()))
        .collect();

    assert!(
        unused.is_empty(),
        "后端注册了但前端从未调用的命令：{unused:?}\n\
         无害但会累积成死代码。二选一：\n\
         - 确认无用 → 从 generate_handler! 里删掉；\n\
         - 确认是预留接口 → 加进本测试的 BACKEND_ONLY_INTENTIONAL 并写明理由。"
    );
}

#[test]
fn 前端订阅的事件名与后端发送的一致() {
    let Some(root) = project_root() else {
        return;
    };

    let frontend_src = read(&root.join("src/lib/bridge.ts")).expect("读不到 src/lib/bridge.ts");

    // 后端事件可能分散在多个模块中，扫描整个 src 目录。
    let backend_src = read_all_rs(&root.join("src-tauri/src"));

    let subscribed = frontend_events(&frontend_src);
    assert!(
        !subscribed.is_empty(),
        "没能从 bridge.ts 抽出事件名，提取规则可能已失效"
    );

    for event in &subscribed {
        // 事件名在两个文件里都是字符串字面量，直接找引号包裹的形式。
        let needle = format!("\"{event}\"");
        assert!(
            backend_src.contains(&needle),
            "前端订阅了事件 {event:?}，但后端 src 目录里找不到这个字符串。\n\
             事件名两端硬编码，拼错不会报错——只会「永远收不到进度」。"
        );
    }
}

/// 递归读一个目录下所有 `.rs` 文件，拼成一个大字符串。
///
/// 用拼接而不是逐个检查：调用方只想做 `contains`，不需要知道在哪个文件里。
fn read_all_rs(dir: &std::path::Path) -> String {
    let mut out = String::new();
    let mut stack = vec![dir.to_path_buf()];

    while let Some(cur) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&cur) else {
            continue;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().and_then(|x| x.to_str()) == Some("rs")
                && let Ok(text) = std::fs::read_to_string(&p)
            {
                out.push_str(&text);
                out.push('\n');
            }
        }
    }

    out
}

#[test]
fn 保存配置保持参数与成功空值契约并严格传播错误() {
    let root = project_root().expect("找不到项目根");
    let backend = read(&root.join("src-tauri/src/commands/app.rs")).unwrap();
    let frontend = read(&root.join("src/lib/bridge.ts")).unwrap();
    let compact_backend: String = backend
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect();
    assert!(compact_backend.contains("pubfnsave_config(state:State<'_,AppState>,config:triage_config::Config,)->Result<(),String>"));
    assert!(
        backend.contains("state.try_mutate_config(|current| replace_settings(current, config))?")
    );
    assert!(frontend.contains("export function saveConfig(config: Config): Promise<void>"));
    assert!(frontend.contains("call<void>(\"save_config\", { config })"));
    let config = triage_config::Config::default();
    let payload = serde_json::json!({ "config": config });
    let decoded: triage_config::Config = serde_json::from_value(payload["config"].clone()).unwrap();
    assert_eq!(decoded.cache_ttl_secs, config.cache_ttl_secs);
    assert!(payload["config"]["overrides"].is_array());
}

/// 背景参数的字段名在前后端之间必须逐字一致。
///
/// ## 为什么需要这条
///
/// 命令参数走 Tauri 的 `rename_all`（默认 camelCase，本项目显式声明 snake_case），
/// 而**配置结构体**走 serde 的字段名，两者是**两套独立规则**。
/// 新增 `backdrop_blur` 时曾因为命令侧没声明 snake_case，
/// 前端传 `backdrop_blur`、后端等 `backdropBlur`，整个命令被拒——
/// 界面上没有任何提示，用户只看到「拖滑杆没反应」。
///
/// 这条测试把**序列化后的键名**钉死：任何人改字段名、或给结构体加
/// `rename_all`，这里立刻红。
#[test]
fn 背景配置的序列化键名保持下划线风格() {
    let bg = triage_config::BackgroundConfig {
        enabled: true,
        file: Some("C:/x/bg.png".into()),
        ..Default::default()
    };

    let json = serde_json::to_value(&bg).expect("序列化失败");
    let obj = json.as_object().expect("应当是对象");

    // 这些键名就是前端 `BackgroundConfig` 接口里的字段名。
    // 少一个、多一个、改成驼峰，前端就静默读不到值。
    for key in [
        "enabled",
        "file",
        "fit",
        "dim",
        "blur",
        "opacity",
        "backdrop_blur",
        "card_opacity",
    ] {
        assert!(
            obj.contains_key(key),
            "序列化结果里没有 {key:?}。\n实际键：{:?}\n\
             前端 BackgroundConfig 接口用的是下划线命名，字段名不一致会导致读不到值。",
            obj.keys().collect::<Vec<_>>()
        );
    }

    // `veil` 已按用户决定彻底删除，**不许再出现在序列化结果里**。
    // 少了这条断言，某个手写序列化实现可能把字段悄悄带回来，
    // 而前端按新类型解析时多一个未知键并不会报错——功能看起来「还在」。
    assert!(
        !obj.contains_key("veil"),
        "veil 已删除，序列化结果里不该再有它。实际键：{:?}",
        obj.keys().collect::<Vec<_>>()
    );

    assert_eq!(
        obj.len(),
        8,
        "字段数量变了。新增字段时记得同步前端 src/lib/types.ts 的 BackgroundConfig。"
    );
}

/// 前端实际传的参数名必须能被命令的 rename_all 规则接住。
///
/// ## 为什么需要这条
///
/// `#[tauri::command]` 默认 `rename_all = "camelCase"`：Rust 侧
/// `backdrop_blur` 对应的前端键是 `backdropBlur`。前端若照抄 Rust 的写法
/// 传 `backdrop_blur`，**反序列化失败、整个命令被拒**，
/// 界面没有任何提示——用户只会觉得「拖滑杆没反应」。
///
/// 这个 bug 真实发生过，就是「背景设置改不了」。
///
/// ## 它怎么验证
///
/// 直接构造**前端真实会发的 JSON**（键名从 `bridge.ts` 的
/// `updateBackgroundOptions` 类型字面量里抄，见下面常量），
/// 用 serde 反序列化进一个镜像结构体。
/// 镜像结构体必须与命令签名同形（字段名、类型一致），
/// 并且按命令注解的 rename_all 规则标注。
///
/// ⚠ 改命令签名时，**这个镜像结构体也要跟着改**——它存在的意义就是
/// 把「前端发的键」与「后端收的键」放在同一个编译单元里对照。
#[test]
fn 背景设置命令能接住前端实际发送的参数() {
    // 前端 src/lib/bridge.ts → updateBackgroundOptions 的入参键名。
    // 直接抄过来，**改前端时这里也要改**（否则这条测试失去意义）。
    let frontend_payload = serde_json::json!({
        "enabled": true,
        "fit": "cover",
        "dim": 0.28,
        "blur": 0.12,
        "opacity": 0.85,
        "backdrop_blur": 0.0,
        "card_opacity": 0.62
    });

    // 与命令签名同形的镜像。注解必须与 background.rs 里的一致。
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "snake_case")]
    #[allow(dead_code)]
    struct Payload {
        enabled: bool,
        fit: triage_config::BackgroundFit,
        dim: f32,
        blur: f32,
        opacity: f32,
        backdrop_blur: f32,
        card_opacity: f32,
    }

    let parsed: Result<Payload, _> = serde_json::from_value(frontend_payload);
    assert!(
        parsed.is_ok(),
        "前端发的键接不住：{:?}\n\
         说明 rename_all 规则与前端键名不一致——命令会在运行时被 Tauri 拒绝，\
         而界面上没有任何提示。",
        parsed.err()
    );
}

/* ───────────────────── 配置与权限文件的静态契约 ───────────────────── */

/// 读 `src-tauri/tauri.conf.json`。
///
/// 路径从 `CARGO_MANIFEST_DIR` 起算（cargo 跑测试时它指向 crate 根，
/// 也就是 `src-tauri/`），不依赖当前工作目录。
fn tauri_conf() -> serde_json::Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tauri.conf.json");
    let text = std::fs::read_to_string(&path).expect("读不到 tauri.conf.json");
    serde_json::from_str(&text).expect("tauri.conf.json 不是合法 JSON")
}

/// 读 `src-tauri/capabilities/default.json`。
fn capabilities() -> serde_json::Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("capabilities/default.json");
    let text = std::fs::read_to_string(&path).expect("读不到 capabilities/default.json");
    serde_json::from_str(&text).expect("capabilities/default.json 不是合法 JSON")
}

/// 生产窗口只连接 IPC、只加载本地图片；远端数据源由 Rust 请求。
#[test]
fn 生产_csp_仅允许实际使用的本地端点() {
    let conf = tauri_conf();
    let csp = conf["app"]["security"]["csp"]
        .as_str()
        .expect("缺少生产 CSP");
    for (directive, allowed) in [
        (
            "connect-src",
            vec!["'self'", "ipc:", "http://ipc.localhost"],
        ),
        ("img-src", vec!["'self'", "data:", "http://bg.localhost"]),
    ] {
        let actual: Vec<&str> = csp
            .split(';')
            .map(str::trim)
            .find(|part| part.split_whitespace().next() == Some(directive))
            .expect("缺少受保护指令")
            .split_whitespace()
            .skip(1)
            .collect();
        assert_eq!(
            actual, allowed,
            "{directive} 不得放行未使用的第三方或通配端点"
        );
    }
    assert!(!csp.contains("'unsafe-eval'"));
}

/// `devCsp` 必须存在，并且额外允许 Vite 的 HMR 端口与 `'unsafe-eval'`。
///
/// 开发时 Vite 走 5273 端口的 WebSocket 做热更新，还用 `eval` 做模块包装。
/// 少了这两项，`npm run app:dev` 会白屏——而生产构建正常，
/// 所以这类问题只在开发时出现，最容易让人怀疑「后端改坏了」。
#[test]
fn dev_csp_允许_vite_开发所需() {
    let conf = tauri_conf();
    let dev = conf["app"]["security"]["devCsp"]
        .as_str()
        .expect("tauri.conf.json 里没有 app.security.devCsp");

    assert!(
        dev.contains("http://localhost:5273"),
        "devCsp 的 connect-src 必须允许 Vite dev server：{dev}"
    );
    assert!(
        dev.contains("ws://localhost:5273"),
        "devCsp 必须允许 Vite 的 HMR WebSocket：{dev}"
    );
    assert!(
        dev.contains("'unsafe-eval'"),
        "devCsp 必须允许 'unsafe-eval'（Vite 开发模式的模块包装）：{dev}"
    );
}

/// 两个 CSP 都必须保留背景图协议与几条基线指令。
///
/// `img-src` 少了 `http://bg.localhost`，自定义背景图会**静默不显示**——
/// 这正是第四轮踩过的坑（当时是 CSP 里没加这个域名）。
#[test]
fn 两个_csp_都保留背景协议与基线指令() {
    let conf = tauri_conf();
    let security = &conf["app"]["security"];

    for key in ["csp", "devCsp"] {
        let csp = security[key].as_str().unwrap_or_else(|| {
            panic!("tauri.conf.json 里没有 app.security.{key}");
        });

        assert!(
            csp.contains("img-src 'self' data: http://bg.localhost"),
            "{key} 的 img-src 丢了背景图协议，自定义背景会静默不显示：{csp}"
        );

        for directive in [
            "object-src 'none'",
            "base-uri 'none'",
            "frame-src 'none'",
            "frame-ancestors 'none'",
            "form-action 'none'",
        ] {
            assert!(
                csp.contains(directive),
                "{key} 里缺少 {directive:?}——这几条是基线，不能为了省事删掉：{csp}"
            );
        }
    }

    assert_eq!(
        security["freezePrototype"], true,
        "freezePrototype 必须保持开启"
    );
}

/// 主窗口必须是 `visible: false`，并且权限里补了 show / is-visible。
///
/// ## 这两条必须一起守
///
/// 窗口改成隐藏创建是为了消除启动白闪。但「隐藏」本身会带来两个新失败面：
///
/// 1. 前端调 `show()` 时**需要 `core:window:allow-show`**——少了它，
///    `getCurrentWindow().show()` 被 ACL 拒绝，窗口永久隐藏。
///    用户看到的是「双击没反应」，日志里只写着「程序已启动」。
/// 2. 3 秒兜底要查 `is_visible()`，需要 `core:window:allow-is-visible`；
///    少了它，兜底逻辑自己也会失败——而这恰恰是最后的保险。
///
/// 所以「visible: false」与「两条权限」是一个整体，缺任何一角都会
/// 变成「程序起来了但什么都不显示」。
#[test]
fn 启动隐藏窗口与配套权限必须同时存在() {
    let conf = tauri_conf();
    let windows = conf["app"]["windows"]
        .as_array()
        .expect("配置里没有 app.windows");

    let main = windows
        .iter()
        .find(|w| w["label"] == "main")
        .expect("找不到 label 为 main 的窗口");

    assert_eq!(
        main["visible"], false,
        "主窗口必须是 visible: false（消除启动白闪），\
         配套的 3 秒兜底与 report_frontend_ready 才成立"
    );

    let caps = capabilities();
    let perms: Vec<&str> = caps["permissions"]
        .as_array()
        .expect("capabilities 里没有 permissions")
        .iter()
        .filter_map(|v| v.as_str())
        .collect();

    for needed in ["core:window:allow-show", "core:window:allow-is-visible"] {
        assert!(
            perms.contains(&needed),
            "capabilities/default.json 缺少 {needed:?}。\n\
             少了它：前端 show() 被 ACL 拒绝 → 窗口永久隐藏；\
             或 3 秒兜底查不到可见性 → 最后的保险也失效。\n\
             现有权限：{perms:?}"
        );
    }

    // 交互权限保留。关闭和销毁由后端检查任务状态后执行，前端不得绕过关闭保护。
    for existing in [
        "core:window:allow-minimize",
        "core:window:allow-maximize",
        "core:window:allow-unmaximize",
        "core:window:allow-toggle-maximize",
        "core:window:allow-is-maximized",
        "core:window:allow-start-dragging",
        "core:window:allow-start-resize-dragging",
        "core:window:allow-internal-toggle-maximize",
    ] {
        assert!(
            perms.contains(&existing),
            "既有的窗口权限 {existing:?} 被删掉了——那是之前真实踩过的问题"
        );
    }

    for forbidden in ["core:window:allow-close", "core:window:allow-destroy"] {
        assert!(
            !perms.contains(&forbidden),
            "前端不应直接取得 {forbidden:?}；窗口销毁必须通过后端关闭保护"
        );
    }
}

/// 启动与前端诊断入口必须注册进 `generate_handler!`。
///
/// `ipc_contract` 的通用检查只验证「前端调的命令后端有」与「后端命令前端有包装
/// 或已登记例外」，它**不会**发现「函数写了但忘了注册」——
/// 那种情况下命令存在、编译通过、测试全绿，只有运行时才会「命令不存在」。
#[test]
fn 启动与前端诊断命令都已注册() {
    let root = project_root().expect("找不到项目根");
    let backend_src =
        read(&root.join("src-tauri/src/lib.rs")).expect("读不到 src-tauri/src/lib.rs");
    let registered = backend_commands(&backend_src);

    for name in [
        "report_frontend_ready",
        "report_frontend_error",
        "init_status",
        "retry_init",
    ] {
        assert!(
            registered.contains(name),
            "{name} 没有注册进 generate_handler!。\n\
             函数写了但没注册的表现是：编译通过、测试全绿，\
             运行时前端一调就报「命令不存在」。\n\
             已注册：{registered:?}"
        );
    }
}

/// 日志必须同时产出人类可读与 JSONL 两个文件。
///
/// 这条守的是「双输出」这个契约本身：只留一个文件也能编译、也能跑，
/// 但排障能力会少一半——用户能看懂 `.log`，自动化工具需要 `.jsonl`。
#[test]
fn 日志模块声明了双文件输出() {
    let root = project_root().expect("找不到项目根");
    let src = read(&root.join("src-tauri/src/logging.rs")).expect("读不到 logging.rs");

    assert!(
        src.contains("\"modtriage.log\""),
        "logging.rs 里找不到人类可读日志的文件名"
    );
    assert!(
        src.contains("\"modtriage.jsonl\""),
        "logging.rs 里找不到 JSONL 日志的文件名"
    );
    assert!(
        src.contains(".json()"),
        "logging.rs 里没有调用 `.json()`——JSONL 层没接上"
    );
}

/// 旧配置里残留的 `veil` 键不能让整份配置读不出来。
///
/// 用户机器上的 `config.json` 是上一版写的，里面还带着 `veil`。
/// 新版本删掉了这个字段，靠 serde「忽略未知字段」的默认行为兼容。
/// 这条测试的价值在于**钉死「不许给结构体加 `deny_unknown_fields`」**——
/// 加了之后升级用户会静默回落到默认配置，数据源开关与覆写表全部丢失，
/// 而界面上只会表现为「更新完设置都没了」，没有任何报错。
#[test]
fn 带_veil_的旧配置仍能读出整份_config() {
    let old = r#"{
        "version": 2,
        "ui": {
            "theme": "light",
            "density": "compact",
            "surface": "refined",
            "first_run_done": true,
            "background": {
                "enabled": true,
                "file": "C:/data/background/abc.png",
                "fit": "tile",
                "dim": 0.42,
                "blur": 0.55,
                "opacity": 0.72,
                "backdrop_blur": 0.28,
                "veil": 0.62
            }
        }
    }"#;

    let cfg: triage_config::Config =
        serde_json::from_str(old).expect("带 veil 的旧配置必须能读，不能被拒绝");

    // 用户的偏好不能被一个已删除的字段连带弄丢
    assert_eq!(cfg.ui.theme, triage_config::Theme::Light);
    // ⚠ 这份旧配置里 `surface` 是 `"refined"`（极早期的一档）。
    // 它能读出来、并且迁移成「毛玻璃 + 开玻璃」，正是这条测试要守住的东西：
    // 旧枚举值必须兼容解析，避免升级后被判为配置故障并阻止正常保存。
    //
    // ⚠ 迁移目标是毛玻璃（而不是纯色）：`refined` 当初就是玻璃语义，
    // 把它迁成纯色会让这批用户停在一个界面上没有出口的状态。
    let mut cfg = cfg;
    assert_eq!(
        cfg.ui.surface,
        Some(triage_config::SurfaceStyle::Refined),
        "先确认旧字段被真实解析出来"
    );
    triage_config::migrate_surface(&mut cfg.ui);
    assert_eq!(
        cfg.ui.material,
        triage_config::Material::Frosted,
        "旧值必须迁移成毛玻璃"
    );
    assert!(cfg.ui.glass, "旧值必须保留玻璃（不能被迁成纯色）");
    assert!(cfg.ui.surface.is_none(), "迁移后旧字段必须被清掉");
    assert!(cfg.ui.first_run_done);
    assert!(cfg.ui.background.enabled);
    assert_eq!(cfg.ui.background.fit, triage_config::BackgroundFit::Tile);
    assert!((cfg.ui.background.dim - 0.42).abs() < 1e-6);
}

/// `UiConfig` 的序列化键名必须与前端 `types.ts` 逐字一致。
///
/// ## 为什么需要这条
///
/// `ui.allow_drag_drop` 曾经只存在于前端 `types.ts`：设置页的开关写进
/// 前端状态、`save_config` 序列化时被 serde 当成**未知字段忽略**，
/// 落盘即丢，重启后回到默认值。表现是「开关一开一关，重启就变回去了」，
/// 而没有任何报错。
///
/// 之前只有 `BackgroundConfig` 有这种键名契约测试，`UiConfig` 没有——
/// 于是那个字段的缺失一路没人发现。这条补上同一个保护。
#[test]
fn 界面配置的序列化键名与前端一致() {
    let ui = triage_config::UiConfig::default();
    let json = serde_json::to_value(&ui).expect("序列化失败");
    let obj = json.as_object().expect("应当是对象");

    // 这些键名就是前端 `src/lib/types.ts` 的 `UiConfig` 接口字段。
    // 少一个、多一个、改成驼峰，前端就静默读不到值。
    //
    // ⚠ `surface` 是**旧字段**，新版已换成 `skin` + `material` + `glass`。
    // 它现在只在读老配置时出现（`skip_serializing_if = "Option::is_none"`），
    // 新配置里**不该**再有这个键——所以这里断言它不存在。
    for key in [
        "theme",
        "density",
        "skin",
        "material",
        "glass",
        "background",
        "first_run_done",
        "allow_drag_drop",
    ] {
        assert!(
            obj.contains_key(key),
            "序列化结果里没有 {key:?}。\n实际键：{:?}\n\
             前端 UiConfig 接口用的是下划线命名，字段名不一致会导致读不到值。",
            obj.keys().collect::<Vec<_>>()
        );
    }
    assert!(
        !obj.contains_key("surface"),
        "新配置不应再写出旧的 surface 键，实际键：{:?}",
        obj.keys().collect::<Vec<_>>()
    );

    // 拖放默认开启：这是「选目录」最省事的方式
    assert_eq!(
        obj.get("allow_drag_drop")
            .and_then(serde_json::Value::as_bool),
        Some(true),
        "拖放应当默认开启"
    );

    // 反序列化也要能接住：前端传回来的键名必须能被读进去
    let back: triage_config::UiConfig =
        serde_json::from_value(json).expect("自己序列化的结果必须能读回");
    assert!(back.allow_drag_drop);
}

/* ───────────────────── 共享数据模型的字段契约 ───────────────────── */

/// 读前端共享类型声明 `src/lib/types.ts`。
fn types_ts() -> String {
    let root = project_root().expect("找不到项目根，无法校验前端类型");
    read(&root.join("src/lib/types.ts")).expect("读不到 src/lib/types.ts")
}

/// 抽出 TypeScript 接口里声明的字段名。
///
/// 只处理本项目实际使用的写法：`export interface X {` 之后一行一个字段，
/// 字段前可以有 JSDoc 或行注释。这里刻意不引入 TS 解析器——只需要字段名，
/// 而多一个依赖会让「契约测试」本身也需要维护。
fn ts_interface_fields(source: &str, name: &str) -> BTreeSet<String> {
    let needle = format!("export interface {name}");
    let Some(start) = source.find(&needle) else {
        panic!("src/lib/types.ts 里找不到 `{needle}`");
    };
    let rest = &source[start..];
    let Some(open) = rest.find('{') else {
        panic!("interface {name} 没有字段块");
    };

    let mut fields = BTreeSet::new();
    let mut in_comment = false;
    for line in rest[open + 1..].lines() {
        let line = line.trim();
        if in_comment {
            if line.contains("*/") {
                in_comment = false;
            }
            continue;
        }
        if line.starts_with("/*") {
            in_comment = !line.contains("*/");
            continue;
        }
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        if line == "}" {
            break;
        }
        let field: String = line
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        assert!(
            !field.is_empty(),
            "无法从这一行解析出字段名：{line:?}（interface {name}）"
        );
        fields.insert(field);
    }
    assert!(!fields.is_empty(), "interface {name} 没解析出任何字段");
    fields
}

/// 序列化结果里的对象键名集合。
fn serialized_keys<T: serde::Serialize>(value: &T) -> BTreeSet<String> {
    let json = serde_json::to_value(value).expect("序列化失败");
    json.as_object()
        .expect("序列化结果应当是对象")
        .keys()
        .cloned()
        .collect()
}

/// 断言两边的字段集合完全一致，并把差异指明到具体字段。
fn assert_same_fields(actual: BTreeSet<String>, expected: BTreeSet<String>, label: &str) {
    let 前端独有: Vec<&String> = expected.difference(&actual).collect();
    let 后端独有: Vec<&String> = actual.difference(&expected).collect();
    assert!(
        前端独有.is_empty() && 后端独有.is_empty(),
        "{label} 的前后端字段不一致：\n\
         · 前端声明了但后端从不序列化（界面永远读不到）：{前端独有:?}\n\
         · 后端序列化了但前端没声明（按前端类型重建时会被静默丢掉）：{后端独有:?}\n\
         修法：让 src/lib/types.ts 与对应的 Rust 结构体逐字段对齐。"
    );
}

/// 一个字段全部有值的示例档案，用来固定 serde 的真实输出键名。
fn 示例档案() -> triage_core::ModProfile {
    triage_core::ModProfile {
        id: "示例".into(),
        file_name: "示例.jar".into(),
        file_path: "D:/mods/示例.jar".into(),
        file_size: 1024,
        file_sha256: Some("0".repeat(64)),
        loader: triage_core::Loader::Fabric,
        metadata_origin: Some("fabric.mod.json".into()),
        descriptor_read: true,
        warnings: Vec::new(),
        mod_id: "example".into(),
        display_name: "示例模组".into(),
        description: String::new(),
        version: "1.0.0".into(),
        declared_environment: None,
        entrypoints: Vec::new(),
        dependency_sides: Vec::new(),
        depends_on: vec!["fabric-api".into()],
        dependency_details: Vec::new(),
        bundled_mods: Vec::new(),
        provides: vec!["fabric".into()],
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
    }
}

/// 模组档案的序列化键名必须与前端 `types.ts` 的 `ModProfile` 逐字一致。
///
/// ## 为什么需要这条
///
/// 同一份数据结构被手写了两遍：Rust 侧 `crates/triage-core/src/model.rs`，
/// 前端 `src/lib/types.ts`。后端加了字段而前端没加，界面读不到；
/// 前端按自己的类型重建对象再写回，后端收不到的字段会被静默丢掉。
/// `depends_on` 与 `provides` 就这样漏过一次：它们参与依赖救援
/// （`mod_id ∪ provides` 才是完整匹配面），前端却从未声明。
///
/// 这里**不维护第三份字段清单**，而是直接读 `types.ts` 抽字段名，
/// 与 serde 的真实输出逐键比对：任何一边增删字段，这条测试立刻红。
#[test]
fn 模组档案的序列化键名与前端类型一致() {
    let actual = serialized_keys(&示例档案());
    let expected = ts_interface_fields(&types_ts(), "ModProfile");
    assert_same_fields(actual, expected, "ModProfile");
}

/// 服务端构建配置的序列化键名必须与前端 `types.ts` 的 `ServerBuildConfig` 一致。
///
/// ## 为什么需要这条
///
/// `copy_specs` 曾经只存在于 Rust 侧：前端接口只声明了 6 个字段。
/// 读配置时它靠 `structuredClone` 侥幸保住，但**只要有人按前端类型重建
/// `server` 配置**（恢复默认、迁移、组装请求），`copy_specs` 就会变成空数组，
/// 后端 `effective_specs()` 随之回落到 `copy_dirs`——复制集合静默改变，
/// 界面上看不出任何差异。这是同一类缺口第二次出现。
#[test]
fn 服务端构建配置的序列化键名与前端类型一致() {
    let config = triage_config::ServerBuildConfig::default();
    let json = serde_json::to_value(&config).expect("序列化失败");

    assert_same_fields(
        serialized_keys(&config),
        ts_interface_fields(&types_ts(), "ServerBuildConfig"),
        "ServerBuildConfig",
    );

    // 字段存在还不够：`copy_specs` 必须真的出现在序列化结果里并参与生效规格，
    // 否则前端「看得见、写了没用」。
    assert!(
        json.get("copy_specs")
            .is_some_and(serde_json::Value::is_array),
        "服务端构建配置必须序列化 copy_specs 数组，实际：{json}"
    );

    let back: triage_config::ServerBuildConfig =
        serde_json::from_value(json).expect("自己序列化的结果必须能读回");
    assert_eq!(back.copy_specs, config.copy_specs);

    // 规格本身的字段名同样要和前端 `CopySpec` 对齐。
    let spec = triage_config::CopySpec::from_dir_name("config");
    assert_same_fields(
        serialized_keys(&spec),
        ts_interface_fields(&types_ts(), "CopySpec"),
        "CopySpec",
    );
}

/// JVM 预设必须来自前端共享的 `src/lib/jvm-policy.json` 并完整展开。
///
/// 原来这条检查写在前端测试里，靠匹配 `include_str!` 与 `out.extend(...)` 的
/// 源码字符串证明「前后端共用同一份策略」——改个换行或提取变量就会误红，
/// 而它其实一行行为都没验证。这里换成真正的契约断言：
///
/// 1. 后端 `expand()` 展开出的 G1GC 参数必须**逐项等于**仓库里的 JSON
///    （后端用 `include_str!` 内嵌同一份文件，所以这同时守住「别再抄一份常量」）；
/// 2. 关掉预设时不带任何 G1GC 参数，用户追加参数始终排在最后。
#[test]
fn jvm_预设来自前端共享策略声明且完整展开() {
    let root = project_root().expect("找不到项目根");
    let text = read(&root.join("src/lib/jvm-policy.json")).expect("读不到 src/lib/jvm-policy.json");
    let policy: serde_json::Value =
        serde_json::from_str(&text).expect("jvm-policy.json 不是合法 JSON");
    let declared: Vec<String> = policy["g1gc_args"]
        .as_array()
        .expect("jvm-policy.json 缺少 g1gc_args 数组")
        .iter()
        .map(|value| value.as_str().expect("g1gc_args 必须是字符串").to_string())
        .collect();
    assert!(!declared.is_empty(), "共享的 G1GC 参数不该是空表");

    let jvm = triage_config::JvmConfig {
        xms: "2G".into(),
        xmx: "4G".into(),
        use_preset: true,
        extra_args: vec!["-D测试=中文".into()],
    };
    let args = jvm.expand();
    assert_eq!(args[0], "-Xms2G");
    assert_eq!(args[1], "-Xmx4G");
    assert_eq!(
        &args[2..2 + declared.len()],
        declared.as_slice(),
        "后端展开的 G1GC 参数与 src/lib/jvm-policy.json 不一致"
    );
    assert_eq!(
        args.len(),
        2 + declared.len() + 1,
        "展开顺序：堆 → 预设 → 用户追加"
    );
    assert_eq!(args.last().map(String::as_str), Some("-D测试=中文"));

    let without_preset = triage_config::JvmConfig {
        use_preset: false,
        ..jvm
    };
    assert_eq!(
        without_preset.expand(),
        vec![
            "-Xms2G".to_string(),
            "-Xmx4G".to_string(),
            "-D测试=中文".to_string()
        ],
        "关掉预设时不该带任何 G1GC 参数"
    );
}
