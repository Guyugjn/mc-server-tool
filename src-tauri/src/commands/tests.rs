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
        "client_root": "D:\\客户端",
        "out_dir": "D:\\服务端",
        "loader": triage_core::Loader::Fabric,
        "java_path": "D:\\运行时\\bin\\java.exe",
        "jvm": triage_config::JvmConfig::default(),
        "properties": triage_config::ServerPropertiesDefaults::default(),
    })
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
    let first = create_zip_staging(&root, 17).unwrap();
    std::fs::write(first.join("文件"), b"data").unwrap();
    let second = create_zip_staging(&root, 17).unwrap();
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
        profiles: vec![],
        summary: ScanSummary::default(),
        cancelled: false,
        finished_at: "现在".into(),
        directory: PathBuf::from(&req.client_root)
            .join("mods")
            .display()
            .to_string(),
    };
    resolve_saved_build_mods(&mut req, &saved);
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
