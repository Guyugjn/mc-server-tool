use super::{
    app::{reset_data_dirs, reset_data_files},
    build::*,
    cache::*,
    output::remember_output_paths,
    rules::*,
    scan::{ScanResult, record_scan_save_failure, scan_task_concurrency},
};
use crate::{output::OutputPlan, store::SavedResult};
use std::path::PathBuf;
use triage_core::{ScanSummary, SideRequirement, rules::RuleSet};

#[test]
fn 配置复制取消必须返回中断而非成功计数() {
    let root = 临时目录("config_cancel_contract");
    let client = root.join("client");
    let source = client.join("config");
    let output = root.join("out");
    std::fs::create_dir_all(&source).unwrap();
    std::fs::create_dir_all(&output).unwrap();
    std::fs::write(source.join("a.toml"), b"a=1").unwrap();
    let spec = triage_config::copyspec::from_dir_names(&["config".to_owned()]).remove(0);
    let result = copy_spec_tree(
        &source,
        &output.join("config"),
        &spec,
        &|| true,
        &client,
        &output,
    );
    assert!(result.is_err(), "取消不能被解释成复制完成：{result:?}");
    assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::Interrupted);
    assert!(!output.join("config/a.toml").exists());
    assert_eq!(std::fs::read(source.join("a.toml")).unwrap(), b"a=1");
    std::fs::remove_dir_all(root).unwrap();
}

fn 受控安装器(
    request: crate::installer::InstallRequest<'_>,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send + '_>> {
    Box::pin(async move {
        let mode = request.loader_version.unwrap_or("healthy");
        let mode = mode.strip_suffix("_zip").unwrap_or(mode);
        std::fs::write(
            request.out_dir.join("fabric-server-launch.jar"),
            b"controlled",
        )
        .unwrap();
        std::fs::write(request.out_dir.join("mode"), mode).unwrap();
        if mode == "bad_log" {
            std::fs::create_dir(request.out_dir.join("启动验证日志.txt")).unwrap();
        }
        if mode == "preexisting" {
            std::fs::write(request.out_dir.join("eula.txt"), "# 保留注释\neula=true\n").unwrap();
            std::fs::write(
                request.out_dir.join("server.properties"),
                "spawn-protection=31\ncustom-setting=keep\nserver-port=1\n",
            )
            .unwrap();
            std::fs::write(request.out_dir.join("user_jvm_args.txt"), "-Xmx1234M\n").unwrap();
            std::fs::write(request.out_dir.join("variables.txt"), "XMX=1234M\n").unwrap();
        }
        Ok(())
    })
}

async fn 运行受控构建(
    mode: &str,
    cancel_stage: Option<&str>,
    verify: bool,
    check: bool,
) -> (Result<BuildResult, String>, Vec<String>, PathBuf) {
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    };
    let root = 临时目录(&format!(
        "controlled_build_{mode}_{verify}_{check}_{}",
        cancel_stage.unwrap_or("none")
    ));
    let client = root.join("client");
    std::fs::create_dir_all(client.join("config")).unwrap();
    std::fs::create_dir_all(client.join("mods")).unwrap();
    std::fs::write(client.join("config/a.toml"), b"keep=1").unwrap();
    let out = root.join("out");
    let mut json = 构建请求_json();
    json["client_root"] = serde_json::json!(client);
    json["out_dir"] = serde_json::json!(out);
    json["java_path"] = serde_json::json!(crate::launch::controlled_process::java());
    json["game_version"] = serde_json::json!("1.20.1");
    json["loader_version"] = serde_json::json!(mode);
    json["copy_dirs"] = serde_json::json!(["config"]);
    json["copy_dirs_resolved"] = serde_json::json!(true);
    json["accept_eula"] = serde_json::json!(true);
    json["verify_launch"] = serde_json::json!(verify);
    json["check_launch"] = serde_json::json!(check);
    json["zip_after"] = serde_json::json!(mode.ends_with("_zip"));
    json["properties"]["port"] = serde_json::json!(25577);
    let mut request: BuildRequest = serde_json::from_value(json).unwrap();
    request.jar_digests = Some(std::collections::BTreeMap::new());
    request.server_mods_resolved = true;
    let cancelled = Arc::new(AtomicBool::new(false));
    let cancel_flag = cancelled.clone();
    let stages = Arc::new(Mutex::new(Vec::new()));
    let events = stages.clone();
    let cancel_stage = cancel_stage.map(str::to_owned);
    let emit = move |stage: BuildStage| {
        let kind = serde_json::to_value(stage).unwrap()["kind"]
            .as_str()
            .unwrap()
            .to_owned();
        if cancel_stage.as_deref() == Some(kind.as_str()) {
            cancelled.store(true, Ordering::SeqCst);
        }
        events.lock().unwrap().push(kind);
    };
    let result = build_server_inner_with_services(
        request,
        emit,
        Arc::new(|_| {}),
        1,
        Arc::new(move || cancel_flag.load(Ordering::SeqCst)),
        None,
        BuildServices {
            install: 受控安装器,
            launch_budget: Some(if mode == "timeout" {
                std::time::Duration::from_millis(700)
            } else {
                std::time::Duration::from_secs(10)
            }),
        },
    )
    .await;
    let recorded = stages.lock().unwrap().clone();
    (result, recorded, root)
}

#[tokio::test]
async fn 生产编排_预建配置保留且首次默认补齐后仍做二次验证() {
    for mode in ["healthy", "preexisting"] {
        let (result, stages, root) = 运行受控构建(mode, None, true, false).await;
        let result = result.unwrap_or_else(|e| panic!("生产编排失败：{e}"));
        assert!(result.launch_verified);
        assert!(!result.launch_failed);
        assert!(result.diagnosis.is_none(), "健康启动不能生成失败诊断");
        let out = root.join("out");
        assert_eq!(
            std::fs::read_to_string(out.join("runs")).unwrap(),
            "2",
            "不能将二次启动退化为无验证"
        );
        for n in [1, 2] {
            assert!(
                out.join(format!("stopped-{n}")).is_file(),
                "两次启动都必须优雅stop"
            );
        }
        let second = std::fs::read_to_string(out.join("properties-2")).unwrap();
        assert!(second.contains("server-port=25577"));
        assert!(second.contains(if mode == "healthy" {
            "spawn-protection=16"
        } else {
            "spawn-protection=31"
        }));
        if mode == "preexisting" {
            assert!(second.contains("custom-setting=keep"));
            assert_eq!(
                std::fs::read_to_string(out.join("eula.txt")).unwrap(),
                "# 保留注释\neula=true\n"
            );
            assert_eq!(
                std::fs::read_to_string(out.join("user_jvm_args.txt")).unwrap(),
                "-Xmx1234M\n"
            );
            assert_eq!(
                std::fs::read_to_string(out.join("variables.txt")).unwrap(),
                "XMX=1234M\n"
            );
        }
        assert_eq!(stages.last().map(String::as_str), Some("done"));
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[tokio::test]
async fn 生产编排_首轮次轮失败和超时均返回诊断而非完成() {
    for (mode, verify, check) in [
        ("fail", true, false),
        ("fail_second", false, true),
        ("timeout", true, false),
    ] {
        let (result, stages, root) = 运行受控构建(mode, None, verify, check).await;
        let result = result.unwrap_or_else(|e| panic!("业务失败应返回诊断：{e}"));
        assert!(result.launch_failed);
        assert!(!result.launch_verified);
        let diagnosis = result.diagnosis.unwrap();
        assert_ne!(diagnosis.log_text, "", "失败诊断必须保留实际日志");
        assert!(std::path::Path::new(result.launch_log.as_ref().unwrap()).is_file());
        if mode == "timeout" {
            assert!(diagnosis.summary.contains("没有报告就绪"));
        } else {
            assert_eq!(diagnosis.kind, "MissingDependency");
            assert!(diagnosis.log_text.contains("examplelib"));
        }
        assert!(stages.iter().any(|s| s == "failed"));
        assert!(!stages.iter().any(|s| s == "done"));
        assert_eq!(
            std::fs::read_to_string(root.join("out/runs")).unwrap(),
            if mode == "fail_second" { "2" } else { "1" }
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[tokio::test]
async fn 生产编排_配置复制中取消不会写后续脚本清单或完成() {
    let (result, stages, root) = 运行受控构建("healthy", Some("copy-configs"), false, false).await;
    assert!(result.is_err());
    assert!(result.err().unwrap().contains("取消"));
    for kind in [
        "write-scripts",
        "first-launch",
        "verify-launch",
        "packaging",
        "done",
    ] {
        assert!(!stages.iter().any(|s| s == kind), "取消后不可继续{kind}");
    }
    for name in [
        "eula.txt",
        "server.properties",
        "manifest.json",
        crate::scripts::BAT_NAME,
    ] {
        assert!(!root.join("out").join(name).exists(), "取消后不再写{name}");
    }
    assert_eq!(
        std::fs::read(root.join("client/config/a.toml")).unwrap(),
        b"keep=1"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn 生产编排_日志基础设施失败与启动取消仍返回错误() {
    for (mode, cancel_stage) in [
        ("bad_log", None),
        ("healthy", Some("first-launch")),
        ("healthy", Some("verify-launch")),
    ] {
        let (result, stages, root) = 运行受控构建(mode, cancel_stage, true, false).await;
        let error = result
            .err()
            .expect("基础设施错误和用户取消不得转为成功结果");
        assert!(
            error.contains(if mode == "bad_log" {
                "日志"
            } else {
                "取消"
            }),
            "实际：{error}"
        );
        assert!(!stages.iter().any(|stage| stage == "done"));
        assert_eq!(stages.last().map(String::as_str), Some("failed"));
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[tokio::test]
async fn 生产编排_失败打包后压缩包收尾保留可打开的日志诊断() {
    let (result, stages, root) = 运行受控构建("fail_zip", None, true, false).await;
    let mut result = result.unwrap();
    assert!(result.launch_failed);
    assert!(std::path::Path::new(result.zip_path.as_ref().unwrap()).is_file());
    let staging = root.join("out");
    let output = root.join("delivery");
    finalize_zip_only_result(&mut result, &staging, &output).unwrap();
    let log = result.launch_log.as_ref().unwrap();
    assert!(std::path::Path::new(log).is_file());
    assert_eq!(&result.diagnosis.as_ref().unwrap().log_path, log);
    assert!(
        result
            .warnings
            .iter()
            .any(|warning| warning.contains("临时文件保留"))
    );
    assert_eq!(stages.last().map(String::as_str), Some("failed"));
    assert!(!stages.iter().any(|stage| stage == "done"));
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn 生产编排_首轮次轮零码无就绪均不能被后续启动掩盖() {
    for mode in ["zero_first", "zero_second"] {
        let (result, stages, root) = 运行受控构建(mode, None, true, false).await;
        let result = result.unwrap();
        assert!(result.launch_failed, "{mode}零码退出但无Done仍必须失败");
        assert!(!result.launch_verified);
        let diagnosis = result.diagnosis.unwrap();
        assert!(diagnosis.summary.contains("退出码 0"));
        assert!(
            diagnosis
                .log_text
                .contains("startup ended before readiness")
        );
        assert!(std::path::Path::new(result.launch_log.as_ref().unwrap()).is_file());
        assert_eq!(
            std::fs::read_to_string(root.join("out/runs")).unwrap(),
            if mode == "zero_first" { "1" } else { "2" }
        );
        if mode == "zero_first" {
            assert!(
                !stages.iter().any(|stage| stage == "verify-launch"),
                "首轮失败后不可再启动第二轮"
            );
        }
        assert_eq!(stages.last().map(String::as_str), Some("failed"));
        assert!(!stages.iter().any(|stage| stage == "done"));
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn 出厂重置包含学习名单且保留日志() {
    let files = reset_data_files();
    assert!(files.contains(&crate::clientlist::LIST_FILE_NAME));
    assert!(files.contains(&"config.json"));
    assert!(files.contains(&"last-result.json"));
    assert!(!files.contains(&"logs"));
    assert!(reset_data_dirs().contains(&"background"));
    assert!(
        !reset_data_dirs().contains(&"cache"),
        "清空缓存后保留根目录，原客户端后续仍可落盘"
    );
}

#[test]
fn 保存失败的扫描仍返回结果与明确警告() {
    let mut result = ScanResult {
        run_id: 1,
        profiles: vec![],
        summary: ScanSummary::default(),
        cancelled: false,
        partial: false,
        finished_at: "现在".into(),
        directory: "模组".into(),
        warnings: vec![],
    };
    record_scan_save_failure(&mut result, &"磁盘已满");
    assert_eq!(result.warnings.len(), 1);
    assert!(result.warnings[0].contains("磁盘已满"));
    assert!(result.warnings[0].contains("关闭前请导出"));
    let value = serde_json::to_value(result).unwrap();
    assert!(value["warnings"][0].as_str().unwrap().contains("当前窗口"));
}

#[test]
fn 配置与构建使用同一复制规格契约() {
    for dirs in [vec![], vec!["自定义".to_string()]] {
        let config = triage_config::ServerBuildConfig {
            copy_dirs: dirs.clone(),
            ..Default::default()
        };
        let mut json = 构建请求_json();
        json["copy_dirs"] = serde_json::json!(dirs);
        json["copy_dirs_resolved"] = serde_json::json!(true);
        let req = serde_json::from_value(json).unwrap();
        assert_eq!(build_copy_specs(&req), config.effective_specs());
    }
}

#[test]
fn 扫描任务容量覆盖启用来源设定() {
    let mut config = triage_config::Config::default();
    config.scan.concurrency = 2;
    let ids = vec!["mcmod".to_string(), "modrinth".to_string()];
    assert_eq!(scan_task_concurrency(&config, &ids), 4);
    config
        .sources
        .iter_mut()
        .find(|s| s.id == "modrinth")
        .unwrap()
        .concurrency = Some(10);
    assert_eq!(scan_task_concurrency(&config, &ids), 10);
    config
        .sources
        .iter_mut()
        .find(|s| s.id == "modrinth")
        .unwrap()
        .concurrency = Some(99);
    assert_eq!(scan_task_concurrency(&config, &ids), 12);
    assert_eq!(scan_task_concurrency(&config, &["mcmod".to_string()]), 2);
}

#[test]
fn 复制完成时保留期间修改的输出路径() {
    let original = triage_config::PathConfig::default();
    let mut paths = original.clone();
    let plan = OutputPlan {
        mods_dir: "mods".into(),
        mode: triage_config::OutputMode::Subdir,
        server_dir: "旧服务端".into(),
        client_dir: "旧客户端".into(),
        pending_dir: "旧待确认".into(),
        overwrite: false,
        dry_run: false,
    };
    paths.server_out_dir = Some("新目标".into());
    remember_output_paths(&mut paths, &original, &plan);
    assert_eq!(paths.server_out_dir.as_deref(), Some("新目标"));
    assert_eq!(paths.client_out_dir, None);

    let mut unchanged = original.clone();
    remember_output_paths(&mut unchanged, &original, &plan);
    assert_eq!(unchanged.server_out_dir.as_deref(), Some("旧服务端"));
}

fn 临时目录(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("modtriage_cmd_{}_{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn 构建请求_json() -> serde_json::Value {
    serde_json::json!({
        "client_root": std::env::temp_dir().join("modtriage_测试客户端").to_string_lossy(),
        "out_dir": std::env::temp_dir().join("modtriage_测试服务端").to_string_lossy(),
        "loader": triage_core::Loader::Fabric,
        "java_path": "D:\\运行时\\bin\\java.exe",
        "jvm": triage_config::JvmConfig::default(),
        "properties": triage_config::ServerPropertiesDefaults::default(),
    })
}

#[test]
fn 构建前模组文件变化必须重新分类() {
    let root = 临时目录("build_snapshot");
    let mods = root.join("mods");
    std::fs::create_dir(&mods).unwrap();
    let first = mods.join("两端.jar");
    let second = mods.join("待确认.jar");
    std::fs::write(&first, b"a").unwrap();
    std::fs::write(&second, b"b").unwrap();
    let profiles = vec![
        构建确认档案("两端", SideRequirement::BothSides),
        构建确认档案("待确认", SideRequirement::Unresolved),
    ];
    assert!(validate_scanned_mods(&mods, &profiles).is_ok());
    let extra = mods.join("新增.jar");
    std::fs::write(&extra, b"c").unwrap();
    assert!(validate_scanned_mods(&mods, &profiles).is_err());
    std::fs::remove_file(&extra).unwrap();
    std::fs::remove_file(&second).unwrap();
    assert!(validate_scanned_mods(&mods, &profiles).is_err());
    std::fs::write(&second, b"bb").unwrap();
    assert!(validate_scanned_mods(&mods, &profiles).is_err());
    assert!(validate_scanned_mods(&root.join("不存在"), &profiles).is_err());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn 内容身份拒绝等长替换与预检后变化() {
    let root = 临时目录("content_identity");
    let mods = root.join("mods");
    std::fs::create_dir(&mods).unwrap();
    let jar = mods.join("测试.jar");
    let dest = root.join("输出.jar");
    std::fs::write(&jar, b"abcd").unwrap();
    let identity = crate::scanner::jar_snapshot(&mods, &|| false).unwrap();
    validate_snapshot(&mods, &identity, &|| false).unwrap();
    std::fs::write(&jar, b"wxyz").unwrap();
    assert!(
        validate_snapshot(&mods, &identity, &|| false)
            .unwrap_err()
            .contains("已变化")
    );
    let error = copy_verified_mod(&jar, &dest, &identity["测试.jar"], &|| false).unwrap_err();
    assert!(error.contains("已变化"));
    assert!(!dest.exists());
    assert_eq!(std::fs::read(&jar).unwrap(), b"wxyz");
    std::fs::write(&dest, "旧内容".as_bytes()).unwrap();
    assert!(
        existing_mod_matches(&dest, &identity["测试.jar"], &|| false)
            .unwrap_err()
            .contains("不同")
    );
    assert!(copy_verified_mod(&jar, &dest, &identity["测试.jar"], &|| true).is_err());
    assert_eq!(std::fs::read(&dest).unwrap(), "旧内容".as_bytes());
    std::fs::write(&jar, b"abcd").unwrap();
    assert!(copy_verified_mod(&jar, &dest, &identity["测试.jar"], &|| false).is_err());
    assert_eq!(std::fs::read(&dest).unwrap(), "旧内容".as_bytes());
    let fresh = root.join("新输出.jar");
    copy_verified_mod(&jar, &fresh, &identity["测试.jar"], &|| false).unwrap();
    assert_eq!(std::fs::read(&fresh).unwrap(), b"abcd");
    assert!(existing_mod_matches(&fresh, &identity["测试.jar"], &|| false).unwrap());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn 复制中途取消不会发布目标或更改已有文件() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let root = 临时目录("copy_midstream_cancel");
    let src = root.join("源.jar");
    let target = root.join("目标.jar");
    let other = root.join("用户.jar");
    std::fs::write(&src, vec![42; 200_000]).unwrap();
    std::fs::write(&other, b"external").unwrap();
    let digest = crate::scanner::digest_file(&src, &|| false).unwrap();
    let checks = AtomicUsize::new(0);
    let error = copy_verified_mod(&src, &target, &digest, &|| {
        checks.fetch_add(1, Ordering::SeqCst) >= 1
    })
    .unwrap_err();
    assert!(error.contains("取消"));
    assert!(!target.exists());
    assert_eq!(std::fs::read(&other).unwrap(), b"external");
    assert_eq!(std::fs::read(&src).unwrap(), vec![42; 200_000]);
    assert_eq!(std::fs::read_dir(&root).unwrap().count(), 2);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn 旧清单仅文件名和损坏清单均保留原文件() {
    let dir = 临时目录("legacy_ledger_safety");
    let ledger = dir.join(".modtriage-mods.json");
    let jar = dir.join("旧.jar");
    std::fs::write(&jar, "用户后来替换的内容".as_bytes()).unwrap();
    for (contents, message) in [
        (r#"["旧.jar"]"#.as_bytes().to_vec(), "只记录文件名"),
        (b"[invalid".to_vec(), "格式无法确认"),
        (vec![b'x'; 1_048_577], "超过大小限制"),
    ] {
        std::fs::write(&ledger, &contents).unwrap();
        let result = preserve_existing_mods(&dir);
        assert_eq!(result.removed, 0);
        assert!(
            result
                .warnings
                .iter()
                .any(|warning| warning.contains(message))
        );
        assert_eq!(std::fs::read(&ledger).unwrap(), contents);
        assert_eq!(
            std::fs::read(&jar).unwrap(),
            "用户后来替换的内容".as_bytes()
        );
    }
    std::fs::remove_file(&ledger).unwrap();
    std::fs::create_dir(&ledger).unwrap();
    let result = preserve_existing_mods(&dir);
    assert!(
        result
            .warnings
            .iter()
            .any(|warning| warning.contains("不是普通文件"))
    );
    assert!(ledger.is_dir());
    assert_eq!(
        std::fs::read(&jar).unwrap(),
        "用户后来替换的内容".as_bytes()
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn 构建启动事件在哈希前发送且不是完成事件() {
    let source = include_str!("build.rs");
    let start = source.find("pub async fn start_build(").unwrap();
    let end = source[start..]
        .find("pub struct BuildProgressPayload")
        .unwrap()
        + start;
    let body = &source[start..end];
    let reset = body.find("state.build_cancel().store(false").unwrap();
    let event = body.find("emit(BuildStage::Precheck {").unwrap();
    let hash = body.find("validate_snapshot(&mods_dir").unwrap();
    assert!(reset < event && event < hash);
    assert!(!body[event..hash].contains("BuildStage::Done"));
}

#[test]
fn 空模组目录不提示旧模组警告() {
    let dir = create_zip_staging(&std::env::temp_dir(), 8725, None).unwrap();
    let result = preserve_existing_mods(&dir);
    assert_eq!(result.removed, 0);
    assert!(result.warnings.is_empty(), "{:?}", result.warnings);
    std::fs::write(dir.join(".modtriage-mods.json"), b"[]").unwrap();
    let result = preserve_existing_mods(&dir);
    assert!(result.warnings.is_empty(), "{:?}", result.warnings);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn 保守构建不清理旧模组并给出警告() {
    let dir = 临时目录("preserve_old_mods");
    let old = dir.join("旧.jar");
    std::fs::write(&old, "旧内容").unwrap();
    let result = preserve_existing_mods(&dir);
    assert_eq!(result.removed, 0);
    assert!(
        result
            .warnings
            .iter()
            .any(|warning| warning.contains("手动处理"))
    );
    assert_eq!(std::fs::read(&old).unwrap(), "旧内容".as_bytes());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn 局部重扫不升级旧身份() {
    let req: BuildRequest = serde_json::from_value(构建请求_json()).unwrap();
    let mut result = 构建确认结果(&req);
    let current = std::collections::BTreeMap::from([("a.jar".to_owned(), "摘要".to_owned())]);
    super::scan::preserve_partial_identity(&mut result, Some(&current));
    assert!(result.jar_digests.is_none());
    result.jar_digests = Some(current.clone());
    super::scan::preserve_partial_identity(&mut result, Some(&current));
    assert_eq!(result.jar_digests, Some(current));
    super::scan::preserve_partial_identity(&mut result, Some(&std::collections::BTreeMap::new()));
    assert!(result.jar_digests.is_none());
}

#[test]
fn 旧结果没有身份仍可读取() {
    let req: BuildRequest = serde_json::from_value(构建请求_json()).unwrap();
    let result = 构建确认结果(&req);
    let mut value = serde_json::to_value(result).unwrap();
    value.as_object_mut().unwrap().remove("jar_digests");
    let old: SavedResult = serde_json::from_value(value).unwrap();
    assert!(old.jar_digests.is_none());
    assert!(saved_digests(&old).unwrap_err().contains("重新完整分类"));
}

#[test]
fn 构建或扫描期间不能修改分类() {
    let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let build = crate::ScanRunningGuard::try_acquire(&flag).unwrap();
    assert!(super::overrides::lock_override_change(&flag).is_err());
    drop(build);
    let change = super::overrides::lock_override_change(&flag).unwrap();
    assert!(crate::ScanRunningGuard::try_acquire(&flag).is_none());
    drop(change);
    assert!(crate::ScanRunningGuard::try_acquire(&flag).is_some());
}

#[test]
fn eula_读取失败保留原始字节并报告错误() {
    let root = 临时目录("eula_invalid_utf8");
    let path = root.join("eula.txt");
    let original = b"# \xff\xfe\neula=false\n";
    std::fs::write(&path, original).unwrap();
    let error = accept_eula(&path).unwrap_err();
    assert!(error.contains("读取 eula.txt 失败"), "{error}");
    assert_eq!(std::fs::read(&path).unwrap(), original);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn eula_硬链接更新不改动原文件() {
    let root = 临时目录("eula_hard_link");
    let original = root.join("客户端原文件.txt");
    let output = root.join("eula.txt");
    std::fs::write(&original, b"eula=false\n").unwrap();
    std::fs::hard_link(&original, &output).unwrap();
    accept_eula(&output).unwrap();
    assert_eq!(std::fs::read(&original).unwrap(), b"eula=false\n");
    assert!(
        std::fs::read_to_string(&output)
            .unwrap()
            .contains("eula=true")
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn eula_缺失时创建且已同意时保留原内容() {
    let root = 临时目录("eula_success");
    let path = root.join("eula.txt");
    accept_eula(&path).unwrap();
    assert!(
        std::fs::read_to_string(&path)
            .unwrap()
            .contains("eula=true")
    );
    let original = "# 用户注释\n eula=true \n";
    std::fs::write(&path, original).unwrap();
    accept_eula(&path).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    std::fs::write(&path, "eula=false\n").unwrap();
    accept_eula(&path).unwrap();
    assert!(
        std::fs::read_to_string(&path)
            .unwrap()
            .contains("eula=true")
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn 存档预检拒绝目标冲突并兼容旧请求() {
    let root = 临时目录("world_preflight");
    let client = root.join("客户端");
    let source = client.join("saves").join("世界");
    let output = root.join("服务端");
    std::fs::create_dir_all(&source).unwrap();
    std::fs::create_dir_all(output.join("wOrLd")).unwrap();
    std::fs::write(source.join("level.dat"), b"level").unwrap();
    let mut json = 构建请求_json();
    let old: BuildRequest = serde_json::from_value(json.clone()).unwrap();
    assert!(old.world_name.is_none());
    json["client_root"] = client.to_string_lossy().to_string().into();
    json["out_dir"] = output.to_string_lossy().to_string().into();
    json["world_name"] = "世界".into();
    json["copy_dirs_resolved"] = true.into();
    let req: BuildRequest = serde_json::from_value(json.clone()).unwrap();
    assert!(
        preflight_world(
            &client,
            req.world_name.as_deref(),
            &build_copy_specs(&req),
            &output,
            &|| false,
            true
        )
        .is_err()
    );
    std::fs::remove_dir(output.join("wOrLd")).unwrap();
    assert!(
        preflight_world(
            &client,
            req.world_name.as_deref(),
            &build_copy_specs(&req),
            &output,
            &|| false,
            true
        )
        .is_ok()
    );
    json["copy_dirs"] = serde_json::json!(["saves"]);
    let req: BuildRequest = serde_json::from_value(json).unwrap();
    assert!(
        preflight_world(
            &client,
            req.world_name.as_deref(),
            &build_copy_specs(&req),
            &output,
            &|| false,
            true
        )
        .is_err()
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn 合并属性时指定世界且保留其他配置() {
    let root = 临时目录("world_properties");
    let path = root.join("server.properties");
    std::fs::write(
        &path,
        "level-name=旧世界\nlevel-name: 旧世界二\nlevel-name 旧世界三\ncustom-setting=保留\n",
    )
    .unwrap();
    merge_properties(
        &path,
        &triage_config::ServerPropertiesDefaults::default(),
        true,
    )
    .unwrap();
    let result = std::fs::read_to_string(&path).unwrap();
    assert!(result.contains("level-name=World\n"));
    assert!(result.contains("custom-setting=保留\n"));
    assert_eq!(result.matches("level-name=World").count(), 3);
    assert!(!result.contains("旧世界"));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn 显式服务端属性覆盖冒号和空格语法但保留未管理字段() {
    let root = 临时目录("properties_syntax");
    let path = root.join("server.properties");
    std::fs::write(&path, "motd : 旧说明\ncustom-key : 保留\n# 保留注释\n").unwrap();
    let settings = triage_config::ServerPropertiesDefaults {
        motd: "新说明".into(),
        ..Default::default()
    };
    merge_properties(&path, &settings, false).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("motd=新说明\n"));
    assert!(text.contains("custom-key : 保留\n"));
    assert!(text.contains("# 保留注释\n"));
    assert!(!text.contains("旧说明"));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn 复制目录明确选择与旧请求兼容() {
    let mut json = 构建请求_json();
    let req: BuildRequest = serde_json::from_value(json.clone()).unwrap();
    assert!(!req.copy_dirs_resolved);
    assert_eq!(build_copy_specs(&req), triage_config::copyspec::defaults());
    json["copy_dirs"] = serde_json::json!([]);
    let req: BuildRequest = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(build_copy_specs(&req), triage_config::copyspec::defaults());
    json["copy_dirs_resolved"] = serde_json::json!(true);
    let req: BuildRequest = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(
        build_copy_specs(&req).len(),
        0,
        "没有可复制目录时不该生成规格"
    );
    json["copy_dirs"] = serde_json::json!(["自定义"]);
    let req: BuildRequest = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(
        build_copy_specs(&req),
        triage_config::copyspec::from_dir_names(&["自定义".into()])
    );
    json["copy_specs"] = serde_json::json!([{ "source": "脚本" }]);
    let req: BuildRequest = serde_json::from_value(json).unwrap();
    assert_eq!(
        build_copy_specs(&req),
        triage_config::copyspec::from_dir_names(&["脚本".into()])
    );
}

#[test]
fn 复制规格不得写入模组目录及其子目录() {
    let root = 临时目录("mods_copy_guard");
    let output = root.join("输出");
    std::fs::create_dir_all(output.join("mods")).unwrap();
    let allowed = triage_config::CopySpec::from_dir_name("config");
    assert!(validate_mods_copy_specs(std::slice::from_ref(&allowed), &output).is_ok());
    for target in ["mods", "mods/子目录", "MODS/子目录"] {
        let mut spec = allowed.clone();
        spec.destination = target.into();
        if target.starts_with("MODS") && !cfg!(windows) {
            continue;
        }
        assert!(
            validate_mods_copy_specs(&[spec], &output)
                .unwrap_err()
                .contains("mods")
        );
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn 明确不复制目录不会生成配置文件() {
    let root = 临时目录("empty_copy_dirs");
    let client = root.join("客户端");
    let output = root.join("服务端");
    for name in ["config", "defaultconfigs"] {
        std::fs::create_dir_all(client.join(name)).unwrap();
        std::fs::write(client.join(name).join("配置.txt"), "数据").unwrap();
    }
    std::fs::create_dir_all(&output).unwrap();
    let mut json = 构建请求_json();
    json["copy_dirs_resolved"] = serde_json::json!(true);
    let req: BuildRequest = serde_json::from_value(json).unwrap();
    for spec in build_copy_specs(&req) {
        copy_spec_tree(
            &client.join(&spec.source),
            &output.join(spec.target()),
            &spec,
            &|| false,
            &client,
            &output,
        )
        .unwrap();
    }
    assert!(!output.join("config").exists());
    assert!(!output.join("defaultconfigs").exists());
    assert!(client.join("config").join("配置.txt").exists());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn 仅压缩包临时目录碰撞和清理() {
    let root = 临时目录("zip_only");
    let first = create_zip_staging(&root, 17, None).unwrap();
    std::fs::write(first.join("文件"), b"data").unwrap();
    let second = create_zip_staging(&root, 17, None).unwrap();
    assert_ne!(first, second);
    let error = cleanup_zip_staging(&first, None).unwrap_err();
    assert!(error.contains("临时文件保留"));
    assert!(first.join("文件").exists());
    assert_eq!(
        cleanup_zip_staging(&second, Some("完成.zip")).unwrap(),
        None
    );
    assert!(!second.exists());
    assert!(first.join("文件").exists());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn 取消后目录准备不会创建输出() {
    let root = create_zip_staging(&std::env::temp_dir(), 8723, None).unwrap();
    let output = root.join("输出");
    let error = prepare_build_directories(&output, &|| true).unwrap_err();
    assert!(error.contains("取消"), "{error}");
    assert!(!output.exists());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn 临时目录不能落入客户端实例() {
    let root = create_zip_staging(&std::env::temp_dir(), 8724, None).unwrap();
    let client = root.join("客户端");
    let temp = client.join("临时");
    std::fs::create_dir_all(&temp).unwrap();
    let error = validate_zip_staging_base(&temp, &client).unwrap_err();
    assert!(error.contains("临时目录"), "{error}");
    let error = create_zip_staging(&temp, 31, Some(&client)).unwrap_err();
    assert!(error.contains("重叠"), "{error}");
    assert_eq!(std::fs::read_dir(&temp).unwrap().count(), 0);
    assert!(validate_zip_staging_base(&root, &client).is_ok());
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn 仅压缩包生产预检失败不创建输出目录() {
    let root = create_zip_staging(&std::env::temp_dir(), 8721, None).unwrap();
    let client = root.join("客户端");
    let output = root.join("输出");
    let java = root.join("java.exe");
    std::fs::create_dir(&client).unwrap();
    std::fs::write(&java, b"not java").unwrap();
    let mut input = 构建请求_json();
    input["client_root"] = client.to_string_lossy().as_ref().into();
    input["out_dir"] = output.to_string_lossy().as_ref().into();
    input["java_path"] = java.to_string_lossy().as_ref().into();
    input["zip_only"] = true.into();
    let mut req: BuildRequest = serde_json::from_value(input).unwrap();
    let cancel: crate::scanner::CancelFn = std::sync::Arc::new(|| false);
    let error = preflight_zip_only(&req, cancel.clone()).await.unwrap_err();
    assert!(error.contains("游戏版本"), "{error}");
    assert!(!output.exists());
    req.game_version = Some("1.20.1".into());
    req.loader = triage_core::Loader::Quilt;
    let error = preflight_zip_only(&req, cancel).await.unwrap_err();
    assert!(error.contains("Quilt"), "{error}");
    assert!(!output.exists());
    assert_eq!(std::fs::read_dir(&root).unwrap().count(), 2);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn 仅压缩包请求兼容旧字段() {
    let mut input = 构建请求_json();
    let old: BuildRequest = serde_json::from_value(input.clone()).unwrap();
    assert!(!old.zip_only);
    input["zip_only"] = true.into();
    let selected: BuildRequest = serde_json::from_value(input).unwrap();
    assert!(selected.zip_only);
}

#[test]
fn 旧构建请求缺省名单标记时保留兼容回退() {
    let req: BuildRequest = serde_json::from_value(构建请求_json()).unwrap();
    assert!(!req.server_mods_resolved);
    assert_eq!(req.server_mods, [] as [String; 0]);
    assert!(server_mods_need_fallback(
        &req.server_mods,
        req.server_mods_resolved
    ));
    let jars = vec![PathBuf::from("客户端.jar"), PathBuf::from("两端.jar")];
    assert_eq!(
        select_build_mods(jars.clone(), &req.server_mods, req.server_mods_resolved),
        jars
    );
}

#[test]
fn 已保存结果推导为空仍是明确空名单() {
    let mut req: BuildRequest = serde_json::from_value(构建请求_json()).unwrap();
    let saved = SavedResult {
        run_id: 1,
        profiles: vec![构建确认档案("仅客户端", SideRequirement::DisplayOnly)],
        summary: ScanSummary::default(),
        cancelled: false,
        finished_at: "现在".into(),
        directory: PathBuf::from(&req.client_root)
            .join("mods")
            .display()
            .to_string(),
        jar_digests: None,
    };
    resolve_saved_build_mods(
        &mut req,
        &saved,
        &triage_config::OverrideTable::default(),
        1,
    )
    .unwrap();
    assert!(req.server_mods_resolved);
    assert_eq!(req.server_mods, [] as [String; 0]);
    assert_eq!(
        select_build_mods(
            vec![PathBuf::from("仅客户端.jar")],
            &req.server_mods,
            req.server_mods_resolved
        )
        .len(),
        0,
        "仅客户端模组不该进入服务端包"
    );
}

fn 构建确认档案(id: &str, requirement: SideRequirement) -> triage_core::ModProfile {
    serde_json::from_value(serde_json::json!({
        "id": id, "file_name": format!("{id}.jar"), "file_path": format!("mods/{id}.jar"),
        "file_size": 1, "loader": "forge", "metadata_origin": null,
        "mod_id": id, "display_name": id, "description": "", "version": "1",
        "declared_environment": null, "entrypoints": [], "dependency_sides": [],
        "readable": true, "read_error": null,
        "verdict": {"requirement": requirement, "supporting": [], "dissenting": [], "inconclusive": []}
    })).unwrap()
}

fn 构建确认结果(req: &BuildRequest) -> SavedResult {
    let profiles = vec![
        构建确认档案("两端", SideRequirement::BothSides),
        构建确认档案("待确认", SideRequirement::Unresolved),
        构建确认档案("仅客户端", SideRequirement::DisplayOnly),
    ];
    SavedResult {
        run_id: 9,
        summary: ScanSummary::tally(&profiles, 0),
        profiles,
        cancelled: false,
        finished_at: "本轮扫描".into(),
        directory: PathBuf::from(&req.client_root)
            .join("mods")
            .display()
            .to_string(),
        jar_digests: None,
    }
}

#[test]
fn 构建确认旧请求默认不接受待确认() {
    let req: BuildRequest = serde_json::from_value(构建请求_json()).unwrap();
    assert!(!req.include_unresolved);
    assert_eq!(req.classification_run_id, None);
    assert_eq!(req.classification_finished_at, None);
}

#[test]
fn 构建确认不能用显式名单或零名单绕过() {
    for wanted in [
        vec![],
        vec!["两端.jar".to_string()],
        vec!["待确认.jar".to_string()],
    ] {
        let mut req: BuildRequest = serde_json::from_value(构建请求_json()).unwrap();
        req.server_mods = wanted;
        req.server_mods_resolved = true;
        let saved = 构建确认结果(&req);
        let error = resolve_saved_build_mods(
            &mut req,
            &saved,
            &triage_config::OverrideTable::default(),
            9,
        )
        .unwrap_err();
        assert!(error.contains("明确确认保留"));
    }
}

#[test]
fn 构建确认保留待确认且不改标签证据并排除仅客户端() {
    let mut req: BuildRequest = serde_json::from_value(构建请求_json()).unwrap();
    let mut saved = 构建确认结果(&req);
    saved.profiles[1]
        .verdict
        .dissenting
        .push(triage_core::Evidence::new(
            "来源",
            "来源",
            Some(SideRequirement::DisplayOnly),
            triage_core::Confidence::Certain,
            "冲突依据",
        ));
    let before = serde_json::to_value(&saved).unwrap();
    req.include_unresolved = true;
    req.classification_run_id = Some(saved.run_id);
    req.classification_finished_at = Some(saved.finished_at.clone());
    req.server_mods = vec!["仅客户端.jar".into()];
    resolve_saved_build_mods(
        &mut req,
        &saved,
        &triage_config::OverrideTable::default(),
        9,
    )
    .unwrap();
    assert_eq!(req.server_mods, ["两端.jar", "待确认.jar"]);
    assert!(req.server_mods_resolved);
    assert_eq!(serde_json::to_value(&saved).unwrap(), before);
    let selected = select_build_mods(
        vec![
            PathBuf::from("两端.jar"),
            PathBuf::from("待确认.jar"),
            PathBuf::from("仅客户端.jar"),
        ],
        &req.server_mods,
        req.server_mods_resolved,
    );
    assert_eq!(
        selected,
        [PathBuf::from("两端.jar"), PathBuf::from("待确认.jar")]
    );
}

#[test]
fn 构建确认在重扫取消重启换目录及过期标识时均失效() {
    for reason in [
        "重扫",
        "重启",
        "取消",
        "换目录",
        "旧标识",
        "旧时刻",
        "空结果",
    ] {
        let mut req: BuildRequest = serde_json::from_value(构建请求_json()).unwrap();
        let mut saved = 构建确认结果(&req);
        req.include_unresolved = true;
        req.classification_run_id = Some(saved.run_id);
        req.classification_finished_at = Some(saved.finished_at.clone());
        let latest = match reason {
            "重扫" => 10,
            "重启" => 0,
            _ => 9,
        };
        match reason {
            "取消" => saved.cancelled = true,
            "换目录" => saved.directory = "其他实例/mods".into(),
            "旧标识" => req.classification_run_id = Some(8),
            "旧时刻" => req.classification_finished_at = Some("上轮扫描".into()),
            "空结果" => saved.profiles.clear(),
            _ => {}
        }
        assert!(
            resolve_saved_build_mods(
                &mut req,
                &saved,
                &triage_config::OverrideTable::default(),
                latest
            )
            .is_err(),
            "{reason}不能复用确认"
        );
    }
}

#[test]
fn 明确空名单不读旧结果也不复制全部模组() {
    let mut json = 构建请求_json();
    json["server_mods_resolved"] = serde_json::json!(true);
    json["server_mods"] = serde_json::json!([]);
    let req: BuildRequest = serde_json::from_value(json).unwrap();
    assert!(req.server_mods_resolved, "IPC必须识别明确名单标记");
    assert!(!server_mods_need_fallback(
        &req.server_mods,
        req.server_mods_resolved
    ));
    let jars = vec![
        PathBuf::from("客户端.jar"),
        PathBuf::from("另一个客户端.jar"),
    ];
    assert_eq!(
        select_build_mods(jars, &req.server_mods, req.server_mods_resolved).len(),
        0,
        "仅客户端模组不该进入服务端包"
    );
}

#[test]
fn 明确和旧调用的非空名单都只复制指定文件() {
    for resolved in [true, false] {
        let mut json = 构建请求_json();
        json["server_mods_resolved"] = serde_json::json!(resolved);
        json["server_mods"] = serde_json::json!(["保留.JAR"]);
        let req: BuildRequest = serde_json::from_value(json).unwrap();
        assert!(!server_mods_need_fallback(
            &req.server_mods,
            req.server_mods_resolved
        ));
        let keep = PathBuf::from("目录/保留.jar");
        let jars = vec![keep.clone(), PathBuf::from("目录/客户端.jar")];
        assert_eq!(
            select_build_mods(jars, &req.server_mods, req.server_mods_resolved),
            [keep]
        );
    }
}

#[test]
fn 显式未确认的空名单仍然兼容复制全部() {
    let mut json = 构建请求_json();
    json["server_mods_resolved"] = serde_json::json!(false);
    json["server_mods"] = serde_json::json!([]);
    let req: BuildRequest = serde_json::from_value(json).unwrap();
    assert!(server_mods_need_fallback(
        &req.server_mods,
        req.server_mods_resolved
    ));
    let jars = vec![PathBuf::from("模组.jar")];
    assert_eq!(
        select_build_mods(jars.clone(), &req.server_mods, req.server_mods_resolved),
        jars
    );
}

#[test]
fn 明确空名单遇到旧模组时警告但不删除文件() {
    let dir = 临时目录("resolved_empty_previous");
    assert!(empty_selection_existing_mods_warning(&dir).is_none());
    let old = dir.join("上一轮.jar");
    std::fs::write(&old, "旧模组").unwrap();
    std::fs::write(dir.join(MODS_MANIFEST), "[\"上一轮.jar\"]").unwrap();
    let selected = select_build_mods(vec![PathBuf::from("客户端.jar")], &[], true);
    let warning = empty_selection_existing_mods_warning(&dir).unwrap();
    assert!(warning.contains("原样保留"));
    assert!(warning.contains("新的空目录"));
    let result = prune_stale_mods(&dir, &selected, &[]);
    assert_eq!(result.removed, 0, "不能借空名单清空旧目录");
    assert_eq!(std::fs::read_to_string(&old).unwrap(), "旧模组");
    assert_eq!(
        std::fs::read_to_string(dir.join(MODS_MANIFEST)).unwrap(),
        "[\"上一轮.jar\"]"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

/// 这是删除文件的功能，最重要的性质是「只删自己记录的、且这次不要的」。
#[test]
fn 清理只删上一轮记录过的残留() {
    let dir = 临时目录("prune");

    // 上一轮程序写了 a.jar 与 b.jar
    for name in ["a.jar", "b.jar"] {
        std::fs::write(dir.join(name), b"x").unwrap();
    }
    // 用户自己手工放进去的 c.jar —— 不在清单里，绝不能动
    std::fs::write(dir.join("c.jar"), b"x").unwrap();
    std::fs::write(
        dir.join(MODS_MANIFEST),
        serde_json::to_string(&vec!["a.jar", "b.jar"]).unwrap(),
    )
    .unwrap();

    // 这一轮只要 a.jar：b.jar 应当被清理，c.jar 必须保留
    let keep = vec![dir.join("a.jar")];
    let pruned = prune_stale_mods(&dir, &keep, &[]).removed;

    assert_eq!(pruned, 1, "应当只删掉 b.jar");
    assert!(dir.join("a.jar").is_file(), "这次还要的不能被删");
    assert!(!dir.join("b.jar").exists(), "上一轮残留应当被清理");
    assert!(
        dir.join("c.jar").is_file(),
        "用户手工放进去的 jar 绝不能被删——这是这个功能最要紧的边界"
    );

    // 清单应当更新成本次保留的内容
    let text = std::fs::read_to_string(dir.join(MODS_MANIFEST)).unwrap();
    let list: Vec<String> = serde_json::from_str(&text).unwrap();
    assert_eq!(list, vec!["a.jar".to_string()]);

    let _ = std::fs::remove_dir_all(&dir);
}

/// 首次构建（没有清单）时不能删任何东西。
#[test]
fn 没有清单时不做任何删除() {
    let dir = 临时目录("nomanifest");
    std::fs::write(dir.join("a.jar"), b"x").unwrap();
    std::fs::write(dir.join("b.jar"), b"x").unwrap();

    let pruned = prune_stale_mods(&dir, &[dir.join("a.jar")], &[]).removed;

    assert_eq!(pruned, 0, "没有清单就不知道该删什么，不能猜");
    assert!(dir.join("b.jar").is_file(), "不能动没记录过的文件");

    let _ = std::fs::remove_dir_all(&dir);
}

/// 清单损坏时同样保守处理：不删，只重建。
#[test]
fn 清单损坏时不删除() {
    let dir = 临时目录("badmanifest");
    std::fs::write(dir.join("a.jar"), b"x").unwrap();
    std::fs::write(dir.join(MODS_MANIFEST), "{ 这不是 json").unwrap();

    let pruned = prune_stale_mods(&dir, &[], &[]).removed;

    assert_eq!(pruned, 0);
    assert!(dir.join("a.jar").is_file());

    let _ = std::fs::remove_dir_all(&dir);
}

/// 文件名大小写不影响判断（Windows 习惯）。
#[test]
fn 大小写不同的同名文件不算残留() {
    let dir = 临时目录("case");
    std::fs::write(dir.join("A.jar"), b"x").unwrap();
    std::fs::write(
        dir.join(MODS_MANIFEST),
        serde_json::to_string(&vec!["a.jar"]).unwrap(),
    )
    .unwrap();

    let pruned = prune_stale_mods(&dir, &[dir.join("A.jar")], &[]).removed;
    assert_eq!(pruned, 0, "同一文件换个大小写不该被当成残留");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn 清单文件名不允许路径或非模组文件() {
    for name in [
        "",
        ".",
        "..",
        "../外部.jar",
        "..\\外部.jar",
        "/外部.jar",
        "C:\\外部.jar",
        "子目录/模组.jar",
        "子目录\\模组.jar",
        "a:数据.jar",
        "配置.json",
        "a\0.jar",
    ] {
        assert!(!managed_mod_name(name), "不应接受：{name:?}");
    }
    for name in ["中文模组.jar", "模组-1.0.JAR", ".隐藏.jar"] {
        assert!(managed_mod_name(name), "普通 jar 文件名应接受：{name}");
    }
}

#[test]
fn 清单越界条目不能删除目录外文件() {
    let root = 临时目录("prune_traversal");
    let mods = root.join("mods");
    std::fs::create_dir(&mods).unwrap();
    let outside = root.join("外部.jar");
    std::fs::write(&outside, "原始文件").unwrap();
    std::fs::write(mods.join("old.jar"), "旧模组").unwrap();
    std::fs::write(mods.join("keep.jar"), "保留模组").unwrap();
    std::fs::write(mods.join("配置.json"), "用户配置").unwrap();
    let names = vec![
        "../外部.jar".to_string(),
        "..\\外部.jar".to_string(),
        outside.to_string_lossy().into_owned(),
        "配置.json".to_string(),
        "old.jar".to_string(),
        "keep.jar".to_string(),
    ];
    std::fs::write(
        mods.join(MODS_MANIFEST),
        serde_json::to_vec(&names).unwrap(),
    )
    .unwrap();

    let result = prune_stale_mods(&mods, &[mods.join("keep.jar")], &[]);

    assert_eq!(result.removed, 1, "只清理目录内的旧模组");
    assert_eq!(std::fs::read(&outside).unwrap(), "原始文件".as_bytes());
    assert!(mods.join("配置.json").is_file(), "非模组文件不能被清理");
    assert!(!mods.join("old.jar").exists());
    assert!(!result.warnings.is_empty(), "无效条目必须可见");
    let current: Vec<String> =
        serde_json::from_slice(&std::fs::read(mods.join(MODS_MANIFEST)).unwrap()).unwrap();
    assert_eq!(current, ["keep.jar"]);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn 跳过的用户模组不领所有权而新复制的模组仍可清理() {
    let dir = 临时目录("prune_ownership");
    let user_mod = dir.join("用户自放.jar");
    let copied_mod = dir.join("程序复制.jar");
    std::fs::write(&user_mod, "用户文件").unwrap();
    std::fs::write(&copied_mod, "程序文件").unwrap();
    let keep = [user_mod.clone(), copied_mod.clone()];
    let result = prune_stale_mods(&dir, &keep, std::slice::from_ref(&copied_mod));
    assert_eq!(result.removed, 0);
    assert_eq!(result.warnings.len(), 0, "正常流程不应产生警告");
    let current: Vec<String> =
        serde_json::from_slice(&std::fs::read(dir.join(MODS_MANIFEST)).unwrap()).unwrap();
    assert_eq!(current, ["程序复制.jar"], "跳过的同名文件不属于程序");

    let next = prune_stale_mods(&dir, &[dir.join("下一轮.jar")], &[]);
    assert_eq!(next.removed, 1, "程序确实复制过的旧模组仍应清理");
    assert!(!copied_mod.exists());
    assert_eq!(std::fs::read(&user_mod).unwrap(), "用户文件".as_bytes());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn 目录和目录外的文件不能领为模组() {
    let root = 临时目录("prune_nonfile");
    let mods = root.join("mods");
    let fake = mods.join("目录.jar");
    std::fs::create_dir_all(&fake).unwrap();
    let outside = root.join("外部.jar");
    std::fs::write(&outside, "外部").unwrap();
    std::fs::write(mods.join(MODS_MANIFEST), "[\"目录.jar\"]").unwrap();
    let result = prune_stale_mods(
        &mods,
        std::slice::from_ref(&fake),
        &[fake.clone(), outside.clone()],
    );
    assert_eq!(result.removed, 0);
    let current: Vec<String> =
        serde_json::from_slice(&std::fs::read(mods.join(MODS_MANIFEST)).unwrap()).unwrap();
    assert_eq!(current.len(), 0, "清空后清单应为空");
    assert!(outside.is_file());
    assert!(mods.join("目录.jar").is_dir());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn 清单被目录占用时警告且不清理模组() {
    let dir = 临时目录("prune_manifest_dir");
    std::fs::create_dir(dir.join(MODS_MANIFEST)).unwrap();
    std::fs::write(dir.join("old.jar"), "旧模组").unwrap();
    let result = prune_stale_mods(&dir, &[dir.join("keep.jar")], &[]);
    assert_eq!(result.removed, 0);
    assert!(!result.warnings.is_empty(), "该场景必须给出可见警告");
    assert!(dir.join("old.jar").is_file());
    assert!(dir.join(MODS_MANIFEST).is_dir());
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(windows)]
#[test]
fn 清理被占用的模组时警告并保留清单以便重试() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = 临时目录("prune_locked");
    let old = dir.join("old.jar");
    std::fs::write(&old, "旧模组").unwrap();
    std::fs::write(dir.join(MODS_MANIFEST), "[\"old.jar\"]").unwrap();
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&old)
        .unwrap();

    let result = prune_stale_mods(&dir, &[dir.join("keep.jar")], &[]);
    assert_eq!(result.removed, 0);
    assert!(!result.warnings.is_empty(), "占用失败必须告知用户");
    let current: Vec<String> =
        serde_json::from_slice(&std::fs::read(dir.join(MODS_MANIFEST)).unwrap()).unwrap();
    assert_eq!(current, ["old.jar"], "失败条目要保留，以便重试");
    drop(lock);
    assert_eq!(
        prune_stale_mods(&dir, &[dir.join("keep.jar")], &[]).removed,
        1
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[test]
fn 符号链接不领所有权也不跟随链接清单() {
    let root = 临时目录("prune_symlink");
    let mods = root.join("mods");
    std::fs::create_dir(&mods).unwrap();
    let outside = root.join("外部.jar");
    std::fs::write(&outside, "外部").unwrap();
    let link = mods.join("链接.jar");
    std::os::unix::fs::symlink(&outside, &link).unwrap();
    std::fs::write(mods.join(MODS_MANIFEST), "[\"链接.jar\"]").unwrap();
    let result = prune_stale_mods(
        &mods,
        std::slice::from_ref(&link),
        std::slice::from_ref(&link),
    );
    assert_eq!(result.removed, 0);
    assert_eq!(std::fs::read(mods.join(MODS_MANIFEST)).unwrap(), b"[]");
    std::fs::remove_file(mods.join(MODS_MANIFEST)).unwrap();
    let external_manifest = root.join("外部清单.json");
    std::fs::write(&external_manifest, "[\"外部.jar\"]".as_bytes()).unwrap();
    std::os::unix::fs::symlink(&external_manifest, mods.join(MODS_MANIFEST)).unwrap();
    let result = prune_stale_mods(&mods, &[mods.join("其他.jar")], &[]);
    assert_eq!(result.removed, 0);
    assert!(!result.warnings.is_empty(), "该场景必须给出可见警告");
    assert_eq!(
        std::fs::read(&external_manifest).unwrap(),
        "[\"外部.jar\"]".as_bytes()
    );
    assert!(outside.is_file());
    std::fs::remove_dir_all(root).unwrap();
}

/* ─────────── C：不支持的加载器必须阻断 ─────────── */

#[test]
fn fabric_forge_neoforge_允许构建() {
    for loader in [
        triage_core::Loader::Fabric,
        triage_core::Loader::Forge,
        triage_core::Loader::NeoForge,
    ] {
        assert!(
            check_loader_supported(loader).is_ok(),
            "{} 是支持的服务端加载器",
            loader.label()
        );
    }
}

#[test]
fn quilt_被阻断且文案给出下一步() {
    let err = check_loader_supported(triage_core::Loader::Quilt).unwrap_err();
    assert_eq!(
        err, "本程序不支持 Quilt 服务端，只能复制模组，需要你自己安装 Quilt 服务端。",
        "文案要与文档第 11 节 P2 逐字一致，前端置灰提示写的是同一句"
    );
}

#[test]
fn unknown_加载器被阻断且文案给出下一步() {
    let err = check_loader_supported(triage_core::Loader::Unknown).unwrap_err();
    assert_eq!(
        err,
        "没能识别出加载器，无法自动生成正确的服务端。请先确认这个整合包的加载器。"
    );
}

/* ─────────── B：Java 版本阻断与逃生舱 ─────────── */

#[test]
fn java_32位必须确认风险且保留警告() {
    assert!(
        matches!(judge_java_architecture(false), JavaCheck::Blocked(message) if message.contains("32 位") && message.contains("64 位 JDK"))
    );
    assert!(
        matches!(judge_java_architecture(true), JavaCheck::Warn(message) if message.contains("32 位") && message.contains("确认"))
    );
}

#[test]
fn java_低于要求时阻断() {
    // 1.20.6 要 21，实际 17
    let got = judge_java_major("1.20.6", Some(21), Some(17), false);
    let JavaCheck::Blocked(msg) = got else {
        panic!("低版本必须阻断，实际是 {got:?}");
    };

    // 错误文案必须能照做：说清版本、给出装 Java 的路径、提供手动指定
    assert!(msg.contains("Minecraft 1.20.6 需要 Java 21"), "实际：{msg}");
    assert!(msg.contains("当前选择的是 Java 17"), "实际：{msg}");
    assert!(msg.contains("请重新选择 Java 21 或更高版本"), "实际：{msg}");
    assert!(msg.contains("64 位 JDK"), "缺少可执行的安装路径：{msg}");
    assert!(msg.contains("重新扫描"), "缺少可执行的下一步：{msg}");
    assert!(msg.contains("手动指定 java.exe"), "缺少逃生路径：{msg}");
}

#[test]
fn java_版本恰好够用时不提示() {
    assert_eq!(
        judge_java_major("1.20.6", Some(21), Some(21), false),
        JavaCheck::Ok
    );
}

#[test]
fn java_偏高时只警告不阻断() {
    let got = judge_java_major("1.20.1", Some(17), Some(21), false);
    let JavaCheck::Warn(msg) = got else {
        panic!("高版本应当只警告，实际是 {got:?}");
    };
    assert!(msg.contains("高于"), "实际：{msg}");
    assert!(msg.contains("Java 17"), "要提示该换成哪个版本：{msg}");
}

/// **逃生舱**：用户勾了「我确认要用这个 Java 继续」时不能阻断，
/// 但风险提示必须原样留下——否则就成了静默放宽。
#[test]
fn 接受风险后低版本改为警告() {
    let got = judge_java_major("1.20.6", Some(21), Some(17), true);
    let JavaCheck::Warn(msg) = got else {
        panic!("勾选风险确认后应放行并给警告，实际是 {got:?}");
    };
    assert!(msg.contains("UnsupportedClassVersionError"), "实际：{msg}");
    assert!(msg.contains("你已确认要承担风险"), "实际：{msg}");
}

/// 取不到要求版本时**既不猜也不阻断**。
#[test]
fn 取不到要求版本时不阻断() {
    assert_eq!(
        judge_java_major("这是个奇怪版本号", None, Some(8), false),
        JavaCheck::Ok
    );
}

/// 读不出实际版本时同理：判断不了就交给启动验证去暴露。
#[test]
fn 读不出实际版本时不阻断() {
    assert_eq!(
        judge_java_major("1.20.6", Some(21), None, false),
        JavaCheck::Ok
    );
}

#[test]
fn 游戏版本到_java_要求的换算符合硬事实() {
    // 这张表是 Minecraft 的硬事实，写错会让用户拿 17 开 1.20.6 的服
    for (game, want) in [
        ("1.16.5", 8),
        ("1.17.1", 16),
        ("1.18.2", 17),
        ("1.20.1", 17),
        ("1.20.4", 17),
        ("1.20.5", 21),
        ("1.20.6", 21),
        ("1.21", 21),
    ] {
        assert_eq!(
            crate::builder::required_java_for(game),
            Some(want),
            "Minecraft {game} 应当要 Java {want}"
        );
    }
}

/* ─────────── E：缓存 TTL 夹取 ─────────── */

/// TTL 必须夹到 [1, 90] 天。
///
/// 不夹的话，前端传 0 会让缓存立刻全过期（等于每次扫描都重新联网），
/// 传 10000 天则让过时数据永远不被刷新。配置里 `cache_ttl_secs` 是 `u64`，
/// 0 与极大值都不会报错，只会在很久以后表现为「怎么每次都慢」。
#[test]
fn 缓存_ttl_夹到合法区间() {
    let day = 24 * 3600;

    // 下界：0 天夹到 1 天
    assert_eq!(ttl_days_to_secs(0), day, "0 天要夹到 1 天");
    assert_eq!(ttl_days_to_secs(1), day);
    // 区间内原样
    assert_eq!(ttl_days_to_secs(7), 7 * day);
    assert_eq!(ttl_days_to_secs(30), 30 * day);
    assert_eq!(ttl_days_to_secs(90), 90 * day);
    // 上界：91 天夹到 90 天
    assert_eq!(ttl_days_to_secs(91), 90 * day, "91 天要夹到 90 天");
}

/// 极大天数不能溢出。
///
/// 这是「先夹再乘」与「先乘再夹」的分水岭：先乘的话
/// `u64::MAX * 86400` 在 debug 下 panic、release 下回绕成一个很小的数，
/// 用户以为自己设了永久缓存，实际是「立刻全过期」。
#[test]
fn 极大天数不溢出() {
    let day = 24 * 3600;
    assert_eq!(
        ttl_days_to_secs(u64::MAX),
        90 * day,
        "先夹再乘，不能先乘——否则溢出"
    );
}

/// 缓存目录统计：不存在时是 (0,0)，不是错误。
#[test]
fn 空缓存目录统计为零() {
    let dir = 临时目录("cacheempty");
    assert_eq!(measure_dir(&dir), (0, 0));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn 不存在的缓存目录统计为零而不是报错() {
    let dir = std::env::temp_dir().join("modtriage_不存在的缓存目录_xyz");
    assert_eq!(measure_dir(&dir), (0, 0), "还没扫过就没有缓存，不是错误");
}

#[test]
fn 缓存统计数与字节() {
    let dir = 临时目录("cachebytes");
    std::fs::write(dir.join("a.json"), vec![b'x'; 100]).unwrap();
    std::fs::write(dir.join("b.json"), vec![b'y'; 50]).unwrap();
    // 子目录不该被算进条目数（缓存目录是平铺的）
    std::fs::create_dir_all(dir.join("sub")).unwrap();

    let (bytes, count) = measure_dir(&dir);
    assert_eq!(count, 2, "只数文件，不数子目录");
    assert_eq!(bytes, 150);

    let _ = std::fs::remove_dir_all(&dir);
}

/// 清缓存只删文件、不删子目录、不碰别的目录。
#[test]
fn 清缓存只删文件不删子目录() {
    let dir = 临时目录("cacheclear");
    std::fs::write(dir.join("a.json"), b"x").unwrap();
    std::fs::write(dir.join("b.json"), b"y").unwrap();
    std::fs::create_dir_all(dir.join("sub")).unwrap();

    let removed = clear_dir_files(&dir).unwrap();
    assert_eq!(removed, 2);
    assert!(
        dir.join("sub").is_dir(),
        "子目录里有程序不认识的东西，保守起见不动它"
    );
    assert!(!dir.join("a.json").exists());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn 清空不存在的缓存目录返回零() {
    let dir = std::env::temp_dir().join("modtriage_不存在的清缓存目录_xyz");
    assert_eq!(clear_dir_files(&dir).unwrap(), 0);
}

/* ─────────── E2：输出目录与客户端实例重叠必须被拒绝 ─────────── */

/// 重叠的三种形态都要拒绝。
///
/// 这条守的是项目第一条硬约束「只复制，不动原文件」：
/// 重叠时服务端 `mods/` 就是客户端 `mods/`，第二次构建会按清单
/// 删掉原整合包的 jar。
#[test]
fn 输出目录与客户端实例重叠时拒绝() {
    let client = PathBuf::from(r"D:\整合包\1.20.1-Forge");

    // ① 完全相同
    assert!(
        out_dir_overlaps_client(&client, &client).is_some(),
        "输出目录 = 客户端实例时必须拒绝"
    );

    // ② 输出目录在客户端实例内部（含最常见的 client/mods）
    assert!(
        out_dir_overlaps_client(&client.join("mods"), &client).is_some(),
        "输出目录在客户端实例内部时必须拒绝"
    );
    assert!(
        out_dir_overlaps_client(&client.join("服务端"), &client).is_some(),
        "输出目录在客户端实例内部时必须拒绝"
    );

    // ③ 输出目录是客户端实例的父级
    assert!(
        out_dir_overlaps_client(&PathBuf::from(r"D:\整合包"), &client).is_some(),
        "输出目录是客户端实例的父级时必须拒绝"
    );
}

/// 不重叠的必须放行——否则这个拦截会变成「什么都不让建」。
#[test]
fn 输出目录与客户端实例无关时放行() {
    let client = PathBuf::from(r"D:\整合包\1.20.1-Forge");

    for out in [
        r"D:\服务端\1.20.1-Forge",
        r"E:\build\out",
        r"D:\整合包B\1.20.1-Forge",
    ] {
        assert!(
            out_dir_overlaps_client(&PathBuf::from(out), &client).is_none(),
            "{out} 与客户端实例无关，不该被拒绝"
        );
    }
}

/// ⚠ 关键反例：`mods2` 不是 `mods` 的子目录。
///
/// 如果判据写成字符串前缀比较，`D:\a\mods2` 会被误判成
/// `D:\a\mods` 的子路径，于是把一批合法目录拒掉。
/// `Path::starts_with` 按路径段比较，不会犯这个错。
#[test]
fn 名字相近但不同层级的目录不算重叠() {
    let client = PathBuf::from(r"D:\整合包\mods");
    assert!(
        out_dir_overlaps_client(&PathBuf::from(r"D:\整合包\mods2"), &client).is_none(),
        "mods2 与 mods 是兄弟目录，不是父子关系"
    );
    assert!(
        out_dir_overlaps_client(&PathBuf::from(r"D:\整合包\mods-old"), &client).is_none(),
        "mods-old 与 mods 是兄弟目录"
    );
}

/* ─────────── E3：prune_stale_mods 的空名单保护 ─────────── */

/// 上一轮有清单、这一轮 `keep` 为空时**一个都不能删**。
///
/// 这条对应真实事故：用户换了整合包但忘了重扫，`wanted` 非空而
/// `selected` 为空，旧实现把上一轮全部 jar 删光，构建却返回成功。
#[test]
fn 空名单不清空上一轮的服务端模组() {
    let dir = std::env::temp_dir().join("modtriage_空名单保护_test");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    // 造两个「上一轮写过」的 jar + 清单
    for n in ["a.jar", "b.jar"] {
        std::fs::write(dir.join(n), b"x").unwrap();
    }
    std::fs::write(
        dir.join(MODS_MANIFEST),
        serde_json::to_string(&vec!["a.jar", "b.jar"]).unwrap(),
    )
    .unwrap();

    // 这一轮什么都没保留
    let pruned = prune_stale_mods(&dir, &[], &[]).removed;

    assert_eq!(pruned, 0, "空名单不该删任何东西");
    assert!(dir.join("a.jar").is_file(), "a.jar 必须还在");
    assert!(dir.join("b.jar").is_file(), "b.jar 必须还在");

    let _ = std::fs::remove_dir_all(&dir);
}

/// `keep` 非空时照常清理——这是常规路径，改判后旧 jar 必须被清掉。
#[test]
fn 名单非空时仍然清理残留() {
    let dir = std::env::temp_dir().join("modtriage_正常清理_test");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    for n in ["a.jar", "b.jar"] {
        std::fs::write(dir.join(n), b"x").unwrap();
    }
    std::fs::write(
        dir.join(MODS_MANIFEST),
        serde_json::to_string(&vec!["a.jar", "b.jar"]).unwrap(),
    )
    .unwrap();

    // 这一轮只要 a.jar → b.jar 应被清掉
    let pruned = prune_stale_mods(&dir, &[PathBuf::from("a.jar")], &[]).removed;

    assert_eq!(pruned, 1);
    assert!(dir.join("a.jar").is_file(), "保留的不能删");
    assert!(!dir.join("b.jar").exists(), "不再需要的应被清掉");

    let _ = std::fs::remove_dir_all(&dir);
}

/// 用户手工放进 `mods/` 的 jar 永远不在清单里，因此永远不会被删。
#[test]
fn 清单外的文件不受影响() {
    let dir = std::env::temp_dir().join("modtriage_清单外保护_test");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    std::fs::write(dir.join("mine.jar"), b"x").unwrap();
    std::fs::write(dir.join("old.jar"), b"x").unwrap();
    std::fs::write(
        dir.join(MODS_MANIFEST),
        serde_json::to_string(&vec!["old.jar"]).unwrap(),
    )
    .unwrap();

    prune_stale_mods(&dir, &[PathBuf::from("new.jar")], &[]);

    assert!(dir.join("mine.jar").is_file(), "用户自己放的文件不能被删");
    assert!(!dir.join("old.jar").exists(), "清单里的残留应被清掉");

    let _ = std::fs::remove_dir_all(&dir);
}

/* ─────────── F：规则渲染不 panic 且与默认表一致 ─────────── */

/// 规则数量必须与 `RuleSet::default()` 一致。
///
/// 这条守的是「前端不得硬编码这 10 条」这个约定：后端加一条规则，
/// 这一页必须自动多一行。数量对不上就说明渲染过程中漏了某条。
#[test]
fn 规则视图条数与默认规则表一致() {
    let view = rule_set_view();
    let rules = RuleSet::default();
    assert_eq!(
        view.rows.len(),
        rules.rules.len(),
        "渲染出来的行数必须等于规则表条数"
    );
    assert_eq!(view.client_entrypoint_hints, rules.client_entrypoint_hints);
}

#[test]
fn 规则序号从_1_开始且连续() {
    let view = rule_set_view();
    for (i, row) in view.rows.iter().enumerate() {
        assert_eq!(row.order, i + 1, "序号必须从 1 起连续递增");
    }
}

/// 每一条真实规则的条件都要渲染成**非空且不等于 id** 的中文短语。
///
/// 「不等于 id」是关键：兜底分支返回 id 本身，那是给未知条件用的。
/// 如果某条真实规则也渲染出了 id，说明 `render_condition` 漏了一个分支。
#[test]
fn 每条默认规则的条件都被渲染成中文短语() {
    let view = rule_set_view();
    for row in &view.rows {
        assert!(!row.condition.is_empty(), "规则 {} 的条件是空的", row.id);
        assert_ne!(
            row.condition, row.id,
            "规则 {} 落到了「显示 id」的兜底分支，说明 render_condition 漏了它的条件类型",
            row.id
        );
    }
}

/// 三条结论文案逐字对应三分类，不许出现第四类。
#[test]
fn 结论文案与三分类一致() {
    assert_eq!(verdict_label(SideRequirement::BothSides), "两端都需要");
    assert_eq!(verdict_label(SideRequirement::DisplayOnly), "仅客户端");
    assert_eq!(verdict_label(SideRequirement::Unresolved), "待确认");
}

/// 文档第 20.2.2 节给了这张表的期望内容，逐条核对。
///
/// 用户看到的必须是这份映射，不是「差不多」。
#[test]
fn 关键规则的条件文案符合文档() {
    use triage_core::rules::{EntrypointShape, Trigger};

    assert_eq!(
        render_condition(&Trigger::FlagSet {
            field: "clientSideOnly".into()
        }),
        "元数据声明 clientSideOnly"
    );
    assert_eq!(
        render_condition(&Trigger::DependencySide {
            side: "CLIENT".into()
        }),
        "依赖块 side=CLIENT"
    );
    assert_eq!(
        render_condition(&Trigger::DependencySidesAll {
            side: "CLIENT".into()
        }),
        "全部平台依赖 side=CLIENT"
    );
    assert_eq!(
        render_condition(&Trigger::DisplayTestEquals {
            value: "IGNORE_SERVER_VERSION".into()
        }),
        "元数据声明 displayTest=IGNORE_SERVER_VERSION"
    );
    assert_eq!(
        render_condition(&Trigger::EnvironmentEquals {
            value: "client".into()
        }),
        "environment 声明 client"
    );
    assert_eq!(
        render_condition(&Trigger::EntrypointShape {
            shape: EntrypointShape::HasServerEntry
        }),
        "入口点含 server"
    );
    assert_eq!(
        render_condition(&Trigger::EntrypointShape {
            shape: EntrypointShape::HasMainEntry
        }),
        "只有 main 入口"
    );
    assert_eq!(
        render_condition(&Trigger::LoaderIs {
            loader: triage_core::Loader::Unknown
        }),
        "加载器识别为 未知"
    );
    assert_eq!(render_condition(&Trigger::Always), "以上都不匹配");
}

/// **兜底不 panic**：未知条件必须显示成一句话，而不是让规则页打不开。
///
/// 这条不是理论问题：`when` 来自 config.json，用户可以手改。
/// 手改之后最需要看规则页，而渲染函数若 panic，页面直接白屏。
#[test]
fn 未知条件走兜底不_panic() {
    use triage_core::rules::{EntrypointShape, Trigger};

    // 穷举所有 EntrypointShape 变体，确保每个都有文案而不是 panic
    for shape in [
        EntrypointShape::ClientOnly,
        EntrypointShape::HasServerEntry,
        EntrypointShape::HasMainEntry,
        EntrypointShape::Ambiguous,
        EntrypointShape::Absent,
    ] {
        let text = render_condition(&Trigger::EntrypointShape { shape });
        assert!(!text.is_empty(), "{shape:?} 渲染出空串");
    }

    // 所有 Loader 变体
    for loader in [
        triage_core::Loader::Fabric,
        triage_core::Loader::Quilt,
        triage_core::Loader::Forge,
        triage_core::Loader::NeoForge,
        triage_core::Loader::Unknown,
    ] {
        let text = render_condition(&Trigger::LoaderIs { loader });
        assert!(
            text.starts_with("加载器识别为"),
            "{loader:?} 文案异常：{text}"
        );
    }

    // 任意字段名（含空串、含特殊字符）都不能炸
    for field in ["", "非常奇怪的字段名", "a\"b"] {
        let text = render_condition(&Trigger::FlagSet {
            field: field.into(),
        });
        assert!(text.contains(field), "字段名应原样出现在文案里");
    }
}
