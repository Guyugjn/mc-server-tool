import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ClassifyLogEntry, ClassifyLogSnapshot } from "../lib/bridge";
import * as api from "../lib/bridge";
import { useApp } from "./app";
import { classifyLogView } from "./classify-log";

vi.mock("../lib/bridge", () => ({ onClassifyLog: vi.fn(), readClassifyLog: vi.fn(), formatUserError: String }));

let run = 0;
const entry = (seq: number, id = run): ClassifyLogEntry => ({
  run_id: id, seq, elapsed_ms: seq, level: "info", category: "query", mod_id: "", file_name: "", source: "", message: `日志${seq}`,
});
const snapshot = (first: number, next: number, entries: ClassifyLogEntry[] = [], complete = true): ClassifyLogSnapshot => ({
  run_id: run, first_seq: first, next_seq: next, complete, entries, dropped: first, total: next - first,
});
const deferred = <T,>() => {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((done) => { resolve = done; });
  return { promise, resolve };
};
let handlers: ((entry: ClassifyLogEntry) => void)[];
beforeEach(async () => {
  run += 10;
  vi.useFakeTimers();
  vi.resetAllMocks();
  handlers = [];
  vi.mocked(api.onClassifyLog).mockImplementation(async (handler) => { handlers.push(handler); return vi.fn<() => void>(); });
  await useApp.getState().resetClassifyLog();
});
afterEach(() => { vi.clearAllTimers(); vi.useRealTimers(); });

function seqs() { return classifyLogView(useApp.getState().classifyLog).latest().map(({ seq }) => seq).reverse(); }

describe("分类日志按轮补齐", () => {
  it("高频倒序事件和重复事件只发布一个有序批次", async () => {
    const published = vi.fn();
    const unsubscribe = useApp.subscribe((state, before) => { if (state.classifyLog !== before.classifyLog) published(); });
    try {
      for (let seq = 999; seq >= 0; seq -= 1) handlers[0]!(entry(seq));
      handlers[0]!(entry(1));
      await vi.advanceTimersByTimeAsync(49);
      expect(published).not.toHaveBeenCalled();
      await vi.advanceTimersByTimeAsync(1);
      expect(published).toHaveBeenCalledOnce();
      expect(classifyLogView(useApp.getState().classifyLog).count).toBe(1000);
      expect(seqs()).toEqual(Array.from({ length: 500 }, (_, seq) => seq + 500));
    } finally { unsubscribe(); }
  });

  it("15000 条都已接收时只取元数据，不再传日志正文", async () => {
    for (let i = 0; i < 15_000; i++) handlers[0]!(entry(i));
    vi.mocked(api.readClassifyLog).mockResolvedValue(snapshot(0, 15_000));
    await useApp.getState().refreshClassifyLog(run);
    expect(api.readClassifyLog).toHaveBeenCalledExactlyOnceWith({ runId: run, metadataOnly: true });
    expect(classifyLogView(useApp.getState().classifyLog).count).toBe(15_000);
    expect(seqs()).toEqual(Array.from({ length: 500 }, (_, seq) => seq + 14_500));
  });

  it("仅补中段和末段缺口，保留元数据在途时到达的事件", async () => {
    const meta = deferred<ClassifyLogSnapshot>();
    vi.mocked(api.readClassifyLog).mockReturnValueOnce(meta.promise)
      .mockResolvedValueOnce(snapshot(0, 6, [entry(1)]))
      .mockResolvedValueOnce(snapshot(0, 6, [entry(4), entry(5)]));
    handlers[0]!(entry(0));
    handlers[0]!(entry(2));
    const refresh = useApp.getState().refreshClassifyLog(run);
    handlers[0]!(entry(3));
    meta.resolve(snapshot(0, 6));
    await refresh;
    expect(api.readClassifyLog).toHaveBeenNthCalledWith(2, { runId: run, fromSeq: 1, toSeq: 2 });
    expect(api.readClassifyLog).toHaveBeenNthCalledWith(3, { runId: run, fromSeq: 4, toSeq: 6 });
    expect(seqs()).toEqual([0, 1, 2, 3, 4, 5]);
  });

  it("淘汰导致范围不完整时全量回退并按权威计数汇总", async () => {
    vi.mocked(api.readClassifyLog).mockResolvedValueOnce(snapshot(0, 3))
      .mockResolvedValueOnce(snapshot(2, 4, [entry(2)], false))
      .mockResolvedValueOnce(snapshot(2, 4, [entry(2), entry(3)]));
    await useApp.getState().refreshClassifyLog(run);
    expect(api.readClassifyLog).toHaveBeenNthCalledWith(3, { runId: run });
    expect(seqs()).toEqual([2, 3]);
    expect(useApp.getState().classifyLogDropped).toBe(2);
  });

  it("新代清空取消旧批次，旧回包和跨轮事件不能回填", async () => {
    const old = run;
    const older = deferred<ClassifyLogSnapshot>();
    vi.mocked(api.readClassifyLog).mockReturnValueOnce(older.promise);
    handlers[0]!(entry(8));
    const oldRefresh = useApp.getState().refreshClassifyLog(run);
    await useApp.getState().resetClassifyLog();
    run++;
    handlers[0]!(entry(9, old));
    handlers[1]!(entry(0));
    handlers[1]!(entry(8, old));
    older.resolve({ ...snapshot(7, 9), run_id: old });
    await oldRefresh;
    await vi.advanceTimersByTimeAsync(50);
    expect(seqs()).toEqual([0]);
  });

  it("旧订阅晚完成时立即退订，不夺走新代句柄", async () => {
    const oldSubscription = deferred<() => void>();
    const oldUnlisten = vi.fn();
    const currentUnlisten = vi.fn();
    vi.mocked(api.onClassifyLog).mockReturnValueOnce(oldSubscription.promise).mockResolvedValueOnce(currentUnlisten);
    const oldReset = useApp.getState().resetClassifyLog();
    await useApp.getState().resetClassifyLog();
    oldSubscription.resolve(oldUnlisten);
    await oldReset;
    expect(oldUnlisten).toHaveBeenCalledOnce();
    expect(currentUnlisten).not.toHaveBeenCalled();
    expect(api.readClassifyLog).not.toHaveBeenCalled();
    await useApp.getState().resetClassifyLog();
    expect(currentUnlisten).toHaveBeenCalledOnce();
  });
});
