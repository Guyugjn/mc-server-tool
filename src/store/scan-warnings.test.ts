import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useApp } from "./app";
import * as api from "../lib/bridge";
import type { Config, ModProfile, ScanResult } from "../lib/types";

vi.mock("../lib/bridge", () => ({
  onScanProgress: vi.fn(async () => vi.fn()), onScanRow: vi.fn(async () => vi.fn()),
  onClassifyLog: vi.fn(async () => vi.fn()), readClassifyLog: vi.fn(async () => ({ entries: [], dropped: 0, total: 0 })),
  startScan: vi.fn(), formatUserError: String,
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
    result: result(1, ["旧轮警告"]), live: [profile],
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

  it("旧扫描晚返回不会用旧结果或警告污染新代", async () => {
    let finish!: (value: ScanResult) => void;
    vi.mocked(api.startScan).mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
    const oldScan = useApp.getState().runScan();
    await vi.waitFor(() => expect(finish).toBeDefined());
    vi.mocked(api.startScan).mockResolvedValueOnce(result(3));
    await useApp.getState().runScan();
    finish(result(2, ["过期保存失败"]));
    await oldScan;
    expect(useApp.getState().result?.run_id).toBe(3);
    expect(useApp.getState().notify.warning).not.toHaveBeenCalledWith("过期保存失败");
  });
});
