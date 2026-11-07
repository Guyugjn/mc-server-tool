/** 背景参数的即时反馈、串行保存及失败恢复。 */
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { BackgroundConfig, UiConfig } from "../lib/types";

vi.mock("../lib/bridge", () => ({
  IN_TAURI: true,
  updateBackgroundOptions: vi.fn(),
  setBackground: vi.fn(),
  resetAppearanceConfig: vi.fn(),
  saveConfig: vi.fn(async () => {}),
  backgroundUrl: vi.fn(async () => "http://bg.localhost/新图.png"),
  getAdaptivePalette: vi.fn(async () => null),
  getAdaptiveText: vi.fn(async () => null),
  formatUserError: (error: unknown) => error instanceof Error ? error.message : String(error),
}));

import * as api from "../lib/bridge";
import { pendingSaveState, useApp } from "./app";

const 初始: BackgroundConfig = {
  enabled: true, file: "壁纸.png", fit: "cover", opacity: 0.85, dim: 0.28,
  blur: 0.12, card_opacity: 0.62, backdrop_blur: 0,
};

const 默认外观: UiConfig = {
  theme: "light", density: "comfortable", skin: "paper", material: "frosted", glass: true,
  first_run_done: true, allow_drag_drop: true,
  background: { ...初始, enabled: false, file: null, dim: 0.1, opacity: 1 },
};

function 延迟<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: Error) => void;
  const promise = new Promise<T>((ok, fail) => { resolve = ok; reject = fail; });
  return { promise, resolve, reject };
}

beforeEach(() => {
  vi.clearAllMocks();
  document.documentElement.removeAttribute("style");
  document.documentElement.className = "panel-glass";
  useApp.setState({
    config: { ui: { glass: true, background: { ...初始 } }, overrides: [] } as never,
    backgroundUrl: "http://bg.localhost/壁纸.png",
    adaptiveText: null,
    notices: [],
  });
});

describe("背景参数保存", () => {
  it("不同参数连续修改即时可见，旧请求完成不能覆盖新值", async () => {
    const 首次 = 延迟<BackgroundConfig>();
    const 第二次 = 延迟<BackgroundConfig>();
    vi.mocked(api.updateBackgroundOptions).mockReturnValueOnce(首次.promise).mockReturnValueOnce(第二次.promise);
    const 一 = useApp.getState().updateBackground({ opacity: 1 });
    const 二 = useApp.getState().updateBackground({ dim: 0.1 });
    expect(useApp.getState().config!.ui.background).toMatchObject({ opacity: 1, dim: 0.1 });
    expect(document.documentElement.style.getPropertyValue("--app-bg-dim")).toBe("0.1");
    expect(api.updateBackgroundOptions).toHaveBeenCalledTimes(1);
    首次.resolve({ ...初始, opacity: 1 });
    await 一;
    await Promise.resolve();
    expect(useApp.getState().config!.ui.background.dim).toBe(0.1);
    expect(vi.mocked(api.updateBackgroundOptions).mock.calls[1]![0]).toMatchObject({ opacity: 1, dim: 0.1 });
    第二次.resolve({ ...初始, opacity: 1, dim: 0.1 });
    await 二;
    expect(useApp.getState().config!.ui.background).toMatchObject({ opacity: 1, dim: 0.1 });
  });

  it("保存失败回滚到上次确认值并给用户提示", async () => {
    const 请求 = 延迟<BackgroundConfig>();
    vi.mocked(api.updateBackgroundOptions).mockReturnValueOnce(请求.promise);
    const 保存 = useApp.getState().updateBackground({ opacity: 0.2 });
    expect(document.documentElement.style.getPropertyValue("--app-bg-opacity")).toBe("0.2");
    请求.reject(new Error("连接失败"));
    await 保存;
    expect(useApp.getState().config!.ui.background.opacity).toBe(初始.opacity);
    expect(document.documentElement.style.getPropertyValue("--app-bg-opacity")).toBe("0.85");
    expect(useApp.getState().notices.some((n) => n.message.includes("连接失败"))).toBe(true);
  });

  it("旧请求失败且后续请求也失败时回到真正保存过的值", async () => {
    const 首次 = 延迟<BackgroundConfig>();
    const 第二次 = 延迟<BackgroundConfig>();
    vi.mocked(api.updateBackgroundOptions).mockReturnValueOnce(首次.promise).mockReturnValueOnce(第二次.promise);
    const 一 = useApp.getState().updateBackground({ opacity: 0.2 });
    const 二 = useApp.getState().updateBackground({ dim: 0.7 });
    首次.reject(new Error("失败"));
    await 一;
    第二次.reject(new Error("失败"));
    await 二;
    expect(useApp.getState().config!.ui.background).toEqual(初始);
  });

  it("选图进行时调整参数，先完成选图再保存参数", async () => {
    const 选图请求 = 延迟<BackgroundConfig>();
    vi.mocked(api.setBackground).mockReturnValueOnce(选图请求.promise);
    vi.mocked(api.updateBackgroundOptions).mockImplementationOnce(async (参数) => ({ ...初始, file: "新图.png", ...参数 }));
    const 选图 = useApp.getState().chooseBackground("新图.png");
    await Promise.resolve();
    await Promise.resolve();
    expect(api.setBackground).toHaveBeenCalled();
    const 参数 = useApp.getState().updateBackground({ dim: 0.1 });
    expect(api.updateBackgroundOptions).not.toHaveBeenCalled();
    选图请求.resolve({ ...初始, file: "新图.png" });
    await Promise.all([选图, 参数]);
    expect(useApp.getState().config!.ui.background).toMatchObject({ file: "新图.png", dim: 0.1 });
  });

  it("关窗等待选图后排队的背景修改", async () => {
    const 选图请求 = 延迟<BackgroundConfig>();
    const 参数请求 = 延迟<BackgroundConfig>();
    vi.mocked(api.setBackground).mockReturnValueOnce(选图请求.promise);
    vi.mocked(api.updateBackgroundOptions).mockReturnValueOnce(参数请求.promise);
    const 选图 = useApp.getState().chooseBackground("新图.png");
    await Promise.resolve();
    await Promise.resolve();
    const 参数 = useApp.getState().updateBackground({ dim: 0.1 });
    let 完成 = false;
    const 关窗 = useApp.getState().flushConfig().then(() => { 完成 = true; });
    选图请求.resolve({ ...初始, file: "新图.png" });
    await 选图;
    await Promise.resolve();
    expect(完成).toBe(false);
    参数请求.resolve({ ...初始, file: "新图.png", dim: 0.1 });
    await Promise.all([参数, 关窗]);
    expect(完成).toBe(true);
  });

  it("原子重置失败时保留原配置、背景及 DOM，不报告成功", async () => {
    const 原配置 = structuredClone(useApp.getState().config);
    document.documentElement.classList.add("has-bg");
    document.documentElement.style.setProperty("--app-bg-image", "url(原图.png)");
    vi.mocked(api.resetAppearanceConfig).mockRejectedValueOnce(new Error("磁盘不可写"));
    await expect(useApp.getState().resetAppearance()).rejects.toThrow("磁盘不可写");
    expect(useApp.getState().config).toEqual(原配置);
    expect(useApp.getState().backgroundUrl).toBe("http://bg.localhost/壁纸.png");
    expect(document.documentElement.classList.contains("has-bg")).toBe(true);
    expect(document.documentElement.style.getPropertyValue("--app-bg-image")).toContain("原图");
    expect(useApp.getState().notices.some((n) => n.level === "success")).toBe(false);
    expect(api.setBackground).not.toHaveBeenCalled();
  });

  it("重置期间的后续主题修改不会被覆盖，关窗等待原子提交", async () => {
    useApp.setState((s) => ({ config: { ...s.config!, ui: { ...默认外观, theme: "light", background: { ...初始 } } } }));
    const 请求 = 延迟<UiConfig>();
    vi.mocked(api.resetAppearanceConfig).mockReturnValueOnce(请求.promise);
    const 重置 = useApp.getState().resetAppearance();
    await Promise.resolve();
    await Promise.resolve();
    const 修改 = useApp.getState().patchConfig((c) => { c.ui.theme = "dark"; });
    let 已结束 = false;
    const 关窗 = useApp.getState().flushConfig().then(() => { 已结束 = true; });
    await Promise.resolve();
    expect(已结束).toBe(false);
    请求.resolve(默认外观);
    await Promise.all([重置, 修改, 关窗]);
    expect(useApp.getState().config!.ui.theme).toBe("dark");
    expect(vi.mocked(api.saveConfig).mock.calls.at(-1)?.[0].ui.theme).toBe("dark");
    expect(vi.mocked(api.saveConfig).mock.calls.at(-1)?.[0].ui.background.file).toBeNull();
  });

  it("重置在途时再次选择原值也视为后续操作并保存", async () => {
    useApp.setState((s) => ({ config: { ...s.config!, ui: { ...默认外观, density: "compact", background: { ...初始 } } } }));
    const 请求 = 延迟<UiConfig>();
    vi.mocked(api.resetAppearanceConfig).mockReturnValueOnce(请求.promise);
    const 重置 = useApp.getState().resetAppearance();
    await Promise.resolve();
    await Promise.resolve();
    const 再次选择 = useApp.getState().setDensity("compact");
    请求.resolve(默认外观);
    await Promise.all([重置, 再次选择]);
    expect(useApp.getState().config!.ui.density).toBe("compact");
    expect(vi.mocked(api.saveConfig).mock.calls.at(-1)?.[0].ui.density).toBe("compact");
  });

  it("重置进行时调整参数，参数按重置后的状态应用", async () => {
    const 清除请求 = 延迟<UiConfig>();
    vi.mocked(api.resetAppearanceConfig).mockReturnValueOnce(清除请求.promise);
    vi.mocked(api.updateBackgroundOptions).mockImplementationOnce(async (参数) => ({ ...初始, file: null, ...参数 }));
    const 重置 = useApp.getState().resetAppearance();
    await Promise.resolve();
    await Promise.resolve();
    expect(api.resetAppearanceConfig).toHaveBeenCalled();
    const 参数 = useApp.getState().updateBackground({ dim: 0.4 });
    expect(api.updateBackgroundOptions).not.toHaveBeenCalled();
    清除请求.resolve(默认外观);
    await Promise.all([重置, 参数]);
    expect(useApp.getState().config!.ui.background).toMatchObject({ file: null, enabled: false, dim: 0.4, opacity: 1 });
  });

  it("在途整份配置保存结束后才提交背景参数", async () => {
    const 配置请求 = 延迟<void>();
    vi.mocked(api.saveConfig).mockReturnValueOnce(配置请求.promise);
    vi.mocked(api.updateBackgroundOptions).mockResolvedValueOnce({ ...初始, dim: 0.1 });
    const 改配置 = useApp.getState().patchConfig((c) => { c.ui.glass = false; });
    const 落盘 = useApp.getState().flushConfig();
    await Promise.resolve();
    const 改背景 = useApp.getState().updateBackground({ dim: 0.1 });
    expect(api.updateBackgroundOptions).not.toHaveBeenCalled();
    配置请求.resolve();
    await Promise.all([改配置, 落盘, 改背景]);
    expect(api.updateBackgroundOptions).toHaveBeenCalledTimes(1);
    expect(useApp.getState().config!.ui.background.dim).toBe(0.1);
  });

  it("关窗等待在途背景保存完成", async () => {
    const 请求 = 延迟<BackgroundConfig>();
    vi.mocked(api.updateBackgroundOptions).mockReturnValueOnce(请求.promise);
    const 保存 = useApp.getState().updateBackground({ opacity: 1 });
    let 已结束 = false;
    const 等待 = useApp.getState().flushConfig().then(() => { 已结束 = true; });
    await Promise.resolve();
    expect(pendingSaveState().hasPending).toBe(true);
    expect(已结束).toBe(false);
    请求.resolve({ ...初始, opacity: 1 });
    await Promise.all([保存, 等待]);
    expect(pendingSaveState().hasPending).toBe(false);
  });
});
