/** 初始化首屏必须按配置、历史结果、外观的顺序准备，并保留重试期间的新操作。 */
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import * as api from "../lib/bridge";
import { useApp } from "./app";
import { t } from "../i18n";
import { idleTask, type Config, type ModProfile, type ScanResult } from "../lib/types";

vi.mock("../lib/bridge", async (original) => ({
  ...(await original<typeof import("../lib/bridge")>()),
  IN_TAURI: true,
  getAppInfo: vi.fn(), loadConfig: vi.fn(), loadLastResult: vi.fn(), saveConfig: vi.fn(), retryInit: vi.fn(), initStatus: vi.fn(),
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
  useApp.setState({ config: null, loadingConfig: true, configError: null, selectedDir: "", result: null, live: [], scanning: false,
    scanTask: idleTask(), notices: [], restored: false, refreshBackground: vi.fn(async () => {}) });
  vi.mocked(api.getAppInfo).mockResolvedValue({} as never);
  vi.mocked(api.loadConfig).mockResolvedValue({ config: structuredClone(配置), sources: [] });
  vi.mocked(api.loadLastResult).mockResolvedValue(历史结果);
  vi.mocked(api.initStatus).mockResolvedValue({ failed: false, stage: null, detail: null, at: null, http_ready: true });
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

it("慢历史不阻塞可操作首屏，迟到历史不覆盖用户新目录", async () => {
  let finish!: (value: ScanResult) => void;
  vi.mocked(api.loadLastResult).mockReturnValueOnce(new Promise((resolve) => { finish = resolve; }));
  await useApp.getState().init();
  expect(useApp.getState().loadingConfig).toBe(false);
  expect(useApp.getState().result).toBeNull();
  useApp.setState({ selectedDir: "D:/用户新目录" });
  finish(历史结果);
  await Promise.resolve();
  await Promise.resolve();
  expect(useApp.getState().selectedDir).toBe("D:/用户新目录");
  expect(useApp.getState().result).toBeNull();
});

it("恢复后端投影的历史结果，不把人工档案当基线，也不以配置抹掉后端的重扫提示", async () => {
  const 自动档案 = { id: "自动", mod_id: "自动", readable: true, overridden: false,
    verdict: { requirement: "both-sides", supporting: [], dissenting: [], inconclusive: [] } } as unknown as ModProfile;
  const 人工档案: ModProfile = { ...自动档案, id: "人工", mod_id: "人工", overridden: true,
    verdict: { requirement: "display-only", supporting: [{ provider: "manual", provider_label: "人工改判", supports: "display-only",
      confidence: "certain", rationale: "后端应用当前配置", elapsed_ms: 0 }], dissenting: [], inconclusive: [] } };
  const 不可恢复: ModProfile = { ...自动档案, id: "旧人工", mod_id: "旧人工",
    verdict: { requirement: "unresolved", supporting: [], dissenting: [], inconclusive: [] } };
  const config = structuredClone(配置);
  config.overrides = [{ mod_id: "人工", requirement: "display-only", note: "人工确认", created_at: "2026-11-08T00:00:00Z", last_used_at: null }];
  const warning = "旧人工结论没有可信基线，请重新扫描";
  const response = { ...历史结果, profiles: [人工档案, 自动档案, 不可恢复], warnings: [warning] };
  vi.mocked(api.loadConfig).mockResolvedValue({ config, sources: [] });
  vi.mocked(api.loadLastResult).mockResolvedValue(response);
  await useApp.getState().init();
  expect(useApp.getState().live).toBe(response.profiles);
  expect(useApp.getState().result?.summary).toMatchObject({ display_only: 1, both_sides: 1, unresolved: 1 });
  expect(useApp.getState().baselineProfiles).toEqual([自动档案, 不可恢复]);
  expect(useApp.getState().notices).toEqual(expect.arrayContaining([expect.objectContaining({ level: "warning", message: warning })]));
});

it.each([false, true])("无历史和损坏历史明确区分且均释放首屏（损坏=%s）", async (broken) => {
  const detail = "历史文件无法解析";
  if (broken) vi.mocked(api.loadLastResult).mockRejectedValueOnce(new Error(detail));
  else vi.mocked(api.loadLastResult).mockResolvedValueOnce(null);
  await useApp.getState().init();
  expect(useApp.getState().result).toBeNull();
  expect(useApp.getState().live).toEqual([]);
  expect(useApp.getState().configError).toBeNull();
  expect(useApp.getState().loadingConfig).toBe(false);
  expect(useApp.getState().restored).toBe(false);
  const warnings = useApp.getState().notices.filter((entry) => entry.level === "warning");
  expect(warnings.map((entry) => entry.message)).toEqual(broken ? [t("history.loadFailed", { detail })] : []);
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

it("配置恢复成功后重读权威配置并丢弃安全快照的失败修改", async () => {
  useApp.setState({ config: structuredClone(配置) });
  vi.mocked(api.saveConfig).mockRejectedValueOnce(new Error("配置损坏，禁止覆盖"));
  const edit = useApp.getState().patchConfig((c) => { c.ui.theme = "light"; });
  await useApp.getState().flushConfig(); await edit;
  const restored = { ...structuredClone(配置), sources: [{ id: "modrinth", enabled: false, order: 1, concurrency: null }] };
  vi.mocked(api.retryInit).mockResolvedValueOnce(true);
  vi.mocked(api.loadConfig).mockResolvedValueOnce({ config: restored, sources: [] });
  expect(await useApp.getState().recoverConfig()).toBe(true);
  expect(api.retryInit).toHaveBeenCalledTimes(1);
  expect(useApp.getState().config?.ui.theme).toBe("dark");
  expect(useApp.getState().config?.sources[0]?.enabled).toBe(false);
  await useApp.getState().retryConfigSave();
  expect(api.saveConfig).toHaveBeenCalledTimes(1);
});

it("配置读取恢复但网络初始化失败时仍重读权威配置，旧失败快照不得盖回来源与路径", async () => {
  useApp.setState({ config: { ...structuredClone(配置), sources: [] } });
  vi.mocked(api.saveConfig).mockRejectedValueOnce(new Error("配置损坏，禁止覆盖"));
  const edit = useApp.getState().patchConfig((c) => { c.ui.theme = "light"; c.paths.last_mods_dir = "D:/安全快照"; });
  await useApp.getState().flushConfig(); await edit;
  const restored = { ...structuredClone(配置), sources: [{ id: "modrinth", enabled: true, order: 1, concurrency: null }] };
  vi.mocked(api.retryInit).mockResolvedValueOnce(false);
  vi.mocked(api.initStatus).mockResolvedValueOnce({ failed: true, stage: "创建网络客户端", detail: "测试网络失败", at: null, http_ready: false });
  vi.mocked(api.loadConfig).mockResolvedValueOnce({ config: restored, sources: [] });
  expect(await useApp.getState().recoverConfig()).toBe(false);
  expect(useApp.getState().config?.paths.last_mods_dir).toBe("D:/实例/mods");
  expect(useApp.getState().config?.sources[0]?.enabled).toBe(true);
  await useApp.getState().retryConfigSave();
  expect(api.saveConfig).toHaveBeenCalledTimes(1);
  const next = useApp.getState().patchConfig((c) => { c.ui.density = "comfortable"; });
  await useApp.getState().flushConfig(); await next;
  expect(vi.mocked(api.saveConfig).mock.calls.at(-1)?.[0]).toMatchObject({ paths: restored.paths, sources: restored.sources, ui: { theme: "dark" } });
});

it("配置仍读取失败时重读安全配置并保留错误，拒绝排队直到配置恢复", async () => {
  useApp.setState({ config: structuredClone(配置) });
  vi.mocked(api.retryInit).mockResolvedValueOnce(false);
  vi.mocked(api.initStatus).mockResolvedValueOnce({ failed: true, stage: "读取配置", detail: "原件仍然损坏", at: null, http_ready: false });
  expect(await useApp.getState().recoverConfig()).toBe(false);
  expect(api.loadConfig).toHaveBeenCalledTimes(1);
  expect(useApp.getState().configError).toBe("原件仍然损坏");
  const before = useApp.getState().config;
  await useApp.getState().patchConfig((c) => { c.ui.theme = "light"; });
  await useApp.getState().retryConfigSave();
  expect(useApp.getState().config).toBe(before);
  expect(api.saveConfig).not.toHaveBeenCalled();
  try {
    vi.mocked(api.retryInit).mockResolvedValueOnce(true);
    expect(await useApp.getState().recoverConfig()).toBe(true);
    expect(useApp.getState().configError).toBeNull();
  } finally {
    vi.mocked(api.retryInit).mockResolvedValueOnce(true);
    await useApp.getState().recoverConfig();
  }
});

it("旧配置加载统一固定毛玻璃，保留壁纸和业务且不主动写盘", async () => {
  const config = structuredClone(配置);
  config.ui.material = "liquid";
  config.ui.glass = false;
  config.ui.lightweight = true;
  config.ui.background = { enabled: true, file: "隔离壁纸.png", fit: "contain", dim: 0.3, opacity: 0.7, backdrop_blur: 0.4, blur: 1, card_opacity: 0 };
  document.documentElement.dataset.lightweight = "true";
  vi.mocked(api.loadConfig).mockResolvedValue({ config, sources: [] });
  await useApp.getState().init();
  expect(useApp.getState().config!.ui).toMatchObject({ material: "frosted", glass: true, lightweight: false, background: { ...config.ui.background, blur: 0.12, card_opacity: 0.62 } });
  expect(useApp.getState().config!.paths).toEqual(配置.paths);
  expect(document.documentElement.dataset.material).toBe("frosted");
  expect(document.documentElement.dataset.lightweight).toBeUndefined();
  expect(document.documentElement.classList.contains("panel-glass")).toBe(true);
  expect(api.saveConfig).not.toHaveBeenCalled();
});
