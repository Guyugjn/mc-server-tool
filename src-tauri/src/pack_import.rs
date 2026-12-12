//! 将整合包安全导入隔离的客户端实例；不运行整合包内的任何代码。

mod archive;
mod download;
mod model;
mod pipeline;
#[cfg(test)]
mod pipeline_tests;
mod safety;
#[cfg(test)]
mod tests;

pub use model::{
    ImportCallbacks, ImportCredentials, ImportFailure, ImportPhase, ImportProgress, ImportRequest,
    ImportResult, InstanceDescriptor,
};

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use archive::PreparedImport;
#[cfg(test)]
use model::ImportFormat;
use model::{ImportError, ImportState, ImportStatus, ProgressState};
use safety::Staging;

/// 产品自有描述文件，只在所有文件完成校验后生成。
pub const INSTANCE_DESCRIPTOR: &str = ".mcservertool-instance.json";

/// 导入入口。调用方应串行化同一数据目录的导入，并保持配置快照与取消票据独立。
///
/// 数据源开关检查在任何网络操作之前；工作区由原包内容摘要确定，不接受前端路径。
/// 取消或失败不会清空工作区；CurseForge 网络文件重试时重新下载并校验。
pub async fn import_pack(
    request: ImportRequest,
    data_dir: PathBuf,
    config: triage_config::Config,
    credentials: ImportCredentials,
    callbacks: ImportCallbacks,
) -> Result<ImportResult, ImportFailure> {
    let mut state = ProgressState::new(callbacks);
    state.emit(ImportPhase::Preparing, None);
    let prepared = tokio::task::spawn_blocking({
        let path = PathBuf::from(&request.archive_path);
        let cancel = state.callbacks.cancel.clone();
        move || archive::prepare(&path, &*cancel)
    })
    .await
    .map_err(|_| state.failure("整合包预检未能完成，请重试。"))?
    .map_err(|error| state.failure(error))?;
    state.total = prepared.plan.files.len() + prepared.plan.overrides.len();
    state.emit(ImportPhase::Preparing, None);
    let source = prepared.plan.format.source_id();
    if !config
        .sources
        .iter()
        .any(|item| item.id == source && item.enabled)
    {
        return Err(state.failure(ImportError::action_required(format!(
            "{} 来源已关闭；未访问该来源。请在数据源设置中启用后重新选择整合包。",
            prepared.plan.format.label()
        ))));
    }
    if let Err(error) = preflight_metadata(&prepared) {
        return Err(state.failure(error));
    }
    let workspace = blocking({
        let hash = prepared.archive_sha256.clone();
        move || safety::workspace(&data_dir, &hash)
    })
    .await
    .map_err(|message| state.failure(message))?;
    state.workspace = Some(workspace.clone());
    let guard = WorkspaceGuard::acquire(&workspace)
        .await
        .map_err(|message| state.failure(message))?;

    // 命令未来被丢弃时，任务仍持有工作区锁直到在途文件、终态落盘全部收尾。
    let interrupted = AbortOnDrop(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(
        false,
    )));
    let cancel = state.callbacks.cancel.clone();
    let task_interrupted = interrupted.0.clone();
    state.callbacks.cancel = std::sync::Arc::new(move || {
        task_interrupted.load(std::sync::atomic::Ordering::Relaxed) || cancel()
    });
    let fallback = state.clone();
    tokio::spawn(async move {
        let _guard = guard;
        import_workspace(prepared, workspace, credentials, state).await
    })
    .await
    .map_err(|_| fallback.failure("导入工作区任务未能正常完成"))?
}

struct AbortOnDrop(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

async fn import_workspace(
    prepared: PreparedImport,
    workspace: PathBuf,
    credentials: ImportCredentials,
    mut state: ProgressState,
) -> Result<ImportResult, ImportFailure> {
    let staging = blocking({
        let workspace = workspace.clone();
        move || Staging::begin(&workspace)
    })
    .await
    .map_err(|message| state.failure(message))?;
    let mut journal = ProgressJournal::new(&prepared, &workspace, staging);
    let instance = workspace.join("instance");
    if let Err(message) =
        run_import(&prepared, &instance, &credentials, &mut state, &mut journal).await
    {
        let failure = state.failure(message);
        let status = if failure.cancelled {
            ImportStatus::Cancelled
        } else {
            ImportStatus::Failed
        };
        if let Err(error) = journal.persist(&state, status).await {
            tracing::warn!(%error, "未能保存导入失败终态");
        }
        return Err(failure);
    }

    // 实例完成标记是提交点；进度记录不能将已完整提交的实例降级为失败。
    let mut warnings = prepared.plan.warnings;
    if let Err(error) = journal.persist(&state, ImportStatus::Success).await {
        tracing::warn!(%error, "实例已完成，未能更新导入进度记录");
        warnings.push(format!(
            "实例已完整导入，但未能保存最终进度记录：{error}。实例仍可使用。"
        ));
    }
    state.emit(ImportPhase::Finished, None);
    Ok(ImportResult {
        workspace: workspace.display().to_string(),
        instance_root: instance.display().to_string(),
        format: prepared.plan.format,
        name: prepared.plan.name,
        game_version: prepared.plan.game_version,
        loader: prepared.plan.loader,
        loader_version: prepared.plan.loader_version,
        files: state.completed,
        reused: state.reused,
        warnings,
    })
}

async fn run_import(
    prepared: &PreparedImport,
    instance: &Path,
    credentials: &ImportCredentials,
    state: &mut ProgressState,
    journal: &mut ProgressJournal,
) -> Result<(), ImportError> {
    state.check_cancel()?;
    journal.persist(state, ImportStatus::Running).await?;
    state.check_cancel()?;
    blocking({
        let instance = instance.to_path_buf();
        move || safety::begin_instance(&instance)
    })
    .await?;
    state.emit(ImportPhase::Extracting, None);
    let (extraction, observed_state, observed_journal) = blocking({
        let prepared = prepared.clone();
        let instance = instance.to_path_buf();
        let cancel = state.callbacks.cancel.clone();
        let mut state = state.clone();
        let mut journal = journal.clone();
        let staging = journal.staging.clone();
        move || {
            let result = archive::extract_overrides(
                &prepared,
                &instance,
                &staging,
                &*cancel,
                |path, reused| {
                    journal
                        .observe(&mut state, ImportPhase::Extracting, path, reused)
                        .map_or(Ok(()), ProgressWrite::write)
                },
            );
            Ok((result, state, journal))
        }
    })
    .await?;
    *state = observed_state;
    *journal = observed_journal;
    extraction?;
    state.emit(ImportPhase::Resolving, None);
    let files = run_downloads(
        prepared,
        instance,
        credentials,
        state,
        journal,
        tokio::time::Instant::now() + download::DOWNLOAD_BUDGET,
    )
    .await?;
    state.check_cancel()?;
    state.emit(ImportPhase::Verifying, None);
    blocking({
        let prepared = prepared.clone();
        let instance = instance.to_path_buf();
        let cancel = state.callbacks.cancel.clone();
        let staging = journal.staging.clone();
        move || {
            archive::verify_complete(&prepared, &instance, &files, &*cancel)?;
            if cancel() {
                return Err(pipeline::CANCELLED.into());
            }
            let descriptor =
                InstanceDescriptor::from_plan(&prepared.plan, &prepared.archive_sha256);
            staging.write_descriptor(&instance, &descriptor)
        }
    })
    .await
    .map_err(ImportError::from)
}

async fn run_downloads(
    prepared: &PreparedImport,
    instance: &Path,
    credentials: &ImportCredentials,
    state: &mut ProgressState,
    journal: &mut ProgressJournal,
    download_deadline: tokio::time::Instant,
) -> Result<Vec<archive::DownloadFile>, ImportError> {
    preflight_metadata(prepared)?;
    let client = download::client()?;
    let callbacks = state.callbacks.clone();
    let budget = std::sync::Arc::new(download::MetadataBudget::new());
    let mut admission = DownloadAdmission::new(prepared).map_err(ImportError::replace_archive)?;
    let resolved = pipeline::run_metadata(
        prepared.plan.files.clone(),
        pipeline::MAX_IN_FLIGHT,
        callbacks.cancel.clone(),
        |pending| {
            state.emit(ImportPhase::Resolving, Some(pending.path().to_owned()));
            let client = client.clone();
            let callbacks = callbacks.clone();
            let budget = budget.clone();
            let credentials = ImportCredentials {
                curseforge_api_key: credentials.curseforge_api_key.clone(),
            };
            async move {
                let file =
                    download::resolve(&client, &pending, &credentials, &callbacks, &budget).await?;
                Ok((pending, file))
            }
        },
        |(_, file)| {
            std::future::ready(
                admission
                    .add(&file.path, file.size)
                    .map_err(ImportError::replace_archive),
            )
        },
    )
    .await?;
    // 全部解析完成后统一准入，下载不与尚未确认的路径或容量预算竞跑。
    state.check_cancel()?;
    state.emit(ImportPhase::Downloading, None);
    let staging = journal.staging.clone();
    let downloaded = pipeline::run(
        resolved,
        pipeline::MAX_IN_FLIGHT,
        callbacks.cancel.clone(),
        |(_, file)| {
            let client = client.clone();
            let instance = instance.to_path_buf();
            let staging = staging.clone();
            let callbacks = callbacks.clone();
            async move {
                let reused = download::obtain(
                    &client,
                    &instance,
                    &staging,
                    &file,
                    &callbacks,
                    download_deadline,
                )
                .await?;
                Ok((file, reused))
            }
        },
        |(file, reused)| {
            let write = journal.observe(state, ImportPhase::Downloading, &file.path, *reused);
            async move {
                if let Some(write) = write {
                    blocking(move || write.write()).await?;
                }
                Ok(())
            }
        },
    )
    .await?;
    Ok(downloaded.into_iter().map(|(file, _)| file).collect())
}

fn preflight_metadata(prepared: &PreparedImport) -> Result<(), ImportError> {
    use archive::PendingFile::Curseforge;
    let mut requests = 0;
    let mut projects = std::collections::HashSet::new();
    for pending in &prepared.plan.files {
        if let Curseforge { project_id, .. } = pending {
            requests += 1;
            if projects.insert(*project_id) {
                requests += 1;
            }
            if requests > download::MAX_METADATA_REQUESTS {
                return Err(ImportError::action_required(format!(
                    "CurseForge 元数据请求超出单次导入预算（{} 次），请用官方客户端安装，再从本地实例继续",
                    download::MAX_METADATA_REQUESTS
                )));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
fn validate_downloads(
    prepared: &PreparedImport,
    resolved: &[(archive::PendingFile, archive::DownloadFile)],
) -> Result<(), String> {
    let mut admission = DownloadAdmission::new(prepared)?;
    for (_, file) in resolved {
        admission.add(&file.path, file.size)?;
    }
    Ok(())
}

#[derive(Default)]
struct DownloadAdmission {
    files: std::collections::HashSet<String>,
    directories: std::collections::HashSet<String>,
    total: u64,
}

impl DownloadAdmission {
    fn new(prepared: &PreparedImport) -> Result<Self, String> {
        let mut admission = Self::default();
        for file in &prepared.plan.overrides {
            admission.add(&file.path, file.size)?;
        }
        Ok(admission)
    }

    fn add(&mut self, path: &str, size: u64) -> Result<(), String> {
        safety::relative(path)?;
        let key = path.to_lowercase();
        if self.files.contains(&key) {
            return Err("整合包下载目标与其他文件发生冲突，未覆盖已导入内容".into());
        }
        let parents = key.match_indices('/').map(|(index, _)| &key[..index]);
        if self.directories.contains(&key)
            || parents.clone().any(|parent| self.files.contains(parent))
        {
            return Err("整合包存在文件与目录目标冲突，未覆盖已导入内容".into());
        }
        let total = self.total.checked_add(size).ok_or("导入总大小溢出")?;
        if size > safety::MAX_FILE || total > safety::MAX_TOTAL {
            return Err("导入文件总大小超过上限".into());
        }
        self.total = total;
        self.directories.extend(parents.map(str::to_owned));
        self.files.insert(key);
        Ok(())
    }
}

const CHECKPOINT_FILES: usize = 16;
const CHECKPOINT_INTERVAL: Duration = Duration::from_secs(2);

#[derive(Clone)]
struct ProgressJournal {
    staging: Staging,
    path: PathBuf,
    record: ImportState,
    checkpoint: Checkpoint,
}

impl ProgressJournal {
    fn new(prepared: &PreparedImport, workspace: &Path, staging: Staging) -> Self {
        Self {
            staging,
            path: workspace.join("progress.json"),
            record: ImportState::new(&prepared.archive_sha256, &prepared.plan),
            checkpoint: Checkpoint {
                completed: 0,
                last: Instant::now(),
            },
        }
    }

    fn observe(
        &mut self,
        state: &mut ProgressState,
        phase: ImportPhase,
        path: &str,
        reused: bool,
    ) -> Option<ProgressWrite> {
        state.completed += 1;
        state.reused += usize::from(reused);
        state.emit(phase, Some(path.to_owned()));
        self.checkpoint
            .should_write(state.completed, Instant::now())
            .then(|| self.prepare(state, ImportStatus::Running))
    }

    async fn persist(&mut self, state: &ProgressState, status: ImportStatus) -> Result<(), String> {
        let write = self.prepare(state, status);
        blocking(move || write.write()).await
    }

    fn prepare(&mut self, state: &ProgressState, status: ImportStatus) -> ProgressWrite {
        self.record.completed = state.completed;
        self.record.reused = state.reused;
        self.record.status = status;
        self.checkpoint = Checkpoint {
            completed: state.completed,
            last: Instant::now(),
        };
        ProgressWrite {
            staging: self.staging.clone(),
            path: self.path.clone(),
            record: self.record.clone(),
        }
    }
}

#[derive(Clone, Copy)]
struct Checkpoint {
    completed: usize,
    last: Instant,
}

impl Checkpoint {
    fn should_write(self, completed: usize, now: Instant) -> bool {
        let delta = completed.saturating_sub(self.completed);
        delta >= CHECKPOINT_FILES
            || (delta > 0 && now.duration_since(self.last) >= CHECKPOINT_INTERVAL)
    }
}

struct ProgressWrite {
    staging: Staging,
    path: PathBuf,
    record: ImportState,
}

impl ProgressWrite {
    fn write(self) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(&self.record).map_err(|_| "无法编码导入进度")?;
        self.staging.write_owned(&self.path, &bytes)
    }
}

pub(super) async fn blocking<T: Send + 'static>(
    job: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(job)
        .await
        .map_err(|_| "导入文件任务未能正常完成".to_string())?
}

/// 系统文件锁在退出或崩溃后自动释放，不根据时间夺取活跃任务的工作区。
struct WorkspaceGuard {
    _file: std::fs::File,
}

impl WorkspaceGuard {
    async fn acquire(workspace: &Path) -> Result<Self, String> {
        let path = workspace.join("import.lock");
        blocking(move || {
            safety::reject_links(&path)?;
            let file = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(path)
                .map_err(|_| "无法打开导入工作区锁".to_string())?;
            file.try_lock()
                .map_err(|_| "该整合包工作区正在使用，请等待当前任务结束后重试。".to_string())?;
            Ok(Self { _file: file })
        })
        .await
    }
}
