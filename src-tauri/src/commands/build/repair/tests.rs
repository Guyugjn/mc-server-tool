use super::*;
use crate::commands::build::{
    BuildRequest, BuildServices, InstallFuture, build_server_inner_with_services,
};
use triage_core::dependency::{DependencyDetail, DependencyRelation, VersionDialect};

fn profile(id: &str) -> ModProfile {
    serde_json::from_value(json!({"id":id,"mod_id":id,"file_name":format!("{id}.jar"),"file_path":format!("mods/{id}.jar"),"file_size":8,"loader":"fabric","metadata_origin":"fabric.mod.json","descriptor_read":true,"display_name":id,"description":"","version":"1.0","entrypoints":["main"],"dependency_sides":[],"readable":true,"verdict":{"requirement":"both-sides","supporting":[],"dissenting":[],"inconclusive":[]}})).unwrap()
}
fn install_fixture(request: crate::installer::InstallRequest<'_>) -> InstallFuture<'_> {
    Box::pin(async move {
        for name in ["fabric-server-launch.jar", "server.jar"] {
            fs::write(request.out_dir.join(name), b"controlled").unwrap();
        }
        let mode = request.loader_version.unwrap();
        fs::write(request.out_dir.join("mode"), mode).unwrap();
        InstalledRuntime::capture(
            request.out_dir,
            request.loader,
            request.game_version,
            mode,
            request.cancel.as_ref(),
        )
    })
}
struct Fixture {
    slot: RepairSlot,
    state: AppState,
    id: String,
    root: tempfile::TempDir,
}
impl Fixture {
    async fn build(mode: &str) -> Self {
        let root = tempfile::tempdir().unwrap();
        let client = root.path().join("客户端");
        let out = root.path().join("生成服");
        fs::create_dir_all(client.join("mods")).unwrap();
        fs::create_dir_all(client.join("kubejs/server_scripts")).unwrap();
        let mut profiles = Vec::new();
        let mut selected = Vec::new();
        match mode {
            "repair_move" => {
                profiles.push(profile("clientmod"));
                selected.push("clientmod.jar");
            }
            "repair_restore" => {
                let mut host = profile("hostmod");
                host.dependency_details.push(DependencyDetail {
                    mod_id: "missinglib".into(),
                    relation: DependencyRelation::Required,
                    dialect: VersionDialect::Fabric,
                    ..Default::default()
                });
                profiles.push(host);
                profiles.push(profile("missinglib"));
                selected.push("hostmod.jar");
            }
            "repair_script" => {
                fs::write(
                    client.join("kubejs/server_scripts/broken.js"),
                    b"synthetic script",
                )
                .unwrap();
            }
            _ => unreachable!(),
        }
        for p in &profiles {
            use std::io::Write;
            let file = fs::File::create(client.join("mods").join(&p.file_name)).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            zip.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
                .unwrap();
            let body =
                json!({"schemaVersion":1,"id":p.mod_id,"version":"1.0","name":p.display_name});
            zip.write_all(body.to_string().as_bytes()).unwrap();
            drop(zip.finish().unwrap());
        }
        let mut req:BuildRequest=serde_json::from_value(json!({"client_root":client,"java_path":crate::launch::controlled_process::java(),"loader":"fabric","game_version":"1.20.1","loader_version":mode,"jvm":triage_config::JvmConfig::default(),"properties":triage_config::ServerPropertiesDefaults::default(),"server_mods_resolved":true,"server_mods":selected,"copy_dirs_resolved":true,"copy_dirs":["kubejs"],"accept_eula":true,"check_launch":true})).unwrap();
        req.out_dir = out.display().to_string();
        req.bind_repair = true;
        req.jar_digests =
            Some(crate::scan_files::jar_snapshot(&client.join("mods"), &|| false).unwrap());
        let mut build = build_server_inner_with_services(
            req,
            |_| {},
            Arc::new(|_| {}),
            17,
            Arc::new(|| false),
            None,
            BuildServices {
                install: install_fixture,
                launch_budget: Some(std::time::Duration::from_secs(10)),
                record_launch_failure: None,
            },
        )
        .await
        .unwrap();
        assert!(build.launch_failed);
        assert_eq!(build.launch_attempts.len(), 1);
        let state = crate::config_test_state(root.path());
        let slot = RepairSlot::default();
        slot.register(
            17,
            build
                .repair_seed
                .take()
                .expect("普通目录且有本轮观察，应提供核对"),
            profiles,
            super::super::super::scan::current_scan_run_id(),
            &state.config().overrides,
        )
        .unwrap();
        Self {
            slot,
            state,
            id: build.launch_attempts[0].attempt_id.clone(),
            root,
        }
    }
    async fn request(&self, id: &str, request: Request) -> Result<RepairView, String> {
        dispatch(&self.state, &self.slot, 17, id.into(), request).await
    }
}

#[tokio::test]
async fn 三类失败从真实构建输出逐轮确认复验再撤销() {
    for mode in ["repair_move", "repair_restore", "repair_script"] {
        let f = Fixture::build(mode).await;
        let plan = f.request(&f.id, Request::Preview).await.unwrap();
        let action = plan.action.expect("强证据应有计划");
        assert!(plan.history.is_empty());
        let step = f
            .request(&f.id, Request::Apply(action.plan_id.clone()))
            .await
            .unwrap();
        assert_eq!(step.history.len(), 1, "{:?}", step.stop_reason);
        assert_eq!(step.attempts.len(), 1);
        assert!(step.attempts[0].reached_done);
        assert!(step.attempts[0].failure.is_none());
        let out = f.root.path().join("生成服");
        for n in [1, 2] {
            let properties =
                fs::read_to_string(out.join(format!("启动前监听配置-{n}.txt"))).unwrap();
            // 验证沿用正式监听设置：不再注入回环地址或临时端口。
            assert!(!properties.contains("server-ip=127.0.0.1"));
            assert!(!properties.contains("server-port=0\n"));
            assert_eq!(
                properties,
                triage_config::ServerPropertiesDefaults::default().render()
            );
        }
        assert_eq!(
            fs::read_to_string(out.join("server.properties")).unwrap(),
            triage_config::ServerPropertiesDefaults::default().render()
        );
        assert!(!out.join(crate::launch::RECOVERY_NAME).exists());
        assert!(step.action.is_none());
        assert!(step.stop_reason.as_deref().unwrap().contains("通过"));
        assert!(
            f.request(&f.id, Request::Apply(action.plan_id.clone()))
                .await
                .is_err()
        );
        let fresh = f.request(&f.id, Request::Preview).await.unwrap();
        assert_eq!(fresh.attempt_id, step.attempt_id);
        assert!(fresh.action.is_none());
        let target = Path::new(&action.to);
        assert!(target.is_file());
        let back = f
            .request(&step.attempt_id, Request::Undo(action.plan_id))
            .await
            .unwrap();
        assert!(back.history[0].undone);
        assert!(back.undo_plan_id.is_none());
        assert!(!target.exists());
        let source = Path::new(&action.from);
        assert!(source.is_file());
        let client = f.root.path().join("客户端");
        let path = match mode {
            "repair_move" => client.join("mods/clientmod.jar"),
            "repair_restore" => client.join("mods/missinglib.jar"),
            _ => client.join("kubejs/server_scripts/broken.js"),
        };
        assert_eq!(digest(&path, &|| false).unwrap(), action.sha256);
        let journal = fs::read_to_string(back.log_path.unwrap()).unwrap();
        for key in ["确认修复", "已应用", "复验结束", "已撤销", &action.sha256] {
            assert!(journal.contains(key));
        }
    }
}
#[tokio::test]
async fn 确认后同长篡改拒绝写入和重启() {
    let f = Fixture::build("repair_move").await;
    let preview = f.request(&f.id, Request::Preview).await.unwrap();
    let action = preview.action.unwrap();
    fs::write(&action.from, b"otherjar").unwrap();
    let view = f
        .request(&f.id, Request::Apply(action.plan_id))
        .await
        .unwrap();
    assert!(view.history.is_empty() && view.attempts.is_empty());
    assert!(view.stop_reason.is_some());
    assert_eq!(fs::read(action.from).unwrap(), b"otherjar");
    assert!(!Path::new(&action.to).exists());
}
#[tokio::test]
async fn 不采信旧轮日志且并发构建不能修复() {
    let f = Fixture::build("repair_move").await;
    let guard = crate::BuildRunningGuard::try_acquire(f.state.build_running()).unwrap();
    assert!(f.request(&f.id, Request::Preview).await.is_err());
    drop(guard);
    let log = f
        .root
        .path()
        .join("生成服")
        .join(format!("启动验证日志-{}.txt", f.id));
    fs::write(log, b"replaced").unwrap();
    let view = f.request(&f.id, Request::Preview).await.unwrap();
    assert!(view.action.is_none());
    assert!(view.stop_reason.unwrap().contains("摘要"));
}
