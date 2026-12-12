use super::*;
use std::sync::{Arc, Mutex, atomic::AtomicBool};

fn controlled_install(request: crate::installer::InstallRequest<'_>) -> InstallFuture<'_> {
    Box::pin(async move {
        if request.loader_version == Some("cancel") {
            return Err(crate::installer::InstallError::Cancelled("用户停止".into()));
        }
        if request.loader_version == Some("failed") {
            return Err(crate::installer::InstallError::Failed(
                "I/O失败，取消标志不改判".into(),
            ));
        }
        std::fs::write(
            request.out_dir.join("fabric-server-launch.jar"),
            b"controlled",
        )
        .unwrap();
        std::fs::write(request.out_dir.join("mode"), b"timeout").unwrap();
        std::fs::write(request.out_dir.join("server.jar"), b"controlled minecraft").unwrap();
        crate::installer::InstalledRuntime::capture(
            request.out_dir,
            request.loader,
            request.game_version,
            request.loader_version.unwrap_or("fixture"),
            request.cancel.as_ref(),
        )
    })
}

#[tokio::test]
async fn 无效安装版本在准备目录和复制存档前失败() {
    for (game, loader_version, field) in [
        ("无效 版本", "fixture", "Minecraft 版本"),
        ("1.20.1", "无效 版本", "加载器版本"),
    ] {
        let fixture = tempfile::tempdir().unwrap();
        let client = fixture.path().join("客户端");
        let world = client.join("saves/测试存档");
        let output = fixture.path().join("服务端");
        std::fs::create_dir_all(client.join("mods")).unwrap();
        std::fs::create_dir_all(&world).unwrap();
        std::fs::write(world.join("level.dat"), b"controlled world").unwrap();
        let mut request: BuildRequest = serde_json::from_value(serde_json::json!({
            "client_root": client,
            "world_name": "测试存档",
            "loader": triage_core::Loader::Fabric,
            "game_version": game,
            "loader_version": loader_version,
            "java_path": crate::launch::controlled_process::java(),
            "copy_dirs_resolved": true,
            "jvm": triage_config::JvmConfig::default(),
            "properties": triage_config::ServerPropertiesDefaults::default(),
        }))
        .unwrap();
        request.out_dir = output.display().to_string();
        let events = Mutex::new(Vec::new());
        let result = build_server_inner_with_services(
            request,
            |stage| events.lock().unwrap().push(stage),
            Arc::new(|_| {}),
            11,
            Arc::new(|| false),
            None,
            BuildServices {
                install: controlled_install,
                launch_budget: None,
                record_launch_failure: None,
            },
        )
        .await;
        assert!(
            !output.exists(),
            "本地版本错误不应创建输出或复制存档：{field}"
        );
        let Err(error) = result else {
            panic!("应拒绝无效的{field}");
        };
        assert!(
            error.contains(field) && error.contains("含有不允许的字符"),
            "{error}"
        );
        let events = events.into_inner().unwrap();
        assert!(matches!(
            events.as_slice(),
            [BuildStage::Precheck { .. }, BuildStage::Failed { stage_label, cancelled: false, .. }]
                if stage_label == "预检查"
        ));
        assert_eq!(
            std::fs::read(world.join("level.dat")).unwrap(),
            b"controlled world"
        );
    }
}

#[tokio::test]
async fn 生产构建取消事件覆盖安装配置复制启动和打包() {
    for (case, stop_stage, cancelled) in [
        ("cancel", None, true),
        ("failed", None, false),
        ("config", Some("copy-configs"), true),
        ("launch", Some("first-launch"), true),
        ("zip", Some("packaging"), true),
    ] {
        let root = std::env::temp_dir().join(format!(
            "modtriage_cancel_pipeline_{}_{case}",
            std::process::id()
        ));
        std::fs::create_dir_all(root.join("client/mods")).unwrap();
        std::fs::create_dir_all(root.join("client/config")).unwrap();
        std::fs::write(root.join("client/config/保存.toml"), b"original").unwrap();
        let mut request: BuildRequest = serde_json::from_value(serde_json::json!({
            "client_root": root.join("client"),
            "loader": triage_core::Loader::Fabric, "loader_version": case,
            "game_version": "1.20.1", "java_path": crate::launch::controlled_process::java(),
            "jvm": triage_config::JvmConfig::default(),
            "properties": triage_config::ServerPropertiesDefaults::default(),
            "copy_dirs": ["config"], "copy_dirs_resolved": true,
            "accept_eula": true, "verify_launch": case == "launch", "zip_after": case == "zip"
        }))
        .unwrap();
        request.out_dir = root.join("server").display().to_string();
        request.jar_digests = Some(std::collections::BTreeMap::new());
        request.server_mods_resolved = true;
        let flag = Arc::new(AtomicBool::new(false));
        let shared = flag.clone();
        let events = Mutex::new(Vec::new());
        let emit = |stage| {
            let json = serde_json::to_value(stage).unwrap();
            if stop_stage == json["kind"].as_str() {
                flag.store(true, Ordering::SeqCst);
            }
            events.lock().unwrap().push(json);
        };
        let runtime_thread = std::thread::current().id();
        let temporary = root.join("server/config/保存.toml.copying");
        let cancel = Arc::new(move || {
            if !shared.load(Ordering::SeqCst) {
                return false;
            }
            if case != "config" {
                return true;
            }
            if std::fs::metadata(&temporary).is_ok_and(|meta| meta.len() > 0) {
                assert_ne!(std::thread::current().id(), runtime_thread);
                return true;
            }
            false
        });
        let result = build_server_inner_with_services(
            request,
            emit,
            Arc::new(|_| {}),
            10,
            cancel,
            None,
            BuildServices {
                install: controlled_install,
                launch_budget: Some(std::time::Duration::from_secs(5)),
                record_launch_failure: None,
            },
        )
        .await;
        assert!(result.is_err(), "{case}必须失败或取消");
        let events = events.lock().unwrap();
        let failures: Vec<_> = events
            .iter()
            .filter(|event| event["kind"] == "failed")
            .collect();
        assert_eq!(failures.len(), 1, "{case}应仅有一个失败终态：{events:?}");
        assert_eq!(failures[0]["cancelled"], cancelled, "{case}");
        assert!(!events.iter().any(|event| event["kind"] == "done"));
        if case == "config" {
            assert_eq!(failures[0]["stage_label"], "复制配置");
            assert!(!root.join("server/config/保存.toml").exists());
            assert!(!root.join("server/config/保存.toml.copying").exists());
            assert_eq!(
                std::fs::read(root.join("client/config/保存.toml")).unwrap(),
                b"original"
            );
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn 失败事件取消字段只由明确类别决定() {
    let events = Mutex::new(Vec::new());
    let emit = |stage| {
        events
            .lock()
            .unwrap()
            .push(serde_json::to_value(stage).unwrap());
    };
    stage_fail(&emit, "写文件", "普通错误详情含取消两字".into());
    stage_cancelled(&emit, "打包", "用户停止".into());
    let events = events.lock().unwrap();
    assert_eq!(events[0]["cancelled"], false);
    assert_eq!(events[1]["cancelled"], true);
    assert_eq!(events[0]["error"], "普通错误详情含取消两字");
    assert_eq!(events[0]["retryable"], true);
}

#[tokio::test]
async fn 启动错误映射保留本轮观察和取消口径() {
    let fixture = tempfile::tempdir().unwrap();
    let captured = Mutex::new(None);
    let record = |value: &crate::launch::LaunchOutcome| {
        *captured.lock().unwrap() = Some(value.clone());
    };
    let services = BuildServices {
        install: controlled_install,
        launch_budget: None,
        record_launch_failure: Some(&record),
    };
    let original = "本机启动失败夹具";
    let events = Mutex::new(Vec::new());
    let emit = |stage| events.lock().unwrap().push(stage);
    let runtime = crate::installer::RuntimeLaunch::FabricJar(fixture.path().join("服务端.jar"));
    let error = crate::launch::run_once_with_budget(
        std::path::Path::new(original),
        fixture.path(),
        &runtime,
        &|| true,
        &|_| {},
        crate::launch::LaunchVerification {
            wait_for_done: false,
            budget: None,
            expected_mods: &std::collections::BTreeMap::new(),
        },
    )
    .await
    .unwrap_err();
    let detail = launch_stage_failure(&emit, &services, 91, "首次启动", error);
    assert!(detail.contains("已取消"));
    assert!(matches!(
        events.lock().unwrap().as_slice(),
        [BuildStage::Failed {
            cancelled: true,
            ..
        }]
    ));
    let receipt = captured.lock().unwrap().take().unwrap();
    assert_eq!(receipt.log_path, "");
    assert!(std::path::Path::new(&receipt.observation_path).is_file());
}

#[test]
fn 终态只发送一次且屏蔽迟到进度() {
    let terminal = AtomicBool::new(false);
    let events = Mutex::new(Vec::new());
    let emit = |stage| {
        emit_build_stage(&terminal, stage, |stage| {
            events
                .lock()
                .unwrap()
                .push(serde_json::to_value(stage).unwrap());
        });
    };
    stage_cancelled(&emit, "预检查", "用户停止".into());
    stage_fail(&emit, "兜底", "重复失败".into());
    emit(BuildStage::Done {
        out_dir: "中文目录".into(),
        zip: None,
    });
    emit(BuildStage::CopyMods { done: 1, total: 2 });
    let events = events.lock().unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["cancelled"], true);
}

#[test]
fn 未消费取消回调的普通失败不被迟到标志改判() {
    let flag = Arc::new(AtomicBool::new(false));
    let shared = flag.clone();
    let (cancel, observed) = observed_cancel(Arc::new(move || shared.load(Ordering::SeqCst)));
    assert!(!cancel());
    flag.store(true, Ordering::SeqCst);
    assert!(!observed.load(Ordering::SeqCst));
    assert!(cancel());
    assert!(observed.load(Ordering::SeqCst));
}

#[test]
fn 准备目录取消与普通错误可以稳定区分() {
    let (cancel, observed) = observed_cancel(Arc::new(|| true));
    assert!(
        prepare_build_directories(std::path::Path::new("未创建目录"), cancel.as_ref()).is_err()
    );
    assert!(observed.load(Ordering::SeqCst));
    let (cancel, observed) = observed_cancel(Arc::new(|| false));
    let invalid = std::env::temp_dir()
        .join(format!("modtriage_cancel_missing_{}", std::process::id()))
        .join("a");
    assert!(
        copy_verified_mod(
            &invalid,
            &invalid.with_extension("jar"),
            "",
            cancel.as_ref()
        )
        .is_err()
    );
    assert!(!observed.load(Ordering::SeqCst));
}

#[tokio::test]
async fn 生产预检保留真实探测阻断和风险确认() {
    let root = create_zip_staging(&std::env::temp_dir(), 7622, None).unwrap();
    let client = root.join("客户端");
    let output = root.join("服务端");
    std::fs::create_dir(&client).unwrap();
    let java = crate::launch::controlled_process::java();
    let mut request: BuildRequest = serde_json::from_value(serde_json::json!({
        "client_root": client,

        "loader": triage_core::Loader::Fabric,
        "game_version": "1.21.1",
        "java_path": java,
        "jvm": triage_config::JvmConfig::default(),
        "properties": triage_config::ServerPropertiesDefaults::default(),
        "zip_only": true,
    }))
    .unwrap();
    request.out_dir = output.display().to_string();
    let error = preflight_zip_only(&request, Arc::new(|| false))
        .await
        .unwrap_err();
    assert!(error.contains("需要 Java 21"), "{error}");
    let error = preflight_zip_only(&request, Arc::new(|| true))
        .await
        .unwrap_err();
    assert!(error.contains("取消"), "{error}");
    request.accept_java_risk = true;
    preflight_zip_only(&request, Arc::new(|| false))
        .await
        .unwrap();
    assert!(!output.exists());

    std::fs::create_dir(client.join("mods")).unwrap();
    let staging = root.join("暂存");
    request.out_dir = staging.to_string_lossy().into_owned();
    request.jar_digests = Some(std::collections::BTreeMap::new());
    request.server_mods_resolved = true;
    let result = build_server_inner_with_services(
        request,
        |_| {},
        Arc::new(|_| {}),
        10,
        Arc::new(|| false),
        Some(&output),
        BuildServices {
            install: controlled_install,
            launch_budget: None,
            record_launch_failure: None,
        },
    )
    .await
    .unwrap();
    assert!(
        result.warnings.iter().any(|message| {
            message.contains("需要 Java 21") && message.contains("你已确认")
        })
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn 配置复制在大文件部分写入后取消并保留原目标() {
    let root = create_zip_staging(&std::env::temp_dir(), 7623, None).unwrap();
    let client = root.join("客户端");
    let output = root.join("服务端");
    let source = client.join("config");
    let target = output.join("config");
    std::fs::create_dir_all(&source).unwrap();
    std::fs::create_dir_all(&target).unwrap();
    let bytes = vec![7u8; 256 * 1024];
    std::fs::write(source.join("大配置.dat"), &bytes).unwrap();
    let finished = target.join("大配置.dat");
    std::fs::write(&finished, b"previous").unwrap();
    let temporary = target.join("大配置.dat.copying");
    let conflicting_temp = temporary.with_file_name("大配置.dat.copying1");
    std::fs::write(&temporary, b"existing").unwrap();
    let partial = std::sync::atomic::AtomicU64::new(0);
    let cancel = || {
        let size = std::fs::metadata(&conflicting_temp).map_or(0, |meta| meta.len());
        if size > 0 {
            partial.store(size, Ordering::SeqCst);
        }
        size > 0
    };
    let spec = triage_config::CopySpec::from_dir_name("config");
    let error = copy_spec_tree(&source, &target, &spec, &cancel, &client, &output).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::Interrupted);
    assert!((1..=64 * 1024).contains(&partial.load(Ordering::SeqCst)));
    assert!(!conflicting_temp.exists());
    assert_eq!(std::fs::read(temporary).unwrap(), b"existing");
    assert_eq!(std::fs::read(finished).unwrap(), b"previous");
    assert_eq!(std::fs::read(source.join("大配置.dat")).unwrap(), bytes);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn 配置复制取消有稳定中断类型和消费票据() {
    let root = std::env::temp_dir().join(format!("modtriage_cancel_copy_{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let client = root.join("client");
    let output = root.join("server");
    std::fs::create_dir_all(client.join("config")).unwrap();
    let (cancel, observed) = observed_cancel(Arc::new(|| true));
    let spec = triage_config::CopySpec::from_dir_name("config");
    let error = copy_spec_tree(
        &client.join("config"),
        &output.join("config"),
        &spec,
        cancel.as_ref(),
        &client,
        &output,
    )
    .unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::Interrupted);
    assert!(observed.load(Ordering::SeqCst));
    std::fs::remove_dir_all(root).unwrap();
}
