/** 扫描进度事件合并窗口：只保留窗口内最新一条，终态立即发布。 */
export const SCAN_PROGRESS_BATCH_MS = 100;

export interface ScanProgressBatchItem {
  stage: { kind: string };
}

/**
 * 高频进度在窗口内合并；扫描收尾与副本复制的阶段切换立即发布。
 */
export function createScanProgressBatch<T extends ScanProgressBatchItem>(
  publish: (item: T) => void,
  intervalMs = SCAN_PROGRESS_BATCH_MS,
) {
  let pending: T | undefined;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let closed = false;

  function clearTimer() {
    if (timer !== undefined) clearTimeout(timer);
    timer = undefined;
  }

  function flush() {
    clearTimer();
    if (closed || pending === undefined) return;
    const item = pending;
    pending = undefined;
    publish(item);
  }

  function publishImmediately(item: T) {
    return item.stage.kind === "finished" || item.stage.kind === "finalizing" || item.stage.kind === "copying-output";
  }

  return {
    push(item: T) {
      if (closed) return;
      pending = item;
      if (publishImmediately(item)) {
        flush();
      } else if (timer === undefined) {
        timer = setTimeout(flush, intervalMs);
      }
    },
    flush,
    dispose() {
      closed = true;
      clearTimer();
      pending = undefined;
    },
  };
}
