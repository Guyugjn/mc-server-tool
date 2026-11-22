import { beforeEach, describe, expect, it, vi } from "vitest";
import { useApp } from "./app";
import * as api from "../lib/bridge";
import type { Config, ModProfile, OverrideEntry, ScanResult, SideRequirement } from "../lib/types";
import { overrideRecordKey } from "../lib/override-scope";

vi.mock("../lib/bridge", () => ({
  IN_TAURI: true, NOT_IN_TAURI_HINT: "", formatUserError: String, reportActionError: vi.fn(),
  setOverride: vi.fn(), clearOverride: vi.fn(), clearAllOverrides: vi.fn(),
}));

function profile(id: string, version = "1", loader: ModProfile["loader"] = "fabric"): ModProfile {
  return {
    id, mod_id: "same-mod", version, loader, file_sha256: id.padEnd(64, "a"), file_name: `${id}.jar`, file_path: `D:/scope/${id}.jar`, file_size: 1,
    display_name: id, description: "", metadata_origin: null, descriptor_read: true, warnings: [], nested_jars: 0,
    declared_environment: null, entrypoints: [], dependency_sides: [], readable: true, read_error: null, overridden: false,
    verdict: { requirement: "unresolved", supporting: [], dissenting: [], inconclusive: [] },
  };
}
function manual(p: ModProfile, requirement: SideRequirement, rationale = "人工指定"): ModProfile {
  return { ...p, overridden: true, verdict: { ...p.verdict, requirement, supporting: [
    { provider: "manual", provider_label: "人工改判", supports: requirement, confidence: "certain", rationale, elapsed_ms: 0 },
  ] } };
}
function record(over: Partial<OverrideEntry> = {}): OverrideEntry {
  return { mod_id: "same-mod", requirement: "display-only", note: "作用域测试", created_at: "", last_used_at: null, ...over };
}
function snapshot(profiles: ModProfile[], extra: Partial<ScanResult> = {}): ScanResult {
  return { run_id: 1, profiles, directory: "D:/scope", finished_at: "", cancelled: false,
    summary: { total: profiles.length, both_sides: 0, display_only: 0, unresolved: profiles.length, contested: 0, damaged: 0, elapsed_ms: 0 }, ...extra };
}
function seed(profiles: ModProfile[], overrides: OverrideEntry[] = []) {
  const result = snapshot(profiles);
  useApp.setState({ config: { overrides } as Config, result, live: profiles, baselineProfiles: [], selectedDir: result.directory, scanning: false, notices: [] });
  return result;
}
const current = () => useApp.getState().result!.profiles;

beforeEach(() => {
  vi.mocked(api.setOverride).mockReset();
  vi.mocked(api.clearOverride).mockReset();
  vi.mocked(api.clearAllOverrides).mockReset();
});

describe("改判作用域状态", () => {
  it("准确传递版本加载器上下文并保留后端未改判的档案与其它记录", async () => {
    const a = profile("a"), same = profile("same"), v2 = profile("v2", "2"), forge = profile("forge", "1", "forge");
    const older = record({ scope: "version-loader", mod_version: "2", loader: "fabric", requirement: "both-sides" });
    const matchedV2 = manual(v2, "both-sides");
    seed([a, same, matchedV2, forge], [older]);
    const saved = record({ scope: "version-loader", mod_version: "1", loader: "fabric" });
    const authoritative = snapshot([manual(a, "display-only"), manual(same, "display-only"), matchedV2, forge]);
    vi.mocked(api.setOverride).mockResolvedValue({ entry: saved, result: authoritative });
    const context = { scope: "version-loader" as const, mod_version: "1", loader: "fabric" as const, profile_id: "a", file_sha256: a.file_sha256 };
    await useApp.getState().setOverride("same-mod", "display-only", "测试", context);
    expect(api.setOverride).toHaveBeenCalledWith("same-mod", "display-only", "测试", context);
    expect(useApp.getState().result).toBe(authoritative);
    expect(useApp.getState().live).toBe(authoritative.profiles);
    expect(current().map((item) => item.verdict.requirement)).toEqual(["display-only", "display-only", "both-sides", "unresolved"]);
    expect(useApp.getState().config!.overrides).toEqual([saved, older]);
  });

  it("精确范围传完整摘要，接收后端识别出的同文件档案", async () => {
    const a = profile("a"), copy = { ...profile("copy"), file_sha256: a.file_sha256 }, b = profile("b");
    seed([a, copy, b]);
    const context = { scope: "file" as const, file_sha256: a.file_sha256, profile_id: a.id };
    vi.mocked(api.setOverride).mockResolvedValue({ entry: record(context), result: snapshot([manual(a, "display-only"), manual(copy, "display-only"), b]) });
    await useApp.getState().setOverride("same-mod", "display-only", "", context);
    expect(api.setOverride).toHaveBeenCalledWith("same-mod", "display-only", "", context);
    expect(current().map((item) => item.overridden)).toEqual([true, true, false]);
  });

  it("新增宽作用域后保留后端更精确的裁决与依据", async () => {
    const a = profile("a"), b = profile("b");
    const exact = record({ scope: "file", file_sha256: a.file_sha256, requirement: "both-sides", note: "精确记录" });
    const effective = manual(a, "both-sides", "精确记录");
    seed([effective, b], [exact]);
    vi.mocked(api.setOverride).mockResolvedValue({ entry: record({ scope: "all" }), result: snapshot([effective, manual(b, "display-only")]) });
    await useApp.getState().setOverride("same-mod", "display-only", "", { scope: "all" });
    expect(current().map((item) => item.verdict.requirement)).toEqual(["both-sides", "display-only"]);
    expect(current()[0]!.verdict.supporting[0]!.rationale).toContain("精确记录");
  });

  it("撤销精确记录只传该键，接收剩余范围的裁决与跨文件救援结果", async () => {
    const a = profile("a"), b = { ...profile("b"), mod_id: "依赖档案" };
    const broad = record({ scope: "version-loader", mod_version: "1", loader: "fabric", requirement: "both-sides" });
    const exact = record({ scope: "file", file_sha256: a.file_sha256 });
    seed([manual(a, "display-only"), b], [exact, broad]);
    const rescued: ModProfile = { ...b, verdict: { ...b.verdict, requirement: "both-sides", supporting: [
      { provider: "dependency-rescue", provider_label: "依赖救援", supports: "both-sides", confidence: "certain", rationale: "被同一服务端所需档案依赖", elapsed_ms: 0 },
    ] } };
    const authoritative = snapshot([manual(a, "both-sides"), rescued]);
    vi.mocked(api.clearOverride).mockResolvedValue(authoritative);
    const key = overrideRecordKey(exact);
    await useApp.getState().clearOverride("same-mod", key);
    expect(api.clearOverride).toHaveBeenCalledWith("same-mod", key);
    expect(useApp.getState().config!.overrides).toEqual([broad]);
    expect(useApp.getState().result).toBe(authoritative);
    expect(useApp.getState().live).toBe(authoritative.profiles);
    expect(current()[1]!.verdict.supporting[0]?.provider).toBe("dependency-rescue");
    expect(current()[1]!.overridden).toBe(false);
  });

  it("删除被遮蔽的记录时保持精确裁决，撤销精确记录才显示后端自动结论", async () => {
    const a = profile("a");
    const broad = record({ scope: "all", requirement: "both-sides" });
    const exact = record({ scope: "file", file_sha256: a.file_sha256 });
    const effective = manual(a, "display-only");
    seed([effective], [broad, exact]);
    vi.mocked(api.clearOverride).mockResolvedValueOnce(snapshot([effective])).mockResolvedValueOnce(snapshot([a]));
    await useApp.getState().clearOverride("same-mod", overrideRecordKey(broad));
    expect(current()[0]).toBe(effective);
    expect(useApp.getState().config?.overrides).toEqual([exact]);
    await useApp.getState().clearOverride("same-mod", overrideRecordKey(exact));
    expect(current()[0]).toBe(a);
    expect(useApp.getState().config?.overrides).toEqual([]);
  });

  it("同路径大小版本但摘要变化时采用后端待确认及重扫提示", async () => {
    const old = profile("same-path");
    const automatic: ModProfile = { ...old, verdict: { ...old.verdict, requirement: "both-sides" } };
    const changed = { ...old, file_sha256: "b".repeat(64) };
    const scoped = record({ scope: "version-loader", mod_version: "1", loader: "fabric" });
    seed([manual(changed, "display-only")], [scoped]);
    useApp.setState({ baselineProfiles: [automatic] });
    const unknown: ModProfile = { ...changed, verdict: { ...changed.verdict, inconclusive: [
      { provider: "auto-unavailable", provider_label: "自动基线不可用", supports: null, confidence: "hint", rationale: "文件已变化，请重新扫描", elapsed_ms: 0 },
    ] } };
    vi.mocked(api.clearOverride).mockResolvedValue(snapshot([unknown], { warnings: ["文件已变化，请重新扫描"] }));
    await useApp.getState().clearOverride("same-mod", overrideRecordKey(scoped));
    expect(current()[0]).toBe(unknown);
    expect(current()[0]!.file_sha256).not.toBe(automatic.file_sha256);
    expect(useApp.getState().live[0]!.verdict.requirement).toBe("unresolved");
    expect(useApp.getState().notices).toEqual(expect.arrayContaining([expect.objectContaining({ level: "warning", message: "文件已变化，请重新扫描" })]));
  });

  it("旧记录兼容全部版本且未指定键仍传递全标识清除请求", async () => {
    const a = profile("a"), b = profile("b", "2", "forge");
    seed([a, b]);
    vi.mocked(api.setOverride).mockResolvedValue({ entry: record(), result: snapshot([manual(a, "display-only"), manual(b, "display-only")]) });
    vi.mocked(api.clearOverride).mockResolvedValue(snapshot([a, b]));
    await useApp.getState().setOverride("same-mod", "display-only", "", { scope: "all" });
    expect(current().every((item) => item.overridden)).toBe(true);
    await useApp.getState().clearOverride("same-mod");
    expect(api.clearOverride).toHaveBeenCalledWith("same-mod", undefined);
    expect(current().every((item) => !item.overridden)).toBe(true);
    expect(useApp.getState().config!.overrides).toEqual([]);
  });

  it("批量撤销落盘失败时完整保留配置和分类，不发成功通知", async () => {
    const entry = record();
    const old = seed([manual(profile("a"), "display-only")], [entry]);
    vi.mocked(api.clearAllOverrides).mockRejectedValue(new Error("配置无法落盘"));
    await useApp.getState().clearAllOverrides();
    expect(useApp.getState().result).toBe(old);
    expect(useApp.getState().live).toBe(old.profiles);
    expect(useApp.getState().config?.overrides).toEqual([entry]);
    const notices = useApp.getState().notices;
    expect(notices).toEqual(expect.arrayContaining([expect.objectContaining({ level: "error", message: expect.stringContaining("配置无法落盘") })]));
    expect(notices.some((notice) => notice.level === "success")).toBe(false);
  });

  it("无后端分类快照时只同步全局记录，不本地推导人工结果", async () => {
    const old = seed([profile("a")]);
    const entry = record({ scope: "all" });
    vi.mocked(api.setOverride).mockResolvedValueOnce({ entry, result: null });
    await useApp.getState().setOverride("same-mod", "display-only", "", { scope: "all" });
    expect(useApp.getState().config?.overrides).toEqual([entry]);
    expect(useApp.getState().result).toBe(old);
    expect(useApp.getState().live).toBe(old.profiles);
  });

  it("换目录后旧改判响应可同步全局记录，但不能覆盖新目录快照", async () => {
    const a = profile("a");
    seed([a]);
    let finish!: (value: Awaited<ReturnType<typeof api.setOverride>>) => void;
    vi.mocked(api.setOverride).mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
    const task = useApp.getState().setOverride("same-mod", "display-only", "", { scope: "all" });
    useApp.getState().setSelectedDir("E:/新目录");
    const newer = snapshot([profile("新档案")], { run_id: 2, directory: "E:/新目录" });
    useApp.setState({ result: newer, live: newer.profiles });
    const entry = record({ scope: "all" });
    finish({ entry, result: snapshot([manual(a, "display-only")], { warnings: ["旧目录警告"] }) });
    await task;
    expect(useApp.getState().result).toBe(newer);
    expect(useApp.getState().live).toBe(newer.profiles);
    expect(useApp.getState().config?.overrides).toEqual([entry]);
    expect(useApp.getState().notices.some((notice) => notice.message.includes("旧目录警告"))).toBe(false);
  });
});
