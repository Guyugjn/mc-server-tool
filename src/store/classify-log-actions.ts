import type { StateCreator } from "zustand";
import * as api from "../lib/bridge";
import type { AppState } from "./app-types";
import { ClassifyLogBuffer, EMPTY_CLASSIFY_LOG } from "./classify-log";
import type { ScanState } from "./scan-state";
import { runtime } from "./store-session";

const CLASSIFY_LOG_BATCH_MS = 50;

type ClassifyLogActions = Pick<ScanState, "resetClassifyLog" | "refreshClassifyLog" | "exportClassifyLog">;

/** 分类日志的订阅、补拉与导出。 */
export const createClassifyLogActions: StateCreator<AppState, [], [], ClassifyLogActions> = (set) => ({
  /** 清空旧代日志并按短批次发布；完成扫描后再补拉，避免读到后端重置前的旧快照。 */
  async resetClassifyLog() {
    const generation = ++runtime.classifyLog.classifyLogGeneration;
    runtime.classifyLog.unlistenClassifyLog?.();
    runtime.classifyLog.unlistenClassifyLog = null;
    if (runtime.classifyLog.classifyLogTimer !== null) clearTimeout(runtime.classifyLog.classifyLogTimer);
    runtime.classifyLog.classifyLogTimer = null;
    runtime.classifyLog.classifyLogRun = null;
    runtime.classifyLog.classifyLogBuffer = new ClassifyLogBuffer();
    set({ classifyLog: EMPTY_CLASSIFY_LOG, classifyLogProblems: 0, classifyLogDropped: 0, classifyLogDroppedAtLeast: false });
    const unlisten = await api.onClassifyLog((entry) => {
      if (generation !== runtime.classifyLog.classifyLogGeneration || entry.run_id === null || entry.run_id <= runtime.classifyLog.lastClassifyLogRun) return;
      if (runtime.classifyLog.classifyLogRun !== null && entry.run_id < runtime.classifyLog.classifyLogRun) return;
      if (runtime.classifyLog.classifyLogRun !== entry.run_id) {
        runtime.classifyLog.classifyLogRun = entry.run_id;
        runtime.classifyLog.classifyLogBuffer = new ClassifyLogBuffer();
      }
      if (!runtime.classifyLog.classifyLogBuffer.add(entry)) return;
      if (runtime.classifyLog.classifyLogTimer !== null) return;
      runtime.classifyLog.classifyLogTimer = setTimeout(() => {
        if (generation !== runtime.classifyLog.classifyLogGeneration) return;
        runtime.classifyLog.classifyLogTimer = null;
        set(runtime.classifyLog.classifyLogBuffer.snapshot());
      }, CLASSIFY_LOG_BATCH_MS);
    });
    if (generation !== runtime.classifyLog.classifyLogGeneration) {
      unlisten();
      return;
    }
    runtime.classifyLog.unlistenClassifyLog = unlisten;
  },

  async refreshClassifyLog(runId) {
    const generation = runtime.classifyLog.classifyLogGeneration;
    const current = () => generation === runtime.classifyLog.classifyLogGeneration;
    const meta = await api.readClassifyLog({ runId, metadataOnly: true });
    if (!current() || !meta.complete || meta.run_id === null || (runId !== undefined && meta.run_id !== runId)) return;
    const run = meta.run_id;
    if (runtime.classifyLog.classifyLogRun !== run) {
      if (runtime.classifyLog.classifyLogRun !== null && runtime.classifyLog.classifyLogRun > run) return;
      runtime.classifyLog.classifyLogRun = run;
      runtime.classifyLog.classifyLogBuffer = new ClassifyLogBuffer();
    }
    const matching = (snap: api.ClassifyLogSnapshot) => current() && runtime.classifyLog.classifyLogRun === run && snap.run_id === run;
    const gaps = runtime.classifyLog.classifyLogBuffer.missingRanges(meta.first_seq, meta.next_seq);
    let full = gaps === null;
    let dropped = meta.dropped;
    for (const [fromSeq, toSeq] of gaps ?? []) {
      const snap = await api.readClassifyLog({ runId: run, fromSeq, toSeq });
      if (!matching(snap)) return;
      if (!snap.complete) { full = true; break; }
      runtime.classifyLog.classifyLogBuffer.merge(snap.entries, snap.dropped);
      dropped = Math.max(dropped, snap.dropped);
    }
    if (full) {
      const snap = await api.readClassifyLog({ runId: run });
      if (!matching(snap) || !snap.complete) return;
      runtime.classifyLog.classifyLogBuffer.merge(snap.entries, snap.dropped);
      dropped = Math.max(dropped, snap.dropped);
    }
    if (!current() || runtime.classifyLog.classifyLogRun !== run) return;
    runtime.classifyLog.classifyLogBuffer.merge([], dropped);
    runtime.classifyLog.lastClassifyLogRun = Math.max(runtime.classifyLog.lastClassifyLogRun, run);
    if (runtime.classifyLog.classifyLogTimer !== null) clearTimeout(runtime.classifyLog.classifyLogTimer);
    runtime.classifyLog.classifyLogTimer = null;
    set(runtime.classifyLog.classifyLogBuffer.snapshot());
  },

  async exportClassifyLog(mode, runId) {
    return api.exportClassifyLog(mode, runId);
  },
});
