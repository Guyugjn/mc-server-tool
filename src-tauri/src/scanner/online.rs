//! 联网来源按档案推进；待查询档案相互独立，批量与单条共用在途额度。

use std::collections::{HashMap, VecDeque};
use std::hash::BuildHasher;
use std::sync::Arc;
use std::time::Duration;

use tokio::task::{Id, JoinError, JoinSet};
use tokio::time::Instant;
use triage_core::{Confidence, Evidence, EvidenceKind, ModProfile, ScanStage, SideRequirement};
use triage_net::HttpClient;
use triage_sources::{ProbeContext, RemoteSource, inconclusive_kind, timed};

use super::{
    BUILTIN_CLIENT_LIST_SOURCE_ID, BlockedSources, CancelFn, LogFn, ProgressFn, RecheckRequest,
    adjudicate_scanned, collect_evidence,
};

const QUERY_CHUNK: usize = 64;
const BATCH_WAIT: Duration = Duration::from_secs(1);
const CANCEL_INTERVAL: Duration = Duration::from_millis(25);

fn fixed_source_order(id: &str) -> usize {
    match id {
        "minekuai" => 0,
        "modrinth" => 1,
        "mcmod" => 2,
        "curseforge" => 3,
        _ => 4,
    }
}

fn is_real_side(item: &Evidence) -> bool {
    item.kind == EvidenceKind::Data
        && item.confidence > Confidence::Hint
        && !matches!(item.supports, None | Some(SideRequirement::Unresolved))
}

pub(super) fn local_concludes(profile: &ModProfile) -> bool {
    profile.verdict.requirement != SideRequirement::Unresolved
        && !profile.verdict.is_contested()
        && profile
            .verdict
            .supporting
            .iter()
            .any(|item| item.confidence == Confidence::Certain && is_real_side(item))
}

fn source_concludes(profile: &ModProfile, fresh: &[Evidence], raw: &[Evidence]) -> bool {
    let side = profile.verdict.requirement;
    side != SideRequirement::Unresolved
        && !profile.verdict.is_contested()
        && profile.bundled_mods.is_empty()
        && !raw.iter().any(|item| item.provider == "multi-mod-archive")
        && fresh.iter().any(|item| {
            is_real_side(item)
                && item.supports == Some(side)
                && item.confidence >= Confidence::Curated
                && item.provider != "curseforge"
        })
        // 精确名单仍在联网之后计票；潜在反证不能被联网早停盖过去。
        && (side == SideRequirement::DisplayOnly
            || !raw.iter().any(|item| {
                item.provider == BUILTIN_CLIENT_LIST_SOURCE_ID
                    && item.confidence == Confidence::Curated
            }))
}

struct SourceQueue {
    ready: VecDeque<usize>,
    ready_since: Option<Instant>,
    fallbacks: VecDeque<(usize, ProbeContext)>,
    remaining: usize,
    in_flight: usize,
    limit: usize,
    batch_active: bool,
}

impl SourceQueue {
    fn new(limit: usize) -> Self {
        Self {
            ready: VecDeque::new(),
            ready_since: None,
            fallbacks: VecDeque::new(),
            remaining: 0,
            in_flight: 0,
            limit,
            batch_active: false,
        }
    }

    fn enqueue(&mut self, index: usize) {
        if self.ready.is_empty() {
            self.ready_since = Some(Instant::now());
        }
        self.ready.push_back(index);
        self.remaining += 1;
    }

    fn take_ready(&mut self, count: usize) -> Vec<usize> {
        let indices = self.ready.drain(..count.min(self.ready.len())).collect();
        if self.ready.is_empty() {
            self.ready_since = None;
        }
        indices
    }
}

struct Work {
    source: usize,
    targets: Vec<usize>,
    batch: bool,
}

enum Answer {
    Single(Vec<Evidence>),
    Batch {
        items: Vec<Option<Vec<Evidence>>>,
        context: ProbeContext,
    },
}

pub(super) struct OnlineQuery<'a> {
    req: RecheckRequest<'a>,
    sources: Vec<Arc<dyn RemoteSource>>,
    queued: Vec<SourceQueue>,
    raw: Vec<Vec<Evidence>>,
    http: &'a HttpClient,
    context: ProbeContext,
    workers: JoinSet<Answer>,
    active: HashMap<Id, Work>,
    done: usize,
    rechecking: bool,
}

impl<'a> OnlineQuery<'a> {
    pub(super) fn new(
        req: RecheckRequest<'a>,
        rechecking: bool,
        http: &'a HttpClient,
        context: ProbeContext,
    ) -> Self {
        let mut sources = req.sources.to_vec();
        sources.sort_by_key(|source| fixed_source_order(source.id()));
        let mut queued: Vec<_> = sources
            .iter()
            .map(|source| SourceQueue::new(http.site_concurrency(source.id())))
            .collect();
        if let Some(first) = queued.first_mut() {
            for &target in req.targets {
                first.enqueue(target);
            }
        }
        let mut raw = vec![Vec::new(); req.profiles.len()];
        for &target in req.targets {
            raw[target] = collect_evidence(&req.profiles[target].verdict);
        }
        Self {
            req,
            sources,
            queued,
            raw,
            http,
            context,
            workers: JoinSet::new(),
            active: HashMap::new(),
            done: 0,
            rechecking,
        }
    }

    pub(super) async fn run(mut self) {
        if (self.req.cancel)() {
            return;
        }
        self.publish_progress();
        let mut tick = tokio::time::interval(CANCEL_INTERVAL);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let limit = self.req.concurrency.clamp(1, 32);
        while self.done < self.total() && !(self.req.cancel)() {
            while self.workers.len() < limit && !(self.req.cancel)() && self.dispatch() {}
            if self.done == self.total() || (self.req.cancel)() {
                break;
            }
            tokio::select! {
                Some(joined) = self.workers.join_next_with_id() => {
                    if !(self.req.cancel)() {
                        self.receive(joined);
                    }
                }
                _ = tick.tick() => {}
            }
        }
        self.workers.shutdown().await;
        tracing::info!(
            phase = if self.rechecking {
                "复筛"
            } else {
                "首轮联网"
            },
            done = self.done,
            total = self.total(),
            cancelled = (self.req.cancel)(),
            "联网分类阶段结束"
        );
    }

    fn total(&self) -> usize {
        if self.sources.is_empty() {
            0
        } else {
            self.req.targets.len()
        }
    }

    fn publish_progress(&self) {
        let done = self.done;
        let total = self.total();
        (self.req.progress)(if self.rechecking {
            ScanStage::Rechecking { done, total }
        } else {
            ScanStage::OnlineProgress { done, total }
        });
    }

    fn dispatch(&mut self) -> bool {
        // 先接续已通过前站的档案，避免同一来源抢占所有空闲通道。
        for pos in (0..self.sources.len()).rev() {
            let can_batch = !self.rechecking && may_batch(self.sources[pos].id());
            let upstream_empty = self.queued[..pos].iter().all(|queue| queue.remaining == 0);
            let queue = &mut self.queued[pos];
            if !(queue.ready.is_empty() && queue.fallbacks.is_empty())
                && source_blocked(&self.req.blocked, self.sources[pos].id())
            {
                let mut skipped = queue.take_ready(QUERY_CHUNK);
                let count = (QUERY_CHUNK - skipped.len()).min(queue.fallbacks.len());
                skipped.extend(queue.fallbacks.drain(..count).map(|(index, _)| index));
                for index in skipped {
                    if (self.req.cancel)() {
                        break;
                    }
                    self.accept(pos, index, Vec::new());
                }
                return true;
            }
            // 一个站点已达并发上限时，其待处理项不占其它来源的工作槽。
            if queue.in_flight >= queue.limit {
                continue;
            }
            if can_batch && !queue.ready.is_empty() && !queue.batch_active {
                // 已可派发的精确批查不排在旧批次逐个名称补查后面。
                let batch_ready = queue.ready.len() >= QUERY_CHUNK
                    || upstream_empty
                    || queue
                        .ready_since
                        .is_some_and(|since| since.elapsed() >= BATCH_WAIT);
                if batch_ready {
                    queue.batch_active = true;
                    let indices = queue.take_ready(QUERY_CHUNK);
                    self.start(pos, indices, self.context.for_batch(), true);
                    return true;
                }
            }
            if let Some((index, context)) = queue.fallbacks.pop_front() {
                self.start(pos, vec![index], context, false);
                return true;
            }
            if !can_batch && !queue.ready.is_empty() {
                let indices = queue.take_ready(1);
                self.start(pos, indices, self.context.for_batch(), false);
                return true;
            }
        }
        false
    }

    fn start(&mut self, pos: usize, targets: Vec<usize>, context: ProbeContext, batch: bool) {
        let source = Arc::clone(&self.sources[pos]);
        if !self.rechecking {
            (self.req.progress)(ScanStage::QueryingSource {
                provider_label: source.label().to_owned(),
                done: self.done,
                total: self.total(),
            });
        }
        let profiles = targets
            .iter()
            .map(|&i| self.req.profiles[i].clone())
            .collect();
        let query = SourceProbe {
            source,
            context,
            http: self.http.clone(),
            blocked: Arc::clone(&self.req.blocked),
            cancel: Arc::clone(self.req.cancel),
            progress: Arc::clone(self.req.progress),
            retries: self.req.retries,
        };
        let task = self.workers.spawn(query.run(profiles, batch));
        self.queued[pos].in_flight += 1;
        self.active.insert(
            task.id(),
            Work {
                source: pos,
                targets,
                batch,
            },
        );
    }

    fn receive(&mut self, result: Result<(Id, Answer), JoinError>) {
        let id = match &result {
            Ok((id, _)) => *id,
            Err(error) => error.id(),
        };
        let Some(work) = self.active.remove(&id) else {
            return;
        };
        let pos = work.source;
        let queue = &mut self.queued[pos];
        queue.in_flight -= 1;
        if work.batch {
            queue.batch_active = false;
        }
        match result {
            Ok((_, Answer::Single(evidence))) => {
                self.accept(pos, work.targets[0], evidence);
            }
            Ok((_, Answer::Batch { items, context })) => {
                let mut items = items.into_iter();
                for index in work.targets {
                    if (self.req.cancel)() {
                        return;
                    }
                    if let Some(Some(evidence)) = items.next() {
                        self.accept(pos, index, evidence);
                    } else {
                        self.queued[pos]
                            .fallbacks
                            .push_back((index, context.clone()));
                    }
                }
            }
            Err(error) => self.failed(pos, work.targets, &error),
        }
    }

    fn failed(&mut self, pos: usize, targets: Vec<usize>, error: &JoinError) {
        let (provider, label) = (self.sources[pos].id(), self.sources[pos].label());
        tracing::warn!(%provider, %error, "来源查询任务未完成");
        for index in targets {
            if (self.req.cancel)() {
                break;
            }
            self.accept(
                pos,
                index,
                vec![inconclusive_kind(
                    provider,
                    label,
                    EvidenceKind::LocalError,
                    format!("来源查询任务未完成：{error}"),
                )],
            );
        }
    }

    fn accept(&mut self, pos: usize, index: usize, mut fresh: Vec<Evidence>) {
        self.queued[pos].remaining -= 1;
        let source = self.sources[pos].id();
        let profile = &mut self.req.profiles[index];
        let mut concluded = false;
        if !fresh.is_empty() {
            if source == "curseforge" {
                for item in &mut fresh {
                    item.supports = None;
                    item.confidence = Confidence::Hint;
                }
            }
            log_evidence(self.req.log, profile, source, &fresh, self.rechecking);
            self.raw[index].extend(fresh.iter().cloned());
            profile.verdict = adjudicate_scanned(self.raw[index].clone());
            concluded = source_concludes(profile, &fresh, &self.raw[index]);
            (self.req.on_row)(
                index,
                self.req.profiles.len(),
                self.req.profiles[index].clone(),
            );
        }
        if (self.req.cancel)() {
            return;
        }
        if !concluded && let Some(next) = self.queued.get_mut(pos + 1) {
            next.enqueue(index);
        } else {
            self.done += 1;
            self.publish_progress();
        }
    }
}

fn may_batch(id: &str) -> bool {
    match id {
        "modrinth" | "curseforge" => true,
        // 测试可注入不同来源校验批量失败等路径；其它线上来源没有批量入口。
        _ => cfg!(test) && !matches!(id, "minekuai" | "mcmod"),
    }
}

fn source_blocked(blocked: &BlockedSources, provider: &str) -> bool {
    blocked
        .lock()
        .is_ok_and(|blocked| blocked.contains(provider))
}

fn block_on_evidence<'a>(
    blocked: &BlockedSources,
    provider: &'static str,
    mut evidence: impl Iterator<Item = &'a Evidence>,
) -> bool {
    let unavailable = evidence.any(|item| item.kind.is_source_blocking());
    if unavailable && let Ok(mut blocked) = blocked.lock() {
        blocked.insert(provider);
    }
    unavailable
}

struct SourceProbe {
    source: Arc<dyn RemoteSource>,
    context: ProbeContext,
    http: HttpClient,
    blocked: BlockedSources,
    cancel: CancelFn,
    progress: ProgressFn,
    retries: u32,
}

impl SourceProbe {
    async fn run(self, profiles: Vec<ModProfile>, batch: bool) -> Answer {
        if batch {
            let items = self.batch(&profiles).await;
            Answer::Batch {
                items,
                context: self.context,
            }
        } else {
            Answer::Single(self.single(&profiles[0]).await)
        }
    }

    async fn batch(&self, profiles: &[ModProfile]) -> Vec<Option<Vec<Evidence>>> {
        let id = self.source.id();
        if (self.cancel)() || source_blocked(&self.blocked, id) {
            return Vec::new();
        }
        let started = Instant::now();
        let mut items = self
            .source
            .probe_batch_with_context(profiles, &self.http, &self.context)
            .await;
        let elapsed = started.elapsed().as_millis() as u64;
        for item in items.iter_mut().flatten().flatten() {
            if item.elapsed_ms == 0 {
                item.elapsed_ms = elapsed;
            }
            if item.provider.is_empty() {
                id.clone_into(&mut item.provider);
                self.source.label().clone_into(&mut item.provider_label);
            }
        }
        block_on_evidence(&self.blocked, id, items.iter().flatten().flatten());
        items
    }

    async fn single(&self, profile: &ModProfile) -> Vec<Evidence> {
        let id = self.source.id();
        let mut attempt = 0;
        loop {
            if (self.cancel)() || source_blocked(&self.blocked, id) {
                return Vec::new();
            }
            let (evidence, _) = timed(self.source.as_ref(), || {
                self.source
                    .probe_with_context(profile, &self.http, &self.context)
            })
            .await;
            if block_on_evidence(&self.blocked, id, evidence.iter())
                || !evidence.iter().any(|item| item.kind.is_retryable())
                || attempt >= self.retries
                || (self.cancel)()
            {
                return evidence;
            }
            attempt += 1;
            (self.progress)(ScanStage::Retrying {
                attempt,
                max: self.retries,
                current: profile.display_name.clone(),
            });
            let entropy =
                std::collections::hash_map::RandomState::new().hash_one((&profile.id, id, attempt));
            tokio::time::sleep(retry_delay(attempt, entropy)).await;
        }
    }
}

fn log_evidence(
    log: &LogFn,
    profile: &ModProfile,
    source: &str,
    items: &[Evidence],
    rechecking: bool,
) {
    use crate::classify_log::{LogCategory, LogLevel};
    for item in items {
        log(
            if item.kind == EvidenceKind::Data {
                LogLevel::Info
            } else {
                LogLevel::Warn
            },
            LogCategory::Query,
            &profile.mod_id,
            &profile.file_name,
            source,
            if rechecking {
                format!("复筛：{}", item.rationale)
            } else {
                item.rationale.clone()
            },
        );
    }
}

/// 退避中心为 1 秒、3 秒，随机抖动限制在中心值的正负四分之一内。
pub(super) fn retry_delay(attempt: u32, entropy: u64) -> Duration {
    let base = if attempt <= 1 { 1_000 } else { 3_000 };
    Duration::from_millis(base * 3 / 4 + entropy % (base / 2 + 1))
}
