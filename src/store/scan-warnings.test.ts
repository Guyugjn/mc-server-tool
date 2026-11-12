import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useApp } from "./app";
import * as api from "../lib/bridge";
import type { Config, ModProfile, ProgressPayload, ScanResult } from "../lib/types";

vi.mock("../lib/bridge", () => ({
  onScanProgress: vi.fn(async () => vi.fn()), onScanRow: vi.fn(async () => vi.fn()),
  onClassifyLog: vi.fn(async () => vi.fn()), readClassifyLog: vi.fn(async () => ({ entries: [], dropped: 0, total: 0 })),
  startScan: vi.fn(), cancelScan: vi.fn(async () => true), formatUserError: String,
  describeStage: vi.fn(() => "扫描中"), stagePercent: vi.fn(() => 0),
}));

const profile = { id: "a", mod_id: "a", readable: true, verdict: { requirement: "unresolved", supporting: [], dissenting: [], inconclusive: [] } } as unknown as ModProfile;
const result = (run_id: number, warnings?: string[]): ScanResult => ({
  run_id, warnings, directory: "D:/mods", profiles: [profile], cancelled: false, finished_at: "2026-11-09T00:00:00Z",
  summary: { total: 1, both_sides: 0, display_only: 0, unresolved: 1, contested: 0, damaged: 0, elapsed_ms: 1 },
});
const notify = useApp.getState().notify;
beforeEach(() => {
  vi.clearAllMocks();
  useApp.setState({
    selectedDir: "D:/mods", config: { recheck: { enabled: true } } as Config,
    result: result(1, ["旧轮警告"]), live: [profile], scanning: false, taskWarnings: [], taskWarningSeen: [], taskWarningDetails: {},
    notify: { success: vi.fn(), warning: vi.fn(), error: vi.fn() },
  });
});
afterEach(() => { useApp.setState({ notify }); });

describe("扫描保存警告传播", () => {
  it("完整扫描成功仍可通知警告，并保留可供界面持续显示的结果字段", async () => {
    vi.mocked(api.startScan).mockResolvedValueOnce(result(2, ["配置保存失败", "结果保存失败"]));
    await useApp.getState().runScan();
    expect(useApp.getState().scanTask.status).toBe("success");
    expect(useApp.getState().result?.warnings).toEqual(["配置保存失败", "结果保存失败"]);
    expect(useApp.getState().notify.warning).toHaveBeenCalledWith("配置保存失败");
    expect(useApp.getState().notify.warning).toHaveBeenCalledWith("结果保存失败");
    vi.mocked(api.startScan).mockResolvedValueOnce(result(3));
    await useApp.getState().runScan();
    expect(useApp.getState().result?.warnings).toBeUndefined();
  });

  it("局部重扫合并本代警告，无警告的新代不会残留旧警告", async () => {
    vi.mocked(api.startScan).mockResolvedValueOnce(result(2, ["局部结果保存失败"]));
    await useApp.getState().recheckPending();
    expect(useApp.getState().result?.profiles).toHaveLength(1);
    expect(useApp.getState().result?.warnings).toEqual(["局部结果保存失败"]);
    expect(useApp.getState().notify.warning).toHaveBeenCalledWith("局部结果保存失败");
    vi.mocked(api.startScan).mockResolvedValueOnce(result(3));
    await useApp.getState().recheckPending();
    expect(useApp.getState().result?.warnings).toEqual([]);
    expect(useApp.getState().notify.warning).not.toHaveBeenCalledWith("旧轮警告");
  });

  it("取消局部重扫保留之前未保存警告，任务保持取消且不假报成功", async () => {
    vi.mocked(api.startScan).mockResolvedValueOnce({ ...result(2), cancelled: true, partial: true });
    await useApp.getState().recheckPending();
    expect(useApp.getState().result?.warnings).toEqual(["旧轮警告"]);
    expect(useApp.getState().scanTask.status).toBe("cancelled");
    expect(useApp.getState().notify.success).not.toHaveBeenCalled();
  });

  it("局部请求回退为实际全量时，磁盘旧B与内存A均不参与旧结果合并", async () => {
    const replacement = { ...profile, id: "b", mod_id: "b" };
    const fresh = { ...result(9), partial: false, profiles: [replacement], summary: { ...result(9).summary, elapsed_ms: 99 } };
    vi.mocked(api.startScan).mockResolvedValueOnce(fresh);
    await useApp.getState().recheckPending();
    expect(useApp.getState().result?.run_id).toBe(9);
    expect(useApp.getState().result?.profiles).toEqual([replacement]);
    expect(useApp.getState().live).toEqual([replacement]);
    expect(useApp.getState().baselineProfiles).toEqual([replacement]);
    expect(useApp.getState().result?.summary).toEqual(fresh.summary);
  });

  it.each(["runScan", "recheckPending"] as const)("%s 监听未就绪时取消不启动后端", async (method) => {
    let ready!: (unlisten: () => void) => void;
    vi.mocked(api.onScanProgress).mockImplementationOnce(() => new Promise((resolve) => { ready = resolve; }));
    const task = useApp.getState()[method]();
    await vi.waitFor(() => expect(ready).toBeDefined());
    await useApp.getState().cancel();
    expect(useApp.getState().scanTask.status).toBe("cancelling");
    expect(api.cancelScan).not.toHaveBeenCalled();
    ready(() => {});
    await task;
    expect(api.startScan).not.toHaveBeenCalled();
    expect(useApp.getState().scanTask.status).toBe("cancelled");
    expect(useApp.getState().taskWarnings.at(-1)?.outcome).toBe("cancelled");
  });

  it.each(["runScan", "recheckPending"] as const)("%s 已发送后等待启动事件才取消", async (method) => {
    let row!: (payload: never) => void;
    let finish!: (value: ScanResult) => void;
    vi.mocked(api.onScanRow).mockImplementationOnce(async (callback) => { row = callback as (payload: never) => void; return () => {}; });
    vi.mocked(api.startScan).mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
    const task = useApp.getState()[method]();
    await vi.waitFor(() => expect(finish).toBeDefined());
    await useApp.getState().cancel();
    expect(api.cancelScan).not.toHaveBeenCalled();
    row({ run_id: 3, index: 0, profile } as never);
    await vi.waitFor(() => expect(api.cancelScan).toHaveBeenCalledTimes(1));
    finish({ ...result(3), cancelled: true, partial: true });
    await task;
    expect(useApp.getState().scanTask.status).toBe("cancelled");
  });

  it.each(["runScan", "recheckPending"] as const)("%s 准备进度即可发送排队取消，无需等待哈希或行结果", async (method) => {
    let progress!: (payload: ProgressPayload) => void;
    let finish!: (value: ScanResult) => void;
    vi.mocked(api.onScanProgress).mockImplementationOnce(async (callback) => { progress = callback; return () => {}; });
    vi.mocked(api.startScan).mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
    const task = useApp.getState()[method]();
    await vi.waitFor(() => expect(finish).toBeDefined());
    await useApp.getState().cancel();
    expect(api.cancelScan).not.toHaveBeenCalled();
    const preparing: ProgressPayload = { run_id: 23, stage: { kind: "enumerating", found: 0 } };
    progress(preparing);
    await vi.waitFor(() => expect(api.cancelScan).toHaveBeenCalledTimes(1));
    expect(useApp.getState().stage).toEqual(preparing.stage);
    expect(useApp.getState().scanTask.status).toBe("cancelling");
    expect(useApp.getState().scanning).toBe(true);
    progress(preparing);
    await useApp.getState().cancel();
    expect(api.cancelScan).toHaveBeenCalledTimes(1);
    finish({ ...result(23), profiles: [], cancelled: true, partial: method === "recheckPending" });
    await task;
    expect(useApp.getState().scanTask.status).toBe("cancelled");
    expect(useApp.getState().notify.success).not.toHaveBeenCalled();
  });

  it("准备事件可以由真实阶段文案与进度映射消费，且不会显示完成", async () => {
    const bridge = await vi.importActual<typeof import("../lib/bridge")>("../lib/bridge");
    const stage: ProgressPayload["stage"] = { kind: "enumerating", found: 0 };
    expect(bridge.describeStage(stage)).toContain("0");
    expect(bridge.describeStage(stage)).not.toContain("完成");
    expect(bridge.stagePercent(stage)).toBe(3);
  });

  it("取消扫描 IPC 失败必须确认且扫描仍运行", async () => {
    let row!: (payload: never) => void;
    let finish!: (value: ScanResult) => void;
    vi.mocked(api.onScanRow).mockImplementationOnce(async (callback) => { row = callback as (payload: never) => void; return () => {}; });
    vi.mocked(api.cancelScan).mockRejectedValueOnce(new Error("停止命令失败"));
    vi.mocked(api.startScan).mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
    const task = useApp.getState().runScan();
    await vi.waitFor(() => expect(finish).toBeDefined());
    row({ run_id: 4, index: 0, profile } as never);
    await useApp.getState().cancel();
    expect(useApp.getState().scanning).toBe(true);
    expect(useApp.getState().scanTask.status).toBe("running");
    expect(useApp.getState().taskWarnings.at(-1)).toMatchObject({ outcome: "cancelFailed", detail: expect.stringContaining("停止命令失败") });
    finish(result(4));
    await task;
  });

  it("扫描中拒绝重复启动与换目录，原扫描的最终警告不丢失", async () => {
    let finish!: (value: ScanResult) => void;
    vi.mocked(api.startScan).mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
    const oldScan = useApp.getState().runScan();
    await vi.waitFor(() => expect(finish).toBeDefined());
    useApp.getState().setSelectedDir("E:/新目录");
    await useApp.getState().runScan();
    expect(useApp.getState().selectedDir).toBe("D:/mods");
    expect(useApp.getState().scanning).toBe(true);
    expect(api.startScan).toHaveBeenCalledTimes(1);
    finish({ ...result(2, ["本轮保存失败"]), cancelled: true });
    await oldScan;
    expect(useApp.getState().result?.run_id).toBe(2);
    expect(useApp.getState().notify.warning).toHaveBeenCalledWith("本轮保存失败");
    expect(useApp.getState().taskWarnings.at(-1)?.outcome).toBe("cancelled");
  });
});
