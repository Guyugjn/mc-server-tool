import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ClassifyLogEntry, ClassifyLogSnapshot } from "../lib/bridge";
import * as api from "../lib/bridge";
import { useApp } from "./app";

vi.mock("../lib/bridge", () => ({
  onClassifyLog: vi.fn(),
  readClassifyLog: vi.fn(),
  formatUserError: String,
}));

const entry = (seq: number): ClassifyLogEntry => ({
  seq, elapsed_ms: seq, level: "info", category: "query", mod_id: "", file_name: "", source: "", message: `日志${seq}`,
});
const snapshot = (...seqs: number[]): ClassifyLogSnapshot => ({ entries: seqs.map(entry), dropped: 0, total: seqs.length });
const deferred = <T,>() => {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((done) => { resolve = done; });
  return { promise, resolve };
};
let handlers: ((entry: ClassifyLogEntry) => void)[];
beforeEach(async () => {
  vi.useFakeTimers();
  vi.clearAllMocks();
  handlers = [];
  vi.mocked(api.onClassifyLog).mockImplementation(async (handler) => { handlers.push(handler); return vi.fn<() => void>(); });
  vi.mocked(api.readClassifyLog).mockResolvedValue(snapshot());
  await useApp.getState().resetClassifyLog();
});
afterEach(() => { vi.clearAllTimers(); vi.useRealTimers(); });

describe("PRF-39A30：日志批次与竞态", () => {
  it("高频事件只在批次窗口发布一次，重复及乱序事件不丢失", async () => {
    const published = vi.fn();
    const unsubscribe = useApp.subscribe((state, before) => { if (state.classifyLog !== before.classifyLog) published(); });
    try {
      for (let seq = 999; seq >= 0; seq -= 1) handlers[0]!(entry(seq));
      handlers[0]!(entry(1));
      expect(published).not.toHaveBeenCalled();
      await vi.advanceTimersByTimeAsync(49);
      expect(published).not.toHaveBeenCalled();
      await vi.advanceTimersByTimeAsync(1);
      expect(published).toHaveBeenCalledTimes(1);
      expect(useApp.getState().classifyLog.map((e) => e.seq)).toEqual(Array.from({ length: 1000 }, (_, seq) => seq));
    } finally { unsubscribe(); }
  });

  it("快照在途时新事件与较早乱序事件全部保留", async () => {
    const read = deferred<ClassifyLogSnapshot>();
    vi.mocked(api.readClassifyLog).mockReturnValueOnce(read.promise);
    handlers[0]!(entry(0));
    const refresh = useApp.getState().refreshClassifyLog();
    handlers[0]!(entry(4));
    handlers[0]!(entry(2));
    read.resolve(snapshot(0, 1));
    await refresh;
    expect(useApp.getState().classifyLog.map((e) => e.seq)).toEqual([0, 1, 2, 4]);
  });

  it("较旧快照晚返回不会覆盖新快照或复活本地淘汰日志", async () => {
    const older = deferred<ClassifyLogSnapshot>();
    vi.mocked(api.readClassifyLog).mockReturnValueOnce(older.promise).mockResolvedValueOnce(snapshot(0, 1, 2));
    const oldRefresh = useApp.getState().refreshClassifyLog();
    await useApp.getState().refreshClassifyLog();
    older.resolve(snapshot(0));
    await oldRefresh;
    expect(useApp.getState().classifyLog.map((e) => e.seq)).toEqual([0, 1, 2]);
  });

  it("新代清空取消旧批次，旧监听和旧快照均不能回填", async () => {
    const older = deferred<ClassifyLogSnapshot>();
    vi.mocked(api.readClassifyLog).mockReturnValueOnce(older.promise);
    handlers[0]!(entry(8));
    const oldRefresh = useApp.getState().refreshClassifyLog();
    await useApp.getState().resetClassifyLog();
    handlers[0]!(entry(9));
    handlers[1]!(entry(0));
    older.resolve(snapshot(7, 8));
    await oldRefresh;
    await vi.advanceTimersByTimeAsync(50);
    expect(useApp.getState().classifyLog.map((e) => e.seq)).toEqual([0]);
  });

  it("较慢的旧订阅晚完成会立即退订，不夺走新代句柄", async () => {
    const oldSubscription = deferred<() => void>();
    const oldUnlisten = vi.fn();
    const currentUnlisten = vi.fn();
    vi.mocked(api.onClassifyLog).mockReturnValueOnce(oldSubscription.promise).mockResolvedValueOnce(currentUnlisten);
    const oldReset = useApp.getState().resetClassifyLog();
    await useApp.getState().resetClassifyLog();
    oldSubscription.resolve(oldUnlisten);
    await oldReset;
    expect(oldUnlisten).toHaveBeenCalledTimes(1);
    expect(currentUnlisten).not.toHaveBeenCalled();
    await useApp.getState().resetClassifyLog();
    expect(currentUnlisten).toHaveBeenCalledTimes(1);
  });

  it("订阅时不补拉后端重置前的旧扫描快照", async () => {
    expect(api.readClassifyLog).not.toHaveBeenCalled();
    expect(useApp.getState().classifyLog).toEqual([]);
  });
});
