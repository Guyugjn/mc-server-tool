import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useApp } from "./app";
import * as api from "../lib/bridge";
import { t } from "../i18n";
import type { Config, ModProfile, ScanResult, SideRequirement } from "../lib/types";

vi.mock("../lib/bridge", () => ({
  IN_TAURI: false,
  onScanProgress: vi.fn(async () => vi.fn()), onScanRow: vi.fn(async () => vi.fn()),
  onClassifyLog: vi.fn(async () => vi.fn()), readClassifyLog: vi.fn(async () => ({ entries: [], dropped: 0, total: 0 })),
  startScan: vi.fn(), clearOverride: vi.fn(async () => {}), clearAllOverrides: vi.fn(async () => {}),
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

describe("REG-02：自动基线与撤销改判", () => {
  it("待确认重扫退为全量后保留同目录同档案的可用自动基线", async () => {
    vi.mocked(api.startScan).mockResolvedValueOnce(result([profile("a", "display-only", true), profile("b", "both-sides")], { partial: false }));
    await useApp.getState().recheckPending();
    await useApp.getState().clearOverride("a");
    expect(useApp.getState().live[0]?.verdict.requirement).toBe("both-sides");
    expect(useApp.getState().live[0]?.verdict.supporting[0]?.provider).toBe("metadata");
    expectNoManualVerdict(useApp.getState().live[0]);
    expect(useApp.getState().baselineProfiles.every((p) => !p.overridden)).toBe(true);
    expect(useApp.getState().notify.warning).not.toHaveBeenCalled();
  });

  it("全量回退替换目录后不复用旧目录同标识的自动基线或旧行", async () => {
    vi.mocked(api.startScan).mockResolvedValueOnce(result([profile("a", "display-only", true)], { partial: false, directory: "E:/另一实例/mods" }));
    await useApp.getState().recheckPending();
    expect(useApp.getState().live).toHaveLength(1);
    await useApp.getState().clearOverride("a");
    expect(useApp.getState().live[0]?.verdict.requirement).toBe("unresolved");
    expectNoManualVerdict(useApp.getState().live[0]);
    expect(useApp.getState().notify.warning).toHaveBeenCalledWith(t("notice.overrideAutoUnavailable", { count: 1 }));
  });

  it.each([
    { version: "2.0.0" }, { file_size: 2048 }, { loader: "forge" as const }, { file_path: "D:/实例/mods/替换.jar" },
  ])("全量回退中实体属性变化不能沿用旧自动判断：%o", async (change) => {
    const changed = { ...profile("a", "display-only", true), ...change };
    vi.mocked(api.startScan).mockResolvedValueOnce(result([changed], { partial: false }));
    await useApp.getState().recheckPending();
    await useApp.getState().clearOverride("a");
    expect(useApp.getState().live[0]?.verdict.requirement).toBe("unresolved");
    expectNoManualVerdict(useApp.getState().live[0]);
  });

  it("局部重扫得到的新自动结论更新对应基线，不丢掉未重扫模组基线", async () => {
    vi.mocked(api.startScan).mockResolvedValueOnce(result([profile("b", "both-sides")], { partial: true }));
    await useApp.getState().recheckPending();
    expect(useApp.getState().baselineProfiles.find((p) => p.id === "a")?.verdict.requirement).toBe("both-sides");
    expect(useApp.getState().baselineProfiles.find((p) => p.id === "b")?.verdict.requirement).toBe("both-sides");
  });

  it("完整扫描返回人工结论时不把它当自动基线，撤销后转待确认并明确警告", async () => {
    vi.mocked(api.startScan).mockResolvedValueOnce(result([profile("a", "display-only", true)], { partial: false }));
    await useApp.getState().runScan();
    expect(useApp.getState().baselineProfiles).toEqual([]);
    vi.mocked(useApp.getState().notify.success).mockClear();
    await useApp.getState().clearOverride("a");
    expect(useApp.getState().live[0]?.verdict.requirement).toBe("unresolved");
    expectNoManualVerdict(useApp.getState().live[0]);
    expect(useApp.getState().result?.summary.unresolved).toBe(1);
    expect(useApp.getState().notify.warning).toHaveBeenCalledWith(t("notice.overrideAutoUnavailable", { count: 1 }));
    expect(useApp.getState().notify.success).not.toHaveBeenCalled();
    expect(useApp.getState().config?.overrides).toEqual([]);
  });

  it("读取历史人工结论后清空全部改判，保留可信自动项并将缺基线项转待确认", async () => {
    useApp.setState({ config: null, selectedDir: "", result: null, live: [], baselineProfiles: [] });
    vi.mocked(api.loadConfig).mockResolvedValueOnce({ config: structuredClone(config), sources: [] });
    vi.mocked(api.loadLastResult).mockResolvedValueOnce(result([profile("a", "display-only", true), profile("b", "both-sides")]));
    await useApp.getState().init();
    expect(useApp.getState().baselineProfiles.map((p) => p.id)).toEqual(["b"]);
    vi.mocked(useApp.getState().notify.success).mockClear();
    await useApp.getState().clearAllOverrides();
    expect(useApp.getState().live.map((p) => p.verdict.requirement)).toEqual(["unresolved", "both-sides"]);
    expectNoManualVerdict(useApp.getState().live[0]);
    expect(useApp.getState().notify.warning).toHaveBeenCalledWith(t("notice.overrideAutoUnavailable", { count: 1 }));
    expect(useApp.getState().notify.success).not.toHaveBeenCalled();
  });

  it("历史快照的人工结论已不在当前改判表时，初始化不会复活失效裁决", async () => {
    useApp.setState({ config: null, selectedDir: "", result: null, live: [], baselineProfiles: [] });
    vi.mocked(api.loadConfig).mockResolvedValueOnce({ config: { ...structuredClone(config), overrides: [] }, sources: [] });
    vi.mocked(api.loadLastResult).mockResolvedValueOnce(result([profile("a", "display-only", true)]));
    await useApp.getState().init();
    expect(useApp.getState().live[0]?.verdict.requirement).toBe("unresolved");
    expectNoManualVerdict(useApp.getState().live[0]);
    expect(useApp.getState().baselineProfiles).toEqual([]);
    expect(useApp.getState().notify.warning).toHaveBeenCalledWith(t("notice.overrideAutoUnavailable", { count: 1 }));
  });

  it("正常自动档案不会因为配置中的过期改判记录而被转待确认或计入警告", async () => {
    const automatic = profile("a", "both-sides");
    useApp.setState({ live: [automatic], result: result([automatic]), baselineProfiles: [] });
    await useApp.getState().clearAllOverrides();
    expect(useApp.getState().live[0]).toBe(automatic);
    expect(useApp.getState().notify.warning).not.toHaveBeenCalled();
    expect(useApp.getState().notify.success).toHaveBeenCalledWith(t("notice.overrideCleared"));
  });
});
