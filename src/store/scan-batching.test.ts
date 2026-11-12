import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { useApp } from "./app";
import * as api from "../lib/bridge";
import type { Config, ModProfile, ScanResult } from "../lib/types";
import { SCAN_ROW_BATCH_LIMIT, SCAN_ROW_BATCH_MS } from "../lib/scan-row-batch";

vi.mock("../lib/bridge", () => ({
  onScanProgress: vi.fn(async () => vi.fn()), onScanRow: vi.fn(async () => vi.fn()),
  onClassifyLog: vi.fn(async () => vi.fn()), readClassifyLog: vi.fn(async () => ({ entries: [], dropped: 0, total: 0 })),
  startScan: vi.fn(), cancelScan: vi.fn(async () => true), formatUserError: String,
  describeStage: vi.fn(() => "扫描中"), stagePercent: vi.fn(() => 0), clearLastResult: vi.fn(),
  setOverride: vi.fn(async () => ({ mod_id: "a", requirement: "display-only", note: "人工" })),
}));
const profile = (id: string, extra = {}): ModProfile => ({ id, mod_id: id, file_name: `${id}.jar`, readable: true, verdict: { requirement: "unresolved", supporting: [], dissenting: [], inconclusive: [] }, ...extra } as unknown as ModProfile);
const result = (profiles: ModProfile[] = [profile("a")], extra = {}): ScanResult => ({
  run_id: 8, directory: "D:/mods", profiles, cancelled: false, finished_at: "2026-11-11T00:00:00Z",
  summary: { total: profiles.length, both_sides: 0, display_only: 0, unresolved: profiles.length, contested: 0, damaged: 0, elapsed_ms: 1 }, ...extra,
});
const notify = useApp.getState().notify;
beforeEach(() => {
  vi.clearAllMocks();
  vi.useFakeTimers();
  useApp.setState({ selectedDir: "D:/mods", config: { recheck: { enabled: true }, overrides: [] } as unknown as Config,
    scanning: false, result: result(), live: [profile("a")], taskWarnings: [], taskWarningSeen: [], taskWarningDetails: {},
    notify: { success: vi.fn(), warning: vi.fn(), error: vi.fn() } });
});
afterEach(() => { vi.useRealTimers(); useApp.setState({ scanning: false, notify }); });

async function start(method: "runScan" | "recheckPending" = "runScan") {
  let row!: Parameters<typeof api.onScanRow>[0];
  let progress!: Parameters<typeof api.onScanProgress>[0];
  let finish!: (value: ScanResult) => void;
  let fail!: (reason: Error) => void;
  const unlistenRow = vi.fn();
  const unlistenProgress = vi.fn();
  vi.mocked(api.onScanRow).mockImplementationOnce(async (handler) => { row = handler; return unlistenRow; });
  vi.mocked(api.onScanProgress).mockImplementationOnce(async (handler) => { progress = handler; return unlistenProgress; });
  vi.mocked(api.startScan).mockImplementationOnce(() => new Promise((resolve, reject) => { finish = resolve; fail = reject; }));
  const task = useApp.getState()[method]();
  for (let i = 0; i < 8; i++) await Promise.resolve();
  expect(finish).toBeDefined();
  return { task, row, progress, finish, fail, unlistenRow, unlistenProgress };
}

it("全扫乱序、同下标替换、先行后进度，最多50ms发布且不修改旧数组", async () => {
  const scan = await start();
  const old = useApp.getState().live;
  scan.row({ run_id: 8, total: 1500, index: 3, profile: profile("旧") });
  scan.row({ run_id: 8, total: 1500, index: 0, profile: profile("a") });
  scan.row({ run_id: 8, total: 1500, index: 3, profile: profile("新") });
  expect(useApp.getState().live).toBe(old);
  vi.advanceTimersByTime(SCAN_ROW_BATCH_MS);
  expect(old).toEqual([]);
  expect(useApp.getState().live[3]?.id).toBe("新");
  expect(useApp.getState().live[0]?.id).toBe("a");
  scan.finish(result()); await scan.task;
  expect(vi.getTimerCount()).toBe(0);
});

it("128事件只发布一次，低速尾部仍按时发布，隐藏不依赖动画帧", async () => {
  const scan = await start();
  let publications = 0;
  const unsub = useApp.subscribe((state, old) => { if (state.live !== old.live) publications++; });
  for (let index = 0; index < SCAN_ROW_BATCH_LIMIT; index++) scan.row({ run_id: 8, total: 1500, index, profile: profile(String(index)) });
  expect(publications).toBe(1);
  scan.row({ run_id: 8, total: 1500, index: 128, profile: profile("尾部") });
  vi.advanceTimersByTime(SCAN_ROW_BATCH_MS);
  expect(publications).toBe(2);
  expect(useApp.getState().live[128]?.id).toBe("尾部");
  unsub(); scan.finish(result()); await scan.task;
});

it.each([false, true])("最终快照优先且关闭迟到事件（取消=%s）", async (cancelled) => {
  const scan = await start();
  scan.row({ run_id: 8, total: 1500, index: 7, profile: profile("过时") });
  const final = result([profile("最终")], { cancelled });
  scan.finish(final); await scan.task;
  scan.row({ run_id: 8, total: 1500, index: 2, profile: profile("迟到") });
  vi.runAllTimers();
  expect(useApp.getState().live).toBe(final.profiles);
  expect(useApp.getState().scanTask.status).toBe(cancelled ? "cancelled" : "success");
  expect(scan.unlistenRow).toHaveBeenCalledTimes(1);
  expect(scan.unlistenProgress).toHaveBeenCalledTimes(1);
  expect(vi.getTimerCount()).toBe(0);
});

it("失败 flush 尚未发布尾部，随后事件与定时器不能复活", async () => {
  const scan = await start();
  scan.row({ run_id: 8, total: 1500, index: 2, profile: profile("尾部") });
  scan.fail(new Error("扫描失败")); await scan.task;
  expect(useApp.getState().live[2]?.id).toBe("尾部");
  expect(useApp.getState().scanTask.status).toBe("failed");
  scan.row({ run_id: 8, total: 1500, index: 3, profile: profile("迟到") });
  vi.runAllTimers();
  expect(useApp.getState().live[3]).toBeUndefined();
  expect(vi.getTimerCount()).toBe(0);
});

it.each([false, true])("人工改判后同批重复行不覆盖人工结果（事件带改判=%s）", async (overridden) => {
  const scan = await start();
  scan.row({ run_id: 8, total: 1500, index: 0, profile: profile("a") });
  vi.advanceTimersByTime(SCAN_ROW_BATCH_MS);
  scan.row({ run_id: 8, total: 1500, index: 0, profile: profile("a") });
  await useApp.getState().setOverride("a", "display-only", "人工");
  scan.row({ run_id: 8, total: 1500, index: 0, profile: profile("a", { overridden }) });
  vi.advanceTimersByTime(SCAN_ROW_BATCH_MS);
  expect(useApp.getState().live[0]?.overridden).toBe(true);
  expect(useApp.getState().live[0]?.verdict.requirement).toBe("display-only");
  scan.finish(result()); await scan.task;
});

it("已改判后才收到首事件仍保留人工证据但更新元数据，自动基线不被行批量修改", async () => {
  const scan = await start();
  scan.row({ run_id: 8, total: 1, index: 0, profile: profile("a") });
  vi.advanceTimersByTime(SCAN_ROW_BATCH_MS);
  const baseline = [profile("基线")];
  useApp.setState({ baselineProfiles: baseline });
  await useApp.getState().setOverride("a", "display-only", "人工");
  const manual = useApp.getState().live[0]!.verdict;
  scan.row({ run_id: 8, total: 1, index: 0, profile: profile("a", { display_name: "最新名称" }) });
  vi.advanceTimersByTime(SCAN_ROW_BATCH_MS);
  expect(useApp.getState().live[0]?.verdict).toBe(manual);
  expect(useApp.getState().live[0]?.display_name).toBe("最新名称");
  expect(useApp.getState().baselineProfiles).toBe(baseline);
  scan.finish(result()); await scan.task;
});

it("事件自身携带人工判定时仍完整发布，flush后改判即时生效", async () => {
  const scan = await start();
  const incoming = profile("a", { overridden: true });
  scan.row({ run_id: 8, total: 1, index: 0, profile: incoming });
  vi.advanceTimersByTime(SCAN_ROW_BATCH_MS);
  expect(useApp.getState().live[0]).toBe(incoming);
  await useApp.getState().setOverride("a", "display-only", "人工");
  expect(useApp.getState().live[0]?.verdict.requirement).toBe("display-only");
  scan.finish(result()); await scan.task;
});

it("旧轮失败后的回调不污染下一轮，旧定时器已释放", async () => {
  const old = await start();
  old.row({ run_id: 8, total: 1500, index: 1, profile: profile("旧") });
  old.fail(new Error("失败")); await old.task;
  const next = await start();
  old.row({ run_id: 8, total: 1500, index: 0, profile: profile("迟到") });
  vi.advanceTimersByTime(SCAN_ROW_BATCH_MS);
  expect(useApp.getState().live).toEqual([]);
  next.finish(result()); await next.task;
});

it("局部重扫行事件不复制完整列表，但立即解锁取消发送，最后按id完整合并", async () => {
  const initial = [profile("a"), profile("保留")];
  useApp.setState({ live: initial, result: result(initial) });
  const scan = await start("recheckPending");
  await useApp.getState().cancel();
  expect(api.cancelScan).not.toHaveBeenCalled();
  for (let index = 0; index < 300; index++) scan.row({ run_id: 8, total: 1500, index, profile: profile("a") });
  expect(api.cancelScan).toHaveBeenCalledTimes(1);
  vi.advanceTimersByTime(500);
  expect(useApp.getState().live).toBe(initial);
  const fresh = profile("a", { display_name: "新结论" });
  scan.finish(result([fresh], { cancelled: true, partial: true })); await scan.task;
  expect(useApp.getState().live).toEqual([fresh, initial[1]]);
  expect(scan.unlistenRow).toHaveBeenCalledTimes(1);
  expect(vi.getTimerCount()).toBe(0);
});

it("第二个监听失败时回收第一个且不启动扫描", async () => {
  const unlisten = vi.fn();
  vi.mocked(api.onScanProgress).mockResolvedValueOnce(unlisten);
  vi.mocked(api.onScanRow).mockRejectedValueOnce(new Error("监听失败"));
  await useApp.getState().runScan();
  expect(api.startScan).not.toHaveBeenCalled();
  expect(unlisten).toHaveBeenCalledTimes(1);
  expect(useApp.getState().scanTask.status).toBe("failed");
  expect(vi.getTimerCount()).toBe(0);
});
