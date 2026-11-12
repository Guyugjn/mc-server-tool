/** 皮肤、材质与玻璃开关的即时反馈、配置持久化及异步文字采样隔离。 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Material, Skin } from "../lib/types";

vi.mock("../lib/bridge", () => ({
  IN_TAURI: true,
  saveConfig: vi.fn(async () => {}),
  getAdaptiveText: vi.fn(async () => null),
  formatUserError: (error: unknown) => error instanceof Error ? error.message : String(error),
}));

import * as api from "../lib/bridge";
import { clearConfigSaveError, useApp } from "./app";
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
    adaptiveText: null,
    configError: null,
  });
});

afterEach(async () => {
  await useApp.getState().flushConfig();
  vi.useRealTimers();
});

describe("十套皮肤", () => {
  const 全部 = [
    "graphite", "harbor", "moss", "clay", "carbon",
    "paper", "frost", "blush", "cream", "lavender",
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
   * 前五套深色、后五套浅色。
   */
  it.each(全部)("%s 会把明暗主题同步到该皮肤的归属", async (皮肤) => {
    const 期望 = ["paper", "frost", "blush", "cream", "lavender"].includes(皮肤) ? "light" : "dark";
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

describe("玻璃材质", () => {
  it.each<Material>(["frosted", "liquid"])("%s 在 DOM 与落盘中一致", async (材质) => {
    const 切换 = useApp.getState().setMaterial(材质);
    expect(document.documentElement.dataset.material).toBe(材质);
    expect(useApp.getState().config?.ui.material).toBe(材质);

    await vi.advanceTimersByTimeAsync(300);
    await 切换;

    expect(api.saveConfig).toHaveBeenCalledWith(
      expect.objectContaining({ ui: expect.objectContaining({ material: 材质 }) }),
    );
  });

  it("材质不动玻璃开关，也不重算字色", async () => {
    const 切换 = useApp.getState().setMaterial("liquid");
    await vi.advanceTimersByTimeAsync(300);
    await 切换;

    expect(useApp.getState().config?.ui.glass).toBe(true);
    expect(document.documentElement.classList.contains("panel-glass")).toBe(true);
    // 材质只影响模糊与高光，不该触发壁纸采样
    expect(api.getAdaptiveText).not.toHaveBeenCalled();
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

describe("玻璃开关", () => {
  it("关掉玻璃后 DOM 不再有 panel-glass，但材质保留", async () => {
    const 切换 = useApp.getState().setGlass(false);
    expect(document.documentElement.classList.contains("panel-glass")).toBe(false);
    // ⚠ 这是本轮最关键的一条：关玻璃**不得**顺手把材质也改掉
    expect(document.documentElement.dataset.material).toBe("frosted");
    expect(useApp.getState().config?.ui.material).toBe("frosted");

    await vi.advanceTimersByTimeAsync(300);
    await 切换;

    expect(useApp.getState().config?.ui.glass).toBe(false);
    expect(api.saveConfig).toHaveBeenCalledWith(
      expect.objectContaining({ ui: expect.objectContaining({ glass: false }) }),
    );
  });

  it("关掉玻璃立即清除自适应字色与低对比度标记", async () => {
    document.documentElement.style.setProperty("--app-ink", "#FFFFFF");
    document.documentElement.classList.add("adaptive-text", "ink-contrast-low");
    const 切换 = useApp.getState().setGlass(false);

    expect(document.documentElement.style.getPropertyValue("--app-ink")).toBe("");
    expect(document.documentElement.classList.contains("ink-contrast-low")).toBe(false);

    await vi.advanceTimersByTimeAsync(300);
    await 切换;
    // 纯色界面不读壁纸
    expect(api.getAdaptiveText).not.toHaveBeenCalled();
  });

  it("重新打开玻璃后材质仍是之前挑的那档", async () => {
    const 关 = useApp.getState().setGlass(false);
    await vi.advanceTimersByTimeAsync(300);
    await 关;

     const 换材质 = useApp.getState().setMaterial("liquid");
    await vi.advanceTimersByTimeAsync(300);
    await 换材质;

     const 开 = useApp.getState().setGlass(true);
    await vi.advanceTimersByTimeAsync(300);
    await 开;

    expect(document.documentElement.classList.contains("panel-glass")).toBe(true);
    expect(document.documentElement.dataset.material).toBe("liquid");
    expect(useApp.getState().config?.ui.material).toBe("liquid");
  });

  it("旧玻璃字色请求晚到不能覆盖纯色界面", async () => {
    let 完成!: (value: typeof 文字结果) => void;
    vi.mocked(api.getAdaptiveText).mockReturnValueOnce(new Promise((resolve) => { 完成 = resolve; }));
    const 旧采样 = useApp.getState().refreshAdaptiveTextOnly();
    const 切换 = useApp.getState().setGlass(false);
    完成(文字结果);
    await 旧采样;
    await vi.advanceTimersByTimeAsync(300);
    await 切换;
    expect(useApp.getState().adaptiveText).toBeNull();
    expect(document.documentElement.style.getPropertyValue("--app-ink")).toBe("");
  });
});

describe("保存失败回滚", () => {
  it("材质保存失败时 DOM 和选中值一起退回原材质", async () => {
    vi.mocked(api.saveConfig).mockRejectedValueOnce(new Error("磁盘不可写"));
    const 切换 = useApp.getState().setMaterial("liquid");
    await vi.advanceTimersByTimeAsync(300);
    await 切换;

    expect(useApp.getState().config?.ui.material).toBe("frosted");
    expect(document.documentElement.dataset.material).toBe("frosted");
    expect(useApp.getState().configError).toBe("磁盘不可写");
  });

  it("皮肤保存失败时 DOM 和选中值一起退回原皮肤", async () => {
    vi.mocked(api.saveConfig).mockRejectedValueOnce(new Error("磁盘不可写"));
    const 切换 = useApp.getState().setSkin("blush");
    await vi.advanceTimersByTimeAsync(300);
    await 切换;

    expect(useApp.getState().config?.ui.skin).toBe("paper");
    expect(document.documentElement.dataset.skin).toBe("paper");
  });

  it("玻璃保存失败时 DOM 和选中值一起退回开", async () => {
    vi.mocked(api.saveConfig).mockRejectedValueOnce(new Error("磁盘不可写"));
    const 切换 = useApp.getState().setGlass(false);
    await vi.advanceTimersByTimeAsync(300);
    await 切换;

    expect(useApp.getState().config?.ui.glass).toBe(true);
    expect(document.documentElement.classList.contains("panel-glass")).toBe(true);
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


describe("轻量模式", () => {
  it("持久化轻量开关但保留壁纸、玻璃、材质，换皮肤也不覆盖独立选择", async () => {
    const before = structuredClone(useApp.getState().config!.ui);
    const enable = useApp.getState().setLightweight(true);
    expect(document.documentElement.dataset.lightweight).toBe("true");
    expect(useApp.getState().config!.ui).toMatchObject({ lightweight: true, glass: before.glass, material: before.material, background: before.background });
    await vi.advanceTimersByTimeAsync(300); await enable;
    expect(api.saveConfig).toHaveBeenCalledWith(expect.objectContaining({ ui: expect.objectContaining({ lightweight: true }) }));
    const material = useApp.getState().setMaterial("liquid");
    await vi.advanceTimersByTimeAsync(300); await material;
    const glass = useApp.getState().setGlass(false);
    await vi.advanceTimersByTimeAsync(300); await glass;
    const skin = useApp.getState().setSkin("carbon");
    await vi.advanceTimersByTimeAsync(300); await skin;
    expect(useApp.getState().config!.ui).toMatchObject({ lightweight: true, glass: false, material: "liquid", background: before.background });
    expect(document.documentElement.dataset.material).toBe("liquid");
    const disable = useApp.getState().setLightweight(false);
    expect(document.documentElement.dataset.lightweight).toBeUndefined();
    await vi.advanceTimersByTimeAsync(300); await disable;
  });

  it("轻量开关写盘失败时DOM与配置一起回滚", async () => {
    vi.mocked(api.saveConfig).mockRejectedValueOnce(new Error("磁盘不可写"));
    const change = useApp.getState().setLightweight(true);
    await vi.advanceTimersByTimeAsync(300); await change;
    expect(useApp.getState().config!.ui.lightweight).toBe(false);
    expect(document.documentElement.dataset.lightweight).toBeUndefined();
  });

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
