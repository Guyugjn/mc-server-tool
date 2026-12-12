import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useApp } from "./app";
import * as api from "../lib/bridge";
import { t } from "../i18n";
import type { Config, ModProfile, ScanResult, SideRequirement } from "../lib/types";

vi.mock("../lib/bridge", () => ({
  IN_TAURI: false,
  onScanProgress: vi.fn(async () => vi.fn()), onScanRows: vi.fn(async () => vi.fn()),
  onClassifyLog: vi.fn(async () => vi.fn()), readClassifyLog: vi.fn(async () => ({ entries: [], dropped: 0, total: 0 })),
  startScan: vi.fn(), clearOverride: vi.fn(), clearAllOverrides: vi.fn(),
  getAppInfo: vi.fn(async () => ({})), loadConfig: vi.fn(), loadLastResult: vi.fn(), formatUserError: String,
}));

function profile(id: string, requirement: SideRequirement, overridden = false): ModProfile {
  return {
    id, mod_id: id, file_name: `${id}.jar`, file_path: `D:/实例/mods/${id}.jar`, file_size: 1024,
    loader: "fabric", metadata_origin: "fabric.mod.json", descriptor_read: true, warnings: [],
    display_name: id, description: "", version: "1.0.0", declared_environment: null,
    entrypoints: [], dependency_sides: [], nested_jars: 0, readable: true, read_error: null, overridden,
    verdict: {
      requirement,
      supporting: requirement === "unresolved" ? [] : [{
        provider: overridden ? "manual" : "metadata", provider_label: overridden ? "手动判定" : "元数据",
        supports: requirement, confidence: "certain", rationale: overridden ? "人工指定" : "自动判断", elapsed_ms: 0,
      }],
      dissenting: [], inconclusive: [],
    },
  };
}
function result(profiles: ModProfile[], extra: Partial<ScanResult> = {}): ScanResult {
  return {
    run_id: 2, directory: "D:/实例/mods", finished_at: "2026-11-09T00:00:00Z", cancelled: false,
    profiles, summary: { total: profiles.length, both_sides: 0, display_only: 0, unresolved: 0, damaged: 0, contested: 0, elapsed_ms: 1 },
    ...extra,
  };
}
const config = {
  recheck: { enabled: true }, overrides: [{ mod_id: "a", requirement: "display-only", note: "", created_at: "", last_used_at: null }],
  paths: { last_mods_dir: "D:/实例/mods" },
  ui: { theme: "dark", density: "compact", skin: "graphite", material: "frosted", glass: false, first_run_done: true, background: { enabled: false } },
} as unknown as Config;
const originalNotify = useApp.getState().notify;
const rescanWarning = "可信的自动判定基线不可用，请重新扫描。";
beforeEach(() => {
  vi.clearAllMocks();
  const manual = profile("a", "display-only", true);
  const pending = profile("b", "unresolved");
  useApp.setState({
    selectedDir: "D:/实例/mods", config: structuredClone(config), live: [manual, pending],
    result: result([manual, pending]), baselineProfiles: [profile("a", "both-sides"), pending],
    scanning: false, notify: { success: vi.fn(), warning: vi.fn(), error: vi.fn() },
  });
});
afterEach(() => useApp.setState({ notify: originalNotify }));

function expectNoManualVerdict(p: ModProfile | undefined) {
  expect(p?.overridden).toBe(false);
  expect([...(p?.verdict.supporting ?? []), ...(p?.verdict.dissenting ?? []), ...(p?.verdict.inconclusive ?? [])].some((entry) => entry.provider === "manual")).toBe(false);
}

describe("REG-02：接收后端重算结论与基线提示", () => {
  it("待确认重扫退为全量后，撤销采用后端可信自动判定", async () => {
    const kept = profile("b", "both-sides");
    const fresh = result([profile("a", "display-only", true), kept], { run_id: 3, partial: false });
    vi.mocked(api.startScan).mockResolvedValueOnce(fresh);
    await useApp.getState().recheckPending();
    const automatic = profile("a", "both-sides");
    const cleared = result([automatic, kept], { run_id: fresh.run_id });
    vi.mocked(api.clearOverride).mockResolvedValueOnce(cleared);
    await useApp.getState().clearOverride("a");
    expect(useApp.getState().live).toBe(cleared.profiles);
    expect(useApp.getState().live[0]?.verdict.supporting[0]?.provider).toBe("metadata");
    expectNoManualVerdict(useApp.getState().live[0]);
    expect(useApp.getState().notify.warning).not.toHaveBeenCalled();
  });

  it.each([
    { version: "2.0.0" }, { file_size: 2048 }, { loader: "forge" as const }, { file_path: "D:/实例/mods/替换.jar" },
  ])("全量回退的档案已变化时显示后端待确认及重扫提示：%o", async (change) => {
    const changed = { ...profile("a", "display-only", true), ...change };
    const fresh = result([changed], { run_id: 3, partial: false });
    vi.mocked(api.startScan).mockResolvedValueOnce(fresh);
    await useApp.getState().recheckPending();
    const unknown = { ...profile("a", "unresolved"), ...change };
    const cleared = result([unknown], { run_id: fresh.run_id, warnings: [rescanWarning] });
    vi.mocked(api.clearOverride).mockResolvedValueOnce(cleared);
    await useApp.getState().clearOverride("a");
    expect(useApp.getState().live).toBe(cleared.profiles);
    expect(useApp.getState().live[0]).toBe(unknown);
    expectNoManualVerdict(useApp.getState().live[0]);
    expect(useApp.getState().notify.warning).toHaveBeenCalledWith(rescanWarning);
  });

  it("局部重扫直接采用完整快照，未重扫档案的失效救援也被替换", async () => {
    const manual = profile("a", "display-only", true);
    const refreshed = profile("b", "display-only");
    const rescued = profile("c", "both-sides");
    const stillPending = profile("b", "unresolved");
    const old = result([manual, stillPending, rescued]);
    useApp.setState({ result: old, live: old.profiles });
    const removedRescue = profile("c", "display-only");
    const fresh = result([manual, refreshed, removedRescue], { run_id: 3, partial: true });
    vi.mocked(api.startScan).mockResolvedValueOnce(fresh);
    await useApp.getState().recheckPending();
    expect(api.startScan).toHaveBeenCalledWith({ directory: "D:/实例/mods", only_unresolved: true, recheck: false });
    expect(useApp.getState().result).toBe(fresh);
    expect(useApp.getState().live).toBe(fresh.profiles);
    expect(useApp.getState().live.map((p) => p.verdict.requirement)).toEqual(["display-only", "display-only", "display-only"]);
  });

  it("全量扫描没有可信自动结论时，撤销接收后端的待确认档案并明确警告", async () => {
    const fresh = result([profile("a", "display-only", true)], { run_id: 3, partial: false });
    vi.mocked(api.startScan).mockResolvedValueOnce(fresh);
    await useApp.getState().runScan();
    expect(useApp.getState().baselineProfiles).toEqual([]);
    const automatic = profile("a", "unresolved");
    vi.mocked(api.clearOverride).mockResolvedValueOnce(result([automatic], {
      run_id: fresh.run_id, warnings: [rescanWarning], summary: { ...fresh.summary, unresolved: 1 },
    }));
    await useApp.getState().clearOverride("a");
    expect(useApp.getState().live[0]).toBe(automatic);
    expectNoManualVerdict(useApp.getState().live[0]);
    expect(useApp.getState().result?.summary.unresolved).toBe(1);
    expect(useApp.getState().notify.warning).toHaveBeenCalledWith(rescanWarning);
    expect(useApp.getState().config?.overrides).toEqual([]);
  });

  it("读取历史人工结论后批量撤销，权威响应保留可信自动项并将缺基线项转待确认", async () => {
    useApp.setState({ config: null, selectedDir: "", result: null, live: [], baselineProfiles: [] });
    vi.mocked(api.loadConfig).mockResolvedValueOnce({ config: structuredClone(config), sources: [] });
    const kept = profile("b", "both-sides");
    vi.mocked(api.loadLastResult).mockResolvedValueOnce(result([profile("a", "display-only", true), kept]));
    await useApp.getState().init();
    expect(useApp.getState().baselineProfiles.map((p) => p.id)).toEqual(["b"]);
    const cleared = result([profile("a", "unresolved"), kept], { warnings: [rescanWarning] });
    vi.mocked(api.clearAllOverrides).mockResolvedValueOnce(cleared);
    await useApp.getState().clearAllOverrides();
    expect(useApp.getState().live).toBe(cleared.profiles);
    expectNoManualVerdict(useApp.getState().live[0]);
    expect(useApp.getState().notify.warning).toHaveBeenCalledWith(rescanWarning);
  });

  it("正常自动档案不会因为清理过期改判而被前端重分类或追加警告", async () => {
    const automatic = profile("a", "both-sides");
    const saved = result([automatic]);
    useApp.setState({ live: [automatic], result: saved, baselineProfiles: [] });
    vi.mocked(api.clearAllOverrides).mockResolvedValueOnce(saved);
    await useApp.getState().clearAllOverrides();
    expect(useApp.getState().live[0]).toBe(automatic);
    expect(useApp.getState().notify.warning).not.toHaveBeenCalled();
    expect(useApp.getState().notify.success).toHaveBeenCalledWith(t("notice.overrideCleared"));
  });
});
