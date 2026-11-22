use super::*;
use std::sync::{Mutex, atomic::Ordering::SeqCst};

#[derive(Clone, Copy)]
enum Reply {
    Identity,
    Failure,
    Side(Confidence),
}

#[derive(Default)]
struct Calls {
    routes: Mutex<std::collections::HashMap<String, Vec<&'static str>>>,
    batches: Mutex<Vec<(&'static str, usize)>>,
}

struct RecordingSource {
    id: &'static str,
    reply: Reply,
    calls: Arc<Calls>,
}

impl RecordingSource {
    fn record(&self, profile: &ModProfile) -> Vec<Evidence> {
        self.calls
            .routes
            .lock()
            .unwrap()
            .entry(profile.mod_id.clone())
            .or_default()
            .push(self.id);
        vec![match self.reply {
            Reply::Identity => {
                Evidence::new(self.id, self.id, None, Confidence::Verified, "仅有文件身份")
            }
            Reply::Failure => inconclusive(self.id, self.id, "离线模拟网络失败")
                .with_kind(triage_core::EvidenceKind::NetworkError),
            Reply::Side(confidence) => Evidence::new(
                self.id,
                self.id,
                Some(SideRequirement::BothSides),
                confidence,
                "测试运行侧别",
            ),
        }]
    }
}

#[async_trait]
impl RemoteSource for RecordingSource {
    fn id(&self) -> &'static str {
        self.id
    }

    fn label(&self) -> &'static str {
        self.id
    }

    async fn probe(&self, profile: &ModProfile, _: &HttpClient) -> Vec<Evidence> {
        self.record(profile)
    }

    async fn probe_batch(
        &self,
        profiles: &[ModProfile],
        _: &HttpClient,
    ) -> Vec<Option<Vec<Evidence>>> {
        assert!(matches!(self.id, "modrinth" | "curseforge"));
        self.calls
            .batches
            .lock()
            .unwrap()
            .push((self.id, profiles.len()));
        profiles
            .iter()
            .map(|profile| Some(self.record(profile)))
            .collect()
    }
}

#[tokio::test]
async fn 固定次序与来源开关不受旧模式及配置顺序影响() {
    let dir = tempfile::tempdir().unwrap();
    造_待确认_jar(dir.path(), "甲.jar");
    造_待确认_jar(dir.path(), "乙.jar");
    for mode in [ScanMode::Fast, ScanMode::Full] {
        for minekuai_enabled in [true, false] {
            let calls = Arc::new(Calls::default());
            let sources: Vec<Arc<dyn RemoteSource>> = [
                ("curseforge", Reply::Side(Confidence::Certain)),
                ("mcmod", Reply::Side(Confidence::Hint)),
                ("modrinth", Reply::Identity),
                ("minekuai", Reply::Failure),
            ]
            .into_iter()
            .map(|(id, reply)| {
                Arc::new(RecordingSource {
                    id,
                    reply,
                    calls: Arc::clone(&calls),
                }) as Arc<dyn RemoteSource>
            })
            .collect();
            let source_ids = ["curseforge", "mcmod", "modrinth", "modrinth", "minekuai"]
                .into_iter()
                .filter(|id| *id != "minekuai" || minekuai_enabled)
                .map(str::to_owned)
                .collect();
            let online = Arc::new(Mutex::new(Vec::new()));
            let capture = Arc::clone(&online);
            let result = Scanner::new(make_http())
                .with_sources(sources)
                .run(
                    ScanRequest {
                        source_ids,
                        scan_mode: mode,
                        ..扫描请求(dir.path(), false)
                    },
                    Arc::new(move |stage| {
                        if let ScanStage::OnlineProgress { done, total } = stage {
                            capture.lock().unwrap().push((done, total));
                        }
                    }),
                    Arc::new(|_, _, _| {}),
                    Arc::new(|| false),
                    空日志(),
                )
                .await
                .unwrap();
            let mut expected = vec!["modrinth", "mcmod", "curseforge"];
            if minekuai_enabled {
                expected.insert(0, "minekuai");
            }
            assert_eq!(calls.routes.lock().unwrap().len(), 2);
            assert_eq!(
                *calls.batches.lock().unwrap(),
                [("modrinth", 2), ("curseforge", 2)]
            );
            assert_eq!(*online.lock().unwrap(), [(0, 2), (1, 2), (2, 2)]);
            for profile in result.profiles {
                assert_eq!(calls.routes.lock().unwrap()[&profile.mod_id], expected);
                assert_eq!(profile.verdict.requirement, SideRequirement::Unresolved);
                assert!(
                    profile
                        .verdict
                        .inconclusive
                        .iter()
                        .any(|item| item.provider == "curseforge"
                            && item.confidence == Confidence::Hint
                            && item.supports.is_none())
                );
                assert_eq!(
                    profile
                        .verdict
                        .inconclusive
                        .iter()
                        .any(|item| item.provider == "minekuai"
                            && item.kind == triage_core::EvidenceKind::NetworkError),
                    minekuai_enabled
                );
            }
        }
    }
}

#[tokio::test]
async fn 麦块可信侧别无反证才停止且弱证据不能短路() {
    let cancel: CancelFn = Arc::new(|| false);
    for (confidence, counter, reaches_second) in [
        (Confidence::Curated, false, false),
        (Confidence::Curated, true, true),
        (Confidence::Probable, false, true),
    ] {
        let calls = Arc::new(Calls::default());
        let sources: Vec<Arc<dyn RemoteSource>> = [
            ("modrinth", Reply::Identity),
            ("minekuai", Reply::Side(confidence)),
        ]
        .into_iter()
        .map(|(id, reply)| {
            Arc::new(RecordingSource {
                id,
                reply,
                calls: Arc::clone(&calls),
            }) as Arc<dyn RemoteSource>
        })
        .collect();
        let mut profiles = vec![fake_profile("测试", SideRequirement::Unresolved)];
        if counter {
            profiles[0].verdict.dissenting.push(Evidence::new(
                "本地",
                "本地",
                Some(SideRequirement::DisplayOnly),
                Confidence::Probable,
                "现有反证",
            ));
        }
        Scanner::new(make_http())
            .query_pending(
                &mut profiles,
                &sources,
                &扫描请求(Path::new("."), false),
                QueryContext {
                    blocked: &BlockedSources::default(),
                    progress: &(Arc::new(|_| {}) as ProgressFn),
                    on_row: &(Arc::new(|_, _, _| {}) as RowFn),
                    cancel: &cancel,
                    log: &空日志(),
                },
            )
            .await;
        let routes = calls.routes.lock().unwrap();
        assert_eq!(
            routes["测试"],
            if reaches_second {
                &["minekuai", "modrinth"][..]
            } else {
                &["minekuai"][..]
            }
        );
        assert_eq!(profiles[0].verdict.requirement, SideRequirement::BothSides);
        assert_eq!(profiles[0].verdict.is_contested(), counter);
    }
}

struct PipelineState {
    slow_gate: tokio::sync::Semaphore,
    first_slow_started: tokio::sync::Notify,
    slow_active: AtomicUsize,
    slow_peak: AtomicUsize,
    fast_started: AtomicUsize,
    third_fast_started: tokio::sync::Notify,
}

struct PipelinedSource {
    id: &'static str,
    state: Arc<PipelineState>,
}

#[async_trait]
impl RemoteSource for PipelinedSource {
    fn id(&self) -> &'static str {
        self.id
    }

    fn label(&self) -> &'static str {
        self.id
    }

    async fn probe(&self, _: &ModProfile, _: &HttpClient) -> Vec<Evidence> {
        let state = &self.state;
        if self.id == "mcmod" {
            let active = state.slow_active.fetch_add(1, SeqCst) + 1;
            state.slow_peak.fetch_max(active, SeqCst);
            state.first_slow_started.notify_one();
            let _permit = state.slow_gate.acquire().await.unwrap();
            state.slow_active.fetch_sub(1, SeqCst);
        } else if state.fast_started.fetch_add(1, SeqCst) == 2 {
            state.third_fast_started.notify_one();
        }
        vec![inconclusive(self.id, self.id, "只核查身份")]
    }
}

#[tokio::test]
async fn 单路慢后站等待期间前站仍能推进其他档案() {
    let http = make_http();
    assert!(http.set_site_concurrency_if_idle("minekuai", 2));
    assert!(http.set_site_concurrency_if_idle("mcmod", 1));
    let state = Arc::new(PipelineState {
        slow_gate: tokio::sync::Semaphore::new(0),
        first_slow_started: tokio::sync::Notify::new(),
        slow_active: AtomicUsize::new(0),
        slow_peak: AtomicUsize::new(0),
        fast_started: AtomicUsize::new(0),
        third_fast_started: tokio::sync::Notify::new(),
    });
    let sources: Vec<Arc<dyn RemoteSource>> = ["minekuai", "mcmod"]
        .into_iter()
        .map(|id| {
            Arc::new(PipelinedSource {
                id,
                state: Arc::clone(&state),
            }) as Arc<dyn RemoteSource>
        })
        .collect();
    let scanner = Scanner::new(http);
    let mut profiles: Vec<_> = (0..128)
        .map(|n| fake_profile(&format!("待查询档案{n}"), SideRequirement::Unresolved))
        .collect();
    let request = ScanRequest {
        concurrency: 2,
        ..扫描请求(Path::new("."), false)
    };
    let blocked = BlockedSources::default();
    let progress: ProgressFn = Arc::new(|_| {});
    let on_row: RowFn = Arc::new(|_, _, _| {});
    let cancel: CancelFn = Arc::new(|| false);
    let log = 空日志();
    let checking = async {
        state.first_slow_started.notified().await;
        state.third_fast_started.notified().await;
        state.slow_gate.add_permits(1);
    };
    tokio::time::timeout(Duration::from_secs(2), async {
        tokio::join!(
            scanner.query_pending(
                &mut profiles,
                &sources,
                &request,
                QueryContext {
                    blocked: &blocked,
                    progress: &progress,
                    on_row: &on_row,
                    cancel: &cancel,
                    log: &log,
                },
            ),
            checking,
        );
    })
    .await
    .expect("后站尚未完成时，前站的第三个档案仍应开始查证");
    assert_eq!(
        state.slow_peak.load(SeqCst),
        1,
        "单路后站不可再派发排队任务"
    );
    assert_eq!(state.slow_active.load(SeqCst), 0);
    assert_eq!(state.fast_started.load(SeqCst), profiles.len());
    for profile in profiles {
        let evidence: Vec<_> = profile
            .verdict
            .inconclusive
            .iter()
            .map(|item| item.provider.as_str())
            .collect();
        assert_eq!(evidence, ["minekuai", "mcmod"]);
    }
}

struct 批次顺序来源(Arc<Mutex<Vec<usize>>>);

#[async_trait]
impl RemoteSource for 批次顺序来源 {
    fn id(&self) -> &'static str {
        "modrinth"
    }
    fn label(&self) -> &'static str {
        "批次顺序"
    }

    async fn probe(&self, _: &ModProfile, _: &HttpClient) -> Vec<Evidence> {
        self.0.lock().unwrap().push(0);
        vec![inconclusive(self.id(), self.label(), "名称补查未定")]
    }

    async fn probe_batch(
        &self,
        profiles: &[ModProfile],
        _: &HttpClient,
    ) -> Vec<Option<Vec<Evidence>>> {
        self.0.lock().unwrap().push(profiles.len());
        vec![None; profiles.len()]
    }
}

#[tokio::test]
async fn 后续精确批查不等待旧批次逐个名称补查() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let sources: Vec<Arc<dyn RemoteSource>> =
        vec![Arc::new(批次顺序来源(Arc::clone(&calls)))];
    let mut profiles: Vec<_> = (0..65)
        .map(|i| fake_profile(&format!("模组{i}"), SideRequirement::Unresolved))
        .collect();
    Scanner::new(make_http())
        .query_pending(
            &mut profiles,
            &sources,
            &ScanRequest {
                concurrency: 1,
                ..扫描请求(Path::new("."), false)
            },
            QueryContext {
                blocked: &BlockedSources::default(),
                progress: &(Arc::new(|_| {}) as ProgressFn),
                on_row: &(Arc::new(|_, _, _| {}) as RowFn),
                cancel: &(Arc::new(|| false) as CancelFn),
                log: &空日志(),
            },
        )
        .await;
    let observed = calls.lock().unwrap();
    assert_eq!(observed.len(), 67);
    assert_eq!(&observed[..2], &[64, 1]);
    assert!(observed[2..].iter().all(|&size| size == 0));
}

#[tokio::test]
async fn 取消时不再查候选档案的后续站点或累计进度() {
    let stop = Arc::new(AtomicBool::new(false));
    let calls = Arc::new(Calls::default());
    let sources: Vec<Arc<dyn RemoteSource>> =
        [("minekuai", Reply::Identity), ("modrinth", Reply::Identity)]
            .into_iter()
            .map(|(id, reply)| {
                Arc::new(RecordingSource {
                    id,
                    reply,
                    calls: Arc::clone(&calls),
                }) as Arc<dyn RemoteSource>
            })
            .collect();
    let mut profiles = vec![fake_profile("测试", SideRequirement::Unresolved)];
    let done = Arc::new(Mutex::new(Vec::new()));
    let capture = Arc::clone(&done);
    let stop_on_row = Arc::clone(&stop);
    Scanner::new(make_http())
        .query_pending(
            &mut profiles,
            &sources,
            &扫描请求(Path::new("."), false),
            QueryContext {
                blocked: &BlockedSources::default(),
                progress: &(Arc::new(move |stage| {
                    if let ScanStage::OnlineProgress { done, total } = stage {
                        capture.lock().unwrap().push((done, total));
                    }
                }) as ProgressFn),
                on_row: &(Arc::new(move |_, _, _| stop_on_row.store(true, SeqCst)) as RowFn),
                cancel: &(Arc::new(move || stop.load(SeqCst)) as CancelFn),
                log: &空日志(),
            },
        )
        .await;
    assert_eq!(calls.routes.lock().unwrap()["测试"], ["minekuai"]);
    assert!(calls.batches.lock().unwrap().is_empty());
    assert_eq!(*done.lock().unwrap(), [(0, 1)]);
}
