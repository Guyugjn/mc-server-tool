//! 每轮以当前后端生成会话和进程观察为准。只允许已经预览的一项变更；不会更新全局分类。
use super::{
    planning,
    repair_fs::{self, Hashes, Store},
    script_inventory::Inventory,
};
use crate::{
    AppState,
    installer::InstalledRuntime,
    launch::{LaunchOutcome, TerminationReason},
    scanner::CancelFn,
};
use serde::Serialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};
use tauri::State;
use triage_core::ModProfile;

#[cfg(all(test, windows))]
mod tests;

const MAX_ROUNDS: usize = 3;
static TOKENS: AtomicU64 = AtomicU64::new(0);
type Shared = Arc<Mutex<Session>>;

/// 固定原启动的 Java、参数和 EULA；复验不重新搜索 Java 或加载器。
pub(super) struct LaunchInputs {
    java: PathBuf,
    hashes: Vec<(PathBuf, String)>,
    _roots: repair_fs::Roots,
}
fn digest(path: &Path, cancel: &dyn Fn() -> bool) -> Result<String, String> {
    crate::path_safety::reject_link_ancestors(path)?;
    let meta =
        fs::symlink_metadata(path).map_err(|e| format!("无法检查 {}：{e}", path.display()))?;
    if !meta.is_file() || meta.len() > 512 * 1024 * 1024 {
        return Err(format!("文件不是合限普通文件：{}", path.display()));
    }
    crate::scan_files::digest_file(path, cancel)
}
impl LaunchInputs {
    pub(super) fn capture(
        java: &Path,
        root: &Path,
        client: &Path,
        cancel: &dyn Fn() -> bool,
    ) -> Result<Self, String> {
        let roots = repair_fs::pin_roots(root, client)?;
        let mut hashes = Vec::new();
        let fixed_inputs = crate::diagnostic_names::REPAIR_FIXED_INPUTS
            .iter()
            .map(|name| root.join(name));
        for p in std::iter::once(java.to_owned()).chain(fixed_inputs) {
            hashes.push((p.clone(), digest(&p, cancel)?));
        }
        Ok(Self {
            java: java.to_owned(),
            hashes,
            _roots: roots,
        })
    }
    fn verify(&self, cancel: &dyn Fn() -> bool) -> Result<(), String> {
        for (path, expected) in &self.hashes {
            if &digest(path, cancel)? != expected {
                return Err(format!("启动输入已变化：{}，请重新生成。", path.display()));
            }
        }
        Ok(())
    }
}

pub(super) struct RepairSeed {
    pub(super) inputs: LaunchInputs,
    pub(super) root: PathBuf,
    pub(super) client: PathBuf,
    pub(super) installed: InstalledRuntime,
    pub(super) outcome: LaunchOutcome,
    pub(super) active: Hashes,
    pub(super) source: Hashes,
    pub(super) scripts: Inventory,
}
#[derive(Default)]
pub(crate) struct RepairSlot(Mutex<Option<Shared>>);
impl RepairSlot {
    pub(super) fn clear(&self) -> Result<(), String> {
        *self.0.lock().map_err(|_| "修复会话不可用。")? = None;
        Ok(())
    }
    pub(super) fn register(
        &self,
        id: u64,
        seed: RepairSeed,
        profiles: Vec<ModProfile>,
        scan: u64,
        overrides: &triage_config::OverrideTable,
    ) -> Result<(), String> {
        let overrides = override_digest(overrides)?;
        *self.0.lock().map_err(|_| "修复会话不可用。")? = Some(Arc::new(Mutex::new(Session {
            first: seed.outcome.attempt_id.clone(),
            run_id: id,
            seed,
            profiles,
            scan,
            overrides,
            history: Vec::new(),
            attempts: Vec::new(),
            pending: None,
            stop: None,
            store: None,
        })));
        Ok(())
    }
    fn current(&self) -> Result<Shared, String> {
        self.0
            .lock()
            .map_err(|_| "修复会话不可用。")?
            .clone()
            .ok_or_else(|| "当前没有可修复的目录生成结果；旧轮或仅压缩包不能申请修复。".into())
    }
}
fn override_digest(t: &triage_config::OverrideTable) -> Result<String, String> {
    serde_json::to_vec(t)
        .map(|b| crate::output::digest_hex(&Sha256::digest(b)))
        .map_err(|e| e.to_string())
}

#[derive(Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
enum Kind {
    MoveAside,
    Restore,
    ScriptAside,
}
#[derive(Clone, Serialize, PartialEq, Eq)]
struct Action {
    plan_id: String,
    kind: Kind,
    file_name: String,
    sha256: String,
    reason: String,
    from: String,
    to: String,
}
#[derive(Clone, Serialize)]
struct Change {
    round: usize,
    attempt_id: String,
    #[serde(flatten)]
    action: Action,
    undone: bool,
}
#[derive(Serialize)]
pub(crate) struct RepairView {
    run_id: u64,
    attempt_id: String,
    round: usize,
    max_rounds: usize,
    action: Option<Action>,
    stop_reason: Option<String>,
    undo_plan_id: Option<String>,
    history: Vec<Change>,
    attempts: Vec<LaunchOutcome>,
    log_path: Option<String>,
}
struct Session {
    run_id: u64,
    first: String,
    seed: RepairSeed,
    profiles: Vec<ModProfile>,
    scan: u64,
    overrides: String,
    history: Vec<Change>,
    attempts: Vec<LaunchOutcome>,
    pending: Option<Action>,
    stop: Option<String>,
    store: Option<Store>,
}
impl Session {
    fn latest(&self) -> &LaunchOutcome {
        self.attempts.last().unwrap_or(&self.seed.outcome)
    }
    fn view(&self) -> RepairView {
        RepairView {
            run_id: self.run_id,
            attempt_id: self.latest().attempt_id.clone(),
            round: (self.history.len() + 1).min(MAX_ROUNDS),
            max_rounds: MAX_ROUNDS,
            action: self.pending.clone(),
            stop_reason: self.stop.clone(),
            undo_plan_id: self
                .history
                .iter()
                .rfind(|h| !h.undone)
                .map(|h| h.action.plan_id.clone()),
            history: self.history.clone(),
            attempts: self.attempts.clone(),
            log_path: self
                .store
                .as_ref()
                .map(|s| s.log_path().display().to_string()),
        }
    }
    fn check_id(&self, run: u64, id: &str) -> Result<(), String> {
        if self.run_id != run || self.latest().attempt_id != id {
            Err("不是最新生成任务和启动轮次，已拒绝旧请求。".into())
        } else {
            Ok(())
        }
    }
    fn verify_output(&self, cancel: &dyn Fn() -> bool) -> Result<(), String> {
        repair_fs::verify_mods(
            &self.seed.root,
            &self.seed.client,
            &self.seed.active,
            cancel,
        )
    }
    fn launch_guard(&self, cancel: &dyn Fn() -> bool) -> Result<(), String> {
        crate::launch::ensure_properties_recovered(&self.seed.root)?;
        self.verify_output(cancel)?;
        self.seed.inputs.verify(cancel)?;
        self.seed
            .installed
            .verify(&self.seed.root, cancel)
            .map_err(|e| e.to_string())
    }
    fn plan(&self, cancel: &dyn Fn() -> bool) -> Result<Action, String> {
        if let Some(reason) = &self.stop {
            return Err(reason.clone());
        }
        let outcome = self.latest();
        if outcome.reached_done
            || outcome.forced_stop
            || outcome.failure.is_none()
            || outcome.log_truncated
            || !matches!(
                outcome.termination_reason,
                TerminationReason::ExitedBeforeReady | TerminationReason::AbnormalExit
            )
        {
            return Err("本轮已就绪、超时、被强停或观察不完整，不自动重试。".into());
        }
        if self.history.len() >= MAX_ROUNDS {
            return Err("已达到三轮修复上限，请手动核查失败原因。".into());
        }
        let log = bound_log(&self.seed.root, outcome)?;
        if log.len() > 512 * 1024 || log.lines().take(16_385).count() > 16_384 {
            return Err("日志超出本轮完整分析上限，仅保留诊断，不进行修复。".into());
        }
        self.launch_guard(cancel)?;
        let active = self.seed.active.keys().cloned().collect();
        let (kind, name, sha, reason) = if matches!(
            crate::diagnose::diagnose(&log, false).map(|d| d.kind),
            Some(crate::diagnose::FailureKind::ScriptIssue)
        ) {
            let (name, line) = crate::diagnose::kubejs_location(&log)
                .ok_or("脚本报错没有唯一、明确的文件与行号；不移动脚本。")?;
            let expected = self.seed.scripts.digest(&name)?;
            if digest(&self.seed.root.join(&name), cancel)? != expected {
                return Err("脚本与生成时完整摘要不符，不予旁置。".into());
            }
            (
                Kind::ScriptAside,
                name.clone(),
                expected.to_owned(),
                format!(
                    "本轮 KubeJS 明确报告 {name} 第 {line} 行失败；旁置整个该脚本会禁用其中所有功能。"
                ),
            )
        } else {
            let p = planning::decide(&log, &self.profiles, &active)?;
            let sha = self
                .seed
                .source
                .get(&p.file_name)
                .ok_or("没有本次完整扫描的文件摘要。")?;
            if p.restore {
                // 先在确切根目录内核对源文件，恢复时仍会边复制边重新计算摘要。
                if !safe_jar_name(&p.file_name)
                    || digest(&self.seed.client.join("mods").join(&p.file_name), cancel)? != *sha
                {
                    return Err("缺失前置的来源身份已变化，不再恢复。".into());
                }
            } else if self.seed.active.get(&p.file_name) != Some(sha) {
                return Err("该模组不是本轮新复制的输出，不能旁置。".into());
            }
            (
                if p.restore {
                    Kind::Restore
                } else {
                    Kind::MoveAside
                },
                p.file_name,
                sha.clone(),
                p.reason,
            )
        };
        if self.history.iter().any(|h| h.action.file_name == name) {
            return Err("候选文件已经处理过；停止重复或相反动作，不再重试。".into());
        }
        let round = self.history.len() + 1;
        let (from, to) = if kind == Kind::ScriptAside {
            Store::script_locations(&self.seed.root, &self.first, round, &name)
        } else {
            Store::locations(
                &self.seed.root,
                &self.seed.client,
                &self.first,
                round,
                kind == Kind::Restore,
                &name,
            )
        };
        if from.is_empty() || to.is_empty() {
            return Err("目标名称或位置无法安全表示，不生成修复计划。".into());
        }
        Ok(Action {
            plan_id: String::new(),
            kind,
            file_name: name,
            sha256: sha,
            reason,
            from,
            to,
        })
    }
    fn preview(&mut self, cancel: &dyn Fn() -> bool) -> RepairView {
        self.pending = None;
        match self.plan(cancel) {
            Ok(mut a) => {
                a.plan_id = format!(
                    "{}-{}",
                    self.latest().attempt_id,
                    TOKENS.fetch_add(1, Ordering::Relaxed)
                );
                self.pending = Some(a);
            }
            Err(reason) => {
                let mut v = self.view();
                v.stop_reason = Some(reason);
                return v;
            }
        }
        self.view()
    }
    fn record(&mut self, event: serde_json::Value) -> Result<(), String> {
        self.store
            .as_mut()
            .ok_or("修复记录尚未建立。")?
            .record(&event)
    }
    fn move_file(
        &mut self,
        round: usize,
        action: &Action,
        undo: bool,
        cancel: &dyn Fn() -> bool,
    ) -> Result<(), String> {
        let store = self.store.as_mut().ok_or("修复记录尚未建立。")?;
        if action.kind == Kind::ScriptAside {
            store.change_script(
                &self.seed.client,
                round,
                undo,
                &action.file_name,
                &action.sha256,
                cancel,
            )?;
        } else {
            store.change(
                &self.seed.client,
                round,
                action.kind == Kind::Restore,
                undo,
                &action.file_name,
                &action.sha256,
                cancel,
            )?;
            if (action.kind == Kind::Restore) == undo {
                self.seed.active.remove(&action.file_name);
            } else {
                self.seed
                    .active
                    .insert(action.file_name.clone(), action.sha256.clone());
            }
        }
        Ok(())
    }
    fn apply(&mut self, plan_id: &str, cancel: &dyn Fn() -> bool) -> Result<(), String> {
        let mut offered = self
            .pending
            .take()
            .filter(|a| a.plan_id == plan_id)
            .ok_or("没有本轮已预览的有效计划，请重新预览。")?;
        let id = std::mem::take(&mut offered.plan_id);
        if self.plan(cancel)? != offered {
            return Err("本轮证据或文件已变化，原计划失效。".into());
        }
        offered.plan_id = id;
        if self.store.is_none() {
            self.store = Some(Store::new(&self.seed.root, &self.seed.client, &self.first)?);
        }
        let change = Change {
            round: self.history.len() + 1,
            attempt_id: self.latest().attempt_id.clone(),
            action: offered,
            undone: false,
        };
        self.record(json!({"事件":"确认修复","生成任务":self.run_id,"变更":change}))?;
        self.move_file(change.round, &change.action, false, cancel)?;
        self.history.push(change);
        self.record(json!({"事件":"已应用，等待启动验证","变更":self.history.last()}))?;
        self.launch_guard(cancel)
    }
    fn undo(&mut self, id: &str, cancel: &dyn Fn() -> bool) -> Result<(), String> {
        let n = self
            .history
            .iter()
            .rposition(|h| !h.undone)
            .ok_or("没有可撤销的修复。")?;
        let h = self.history[n].clone();
        if h.action.plan_id != id {
            return Err("只能按逆序撤销最新尚未撤销的动作。".into());
        }
        self.verify_output(cancel)?;
        self.pending = None;
        self.record(json!({"事件":"确认撤销","变更":h}))?;
        self.move_file(h.round, &h.action, true, cancel)?;
        self.history[n].undone = true;
        self.stop = Some("已撤销；不再按照撤销前的观察继续启动。".into());
        self.record(json!({"事件":"已撤销","变更":self.history[n]}))
    }
    fn failed(&mut self, reason: String) -> RepairView {
        self.pending = None;
        let cause = if self.store.is_some() {
            self.record(json!({"事件":"停止","原因":reason}))
                .err()
                .map(|e| format!("{reason}；记录写入失败：{e}"))
                .unwrap_or(reason)
        } else {
            reason
        };
        self.stop = Some(cause);
        self.view()
    }
}

fn safe_jar_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && !name
            .chars()
            .any(|c| c.is_control() || "<>:\"/\\|?*".contains(c))
        && name.to_ascii_lowercase().ends_with(".jar")
        && Path::new(name).components().count() == 1
}
fn bound_log(root: &Path, outcome: &LaunchOutcome) -> Result<String, String> {
    let path = Path::new(&outcome.log_path);
    if path.parent() != Some(root) {
        return Err("日志路径不属于本轮输出。".into());
    }
    crate::path_safety::reject_link_ancestors(path)?;
    let meta = fs::symlink_metadata(path).map_err(|e| format!("无法核验本轮日志：{e}"))?;
    const MAX: u64 = 8 * 1024 * 1024;
    if !meta.is_file() || meta.len() > MAX {
        return Err("本轮日志不是普通文件或超出上限。".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .and_then(|f| f.take(MAX + 1).read_to_end(&mut bytes))
        .map_err(|e| format!("读取本轮日志失败：{e}"))?;
    if bytes.len() as u64 > MAX
        || crate::output::digest_hex(&Sha256::digest(&bytes)) != outcome.log_sha256
    {
        return Err("日志与本轮进程输出的完整摘要不符，不采用旧日志或替换内容。".into());
    }
    String::from_utf8(bytes).map_err(|_| "本轮日志编码无效。".into())
}

async fn worker<T: Send + 'static>(
    session: Shared,
    f: impl FnOnce(&mut Session) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(move || {
        let mut g = session
            .lock()
            .map_err(|_| "修复会话异常，请重新核对现场。")?;
        f(&mut g)
    })
    .await
    .map_err(|e| format!("修复任务中断：{e}"))?
}
enum Request {
    Preview,
    Apply(String),
    Undo(String),
}
async fn dispatch(
    state: &AppState,
    slot: &RepairSlot,
    run: u64,
    id: String,
    req: Request,
) -> Result<RepairView, String> {
    state.ensure_config_ready()?;
    let _resources = crate::acquire_operation([
        (state.build_running(), "其他构建或修复尚未结束。"),
        (state.apply_running(), "分类复制尚未结束。"),
        (state.scan_running(), "分类尚未结束。"),
    ])?;
    if state.import_running().load(Ordering::SeqCst) {
        return Err("整合包导入尚未结束。".into());
    }
    state.build_cancel().store(false, Ordering::SeqCst);
    let flag = state.build_cancel().clone();
    let cancel: CancelFn = Arc::new(move || flag.load(Ordering::SeqCst));
    let shared = slot.current()?;
    let scan = super::super::scan::current_scan_run_id();
    let overrides = override_digest(&state.config().overrides)?;
    let c = cancel.clone();
    let step = worker(shared.clone(), move |s| {
        if s.check_id(run, &id).is_err()
            && matches!(&req, Request::Preview)
            && s.run_id == run
            && (id == s.first || s.attempts.iter().any(|a| a.attempt_id == id))
        {
            // 遗失应用回执时只恢复当下观察，不借旧轮签发应用许可。
            let mut v = s.view();
            v.action = None;
            return Ok(Next::view(v));
        }
        s.check_id(run, &id)?;
        if !matches!(&req, Request::Undo(_)) && (scan != s.scan || overrides != s.overrides) {
            return Ok(Next::view(
                s.failed("分类或人工改判已变化，请重新生成。".into()),
            ));
        }
        Ok(match req {
            Request::Preview => Next::view(s.preview(c.as_ref())),
            Request::Undo(id) => {
                s.undo(&id, c.as_ref())?;
                Next::view(s.view())
            }
            Request::Apply(id) => {
                if s.pending.as_ref().is_none_or(|a| a.plan_id != id) {
                    return Err("计划已失效，请重新预览。".into());
                }
                match s.apply(&id, c.as_ref()) {
                    Ok(()) => Next::Launch(
                        s.seed.inputs.java.clone(),
                        s.seed.root.clone(),
                        s.seed.installed.launch().clone(),
                        s.seed.active.clone(),
                    ),
                    Err(e) => Next::view(s.failed(e)),
                }
            }
        })
    })
    .await?;
    let (java, root, launch, expected_mods) = match step {
        Next::View(view) => return Ok(*view),
        Next::Launch(j, r, l, mods) => (j, r, l, mods),
    };
    let result = crate::launch::run_once_with_budget(
        &java,
        &root,
        &launch,
        cancel.as_ref(),
        &|_| {},
        crate::launch::LaunchVerification {
            wait_for_done: true,
            budget: None,
            expected_mods: &expected_mods,
        },
    )
    .await;
    worker(shared, move |s| Ok(s.finish(result, cancel.as_ref()))).await
}
impl Next {
    fn view(view: RepairView) -> Self {
        Self::View(Box::new(view))
    }
}
enum Next {
    View(Box<RepairView>),
    Launch(PathBuf, PathBuf, crate::installer::RuntimeLaunch, Hashes),
}
impl Session {
    fn finish(
        &mut self,
        result: Result<LaunchOutcome, crate::launch::LaunchError>,
        cancel: &dyn Fn() -> bool,
    ) -> RepairView {
        let attempt = match result {
            Ok(a) => a,
            Err(crate::launch::LaunchError::Observed {
                detail,
                observation,
                ..
            }) => {
                self.attempts.push(*observation);
                let write = self.record(json!({"事件":"复验中断","观察":self.latest()}));
                return self.failed(
                    write
                        .err()
                        .map_or(detail.clone(), |e| format!("{detail}；记录失败：{e}")),
                );
            }
            Err(e) => return self.failed(format!("复验已停止：{e}；已应用的动作仍可撤销。")),
        };
        self.attempts.push(attempt);
        if let Err(e) = self.record(json!({"事件":"复验结束","观察":self.latest()})) {
            return self.failed(e);
        }
        if self.latest().observation_path.is_empty() {
            return self.failed(
                self.latest()
                    .failure
                    .clone()
                    .unwrap_or_else(|| "本轮启动验证记录不可用。".into()),
            );
        }
        if let Err(e) = self.launch_guard(cancel) {
            return self.failed(format!("复验后身份核验未通过：{e}"));
        }
        if self.latest().failure.is_none() && self.latest().reached_done {
            self.stop = Some("修复后已通过启动验证并正常结束。".into());
        } else if let Err(e) = self.plan(cancel) {
            self.stop = Some(e);
        }
        if let Some(reason) = self.stop.clone()
            && let Err(e) = self.record(json!({"事件":"停止","原因":reason}))
        {
            return self.failed(e);
        }
        self.view()
    }
}
#[tauri::command]
pub(crate) async fn preview_launch_repair(
    state: State<'_, AppState>,
    repairs: State<'_, RepairSlot>,
    run_id: u64,
    attempt_id: String,
) -> Result<RepairView, String> {
    dispatch(&state, &repairs, run_id, attempt_id, Request::Preview).await
}
#[tauri::command]
pub(crate) async fn apply_launch_repair(
    state: State<'_, AppState>,
    repairs: State<'_, RepairSlot>,
    run_id: u64,
    attempt_id: String,
    plan_id: String,
) -> Result<RepairView, String> {
    dispatch(
        &state,
        &repairs,
        run_id,
        attempt_id,
        Request::Apply(plan_id),
    )
    .await
}
#[tauri::command]
pub(crate) async fn undo_launch_repair(
    state: State<'_, AppState>,
    repairs: State<'_, RepairSlot>,
    run_id: u64,
    attempt_id: String,
    plan_id: String,
) -> Result<RepairView, String> {
    dispatch(&state, &repairs, run_id, attempt_id, Request::Undo(plan_id)).await
}
