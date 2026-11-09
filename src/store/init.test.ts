/** 初始化首屏必须按配置、历史结果、外观的顺序准备，并保留重试期间的新操作。 */
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import * as api from "../lib/bridge";
import { useApp } from "./app";
import { idleTask, type Config, type ModProfile, type ScanResult } from "../lib/types";

vi.mock("../lib/bridge", async (original) => ({
  ...(await original<typeof import("../lib/bridge")>()),
  IN_TAURI: true,
  getAppInfo: vi.fn(), loadConfig: vi.fn(), loadLastResult: vi.fn(),
}));
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({ setTheme: vi.fn(async () => {}) }) }));

const 配置 = {
  ui: { theme: "dark", density: "compact", skin: "graphite", material: "frosted", glass: true, first_run_done: true, background: { enabled: false } },
  paths: { last_mods_dir: "D:/实例/mods" }, overrides: [],
} as unknown as Config;
const 历史结果 = {
  run_id: 7, finished_at: "2026-11-08T00:00:00Z", directory: "D:/实例/mods", cancelled: false,
  profiles: [], summary: { total: 0, both_sides: 0, display_only: 0, unresolved: 0, damaged: 0, contested: 0, elapsed_ms: 1 },
} satisfies ScanResult;
const 默认刷新 = useApp.getState().refreshBackground;

beforeEach(() => {
  vi.clearAllMocks();
  useApp.setState({ config: null, loadingConfig: true, configError: null, selectedDir: "", result: null, live: [], scanning: false, scanTask: idleTask(), refreshBackground: vi.fn(async () => {}) });
  vi.mocked(api.getAppInfo).mockResolvedValue({} as never);
  vi.mocked(api.loadConfig).mockResolvedValue({ config: structuredClone(配置), sources: [] });
  vi.mocked(api.loadLastResult).mockResolvedValue(历史结果);
});
afterEach(() => { vi.useRealTimers(); useApp.setState({ refreshBackground: 默认刷新 }); });

it("PRF8C3CA：配置和历史结果并行读取，先释放静态皮肤首屏再异步准备背景", async () => {
  let 完成配置!: (value: Awaited<ReturnType<typeof api.loadConfig>>) => void;
  vi.mocked(api.loadConfig).mockReturnValue(new Promise((resolve) => { 完成配置 = resolve; }));
  let 完成背景!: () => void;
  const 刷新 = vi.fn(() => new Promise<void>((resolve) => { 完成背景 = resolve; }));
  useApp.setState({ refreshBackground: 刷新 });
  const 初始化 = useApp.getState().init();
  expect(api.getAppInfo).toHaveBeenCalledTimes(1);
  expect(api.loadLastResult).toHaveBeenCalledTimes(1);
  expect(刷新).not.toHaveBeenCalled();
  完成配置({ config: structuredClone(配置), sources: [] });
  await vi.waitFor(() => expect(刷新).toHaveBeenCalledTimes(1));
  expect(useApp.getState().config?.ui.skin).toBe("graphite");
  expect(document.documentElement.dataset.skin).toBe("graphite");
  expect(useApp.getState().result?.run_id).toBe(7);
  await 初始化;
  expect(useApp.getState().loadingConfig).toBe(false);
  完成背景();
  expect(useApp.getState().restored).toBe(true);
});

it("恢复历史结果应用当前手动改判，同时保留未经覆写的自动基线", async () => {
  const 自动档案 = { id: "test", mod_id: "test", readable: true, overridden: false, verdict: { requirement: "both-sides", supporting: [], dissenting: [], inconclusive: [] } } as unknown as ModProfile;
  const config = structuredClone(配置);
  config.overrides = [{ mod_id: "test", requirement: "display-only", note: "人工确认", created_at: "2026-11-08T00:00:00Z", last_used_at: null }];
  vi.mocked(api.loadConfig).mockResolvedValue({ config, sources: [] });
  vi.mocked(api.loadLastResult).mockResolvedValue({ ...历史结果, profiles: [自动档案] });
  await useApp.getState().init();
  expect(useApp.getState().result?.profiles[0]?.verdict.requirement).toBe("display-only");
  expect(useApp.getState().result?.summary.display_only).toBe(1);
  expect(useApp.getState().baselineProfiles[0]).toBe(自动档案);
  expect(useApp.getState().baselineProfiles[0]?.verdict.requirement).toBe("both-sides");
});

it("同时调用初始化只读取一份配置和历史结果", async () => {
  let 完成!: () => void;
  useApp.setState({ refreshBackground: vi.fn(() => new Promise<void>((resolve) => { 完成 = resolve; })) });
  const 第一轮 = useApp.getState().init();
  const 第二轮 = useApp.getState().init();
  await vi.waitFor(() => expect(完成).toBeDefined());
  expect(api.loadConfig).toHaveBeenCalledTimes(1);
  expect(api.loadLastResult).toHaveBeenCalledTimes(1);
  完成();
  await Promise.all([第一轮, 第二轮]);
});

it("PRF8C3CA：可选背景永久不返回时，不推进计时器也立即释放首屏", async () => {
  vi.useFakeTimers();
  useApp.setState({ refreshBackground: vi.fn(() => new Promise<void>(() => {})) });
  await useApp.getState().init();
  expect(useApp.getState().loadingConfig).toBe(false);
  expect(useApp.getState().config?.ui.skin).toBe("graphite");
  expect(vi.getTimerCount()).toBe(0);
});

it("PRF8C3CA：异步背景失败独立报告，不把已可用首屏改成配置失败", async () => {
  const warning = vi.spyOn(console, "warn").mockImplementation(() => {});
  try {
    useApp.setState({ refreshBackground: vi.fn(async () => { throw new Error("壁纸准备失败"); }) });
    await useApp.getState().init();
    await vi.waitFor(() => expect(warning).toHaveBeenCalled());
    expect(useApp.getState().loadingConfig).toBe(false);
    expect(useApp.getState().configError).toBeNull();
    expect(warning).toHaveBeenCalledWith("[init] 准备可选背景失败：", expect.any(Error));
  } finally { warning.mockRestore(); }
});

it("配置读取失败也释放首屏，并允许下一次重试", async () => {
  vi.mocked(api.loadConfig).mockRejectedValueOnce(new Error("配置无法读取"));
  await useApp.getState().init();
  expect(useApp.getState().loadingConfig).toBe(false);
  expect(useApp.getState().configError).toBe("配置无法读取");
  await useApp.getState().init();
  expect(useApp.getState().configError).toBeNull();
  expect(useApp.getState().config).not.toBeNull();
});

it("配置重试不把磁盘历史结果覆盖到新一轮扫描", async () => {
  useApp.setState({ config: structuredClone(配置), selectedDir: "D:/当前/mods", result: null, scanning: true, live: [] });
  await useApp.getState().init();
  expect(useApp.getState().selectedDir).toBe("D:/当前/mods");
  expect(useApp.getState().result).toBeNull();
  expect(useApp.getState().scanning).toBe(true);
});

it("配置重试响应晚于用户的新配置修改时，不覆盖新值", async () => {
  const 原配置 = structuredClone(配置);
  useApp.setState({ config: 原配置 });
  let 完成!: (value: Awaited<ReturnType<typeof api.loadConfig>>) => void;
  vi.mocked(api.loadConfig).mockReturnValue(new Promise((resolve) => { 完成 = resolve; }));
  const 初始化 = useApp.getState().init();
  const 新配置 = { ...原配置, ui: { ...原配置.ui, skin: "paper" as const, theme: "light" as const } };
  useApp.setState({ config: 新配置 });
  完成({ config: 原配置, sources: [] });
  await 初始化;
  expect(useApp.getState().config).toBe(新配置);
  expect(useApp.getState().loadingConfig).toBe(false);
});
