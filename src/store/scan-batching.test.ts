import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { clearConfigSaveError, pendingSaveState, useApp } from "./app";
import * as api from "../lib/bridge";
import type { Config, ModProfile, ScanResult } from "../lib/types";
import { SCAN_ROW_BATCH_LIMIT, SCAN_ROW_BATCH_MS } from "../lib/scan-row-batch";
import { SCAN_PROGRESS_BATCH_MS } from "../lib/scan-progress-batch";

vi.mock("../lib/bridge", () => ({
  IN_TAURI: false,
  onScanProgress: vi.fn(async () => vi.fn()), onScanRows: vi.fn(async () => vi.fn()),
  onClassifyLog: vi.fn(async () => vi.fn()), readClassifyLog: vi.fn(async () => ({ entries: [], dropped: 0, total: 0 })),
  startScan: vi.fn(), cancelScan: vi.fn(async () => true), formatUserError: String,
  describeStage: vi.fn(() => "扫描中"), clearLastResult: vi.fn(),
  setOverride: vi.fn(), saveConfig: vi.fn(),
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
    scanning: false, scanEventRunId: 0, result: result(), live: [profile("a")], baselineProfiles: [], taskWarnings: [], taskWarningSeen: [], taskWarningDetails: {},
    notify: { success: vi.fn(), warning: vi.fn(), error: vi.fn() } });
});
afterEach(() => { vi.useRealTimers(); useApp.setState({ scanning: false, notify }); });

async function start(method: "runScan" | "recheckPending" = "runScan") {
  let row!: Parameters<typeof api.onScanRows>[0];
  let progress!: Parameters<typeof api.onScanProgress>[0];
  let finish!: (value: ScanResult) => void;
  let fail!: (reason: Error) => void;
  const unlistenRow = vi.fn();
  const unlistenProgress = vi.fn();
  vi.mocked(api.onScanRows).mockImplementationOnce(async (handler) => { row = handler; return unlistenRow; });
  vi.mocked(api.onScanProgress).mockImplementationOnce(async (handler) => { progress = handler; return unlistenProgress; });
  vi.mocked(api.startScan).mockImplementationOnce(() => new Promise((resolve, reject) => { finish = resolve; fail = reject; }));
  const task = useApp.getState()[method]();
  for (let i = 0; i < 8; i++) await Promise.resolve();
  expect(finish).toBeDefined();
  return { task, row, progress, finish, fail, unlistenRow, unlistenProgress };
}

it.each(["runScan", "recheckPending"] as const)("%s 会等扫描模式真正保存后再发起查询", async (method) => {
  useApp.setState({ config: { ...useApp.getState().config!, ui: { theme: "light" } } as Config });
  let release!: () => void;
  const disk = new Promise<void>((resolve) => { release = resolve; });
  vi.mocked(api.saveConfig).mockReturnValueOnce(disk);
  vi.mocked(api.startScan).mockResolvedValueOnce(result());
  const saving = useApp.getState().patchConfig((c) => { c.scan_mode = "full"; });
  const scanning = useApp.getState()[method]();
  try {
    await vi.advanceTimersByTimeAsync(0);
    expect(api.saveConfig).toHaveBeenCalledWith(expect.objectContaining({ scan_mode: "full" }));
    expect(api.startScan).not.toHaveBeenCalled();
  } finally {
    release();
    await useApp.getState().flushConfig();
    await Promise.all([saving, scanning]);
  }
  expect(api.startScan).toHaveBeenCalledOnce();
});

it.each(["runScan", "recheckPending"] as const)("%s 在保存失败已经落定后也拒绝启动，保存重试成功后才恢复", async (method) => {
  useApp.setState({ config: { ...useApp.getState().config!, ui: { theme: "light" } } as Config });
  vi.mocked(api.saveConfig).mockRejectedValueOnce(new Error("测试磁盘不可写"));
  const saving = useApp.getState().patchConfig((c) => { c.scan_mode = "full"; });
  try {
    await useApp.getState().flushConfig();
    await saving;
    expect(pendingSaveState()).toMatchObject({ hasPending: false, error: expect.stringContaining("测试磁盘不可写") });
    await useApp.getState()[method]();
    expect(api.startScan).not.toHaveBeenCalled();
    expect(useApp.getState().scanError).toContain("测试磁盘不可写");
    await useApp.getState().retryConfigSave();
    expect(pendingSaveState().error).toBeNull();
    useApp.setState({ result: result(), live: [profile("a")] });
    vi.mocked(api.startScan).mockResolvedValueOnce(result());
    await useApp.getState()[method]();
    expect(api.startScan).toHaveBeenCalledOnce();
  } finally {
    clearConfigSaveError();
  }
});

it("清空回执未到时阻止重复清空、完整扫描和局部复筛，结束后可开启新扫描", async () => {
  let resolve!: () => void;
  vi.mocked(api.clearLastResult).mockImplementationOnce(() => new Promise((ok) => { resolve = ok; }));
  const previous = useApp.getState().result;
  const clearing = useApp.getState().clearResult();
  try {
    expect(useApp.getState().clearingResult).toBe(true);
    await Promise.all([useApp.getState().clearResult(), useApp.getState().runScan(), useApp.getState().recheckPending()]);
    expect(api.clearLastResult).toHaveBeenCalledOnce();
    expect(api.startScan).not.toHaveBeenCalled();
    expect(useApp.getState().result).toBe(previous);
  } finally {
    resolve();
    await clearing;
  }
  expect(useApp.getState().clearingResult).toBe(false);
  expect(useApp.getState().result).toBeNull();
  const scan = await start();
  expect(useApp.getState().scanning).toBe(true);
  const fresh = result([profile("新批次")]);
  scan.finish(fresh);
  await scan.task;
  expect(useApp.getState().result).toBe(fresh);
});

it("清空失败保留历史结果、解除互斥并通知错误", async () => {
  vi.mocked(api.clearLastResult).mockRejectedValueOnce(new Error("清空测试失败"));
  const previous = useApp.getState().result;
  const clearing = useApp.getState().clearResult();
  expect(useApp.getState().clearingResult).toBe(true);
  await clearing;
  expect(useApp.getState().clearingResult).toBe(false);
  expect(useApp.getState().result).toBe(previous);
  expect(useApp.getState().notify.error).toHaveBeenCalledWith(expect.stringContaining("清空测试失败"));
});

it("全扫乱序、同下标替换、先行后进度，最多50ms发布且不修改旧数组", async () => {
  const scan = await start();
  const old = useApp.getState().live;
  scan.row([{ run_id: 8, total: 1500, index: 3, profile: profile("旧") }, { run_id: 8, total: 1500, index: 0, profile: profile("a") }, { run_id: 8, total: 1500, index: 3, profile: profile("新") }]);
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
  for (let index = 0; index < SCAN_ROW_BATCH_LIMIT; index++) scan.row([{ run_id: 8, total: 1500, index, profile: profile(String(index)) }]);
  expect(publications).toBe(1);
  scan.row([{ run_id: 8, total: 1500, index: 128, profile: profile("尾部") }]);
  vi.advanceTimersByTime(SCAN_ROW_BATCH_MS);
  expect(publications).toBe(2);
  expect(useApp.getState().live[128]?.id).toBe("尾部");
  unsub(); scan.finish(result()); await scan.task;
});

it.each([false, true])("最终快照优先且关闭迟到事件（取消=%s）", async (cancelled) => {
  const scan = await start();
  scan.row([{ run_id: 8, total: 1500, index: 7, profile: profile("过时") }]);
  const final = result([profile("最终")], { cancelled });
  scan.finish(final); await scan.task;
  scan.row([{ run_id: 8, total: 1500, index: 2, profile: profile("迟到") }]);
  vi.runAllTimers();
  expect(useApp.getState().live).toBe(final.profiles);
  expect(useApp.getState().scanTask.status).toBe(cancelled ? "cancelled" : "success");
  expect(scan.unlistenRow).toHaveBeenCalledTimes(1);
  expect(scan.unlistenProgress).toHaveBeenCalledTimes(1);
  expect(vi.getTimerCount()).toBe(0);
});

it("失败 flush 尚未发布尾部，随后事件与定时器不能复活", async () => {
  const scan = await start();
  scan.row([{ run_id: 8, total: 1500, index: 2, profile: profile("尾部") }]);
  scan.fail(new Error("扫描失败")); await scan.task;
  expect(useApp.getState().live[2]?.id).toBe("尾部");
  expect(useApp.getState().scanTask.status).toBe("failed");
  scan.row([{ run_id: 8, total: 1500, index: 3, profile: profile("迟到") }]);
  vi.runAllTimers();
  expect(useApp.getState().live[3]).toBeUndefined();
  expect(vi.getTimerCount()).toBe(0);
});

it("扫描期间后端拒绝新改判，重复行仍使用实际事件且不写入人工记录", async () => {
  const scan = await start();
  const old = profile("a", { display_name: "首个名称" });
  scan.row([{ run_id: 8, total: 1, index: 0, profile: old }]);
  vi.advanceTimersByTime(SCAN_ROW_BATCH_MS);
  expect(useApp.getState().live[0]).toBe(old);
  vi.mocked(api.setOverride).mockRejectedValueOnce(new Error("正在分类或生成，请等待结束后再修改分类。"));
  await expect(useApp.getState().setOverride("a", "display-only", "人工")).rejects.toThrow("请等待结束后再修改分类");
  const fresh = profile("a", { display_name: "更新名称" });
  scan.row([{ run_id: 8, total: 1, index: 0, profile: fresh }]);
  vi.advanceTimersByTime(SCAN_ROW_BATCH_MS);
  expect(useApp.getState().live[0]).toBe(fresh);
  expect(useApp.getState().config?.overrides).toEqual([]);
  expect(useApp.getState().notify.success).not.toHaveBeenCalled();
  scan.finish(result([fresh])); await scan.task;
});

it("扫描事件自带人工依据时完整发布，不能当成自动基线", async () => {
  const scan = await start();
  const incoming = profile("a", { overridden: true, verdict: {
    requirement: "display-only", supporting: [{ provider: "manual", provider_label: "人工改判", supports: "display-only",
      confidence: "certain", rationale: "后端已有作用域记录", elapsed_ms: 0 }], dissenting: [], inconclusive: [],
  } });
  scan.row([{ run_id: 8, total: 1, index: 0, profile: incoming }]);
  vi.advanceTimersByTime(SCAN_ROW_BATCH_MS);
  expect(useApp.getState().live[0]).toBe(incoming);
  expect(useApp.getState().baselineProfiles).toEqual([]);
  scan.finish(result([incoming])); await scan.task;
  expect(useApp.getState().live[0]).toBe(incoming);
  expect(useApp.getState().baselineProfiles).toEqual([]);
});

it("旧轮失败后的回调不污染下一轮，旧定时器已释放", async () => {
  const old = await start();
  old.row([{ run_id: 8, total: 1500, index: 1, profile: profile("旧") }]);
  old.fail(new Error("失败")); await old.task;
  const next = await start();
  old.row([{ run_id: 8, total: 1500, index: 0, profile: profile("迟到") }]);
  vi.advanceTimersByTime(SCAN_ROW_BATCH_MS);
  expect(useApp.getState().live).toEqual([]);
  next.finish(result()); await next.task;
});

it("只有非取消的命令回执可以报满格，核心汇总和后置核验不视作成功", async () => {
  const scan = await start();
  scan.progress({ run_id: 8, stage: { kind: "reading-metadata", done: 2, total: 2, current: "样本.jar" } });
  scan.progress({ run_id: 8, stage: { kind: "online-progress", done: 1, total: 1 } });
  scan.progress({ run_id: 8, stage: { kind: "finished", total: 2 } });
  scan.progress({ run_id: 8, stage: { kind: "finalizing", total: 2 } });
  expect(useApp.getState().scanRead).toBe(2);
  expect(useApp.getState().scanTask).toMatchObject({ status: "running", percent: 66 });
  scan.finish(result([profile("a"), profile("b")], { cancelled: true }));
  await scan.task;
  expect(useApp.getState().scanTask).toMatchObject({ status: "cancelled", percent: null });
  expect(useApp.getState().progressPercent).toBeNull();
});

it.each([false, true])("副本阶段解除停止等待，拒绝迟到错误（成功先到=%s）", async (finishFirst) => {
  const scan = await start();
  scan.progress({ run_id: 8, stage: { kind: "finalizing", total: 2 } });
  let rejectCancel!: (error: Error) => void;
  vi.mocked(api.cancelScan).mockImplementationOnce(() => new Promise((_resolve, reject) => { rejectCancel = reject; }));
  const stopping = useApp.getState().cancel();
  expect(useApp.getState().scanTask.status).toBe("cancelling");
  scan.progress({ run_id: 8, stage: { kind: "copying-output" } });
  expect(useApp.getState().stage).toEqual({ kind: "copying-output" });
  expect(useApp.getState().scanTask).toMatchObject({ status: "running", stage: "扫描中" });
  expect(api.describeStage).toHaveBeenLastCalledWith({ kind: "copying-output" });
  await useApp.getState().cancel();
  expect(api.cancelScan).toHaveBeenCalledOnce();
  if (finishFirst) {
    scan.finish(result([profile("a")])); await scan.task;
  }
  rejectCancel(new Error("停止回执迟到"));
  await stopping;
  expect(useApp.getState().notify.warning).not.toHaveBeenCalled();
  if (!finishFirst) {
    scan.finish(result([profile("a")])); await scan.task;
  }
  expect(useApp.getState().taskWarnings.filter(({ key }) => key.startsWith("scan-late-"))).toHaveLength(1);
  expect(useApp.getState().scanTask).toMatchObject({ status: "success", percent: 100 });
});

it("新轮订阅拒绝上一轮事件与其它轮次，取消请求不被迟到阶段覆盖", async () => {
  const old = await start();
  old.progress({ run_id: 8, stage: { kind: "preparing" } });
  old.fail(new Error("失败")); await old.task;
  const next = await start();
  await useApp.getState().cancel();
  next.progress({ run_id: 8, stage: { kind: "reading-metadata", done: 1, total: 1, current: "旧.jar" } });
  expect(useApp.getState().scanRead).toBe(0);
  expect(api.cancelScan).not.toHaveBeenCalled();
  next.progress({ run_id: 9, stage: { kind: "preparing" } });
  next.progress({ run_id: 10, stage: { kind: "reading-metadata", done: 1, total: 1, current: "别轮.jar" } });
  expect(api.cancelScan).toHaveBeenCalledOnce();
  expect(useApp.getState().scanRead).toBe(0);
  expect(useApp.getState().scanTask.stage).toBe("正在停止，等待当前请求结束");
  next.finish(result([profile("新")], { run_id: 9, cancelled: true })); await next.task;
  expect(useApp.getState().scanTask).toMatchObject({ status: "cancelled", percent: null });
});

it("局部重扫只计本轮行，重复与改判事件不污染待确认数或进度", async () => {
  const initial = [profile("a"), profile("旧档案")];
  useApp.setState({ result: result(initial), live: initial });
  const scan = await start("recheckPending");
  scan.progress({ run_id: 8, stage: { kind: "reading-metadata", done: 1, total: 5, current: "样本.jar" } });
  vi.advanceTimersByTime(SCAN_PROGRESS_BATCH_MS);
  const percent = useApp.getState().scanTask.percent;
  expect(useApp.getState().scanPending).toBeNull();
  scan.row([{ run_id: 8, total: 5, index: 0, profile: profile("a") }]);
  scan.row([{ run_id: 8, total: 5, index: 0, profile: profile("a") }]);
  expect(useApp.getState().scanPending).toBe(1);
  scan.row([{ run_id: 8, total: 5, index: 0, profile: profile("a", { verdict: { requirement: "both-sides" } }) }]);
  expect(useApp.getState().scanPending).toBe(0);
  expect(useApp.getState().scanRead).toBe(1);
  expect(useApp.getState().scanTask.percent).toBe(percent);
  expect(useApp.getState().live).toBe(initial);
  scan.finish(result(initial, { partial: true, processed: 1 })); await scan.task;
});

it("局部重扫成功计本轮档案，不能把合并进来的旧档案算成已处理", async () => {
  const scan = await start("recheckPending");
  scan.finish(result([profile("a"), profile("旧档案")], { partial: true, processed: 1 }));
  await scan.task;
  expect(useApp.getState().scanTask).toMatchObject({ status: "success", percent: 100, done: 1, total: 1 });
  expect(useApp.getState().result?.profiles).toHaveLength(2);
});

it("局部重扫行事件不改完整列表，但立即解锁取消发送，取消后仍保留旧完整快照", async () => {
  const initial = [profile("a"), profile("保留")];
  const saved = result(initial, { run_id: 7, warnings: ["旧轮保存警告"] });
  useApp.setState({ live: initial, result: saved });
  const scan = await start("recheckPending");
  await useApp.getState().cancel();
  expect(api.cancelScan).not.toHaveBeenCalled();
  for (let index = 0; index < 300; index++) scan.row([{ run_id: 8, total: 1500, index, profile: profile("a") }]);
  expect(api.cancelScan).toHaveBeenCalledTimes(1);
  vi.advanceTimersByTime(500);
  expect(useApp.getState().live).toBe(initial);
  const fresh = profile("a", { display_name: "新结论" });
  scan.finish(result([fresh], { cancelled: true, partial: true })); await scan.task;
  expect(useApp.getState().live).toBe(initial);
  expect(useApp.getState().result).toBe(saved);
  expect(useApp.getState().scanTask.status).toBe("cancelled");
  expect(useApp.getState().notify.success).not.toHaveBeenCalled();
  expect(scan.unlistenRow).toHaveBeenCalledTimes(1);
  expect(vi.getTimerCount()).toBe(0);
});

it.each(["runScan", "recheckPending"] as const)("%s 订阅迟到且换轮时立即回收句柄", async (method) => {
  let ready!: (value: () => void) => void;
  const unlisten = vi.fn();
  vi.mocked(api.onScanProgress).mockImplementationOnce(() => new Promise((resolve) => { ready = resolve; }));
  const task = useApp.getState()[method]();
  useApp.setState({ scanning: false });
  useApp.getState().setSelectedDir("E:/另一实例/mods");
  ready(unlisten);
  await task;
  expect(unlisten).toHaveBeenCalledTimes(1);
  expect(api.onScanRows).not.toHaveBeenCalled();
  expect(api.startScan).not.toHaveBeenCalled();
});

it.each(["runScan", "recheckPending"] as const)("%s 第二个监听失败时回收第一个且不启动扫描", async (method) => {
  const unlisten = vi.fn();
  vi.mocked(api.onScanProgress).mockResolvedValueOnce(unlisten);
  vi.mocked(api.onScanRows).mockRejectedValueOnce(new Error("监听失败"));
  await useApp.getState()[method]();
  expect(api.startScan).not.toHaveBeenCalled();
  expect(unlisten).toHaveBeenCalledTimes(1);
  expect(useApp.getState().scanTask.status).toBe("failed");
  expect(vi.getTimerCount()).toBe(0);
});
