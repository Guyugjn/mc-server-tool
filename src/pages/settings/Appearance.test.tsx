/** 外观设置的皮肤入口、完整图片预览与壁纸参数。 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { readFileSync } from "node:fs";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { isLightSkin } from "../../lib/skins";
import type { BackgroundFit, Skin } from "../../lib/types";

vi.mock("../../lib/bridge", () => ({
  IN_TAURI: false,
  saveConfig: vi.fn(async () => {}),
  paletteFromAccent: vi.fn(async (hex: string) => ({
    brand: hex === "#123ABC" ? "#234BCD" : hex,
    brandSolid: "#111111", brandHover: "#222222", brandDim: "#333333",
    canvas: "#FFFFFF", surface: "#FFFFFF", surfaceRaised: "#FFFFFF", line: "#111111",
  })),
  formatUserError: (error: unknown) => String(error),
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));

import { paletteFromAccent } from "../../lib/bridge";
import { useApp } from "../../store/app";
import { AppearanceSettings } from "./Appearance";

function 准备配置(皮肤: Skin = "paper") {
  useApp.setState({
    config: {
      ui: {
        theme: isLightSkin(皮肤) ? "light" : "dark", density: "comfortable",
        skin: 皮肤,
        background: { enabled: true, file: "壁纸.png", fit: "cover", dim: 0.28, opacity: 0.85, backdrop_blur: 0 },
      }, overrides: [],
    } as never,
    appInfo: null, selfCheck: null, palette: null, paletteMode: "auto", paletteSource: "default",
    customPaletteHex: null, backgroundUrl: null,
  });
}

beforeEach(() => {
  vi.useFakeTimers();
  vi.stubGlobal("ResizeObserver", class {
    observe() {}
    unobserve() {}
    disconnect() {}
  });
  vi.mocked(paletteFromAccent).mockClear();
  准备配置();
});
afterEach(async () => {
  cleanup();
  await useApp.getState().flushConfig();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe("启动器风外观布局", () => {
  it("外观专属根类隔离样式，设置区不再套卡片", () => {
    const { container } = render(<AppearanceSettings />);
    const 根 = container.querySelector(".appearance-settings");
    expect(根).toBeTruthy();
    expect(根?.querySelectorAll(".appearance-section")).toHaveLength(4);
    expect(根?.querySelectorAll(".card-module")).toHaveLength(0);
    expect(根?.querySelectorAll(".appearance-setting-rows > .appearance-setting-row")).toHaveLength(2);
    expect(根?.querySelectorAll(".appearance-slider-group")).toHaveLength(1);
    expect(根?.querySelector(".appearance-notes")?.textContent).toContain("紧凑布局");
  });

  it("十三套皮肤各有完整工作台缩略，装饰不进入读屏名称", () => {
    const { container } = render(<AppearanceSettings />);
    const 预览 = container.querySelectorAll(".skin-preview");
    expect(预览).toHaveLength(13);
    for (const 项 of 预览) {
      expect(项.getAttribute("aria-hidden")).toBe("true");
      expect(项.querySelectorAll(".skin-preview-nav-item")).toHaveLength(3);
      expect(项.querySelector(".skin-preview-world")).toBeTruthy();
      expect(项.querySelector(".skin-preview-instance")).toBeTruthy();
      expect(项.querySelector(".skin-preview-accent")).toBeTruthy();
      expect(项.textContent).toBe("");
    }
  });

  it("布局与比例设置保持说明和选中语义，默认仍为紧凑100%", () => {
    render(<AppearanceSettings />);
    const 布局 = screen.getByRole("group", { name: "布局大小" });
    const 比例 = screen.getByRole("group", { name: "界面大小" });
    expect(布局.closest(".appearance-setting-row")?.textContent).toContain("紧凑");
    expect(比例.closest(".appearance-setting-row")?.textContent).toContain("当前界面大小：100%");
    expect(within(布局).getByRole("button", { name: "紧凑布局" }).getAttribute("aria-pressed")).toBe("true");
    expect(within(比例).getByRole("button", { name: "100%" }).getAttribute("aria-pressed")).toBe("true");
  });
});

describe("整体界面大小", () => {
  it("旧配置默认100%，六档比例可选并显示当前值", () => {
    render(<AppearanceSettings />);
    const 分组=screen.getByRole("group",{name:"界面大小"});
    expect(within(分组).getAllByRole("button").map(项=>项.textContent)).toEqual(["75%","80%","90%","100%","110%","125%"]);
    expect(within(分组).getByRole("button",{name:"100%"}).getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByText("当前界面大小：100%")).toBeTruthy();
  });
  it("选择比例与恢复默认均调用真实设置动作", async () => {
    const 原动作=useApp.getState().setUiScale;
    const 设置=vi.fn(async()=>{});useApp.setState({setUiScale:设置});
    try {
      render(<AppearanceSettings />);
      fireEvent.click(screen.getByRole("button",{name:"80%"}));
      fireEvent.click(screen.getByRole("button",{name:"恢复 100%"}));
      expect(设置.mock.calls).toEqual([[80],[100]]);
    } finally {cleanup();useApp.setState({setUiScale:原动作});}
  });
  it("默认选中紧凑布局，可主动切换标准布局",()=>{
    const 原动作=useApp.getState().setCompactLayout;const 设置=vi.fn(async()=>{});useApp.setState({setCompactLayout:设置});
    try {render(<AppearanceSettings />);expect(screen.getByRole('button',{name:'紧凑布局'}).getAttribute('aria-pressed')).toBe('true');fireEvent.click(screen.getByRole('button',{name:'标准布局'}));expect(设置).toHaveBeenCalledWith(false);}
    finally {cleanup();useApp.setState({setCompactLayout:原动作});}
  });
  it("原生应用失败通知用户而不是静默忽略", async()=>{
    const 原动作=useApp.getState().setUiScale;const 原通知=useApp.getState().notify;
    const 错误=vi.fn();useApp.setState({setUiScale:vi.fn(async()=>{throw Error("缩放失败");}),notify:{...原通知,error:错误}});
    try {render(<AppearanceSettings />);await act(async()=>fireEvent.click(screen.getByRole("button",{name:"80%"})));expect(错误).toHaveBeenCalledWith(expect.stringContaining("界面大小调整失败"));}
    finally {cleanup();useApp.setState({setUiScale:原动作,notify:原通知});}
  });
});

describe("背景预览与提示", () => {
  it("预览使用中性不透明固定画布与contain图片，窄窗尺寸受容器约束", () => {
    const 样式 = readFileSync("src/pages/settings/launcher-appearance.css", "utf8");
    const 画布 = 样式.match(/\.appearance-background-preview\s*\{([^}]+)\}/)?.[1] ?? "";
    const 图片 = 样式.match(/\.appearance-background-image\s*\{([^}]+)\}/)?.[1] ?? "";
    expect(画布).toContain("height: 208px");
    expect(画布).toContain("width: 100%");
    expect(画布).toContain("min-width: 0");
    expect(画布).toContain("background: #e5e5e5");
    expect(画布).toContain("isolation: isolate");
    expect(图片).toContain("object-fit: contain");
    expect(图片).toContain("height: 100%");
    expect(样式).not.toMatch(/material-option|material-preview|appearance-glass|appearance-lightweight/);
  });

  it.each<BackgroundFit>(["cover", "contain", "tile", "stretch"])("%s 铺排不改变预览原图，也不使用裁切背景", (铺排) => {
    const 配置 = useApp.getState().config!;
    useApp.setState({
      config: { ...配置, ui: { ...配置.ui, background: { ...配置.ui.background, fit: 铺排 } } },
      backgroundUrl: "http://bg.localhost/壁纸.png",
    });
    render(<AppearanceSettings />);
    const 预览 = screen.getByTestId("background-preview");
    const 图片 = within(预览).getByRole("img", { name: "自定义背景" });
    expect(图片.getAttribute("src")).toBe("http://bg.localhost/壁纸.png");
    expect(图片.classList.contains("appearance-background-image")).toBe(true);
    expect(预览.style.backgroundImage).toBe("");
    expect(预览.style.backgroundSize).toBe("");
  });

  it("真实图片加载完成后结束等待，失败时明确反馈而不是空白", () => {
    useApp.setState({ backgroundUrl: "http://bg.localhost/壁纸.png" });
    render(<AppearanceSettings />);
    const 预览 = screen.getByTestId("background-preview");
    const 图片 = within(预览).getByRole("img");
    expect(预览.getAttribute("aria-busy")).toBe("true");
    fireEvent.load(图片);
    expect(预览.getAttribute("aria-busy")).toBe("false");
    fireEvent.error(图片);
    expect(screen.getByRole("alert").textContent).toContain("无法读取背景图");
    expect(within(预览).queryByRole("img")).toBeNull();
  });

  it("换图后重置上张图片的失败状态并重新等待加载", () => {
    useApp.setState({ backgroundUrl: "http://bg.localhost/旧图.png" });
    render(<AppearanceSettings />);
    fireEvent.error(screen.getByRole("img", { name: "自定义背景" }));
    expect(screen.getByRole("alert")).toBeTruthy();
    act(() => useApp.setState({ backgroundUrl: "http://bg.localhost/新图.png" }));
    expect(screen.queryByRole("alert")).toBeNull();
    const 图片 = screen.getByRole("img", { name: "自定义背景" });
    expect(图片.getAttribute("src")).toContain("新图.png");
    expect(screen.getByTestId("background-preview").getAttribute("aria-busy")).toBe("true");
    fireEvent.load(图片);
    expect(screen.getByTestId("background-preview").getAttribute("aria-busy")).toBe("false");
  });

  it("关闭背景时仍完整预览图片，状态说明放在图外且没有遮罩", () => {
    const 配置 = useApp.getState().config!;
    useApp.setState({ config: { ...配置, ui: { ...配置.ui, background: { ...配置.ui.background, enabled: false } } }, backgroundUrl: "http://bg.localhost/壁纸.png" });
    render(<AppearanceSettings />);
    const 预览 = screen.getByTestId("background-preview");
    expect(within(预览).getByRole("img")).toBeTruthy();
    expect(预览.contains(screen.getByText(/背景图已关闭/))).toBe(false);
    expect(预览.querySelector(".absolute")).toBeNull();
    fireEvent.error(within(预览).getByRole("img"));
    expect(screen.getByRole("alert").textContent).toContain("无法读取背景图");
  });

  it("未选图片时只显示空状态", () => {
    const 配置 = useApp.getState().config!;
    useApp.setState({ config: { ...配置, ui: { ...配置.ui, background: { ...配置.ui.background, file: null, enabled: false } } } });
    render(<AppearanceSettings />);
    expect(screen.getByText("尚未选择图片")).toBeTruthy();
    expect(screen.queryByText(/无法读取背景图/)).toBeNull();
  });

  it("关闭背景且地址为空时，不误报图片读取失败", () => {
    const 配置 = useApp.getState().config!;
    useApp.setState({ config: { ...配置, ui: { ...配置.ui, background: { ...配置.ui.background, enabled: false } } } });
    render(<AppearanceSettings />);
    expect(screen.getByText(/背景图已关闭/)).toBeTruthy();
    expect(screen.queryByText(/无法读取背景图/)).toBeNull();
    expect(screen.queryByText("尚未选择图片")).toBeNull();
  });

  it("背景开启但地址不可用时提示重新选择", () => {
    render(<AppearanceSettings />);
    expect(screen.getByText(/无法读取背景图/)).toBeTruthy();
    expect(screen.queryByText("尚未选择图片")).toBeNull();
  });

  it("移除背景保存失败时通知用户并保留原配置", async () => {
    const 原选择背景 = useApp.getState().chooseBackground;
    const 原通知 = useApp.getState().notify;
    const 选择背景 = vi.fn(async () => { throw new Error("磁盘不可写"); });
    const 错误通知 = vi.fn();
    useApp.setState({ chooseBackground: 选择背景, notify: { ...原通知, error: 错误通知 } });
    try {
      render(<AppearanceSettings />);
      await act(async () => {
        fireEvent.click(screen.getByRole("button", { name: "移除背景" }));
      });
      expect(选择背景).toHaveBeenCalledWith("");
      expect(错误通知).toHaveBeenCalledOnce();
      expect(错误通知).toHaveBeenCalledWith(expect.stringContaining("磁盘不可写"));
      expect(useApp.getState().config?.ui.background.file).toBe("壁纸.png");
    } finally {
      cleanup();
      useApp.setState({ chooseBackground: 原选择背景, notify: 原通知 });
    }
  });

  it("恢复默认观感使用新的背景默认值", () => {
    const 原更新背景 = useApp.getState().updateBackground;
    const 更新背景 = vi.fn(async () => {});
    useApp.setState({ updateBackground: 更新背景 });
    render(<AppearanceSettings />);
    fireEvent.click(screen.getByRole("button", { name: "恢复默认观感" }));
    expect(更新背景).toHaveBeenCalledWith({ fit: "cover", dim: 0.1, opacity: 1, backdrop_blur: 0 });
    cleanup();
    useApp.setState({ updateBackground: 原更新背景 });
  });
});

describe("皮肤设置", () => {
  it("呈现十三套皮肤，每项都有可读说明", () => {
    render(<AppearanceSettings />);
    const 皮肤组 = screen.getByRole("group", { name: "皮肤" });
    const 选项 = Array.from(皮肤组.querySelectorAll('input[name="skin"]')) as HTMLInputElement[];
    expect(选项).toHaveLength(13);
    for (const 输入 of 选项) {
      const 说明 = 输入.getAttribute("aria-describedby");
      expect(说明).toMatch(/^skin-/);
      // 说明文字必须真的存在且非空，否则读屏用户听到的是一片空白
      expect(document.getElementById(说明!)?.textContent?.trim()).toBeTruthy();
    }
  });

  it("深色七套与浅色六套，不再显示独立明暗切换", () => {
    render(<AppearanceSettings />);
    const 黑色系 = screen.getByRole("group", { name: "黑色系" });
    const 白色系 = screen.getByRole("group", { name: "白色系" });
    expect(within(黑色系).getAllByRole("radio").map((输入) => (输入 as HTMLInputElement).value))
      .toEqual(["void", "graphite", "harbor", "moss", "clay", "carbon", "aurora"]);
    expect(within(白色系).getAllByRole("radio").map((输入) => (输入 as HTMLInputElement).value))
      .toEqual(["paper", "frost", "blush", "cream", "lavender", "sakura"]);
    expect(within(白色系).getByRole("radio", { name: /砂岩/ })).toBeTruthy();
    expect(within(白色系).getByRole("radio", { name: /浅晶/ })).toBeTruthy();
    expect(screen.queryByText("明暗主题")).toBeNull();
  });

  it("默认选中纸白", () => {
    render(<AppearanceSettings />);
    const 选中 = screen.getByRole("radio", { name: /纸白/ }) as HTMLInputElement;
    expect(选中.checked).toBe(true);
  });

  it("当前皮肤摘要跟随选择；读屏名称不重复朗读说明", () => {
    const { container } = render(<AppearanceSettings />);
    const 摘要 = container.querySelector(".appearance-skin-current");
    expect(摘要?.textContent).toContain("纸白");
    fireEvent.click(screen.getByRole("radio", { name: "夜苔" }));
    expect(摘要?.textContent).toContain("夜苔");
    expect(摘要?.textContent).toContain("林下绿底");
    expect(摘要?.textContent).not.toContain("纸白");
  });

  it.each<Skin>(["void", "graphite", "harbor", "moss", "clay", "carbon", "aurora", "paper", "frost", "blush", "cream", "lavender", "sakura"])(
    "恢复 %s 配置时选中状态准确",
    (皮肤) => {
      准备配置(皮肤);
      render(<AppearanceSettings />);
      const 皮肤组 = screen.getByRole("group", { name: "皮肤" });
      const 选中 = Array.from(
        皮肤组.querySelectorAll('input[name="skin"]'),
      ).filter((输入) => (输入 as HTMLInputElement).checked);
      expect(选中.map((输入) => (输入 as HTMLInputElement).value)).toEqual([皮肤]);
    },
  );

  it("切换十三套皮肤时同时设置对应明暗主题与 DOM 标识", () => {
    render(<AppearanceSettings />);
    const 皮肤组 = screen.getByRole("group", { name: "皮肤" });
    const 选项 = within(皮肤组).getAllByRole("radio") as HTMLInputElement[];
    for (const 输入 of [...选项.filter((项) => !项.checked), ...选项.filter((项) => 项.checked)]) {
      const id = 输入.value as Skin;
      fireEvent.click(输入);
      expect(useApp.getState().config?.ui.skin).toBe(id);
      expect(useApp.getState().config?.ui.theme).toBe(isLightSkin(id) ? "light" : "dark");
      expect(document.documentElement.dataset.skin).toBe(id);
      expect(document.documentElement.classList.contains("light")).toBe(isLightSkin(id));
    }
  });
});

describe("手动配色预览", () => {
  it("已应用色而不是原请求色进入预览，重挂设置仍恢复用户输入色", async () => {
    const { unmount } = render(<AppearanceSettings />);
    expect(screen.getByText("默认配色")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "自定义主色" }));
    const 输入 = screen.getByRole("textbox", { name: "自定义主色" }) as HTMLInputElement;
    fireEvent.change(输入, { target: { value: "#123abc" } });
    await act(async () => { fireEvent.blur(输入); await vi.runAllTimersAsync(); });
    expect(vi.mocked(paletteFromAccent)).toHaveBeenCalledWith("#123ABC");
    expect(输入.value).toBe("#123ABC");
    expect(useApp.getState().config?.ui).toMatchObject({ palette_mode: "custom", custom_palette_hex: "#123ABC" });
    expect(screen.getByText("#234BCD")).toBeTruthy();
    expect(screen.getByText("由你指定")).toBeTruthy();
    expect(document.documentElement.style.getPropertyValue("--color-brand")).toBe("#234BCD");
    unmount();
    render(<AppearanceSettings />);
    expect((screen.getByRole("textbox", { name: "自定义主色" }) as HTMLInputElement).value).toBe("#123ABC");
    expect(screen.getByText("#234BCD")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "使用皮肤配色" }));
    expect(screen.getByText("默认配色")).toBeTruthy();
    expect(screen.queryByText("#234BCD")).toBeNull();
    expect(document.documentElement.style.getPropertyValue("--color-brand")).toBe("");
  });

  it("格式无效不发送请求，计算失败保留已应用配色并允许重试", async () => {
    const 原通知 = useApp.getState().notify;
    const 错误 = vi.fn();
    useApp.setState({ notify: { ...原通知, error: 错误 } });
    try {
      render(<AppearanceSettings />);
      fireEvent.click(screen.getByRole("button", { name: "自定义主色" }));
      const 输入 = screen.getByRole("textbox", { name: "自定义主色" }) as HTMLInputElement;
      fireEvent.change(输入, { target: { value: "不是色值" } });
      fireEvent.blur(输入);
      expect(输入.getAttribute("aria-invalid")).toBe("true");
      expect(vi.mocked(paletteFromAccent)).not.toHaveBeenCalled();
      fireEvent.change(输入, { target: { value: "#123abc" } });
      await act(async () => { fireEvent.blur(输入); });
      vi.mocked(paletteFromAccent).mockRejectedValueOnce(new Error("读取失败"));
      fireEvent.change(输入, { target: { value: "#998877" } });
      await act(async () => { fireEvent.blur(输入); });
      expect(输入.value).toBe("#998877");
      expect(screen.getByText("#234BCD")).toBeTruthy();
      expect(错误).toHaveBeenCalledWith(expect.stringContaining("未能应用自定义主色"));
      await act(async () => { fireEvent.blur(输入); });
      expect(screen.getByText("#998877")).toBeTruthy();
    } finally {
      act(() => useApp.setState({ notify: 原通知 }));
    }
  });
});

describe("图片参数与皮肤交互", () => {
  it("皮肤单选框相对各自卡片定位并保持可聚焦", () => {
    render(<AppearanceSettings />);
    for (const 输入 of screen.getAllByRole("radio")) {
      const 卡片 = 输入.closest("label");
      expect(卡片?.classList.contains("relative")).toBe(true);
      expect(输入.classList.contains("sr-only")).toBe(true);
      expect(输入.getAttribute("tabindex")).not.toBe("-1");
      (输入 as HTMLInputElement).focus();
      expect(document.activeElement).toBe(输入);
    }
  });

  it("设置含壁纸位置、衬底浓度及图片开关", () => {
    const { container } = render(<AppearanceSettings />);
    expect(screen.getAllByRole("slider")).toHaveLength(4);
    expect(screen.getByRole("button", { name: "居中" }).getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByRole("slider", { name: "内容衬底浓度" }).getAttribute("aria-valuenow")).toBe("80");
    expect(screen.getAllByRole("switch")).toHaveLength(1);
    expect(screen.getByRole("switch", { name: "显示背景图" })).toBeTruthy();
    expect(container.querySelectorAll('.appearance-materials, .appearance-lightweight, input[name="material"]')).toHaveLength(0);
    expect(screen.queryByText("卡片不透明度")).toBeNull();
    expect(screen.queryByText("玻璃模糊")).toBeNull();
  });

  it("更改图片参数和铺排只提交对应字段", async () => {
    const 原动作 = useApp.getState().updateBackground;
    const 更新 = vi.fn(async () => {});
    useApp.setState({ updateBackground: 更新 });
    try {
      render(<AppearanceSettings />);
      const [不透明度, 图片模糊, 压暗] = screen.getAllByRole("slider");
      if (!不透明度 || !图片模糊 || !压暗) throw new Error("缺少壁纸滑块");
      await act(async () => {
        fireEvent.keyDown(不透明度, { key: "Home" });
        fireEvent.keyDown(图片模糊, { key: "End" });
        fireEvent.keyDown(压暗, { key: "Home" });
        fireEvent.click(screen.getByRole("button", { name: "完整显示" }));
        fireEvent.click(screen.getByRole("switch", { name: "显示背景图" }));
      });
      expect(更新.mock.calls).toEqual([[{ opacity: 0 }], [{ backdrop_blur: 1 }], [{ dim: 0 }], [{ fit: "contain" }], [{ enabled: false }]]);
    } finally { cleanup(); useApp.setState({ updateBackground: 原动作 }); }
  });

  it("图片参数保存失败仍通知用户", async () => {
    const 原动作 = useApp.getState().updateBackground;
    const 原通知 = useApp.getState().notify;
    const 错误 = vi.fn();
    useApp.setState({ updateBackground: vi.fn(async () => { throw new Error("保存失败"); }), notify: { ...原通知, error: 错误 } });
    try {
      render(<AppearanceSettings />);
      await act(async () => fireEvent.click(screen.getByRole("switch", { name: "显示背景图" })));
      expect(错误).toHaveBeenCalledWith(expect.stringContaining("保存失败"));
    } finally { cleanup(); useApp.setState({ updateBackground: 原动作, notify: 原通知 }); }
  });
});
