//! 可注入延迟下载夹具；不访问网络、不借用凭据，实际校验并提交临时文件。

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use super::pipeline;
use super::safety::{self, ExpectedHash};
use super::tests::TestDir;

#[derive(Default)]
struct Metrics {
    active: AtomicUsize,
    maximum: AtomicUsize,
    started: AtomicUsize,
    finished: AtomicUsize,
}

struct Active(Arc<Metrics>);
impl Drop for Active {
    fn drop(&mut self) {
        self.0.active.fetch_sub(1, Ordering::SeqCst);
        self.0.finished.fetch_add(1, Ordering::SeqCst);
    }
}

async fn delayed(
    index: usize,
    delay: Duration,
    metrics: Arc<Metrics>,
    root: std::path::PathBuf,
    fail: bool,
) -> Result<usize, String> {
    metrics.started.fetch_add(1, Ordering::SeqCst);
    let active = metrics.active.fetch_add(1, Ordering::SeqCst) + 1;
    metrics.maximum.fetch_max(active, Ordering::SeqCst);
    let _active = Active(metrics);
    tokio::time::sleep(delay).await;
    if fail {
        return Err("受控下载失败".into());
    }
    super::blocking(move || {
        let bytes = format!("受控文件-{index}").into_bytes();
        let target = safety::target(&root, &format!("mods/{index}.jar"))?;
        let hash = ExpectedHash::Sha256(safety::hash_reader::<sha2::Sha256>(
            &bytes[..],
            bytes.len() as u64,
            &|| false,
        )?);
        let (temporary, mut handle) = crate::path_safety::open_unique_temp(&target, ".copying")
            .map_err(|_| "无法创建受控夹具临时文件")?;
        use std::io::Write;
        handle.write_all(&bytes).map_err(|_| "写入受控夹具失败")?;
        handle.sync_all().map_err(|_| "同步受控夹具失败")?;
        drop(handle);
        assert!(safety::verified(
            &temporary,
            bytes.len() as u64,
            &hash,
            &|| false
        )?);
        safety::commit(&temporary, &target)?;
        Ok(index)
    })
    .await
}

async fn measure(count: usize, limit: usize, delay: Duration) -> (Duration, usize) {
    let temp = TestDir::new();
    let metrics = Arc::new(Metrics::default());
    let start = Instant::now();
    let result = pipeline::run(
        (0..count).collect(),
        limit,
        Arc::new(|| false),
        |index| delayed(index, delay, metrics.clone(), temp.0.clone(), false),
        |_| std::future::ready(Ok(())),
    )
    .await
    .unwrap();
    assert_eq!(result.len(), count);
    assert_eq!(metrics.active.load(Ordering::SeqCst), 0);
    assert_eq!(metrics.finished.load(Ordering::SeqCst), count);
    (start.elapsed(), metrics.maximum.load(Ordering::SeqCst))
}

#[tokio::test]
async fn 四路受控等待有界且确实重叠() {
    let (serial, serial_max) = measure(12, 1, Duration::from_millis(30)).await;
    let (parallel, parallel_max) = measure(12, 4, Duration::from_millis(30)).await;
    assert_eq!(serial_max, 1);
    assert_eq!(parallel_max, 4);
    // 只断言「确实更快」，不断言具体倍数：12 个 30ms 任务的墙钟比在同机高负载
    // （例如同时跑前端测试）下会同时被拉长，3/4 这类硬比例会变成偶发红。
    // 真正的并发契约由上面的 `serial_max == 1` / `parallel_max == 4` 保证。
    assert!(parallel < serial, "串行{serial:?}，四路{parallel:?}");
    println!("受控12文件：串行={serial:?}，四路={parallel:?}，最大在途={parallel_max}");
}

#[tokio::test]
async fn 首项失败不补新任务并收齐在途已验证文件() {
    let temp = TestDir::new();
    let metrics = Arc::new(Metrics::default());
    let mut observed = Vec::new();
    let result = pipeline::run(
        (0..12).collect(),
        4,
        Arc::new(|| false),
        |index| {
            delayed(
                index,
                Duration::from_millis(if index == 0 { 5 } else { 60 }),
                metrics.clone(),
                temp.0.clone(),
                index == 0,
            )
        },
        |index| {
            observed.push(*index);
            std::future::ready(Ok(()))
        },
    )
    .await;
    assert_eq!(result.unwrap_err(), "受控下载失败");
    assert_eq!(metrics.started.load(Ordering::SeqCst), 4);
    assert_eq!(metrics.finished.load(Ordering::SeqCst), 4);
    assert_eq!(metrics.active.load(Ordering::SeqCst), 0);
    observed.sort_unstable();
    assert_eq!(observed, vec![1, 2, 3]);
    assert!(!temp.0.join("mods/0.jar").exists());
    let before: Vec<_> = (1..4)
        .map(|i| std::fs::read(temp.0.join(format!("mods/{i}.jar"))).unwrap())
        .collect();
    tokio::time::sleep(Duration::from_millis(90)).await;
    let after: Vec<_> = (1..4)
        .map(|i| std::fs::read(temp.0.join(format!("mods/{i}.jar"))).unwrap())
        .collect();
    assert_eq!(before, after);
    assert!(!temp.0.join(super::INSTANCE_DESCRIPTOR).exists());
}

#[tokio::test]
async fn 取消后不补任务且等待阻塞写入收尾() {
    let temp = TestDir::new();
    let metrics = Arc::new(Metrics::default());
    let cancelled = Arc::new(AtomicBool::new(false));
    let read = cancelled.clone();
    let start = Instant::now();
    let mut observed = 0;
    let result = pipeline::run(
        (0..12).collect(),
        4,
        Arc::new(move || read.load(Ordering::SeqCst)),
        |index| {
            delayed(
                index,
                Duration::from_millis(if index == 0 { 5 } else { 65 }),
                metrics.clone(),
                temp.0.clone(),
                false,
            )
        },
        |_| {
            observed += 1;
            cancelled.store(true, Ordering::SeqCst);
            std::future::ready(Ok(()))
        },
    )
    .await;
    assert_eq!(result.unwrap_err(), pipeline::CANCELLED);
    assert_eq!(metrics.started.load(Ordering::SeqCst), 4);
    assert_eq!(metrics.finished.load(Ordering::SeqCst), 4);
    assert_eq!(metrics.active.load(Ordering::SeqCst), 0);
    assert_eq!(observed, 4);
    let elapsed = start.elapsed();
    assert!(elapsed >= Duration::from_millis(60));
    println!("受控取消：已启动=4，已收尾=4，耗时={elapsed:?}");
    tokio::time::sleep(Duration::from_millis(90)).await;
    assert_eq!(std::fs::read_dir(temp.0.join("mods")).unwrap().count(), 4);
}

#[tokio::test]
async fn 进度持久化失败也收齐在途不报成功() {
    let temp = TestDir::new();
    let metrics = Arc::new(Metrics::default());
    let mut observed = 0;
    let result = pipeline::run(
        (0..12).collect(),
        4,
        Arc::new(|| false),
        |index| {
            delayed(
                index,
                Duration::from_millis(if index == 0 { 5 } else { 50 }),
                metrics.clone(),
                temp.0.clone(),
                false,
            )
        },
        |_| {
            observed += 1;
            std::future::ready(Err("受控进度落盘失败".into()))
        },
    )
    .await;
    assert_eq!(result.unwrap_err(), "受控进度落盘失败");
    assert_eq!(metrics.started.load(Ordering::SeqCst), 4);
    assert_eq!(metrics.finished.load(Ordering::SeqCst), 4);
    assert_eq!(observed, 4);
}

#[tokio::test]
async fn 并发参数超限仍只允许四路() {
    let (_, maximum) = measure(9, usize::MAX, Duration::from_millis(10)).await;
    assert_eq!(maximum, 4);
}

#[tokio::test]
async fn 已取消任务不开始任何项目() {
    let mut started = 0;
    let result = pipeline::run(
        vec![1_usize],
        4,
        Arc::new(|| true),
        |index| {
            started += 1;
            std::future::ready(Ok(index))
        },
        |_| std::future::ready(Ok(())),
    )
    .await;
    assert_eq!(result.unwrap_err(), pipeline::CANCELLED);
    assert_eq!(started, 0);
}

#[tokio::test]
async fn 正在收尾时已确定的任务错误不被取消覆盖() {
    let cancelled = Arc::new(AtomicBool::new(false));
    let read = cancelled.clone();
    let result = pipeline::run(
        vec![0, 1],
        2,
        Arc::new(move || read.load(Ordering::SeqCst)),
        |index| {
            let cancelled = cancelled.clone();
            async move {
                if index == 0 {
                    cancelled.store(true, Ordering::SeqCst);
                    Err("已确定的文件错误".into())
                } else {
                    Ok(())
                }
            }
        },
        |()| std::future::ready(Ok(())),
    )
    .await;
    assert_eq!(result.unwrap_err(), "已确定的文件错误");
}

#[test]
fn 统一准入拒绝大小写父子冲突和容量越界() {
    use super::archive::{DownloadFile, PendingFile};
    let temp = TestDir::new();
    let path = temp.pack(&[("modrinth.index.json", super::tests::MR)]);
    let prepared = super::archive::prepare(&path, &|| false).unwrap();
    let file = |path: &str, size| DownloadFile {
        source: super::ImportFormat::Mrpack,
        path: path.into(),
        size,
        hash: ExpectedHash::Sha256("a".repeat(64)),
        urls: vec!["https://cdn.modrinth.com/a.jar".into()],
    };
    let resolved = |files: Vec<DownloadFile>| {
        files
            .into_iter()
            .map(|file| (PendingFile::Mrpack(file.clone()), file))
            .collect::<Vec<_>>()
    };
    for files in [
        vec![file("mods/A.jar", 1), file("mods/a.jar", 1)],
        vec![file("mods/a", 1), file("mods/a/b.jar", 1)],
        vec![file("mods/a/b.jar", 1), file("mods/a", 1)],
        vec![file("mods/a.jar", safety::MAX_FILE + 1)],
        (0..17)
            .map(|i| file(&format!("mods/{i}.jar"), safety::MAX_FILE))
            .collect(),
    ] {
        assert!(super::validate_downloads(&prepared, &resolved(files)).is_err());
    }
    let boundary = (0..16)
        .map(|i| file(&format!("mods/{i}.jar"), safety::MAX_FILE))
        .collect();
    assert!(super::validate_downloads(&prepared, &resolved(boundary)).is_ok());
    assert!(!temp.0.join("mods").exists());
}

#[tokio::test]
async fn 生产流水离线重校验复用且单所有者落盘最终计数() {
    use super::archive::{DownloadFile, PendingFile};
    let temp = TestDir::new();
    let path = temp.pack(&[("modrinth.index.json", super::tests::MR)]);
    let mut prepared = super::archive::prepare(&path, &|| false).unwrap();
    let instance = temp.0.join("instance");
    std::fs::create_dir_all(instance.join("mods")).unwrap();
    for index in 0..12 {
        let bytes = format!("生产复用-{index}").into_bytes();
        let path = format!("mods/{index}.jar");
        std::fs::write(instance.join(&path), &bytes).unwrap();
        let hash =
            safety::hash_reader::<sha2::Sha256>(&bytes[..], bytes.len() as u64, &|| false).unwrap();
        prepared.plan.files.push(PendingFile::Mrpack(DownloadFile {
            source: super::ImportFormat::Mrpack,
            path,
            size: bytes.len() as u64,
            hash: ExpectedHash::Sha256(hash),
            urls: Vec::new(),
        }));
    }
    let mut state = super::model::ProgressState::new(super::tests::callbacks());
    state.workspace = Some(temp.0.clone());
    state.total = 12;
    let mut journal =
        super::ProgressJournal::new(&prepared, &temp.0, safety::Staging::begin(&temp.0).unwrap());
    let files = super::run_downloads(
        &prepared,
        &instance,
        &super::ImportCredentials::default(),
        &mut state,
        &mut journal,
        tokio::time::Instant::now() + super::download::DOWNLOAD_BUDGET,
    )
    .await
    .unwrap();
    journal
        .persist(&state, super::ImportStatus::Running)
        .await
        .unwrap();
    assert_eq!(files.len(), 12);
    assert_eq!(state.completed, 12);
    assert_eq!(state.reused, 12);
    let progress: serde_json::Value =
        serde_json::from_slice(&std::fs::read(temp.0.join("progress.json")).unwrap()).unwrap();
    assert_eq!(progress["completed"], 12);
    assert_eq!(progress["reused"], 12);
    assert_eq!(progress["status"], "running");
    assert!(!instance.join(super::INSTANCE_DESCRIPTOR).exists());
    std::fs::write(instance.join("mods/0.jar"), "生产坏用-0".as_bytes()).unwrap();
    let mut retry = super::model::ProgressState::new(super::tests::callbacks());
    retry.workspace = Some(temp.0.clone());
    assert!(
        super::run_downloads(
            &prepared,
            &instance,
            &super::ImportCredentials::default(),
            &mut retry,
            &mut journal,
            tokio::time::Instant::now() + super::download::DOWNLOAD_BUDGET,
        )
        .await
        .is_err()
    );
    assert!(retry.completed < 12);
    assert!(!instance.join(super::INSTANCE_DESCRIPTOR).exists());
}

#[test]
fn 检查点按数量或已有新进展时的时间边界触发() {
    let last = Instant::now();
    let checkpoint = super::Checkpoint {
        completed: 30,
        last,
    };
    assert!(!checkpoint.should_write(30, last + super::CHECKPOINT_INTERVAL));
    assert!(!checkpoint.should_write(31, last));
    assert!(checkpoint.should_write(31, last + super::CHECKPOINT_INTERVAL));
    assert!(!checkpoint.should_write(30 + super::CHECKPOINT_FILES - 1, last));
    assert!(checkpoint.should_write(30 + super::CHECKPOINT_FILES, last));
}

#[test]
fn 元数据预算按文件和唯一项目计数并拒绝超额() {
    use super::archive::PendingFile;
    let temp = super::tests::TestDir::new();
    let path = temp.pack(&[("modrinth.index.json", super::tests::MR)]);
    let mut prepared = super::archive::prepare(&path, &|| false).unwrap();
    let limit = super::download::MAX_METADATA_REQUESTS as u64;
    prepared.plan.files = (0..limit / 2)
        .map(|n| PendingFile::Curseforge {
            project_id: n + 1,
            file_id: n + 1,
        })
        .collect();
    assert!(super::preflight_metadata(&prepared).is_ok());
    prepared.plan.files.push(PendingFile::Curseforge {
        project_id: 1,
        file_id: limit,
    });
    let error = super::preflight_metadata(&prepared).unwrap_err();
    assert!(!error.retryable());
    assert!(error.to_string().contains("本地实例"));
    prepared.plan.files = (1..limit)
        .map(|n| PendingFile::Curseforge {
            project_id: 1,
            file_id: n,
        })
        .collect();
    assert!(super::preflight_metadata(&prepared).is_ok());
}

fn measure_journal(
    prepared: &super::PreparedImport,
    count: usize,
    every_file: bool,
) -> (Duration, usize) {
    let temp = TestDir::new();
    let mut journal =
        super::ProgressJournal::new(prepared, &temp.0, safety::Staging::begin(&temp.0).unwrap());
    let observed = Arc::new(AtomicUsize::new(0));
    let ui = observed.clone();
    let mut state = super::ProgressState::new(super::ImportCallbacks {
        cancel: Arc::new(|| false),
        progress: Arc::new(move |_| {
            ui.fetch_add(1, Ordering::Relaxed);
        }),
    });
    let start = Instant::now();
    journal
        .prepare(&state, super::ImportStatus::Running)
        .write()
        .unwrap();
    let mut writes = 1;
    for _ in 0..count {
        let update = journal.observe(
            &mut state,
            super::ImportPhase::Downloading,
            "mods/夹具.jar",
            true,
        );
        let update = if every_file {
            Some(update.unwrap_or_else(|| journal.prepare(&state, super::ImportStatus::Running)))
        } else {
            update
        };
        if let Some(write) = update {
            write.write().unwrap();
            writes += 1;
        }
    }
    journal
        .prepare(&state, super::ImportStatus::Success)
        .write()
        .unwrap();
    writes += 1;
    let elapsed = start.elapsed();
    let progress: serde_json::Value =
        serde_json::from_slice(&std::fs::read(temp.0.join("progress.json")).unwrap()).unwrap();
    assert_eq!(progress["completed"], count);
    assert_eq!(progress["reused"], count);
    assert_eq!(progress["status"], "success");
    assert_eq!(observed.load(Ordering::Relaxed), count);
    (elapsed, writes)
}

#[test]
#[ignore = "受控检查点写盘对照，单独执行"]
fn 三百条进度写盘对照() {
    let temp = TestDir::new();
    let mut manifest: serde_json::Value = serde_json::from_slice(super::tests::MR).unwrap();
    manifest["files"] = serde_json::Value::Array(
        (0..300)
            .map(|index| {
                serde_json::json!({
                    "path": format!("mods/{index}.jar"), "hashes":{"sha1":"a".repeat(40)},
                    "downloads":["https://cdn.modrinth.com/fixture.jar"], "fileSize":1
                })
            })
            .collect(),
    );
    let bytes = serde_json::to_vec(&manifest).unwrap();
    let path = temp.pack(&[("modrinth.index.json", &bytes)]);
    let prepared = super::archive::prepare(&path, &|| false).unwrap();
    let count = prepared.plan.files.len();
    assert_eq!(count, 300);
    let mut baseline = Vec::new();
    let mut batched = Vec::new();
    for index in 0..3 {
        if index % 2 == 0 {
            baseline.push(measure_journal(&prepared, count, true));
            batched.push(measure_journal(&prepared, count, false));
        } else {
            batched.push(measure_journal(&prepared, count, false));
            baseline.push(measure_journal(&prepared, count, true));
        }
    }
    baseline.sort_unstable();
    batched.sort_unstable();
    assert!(baseline.iter().all(|(_, writes)| *writes == 302));
    assert!(batched.iter().all(|(_, writes)| *writes < 302));
    println!(
        "受控进度同步写盘，3 轮交替，中位数及写盘次数：逐文件={:?}，批量={:?}；全部样本：逐文件={baseline:?}，批量={batched:?}",
        baseline[1], batched[1]
    );
}

#[tokio::test]
#[ignore = "受控300文件100ms延迟性能实测，由主编单独执行"]
async fn 三百文件百毫秒受控基准() {
    let (serial, serial_max) = measure(300, 1, Duration::from_millis(100)).await;
    let (parallel, parallel_max) = measure(300, 4, Duration::from_millis(100)).await;
    assert_eq!(serial_max, 1);
    assert_eq!(parallel_max, 4);
    assert!(parallel < serial / 2, "串行{serial:?}，四路{parallel:?}");
    println!("受控300文件：串行={serial:?}，四路={parallel:?}，最大在途={parallel_max}");
}
