/** 皮肤与固定毛玻璃契约、配置持久化及异步文字采样隔离。 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { PaletteTokens, Skin } from "../lib/types";

vi.mock("../lib/bridge", () => ({
  IN_TAURI: true,
  saveConfig: vi.fn(async () => {}),
  getAdaptiveText: vi.fn(async () => null),
  getAdaptivePalette: vi.fn(async () => null),
  backgroundUrl: vi.fn(async () => null),
  paletteFromAccent: vi.fn(),
  formatUserError: (error: unknown) => error instanceof Error ? error.message : String(error),
}));

import * as api from "../lib/bridge";
import { clearConfigSaveError, pendingSaveState, useApp } from "./app";
import { startVisualLifecycle } from "../lib/visual-lifecycle";

const 文字结果 = {
  ink: "#101010", inkMuted: "#202020", inkFaint: "#303030",
  tone: "on-light", worstContrast: 5, meetsAa: true,
} as const;

function 重置根元素() {
  document.documentElement.className = "light panel-glass";
  document.documentElement.removeAttribute("style");
  delete document.documentElement.dataset.skin;
  delete document.documentElement.dataset.material;
  delete document.documentElement.dataset.lightweight;
  delete document.documentElement.dataset.globalInk;
  // 旧版遗留属性，必须确认它不会再被写入
  delete document.documentElement.dataset.surface;
}

beforeEach(() => {
  vi.useFakeTimers();
  vi.clearAllMocks();
  vi.mocked(api.saveConfig).mockResolvedValue(undefined);
  vi.mocked(api.getAdaptiveText).mockResolvedValue(null);
  clearConfigSaveError();
  重置根元素();
  useApp.setState({
    config: {
      ui: {
        theme: "light", skin: "paper", material: "frosted", glass: true, lightweight: false,
        density: "comfortable",
        background: { enabled: true, file: "壁纸.png", fit: "cover", opacity: 0.85, dim: 0.28, blur: 0.12, card_opacity: 0.62, backdrop_blur: 0 },
      },
      overrides: [],
    } as never,
    paletteMode: "auto", palette: null, paletteSource: "default", customPaletteHex: null,
    adaptiveText: null,
    configError: null,
  });
});

afterEach(async () => {
  await useApp.getState().flushConfig();
  vi.useRealTimers();
});

describe("实际应用的配色只接受当前请求", () => {
  const tokens = (brand: string): PaletteTokens => ({ brand, brandSolid: brand, brandHover: brand, brandDim: brand, canvas: "#000000", surface: "#111111", surfaceRaised: "#222222", line: "#333333" });

  it("手动请求逆序返回时，旧色不覆盖最新色和对应预览", async () => {
    let resolveOld!: (value: PaletteTokens) => void;
    vi.mocked(api.paletteFromAccent).mockImplementationOnce(() => new Promise((resolve) => { resolveOld = resolve; }))
      .mockResolvedValueOnce(tokens("#227722"));
    void useApp.getState().setPaletteMode("custom");
    const old = useApp.getState().setCustomPalette("#FF0000");
    const latest = useApp.getState().setCustomPalette("#00FF00");
    await vi.advanceTimersByTimeAsync(0);
    expect(document.documentElement.style.getPropertyValue("--color-brand")).toBe("#227722");
    resolveOld(tokens("#772222"));
    await expect(old).resolves.toBe(false);
    await useApp.getState().flushConfig();
    await expect(latest).resolves.toBe(true);
    expect(useApp.getState()).toMatchObject({ paletteSource: "custom", customPaletteHex: "#00FF00", palette: { brand: "#227722" } });
    expect(document.documentElement.style.getPropertyValue("--color-brand")).toBe("#227722");
    expect(vi.mocked(api.saveConfig).mock.calls.at(-1)?.[0].ui).toMatchObject({ palette_mode: "custom", custom_palette_hex: "#00FF00" });
  });

  it("切回自动后过期手动结果只被丢弃，不覆盖自动色也不报失败", async () => {
    let finish!: (value: PaletteTokens) => void;
    vi.mocked(api.paletteFromAccent).mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
    vi.mocked(api.getAdaptivePalette).mockResolvedValueOnce(tokens("#335577"));
    useApp.setState({ backgroundUrl: "http://bg.localhost/壁纸.png" });
    void useApp.getState().setPaletteMode("custom");
    const custom = useApp.getState().setCustomPalette("#FFFF00");
    void useApp.getState().setPaletteMode("auto");
    await vi.advanceTimersByTimeAsync(0);
    finish(tokens("#887722"));
    await expect(custom).resolves.toBe(false);
    expect(useApp.getState()).toMatchObject({ paletteSource: "image", customPaletteHex: null, palette: { brand: "#335577" } });
  });

  it("关窗等待主色计算并写入最终色值", async () => {
    let 完成!: (value: PaletteTokens) => void;
    vi.mocked(api.paletteFromAccent).mockReturnValueOnce(new Promise((resolve) => { 完成 = resolve; }));
    const 模式 = useApp.getState().setPaletteMode("custom");
    const 修改 = useApp.getState().setCustomPalette("#123ABC");
    expect(pendingSaveState().hasPending).toBe(true);
    const 刷盘 = useApp.getState().flushConfig();
    完成(tokens("#123ABC"));
    await expect(修改).resolves.toBe(true);
    await Promise.all([模式, 刷盘]);
    expect(vi.mocked(api.saveConfig).mock.calls.at(-1)?.[0].ui).toMatchObject({ palette_mode: "custom", custom_palette_hex: "#123ABC" });
    expect(pendingSaveState().hasPending).toBe(false);
  });
});

describe("十三套皮肤", () => {
  const 全部 = [
    "void", "graphite", "harbor", "moss", "clay", "carbon", "aurora",
    "paper", "frost", "blush", "cream", "lavender", "sakura",
  ] as const satisfies readonly Skin[];

  it.each(全部)("%s 在 DOM、状态和落盘中一致", async (皮肤) => {
    const 原背景 = structuredClone(useApp.getState().config!.ui.background);
    const 切换 = useApp.getState().setSkin(皮肤);

    // 立即生效：DOM 先改，不等落盘
    expect(document.documentElement.dataset.skin).toBe(皮肤);
    expect(useApp.getState().config?.ui.skin).toBe(皮肤);

    await vi.advanceTimersByTimeAsync(300);
    await 切换;

    expect(api.saveConfig).toHaveBeenCalledWith(
      expect.objectContaining({ ui: expect.objectContaining({ skin: 皮肤 }) }),
    );
    // 换皮肤不得动背景与密度
    expect(useApp.getState().config?.ui.background).toEqual(原背景);
    expect(useApp.getState().config?.ui.density).toBe("comfortable");
  });

  /*
   * ⚠ 这条守的是「皮肤自带明暗归属」。
   *
   * 皮肤是整套配色，选了浅色皮肤而主题还停在深色，会得到
   * 深色标题栏 + 浅色内容区这种只坏一半的界面。所以 setSkin 必须
   * 把 theme 一起拨过去。判断依据与 Rust `Skin::is_light()` 一致：
    * 七套深色、六套浅色。
   */
  it.each(全部)("%s 会把明暗主题同步到该皮肤的归属", async (皮肤) => {
    const 期望 = ["paper", "frost", "blush", "cream", "lavender", "sakura"].includes(皮肤) ? "light" : "dark";
    const 切换 = useApp.getState().setSkin(皮肤);
    await vi.advanceTimersByTimeAsync(300);
    await 切换;

    expect(useApp.getState().config?.ui.theme).toBe(期望);
    expect(document.documentElement.classList.contains("light")).toBe(期望 === "light");
    // 落盘的也是同一个值
    expect(api.saveConfig).toHaveBeenCalledWith(
      expect.objectContaining({ ui: expect.objectContaining({ theme: 期望 }) }),
    );
  });

  it("换皮肤会撤回上一套配色与字色采样", async () => {
    document.documentElement.style.setProperty("--color-brand", "#123456");
    document.documentElement.style.setProperty("--app-ink", "#FFFFFF");
    const 切换 = useApp.getState().setSkin("blush");

    // 旧配色属于上一套皮肤，必须当场撤掉
    expect(document.documentElement.style.getPropertyValue("--color-brand")).toBe("");
    expect(document.documentElement.style.getPropertyValue("--app-ink")).toBe("");

    await vi.advanceTimersByTimeAsync(300);
    await 切换;
    expect(useApp.getState().palette).toBeNull();
  });
});

describe("固定毛玻璃", () => {
  it("不再暴露可切换材质、玻璃和轻量的动作", () => {
    expect(useApp.getState()).not.toHaveProperty("setMaterial");
    expect(useApp.getState()).not.toHaveProperty("setGlass");
    expect(useApp.getState()).not.toHaveProperty("setLightweight");
  });

  it("旧外观值与卡片极值不能经通用保存重新启用，壁纸不变", async () => {
    const 背景 = structuredClone(useApp.getState().config!.ui.background);
    const 修改 = useApp.getState().patchConfig((c) => {
      c.ui.material = "liquid";
      c.ui.glass = false;
      c.ui.lightweight = true;
      c.ui.background.blur = 1;
      c.ui.background.card_opacity = 0;
    });
    expect(useApp.getState().config!.ui).toMatchObject({ material: "frosted", glass: true, lightweight: false, background: 背景 });
    await vi.advanceTimersByTimeAsync(300);
    await 修改;
    expect(api.saveConfig).toHaveBeenCalledWith(expect.objectContaining({ ui: expect.objectContaining({ material: "frosted", glass: true, lightweight: false, background: 背景 }) }));
  });

  it("换皮肤从旧配置恢复固定毛玻璃并清除轻量属性", async () => {
    useApp.setState((state) => ({ config: { ...state.config!, ui: { ...state.config!.ui, material: "liquid", glass: false, lightweight: true } } }));
    document.documentElement.dataset.lightweight = "true";
    const 修改 = useApp.getState().setSkin("frost");
    expect(document.documentElement.dataset.material).toBe("frosted");
    expect(document.documentElement.classList.contains("panel-glass")).toBe(true);
    expect(document.documentElement.dataset.lightweight).toBeUndefined();
    await vi.advanceTimersByTimeAsync(300);
    await 修改;
    expect(useApp.getState().config!.ui).toMatchObject({ material: "frosted", glass: true, lightweight: false });
  });
});

describe("全窗口文字颜色", () => {
  it("跟随最新背景采样在黑白之间切换，清除采样后回到主题", async () => {
    vi.mocked(api.getAdaptiveText).mockResolvedValueOnce(文字结果);
    await useApp.getState().refreshAdaptiveTextOnly();
    expect(document.documentElement.dataset.globalInk).toBe("black");

    vi.mocked(api.getAdaptiveText).mockResolvedValueOnce({ ...文字结果, tone: "on-dark" });
    await useApp.getState().refreshAdaptiveTextOnly();
    expect(document.documentElement.dataset.globalInk).toBe("white");

    await useApp.getState().refreshAdaptiveTextOnly();
    expect(document.documentElement.dataset.globalInk).toBeUndefined();
  });
});

describe("保存失败回滚", () => {
  it("皮肤保存失败时 DOM 和选中值一起退回原皮肤", async () => {
    vi.mocked(api.saveConfig).mockRejectedValueOnce(new Error("磁盘不可写"));
    const 切换 = useApp.getState().setSkin("blush");
    await vi.advanceTimersByTimeAsync(300);
    await 切换;

    expect(useApp.getState().config?.ui.skin).toBe("paper");
    expect(document.documentElement.dataset.skin).toBe("paper");
  });


});

describe("快速连切", () => {
  it("连切皮肤只落盘最后一个，且不改壁纸", async () => {
    const 待完成 = ["blush", "frost", "harbor"].map((皮肤) =>
      useApp.getState().setSkin(皮肤 as Skin),
    );
    await vi.advanceTimersByTimeAsync(300);
    await Promise.all(待完成);

    expect(api.saveConfig).toHaveBeenCalledTimes(1);
    expect(document.documentElement.dataset.skin).toBe("harbor");
    expect(useApp.getState().config?.ui.background.file).toBe("壁纸.png");
  });
});


describe("视觉生命周期隔离", () => {
  it("隐藏时不发采样请求，隐藏前的迟到结果不能落到界面", async () => {
    let finish!: (value: typeof 文字结果) => void;
    vi.mocked(api.getAdaptiveText).mockReturnValueOnce(new Promise((resolve) => { finish = resolve; }));
    const sampling = useApp.getState().refreshAdaptiveTextOnly();
    vi.spyOn(document, "visibilityState", "get").mockReturnValue("hidden");
    const stop = startVisualLifecycle({});
    try {
      finish(文字结果); await sampling;
      await useApp.getState().refreshAdaptiveTextOnly();
      await useApp.getState().refreshBackground();
      expect(api.getAdaptiveText).toHaveBeenCalledTimes(1);
      expect(useApp.getState().adaptiveText).toBeNull();
      expect(document.documentElement.dataset.globalInk).toBeUndefined();
    } finally { stop(); vi.restoreAllMocks(); }
  });
});
