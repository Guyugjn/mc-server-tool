/** 逐行事件最多等待一个窗口，突发事件达到上限时提前发布。 */
export const SCAN_ROW_BATCH_MS = 50;
export const SCAN_ROW_BATCH_LIMIT = 128;

/** 合并同一下标的重复更新；不持有或修改已发布的状态数组。 */
export function createScanRowBatch<T>(publish: (rows: ReadonlyMap<number, T>) => void) {
  const pending = new Map<number, T>();
  let timer: ReturnType<typeof setTimeout> | undefined;
  let events = 0;
  let closed = false;

  function clearTimer() {
    if (timer !== undefined) clearTimeout(timer);
    timer = undefined;
  }

  function flush() {
    clearTimer();
    if (closed || pending.size === 0) return;
    const rows = new Map(pending);
    pending.clear();
    events = 0;
    publish(rows);
  }

  function dispose() {
    closed = true;
    clearTimer();
    pending.clear();
    events = 0;
  }

  return {
    pushBatch(rows: Iterable<readonly [number, T]>) {
      if (closed) return;
      for (const [index, profile] of rows) {
        if (!Number.isSafeInteger(index) || index < 0) continue;
        pending.set(index, profile);
        events += 1;
      }
      if (events === 0) return;
      if (events >= SCAN_ROW_BATCH_LIMIT) flush();
      else if (timer === undefined) timer = setTimeout(flush, SCAN_ROW_BATCH_MS);
    },
    flush,
    /** 最终完整快照优先：丢弃尚未发布的事件并永久关闭。 */
    dispose,
  };
}
