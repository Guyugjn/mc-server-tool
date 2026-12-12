//! 有界任务调度；任务退出前等待全部在途结果，由调用方单独汇总进度。

use super::model::ImportError;
use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) const MAX_IN_FLIGHT: usize = 4;
pub(super) const CANCELLED: &str = "导入已取消，已验证文件保留供重试。";

/// 首个失败停止补充任务，在途继续收尾；成功结果仍交给唯一进度所有者。
pub(super) async fn run<I, T, F, Fut, O, Observed>(
    items: Vec<I>,
    limit: usize,
    cancel: Arc<dyn Fn() -> bool + Send + Sync>,
    job: F,
    observe: O,
) -> Result<Vec<T>, String>
where
    I: Send + 'static,
    T: Send + 'static,
    F: FnMut(I) -> Fut,
    Fut: Future<Output = Result<T, String>> + Send + 'static,
    O: FnMut(&T) -> Observed,
    Observed: Future<Output = Result<(), String>>,
{
    run_inner(items, limit, cancel, job, observe, |error: &String| {
        error == CANCELLED
    })
    .await
}

pub(super) async fn run_metadata<I, T, F, Fut, O, Observed>(
    items: Vec<I>,
    limit: usize,
    cancel: Arc<dyn Fn() -> bool + Send + Sync>,
    job: F,
    observe: O,
) -> Result<Vec<T>, ImportError>
where
    I: Send + 'static,
    T: Send + 'static,
    F: FnMut(I) -> Fut,
    Fut: Future<Output = Result<T, ImportError>> + Send + 'static,
    O: FnMut(&T) -> Observed,
    Observed: Future<Output = Result<(), ImportError>>,
{
    run_inner(items, limit, cancel, job, observe, |error| {
        matches!(error, ImportError::Cancelled)
    })
    .await
}

async fn run_inner<I, T, F, Fut, O, Observed, E>(
    items: Vec<I>,
    limit: usize,
    cancel: Arc<dyn Fn() -> bool + Send + Sync>,
    mut job: F,
    mut observe: O,
    is_cancelled: impl Fn(&E) -> bool,
) -> Result<Vec<T>, E>
where
    I: Send + 'static,
    T: Send + 'static,
    F: FnMut(I) -> Fut,
    Fut: Future<Output = Result<T, E>> + Send + 'static,
    O: FnMut(&T) -> Observed,
    Observed: Future<Output = Result<(), E>>,
    E: From<String> + Send + 'static,
{
    let limit = limit.clamp(1, MAX_IN_FLIGHT);
    let stopped = Arc::new(AtomicBool::new(false));
    let mut pending = items.into_iter();
    let mut tasks = tokio::task::JoinSet::new();
    let mut completed = Vec::new();
    let mut failure = None;
    loop {
        while failure.is_none() && !stopped.load(Ordering::SeqCst) && tasks.len() < limit {
            // 停止补位并收取在途真实结果；迟到的取消不能抢先覆盖已确定的任务失败。
            if cancel() {
                break;
            }
            let Some(item) = pending.next() else { break };
            let future = job(item);
            let stopped = stopped.clone();
            let cancel = cancel.clone();
            tasks.spawn(async move {
                let result = if cancel() {
                    Err(CANCELLED.to_owned().into())
                } else {
                    future.await
                };
                if result.is_err() {
                    stopped.store(true, Ordering::SeqCst);
                }
                result
            });
        }
        let Some(joined) = tasks.join_next().await else {
            break;
        };
        match joined {
            Ok(Ok(value)) => {
                if let Err(error) = observe(&value).await {
                    stopped.store(true, Ordering::SeqCst);
                    remember_failure(&mut failure, error, &is_cancelled);
                }
                completed.push(value);
            }
            Ok(Err(error)) => remember_failure(&mut failure, error, &is_cancelled),
            Err(_) => {
                stopped.store(true, Ordering::SeqCst);
                remember_failure(
                    &mut failure,
                    "导入并行任务未能正常完成，未标记导入成功".to_owned().into(),
                    &is_cancelled,
                );
            }
        }
    }
    if cancel() && failure.is_none() {
        failure = Some(CANCELLED.to_owned().into());
    }
    match failure {
        Some(error) => Err(error),
        None => Ok(completed),
    }
}

fn remember_failure<E>(first: &mut Option<E>, error: E, is_cancelled: impl Fn(&E) -> bool) {
    if first.as_ref().is_none_or(is_cancelled) {
        *first = Some(error);
    }
}
