use super::*;
use crate::scanner::decision_memory::{self as memory, LocalFact, Session};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

fn root(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("modtriage-memory-{label}-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn jar(dir: &Path, version: &str) {
    造_名单测试_jar(
        dir,
        "中文.jar",
        "fabric.mod.json",
        &format!(
            r#"{{"schemaVersion":1,"id":"localmod","name":"测试","version":"{version}","environment":"server"}}"#
        ),
    );
}

fn candidate(name: &str) -> ModProfile {
    let mut profile = fake_profile(name, SideRequirement::BothSides);
    profile.file_name = format!("{name}.jar");
    profile.file_sha256 = Some("a".repeat(64));
    profile.verdict.supporting.push(Evidence::new(
        "local-metadata",
        "本地元数据",
        Some(SideRequirement::BothSides),
        Confidence::Certain,
        "描述符明确声明服务端",
    ));
    profile
}

async fn run(dir: &Path, scanner: &Scanner) -> ScanOutcome {
    let mut req = 扫描请求(dir, false);
    req.source_ids.clear();
    scanner
        .run(
            req,
            Arc::new(|_| {}),
            Arc::new(|_, _, _| {}),
            Arc::new(|| false),
            空日志(),
        )
        .await
        .unwrap()
}

#[tokio::test]
async fn 第二次扫描跳过解析且不添票不延长确认时间() {
    let dir = root("hot");
    jar(&dir, "1.0");
    let cache = dir.join("cache");
    let mut req = 扫描请求(&dir, false);
    req.source_ids.clear();
    let policy = memory::scope(&req).unwrap();
    let before = jar_snapshot(&dir, &|| false).unwrap();
    let cold = Arc::new(Session::open(&cache, policy.clone(), &before, 60).unwrap());
    let result = run(
        &dir,
        &Scanner::new(make_http()).with_decision_memory(Some(cold.clone())),
    )
    .await;
    assert_eq!(result.fresh_local_facts.len(), 1);
    cold.commit(&cache, result.fresh_local_facts).unwrap();
    let bytes = fs::read(cache.join("local-decisions-v1.json")).unwrap();
    let hot = Arc::new(Session::open(&cache, policy.clone(), &before, 60).unwrap());
    let mut scanner = Scanner::new(make_http()).with_decision_memory(Some(hot.clone()));
    // 真正重读时没有任何探测器可产出确定判定，故能区分热命中和重复解析。
    scanner.probes.clear();
    let repeated = run(&dir, &scanner).await;
    assert_eq!(
        serde_json::to_value(&repeated.profiles).unwrap(),
        serde_json::to_value(&result.profiles).unwrap()
    );
    assert_eq!(repeated.profiles[0].verdict.supporting.len(), 1);
    assert!(repeated.fresh_local_facts.is_empty());
    hot.commit(&cache, repeated.fresh_local_facts).unwrap();
    assert_eq!(
        fs::read(cache.join("local-decisions-v1.json")).unwrap(),
        bytes
    );
    for ttl_policy in [
        Session::open(&cache, policy.clone(), &before, 0).unwrap(),
        Session::open(&cache, "其他策略".into(), &before, 60).unwrap(),
    ] {
        let mut scanner =
            Scanner::new(make_http()).with_decision_memory(Some(Arc::new(ttl_policy)));
        scanner.probes.clear();
        assert_eq!(
            run(&dir, &scanner).await.profiles[0].verdict.requirement,
            SideRequirement::Unresolved
        );
    }
    jar(&dir, "2.0");
    let changed = jar_snapshot(&dir, &|| false).unwrap();
    assert_ne!(before, changed);
    for session in [
        hot,
        Arc::new(Session::open(&cache, policy, &changed, 60).unwrap()),
    ] {
        let mut scanner = Scanner::new(make_http()).with_decision_memory(Some(session));
        scanner.probes.clear();
        assert_eq!(
            run(&dir, &scanner).await.profiles[0].verdict.requirement,
            SideRequirement::Unresolved
        );
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn 来源规则名单模式和复筛均隔离() {
    let mut req = 扫描请求(Path::new("."), false);
    let baseline = memory::scope(&req).unwrap();
    req.scan_mode = ScanMode::Full;
    assert_ne!(memory::scope(&req).unwrap(), baseline);
    req.scan_mode = ScanMode::Fast;
    req.source_ids.clear();
    assert_ne!(memory::scope(&req).unwrap(), baseline);
    req.source_ids.push("fake".into());
    req.recheck = true;
    assert_ne!(memory::scope(&req).unwrap(), baseline);
    req.recheck = false;
    req.client_list = Some(crate::clientlist::ClientModList::builtin());
    assert_ne!(memory::scope(&req).unwrap(), baseline);
    req.client_list = None;
    req.rules.rules.reverse();
    assert_ne!(memory::scope(&req).unwrap(), baseline);
}

#[test]
fn 弱证据旧档案人工故障及多组件不能入库() {
    let profile = candidate("身份");
    assert!(LocalFact::capture(&profile).is_some());
    let invalid: &[fn(&mut ModProfile)] = &[
        |p| p.file_sha256 = None,
        |p| p.version.clear(),
        |p| p.mod_id.clear(),
        |p| p.descriptor_read = false,
        |p| p.overridden = true,
        |p| p.verdict.supporting[0].provider = "manual".into(),
        |p| p.verdict.supporting[0].provider = "dependency-rescue".into(),
        |p| p.verdict.supporting[0].provider = "modrinth".into(),
        |p| p.verdict.supporting[0].confidence = Confidence::Probable,
        |p| p.verdict.supporting[0].kind = triage_core::EvidenceKind::NetworkError,
        |p| p.warnings.push("临时故障".into()),
        |p| p.nested_jars = 1,
        |p| p.verdict.dissenting.push(p.verdict.supporting[0].clone()),
        |p| p.verdict.inconclusive.push(p.verdict.supporting[0].clone()),
    ];
    for change in invalid {
        let mut weaker = profile.clone();
        change(&mut weaker);
        assert!(LocalFact::capture(&weaker).is_none());
    }
}

#[test]
fn 同文件修订可追溯且清理后旧会话不能回填() {
    let dir = root("revision");
    let cache = dir.join("cache");
    let mut profile = candidate("旧侧别");
    let hashes = BTreeMap::from([(
        profile.file_name.clone(),
        profile.file_sha256.clone().unwrap(),
    )]);
    let first = Session::open(&cache, "策略一".into(), &hashes, 60).unwrap();
    first
        .commit(&cache, vec![LocalFact::capture(&profile).unwrap()])
        .unwrap();
    let next = Session::open(&cache, "策略二".into(), &hashes, 60).unwrap();
    profile.verdict.requirement = SideRequirement::DisplayOnly;
    profile.verdict.supporting[0].supports = Some(SideRequirement::DisplayOnly);
    next.commit(&cache, vec![LocalFact::capture(&profile).unwrap()])
        .unwrap();
    let json: BTreeMap<String, serde_json::Value> =
        serde_json::from_slice(&fs::read(cache.join("local-decisions-v1.json")).unwrap()).unwrap();
    let entry = json.values().next().unwrap();
    assert_eq!(entry["revisions"][0]["side"], "both-sides");
    assert_eq!(entry["revisions"][0]["scope"], "策略一");
    assert_eq!(entry["fact"]["verdict"]["requirement"], "display-only");
    assert_eq!(memory::clear(&cache).unwrap().0, 1);
    next.commit(&cache, vec![LocalFact::capture(&profile).unwrap()])
        .unwrap();
    assert!(!cache.join("local-decisions-v1.json").exists());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn 锁文件硬链接不写目标且竞争超时可退出() {
    let dir = root("lock");
    let cache = dir.join("cache");
    fs::create_dir_all(&cache).unwrap();
    let lock = dir.join("local-decisions.lock");
    let other = dir.join("保护文件");
    fs::write(&other, [0; 8]).unwrap();
    fs::hard_link(&other, &lock).unwrap();
    assert!(memory::clear(&cache).is_err());
    assert_eq!(fs::read(&other).unwrap(), [0; 8]);
    fs::remove_file(&lock).unwrap();
    let held = fs::File::create(&lock).unwrap();
    held.lock().unwrap();
    let start = std::time::Instant::now();
    assert!(Session::open(&cache, "测试".into(), &BTreeMap::new(), 60).is_err());
    assert!(start.elapsed() < Duration::from_secs(5));
    drop(held);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn 两个独立进程合并不同档案不丢失() {
    const CHILD: &str = "MODTRIAGE_MEMORY_TEST_CHILD";
    if let Some(name) = std::env::var_os(CHILD) {
        let cache = PathBuf::from(std::env::var_os("MODTRIAGE_MEMORY_TEST_DIR").unwrap());
        let session = Session::open(&cache, "进程测试".into(), &BTreeMap::new(), 60).unwrap();
        // 两个进程各自持有独立会话，并多次竞争同一快照。
        for i in 0..8 {
            session
                .commit(
                    &cache,
                    vec![
                        LocalFact::capture(&candidate(&format!("{}-{i}", name.display()))).unwrap(),
                    ],
                )
                .unwrap();
        }
        return;
    }
    let dir = root("process");
    let cache = dir.join("cache");
    let mut children = vec![];
    for name in ["甲", "乙"] {
        children.push(
            crate::proc::hidden(std::env::current_exe().unwrap())
                .arg("--exact")
                .arg("scanner::tests::decision_memory_tests::两个独立进程合并不同档案不丢失")
                .env(CHILD, name)
                .env("MODTRIAGE_MEMORY_TEST_DIR", &cache)
                .spawn()
                .unwrap(),
        );
    }
    for mut child in children {
        assert!(child.wait().unwrap().success());
    }
    let value: BTreeMap<String, serde_json::Value> =
        serde_json::from_slice(&fs::read(cache.join("local-decisions-v1.json")).unwrap()).unwrap();
    assert_eq!(value.len(), 16);
    fs::remove_dir_all(dir).unwrap();
}
