/** 外观设置的皮肤入口、材质入口、选中态与关闭玻璃后的参数可见性。 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import type { BackgroundFit, Material, Skin } from "../../lib/types";

vi.mock("../../lib/bridge", () => ({
  IN_TAURI: false,
  saveConfig: vi.fn(async () => {}),
  formatUserError: (error: unknown) => String(error),
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));

import { useApp } from "../../store/app";
import { AppearanceSettings } from "./Appearance";

function 准备配置(皮肤: Skin = "paper", 材质: Material = "frosted", 玻璃 = true) {
  useApp.setState({
    config: {
      ui: {
        theme: "light", density: "comfortable",
        skin: 皮肤, material: 材质, glass: 玻璃,
        background: { enabled: true, file: "壁纸.png", fit: "cover", dim: 0.28, blur: 0.12, opacity: 0.85, card_opacity: 0.62, backdrop_blur: 0 },
      }, overrides: [],
    } as never,
    appInfo: null, selfCheck: null, palette: null, backgroundUrl: null,
  });
}

beforeEach(() => {
  vi.useFakeTimers();
  vi.stubGlobal("ResizeObserver", class {
    observe() {}
    unobserve() {}
    disconnect() {}
  });
  准备配置();
});
afterEach(async () => {
  cleanup();
  await useApp.getState().flushConfig();
  vi.useRealTimers();
  vi.unstubAllGlobals();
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
  it.each<[BackgroundFit, string, string]>([
    ["cover", "cover", "no-repeat"],
    ["contain", "contain", "no-repeat"],
    ["tile", "auto", "repeat"],
    ["stretch", "100% 100%", "no-repeat"],
  ])("%s 铺排与实际背景使用相同尺寸和重复方式", (铺排, 尺寸, 重复) => {
    const 配置 = useApp.getState().config!;
    useApp.setState({
      config: { ...配置, ui: { ...配置.ui, background: { ...配置.ui.background, fit: 铺排 } } },
      backgroundUrl: "http://bg.localhost/壁纸.png",
    });
    render(<AppearanceSettings />);
    const 预览 = screen.getByTestId("background-preview");
    expect(预览.style.backgroundSize).toBe(尺寸);
    expect(预览.style.backgroundRepeat).toBe(重复);
    expect(预览.style.backgroundPosition).toBe("center");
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

  it("纯色模式提示背景被隐藏，不清除已选图片", () => {
    准备配置("paper", "frosted", false);
    useApp.setState({ backgroundUrl: "http://bg.localhost/壁纸.png" });
    render(<AppearanceSettings />);
    expect(screen.getByText(/纯色界面会隐藏背景图/)).toBeTruthy();
    expect(useApp.getState().config?.ui.background.file).toBe("壁纸.png");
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
    expect(更新背景).toHaveBeenCalledWith({ dim: 0.1, blur: 0.12, opacity: 1, backdrop_blur: 0, card_opacity: 0.62 });
    cleanup();
    useApp.setState({ updateBackground: 原更新背景 });
  });
});

describe("皮肤设置", () => {
  it("呈现十套皮肤，每项都有可读说明", () => {
    render(<AppearanceSettings />);
    const 皮肤组 = screen.getByRole("group", { name: "皮肤" });
    const 选项 = Array.from(皮肤组.querySelectorAll('input[name="skin"]')) as HTMLInputElement[];
    expect(选项).toHaveLength(10);
    for (const 输入 of 选项) {
      const 说明 = 输入.getAttribute("aria-describedby");
      expect(说明).toMatch(/^skin-/);
      // 说明文字必须真的存在且非空，否则读屏用户听到的是一片空白
      expect(document.getElementById(说明!)?.textContent?.trim()).toBeTruthy();
    }
  });

  it("黑色系与白色系各五套，不再显示独立明暗切换", () => {
    render(<AppearanceSettings />);
    const 黑色系 = screen.getByRole("group", { name: "黑色系" });
    const 白色系 = screen.getByRole("group", { name: "白色系" });
    expect(within(黑色系).getAllByRole("radio").map((输入) => (输入 as HTMLInputElement).value))
      .toEqual(["graphite", "harbor", "moss", "clay", "carbon"]);
    expect(within(白色系).getAllByRole("radio").map((输入) => (输入 as HTMLInputElement).value))
      .toEqual(["paper", "frost", "blush", "cream", "lavender"]);
    expect(within(白色系).getByRole("radio", { name: /砂岩/ })).toBeTruthy();
    expect(within(白色系).getByRole("radio", { name: /浅晶/ })).toBeTruthy();
    expect(screen.queryByText("明暗主题")).toBeNull();
  });

  it("默认选中纸白", () => {
    render(<AppearanceSettings />);
    const 选中 = screen.getByRole("radio", { name: /纸白/ }) as HTMLInputElement;
    expect(选中.checked).toBe(true);
  });

  it.each<Skin>(["graphite", "harbor", "moss", "clay", "carbon", "paper", "frost", "blush", "cream", "lavender"])(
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

  it("点选皮肤会立刻落到状态上", () => {
    render(<AppearanceSettings />);
    fireEvent.click(screen.getByRole("radio", { name: /冰湾/ }));
    expect(useApp.getState().config?.ui.skin).toBe("frost");
  });
});

describe("玻璃材质设置", () => {
  it("皮肤与材质单选框相对各自卡片定位并保持可聚焦", () => {
    render(<AppearanceSettings />);
    for (const 输入 of screen.getAllByRole("radio")) {
      if (!["skin", "material"].includes((输入 as HTMLInputElement).name)) continue;
      const 卡片 = 输入.closest("label");
      expect(卡片?.classList.contains("relative")).toBe(true);
      expect(输入.classList.contains("sr-only")).toBe(true);
      expect(输入.getAttribute("tabindex")).not.toBe("-1");
      (输入 as HTMLInputElement).focus();
      expect(document.activeElement).toBe(输入);
    }
  });

  it("只呈现两档材质", () => {
    render(<AppearanceSettings />);
    const 材质组 = screen.getByRole("group", { name: "玻璃材质" });
    const 选项 = Array.from(
      材质组.querySelectorAll('input[name="material"]'),
    ) as HTMLInputElement[];
    expect(选项).toHaveLength(2);
    expect(选项.map((输入) => 输入.value)).toEqual(["frosted", "liquid"]);
  });

  it.each<Material>(["frosted", "liquid"])("恢复 %s 配置时选中状态准确", (材质) => {
    准备配置("paper", 材质);
    render(<AppearanceSettings />);
    const 材质组 = screen.getByRole("group", { name: "玻璃材质" });
    const 选中 = Array.from(
      材质组.querySelectorAll('input[name="material"]'),
    ).filter((输入) => (输入 as HTMLInputElement).checked);
    expect(选中.map((输入) => (输入 as HTMLInputElement).value)).toEqual([材质]);
  });

  /*
   * ⚠ 这条守的是「关玻璃不等于删材质」。
   *
   * 旧版把纯色做成一档材质，于是关掉玻璃时就丢掉了自己挑的质感。
   * 现在材质与开关独立：关掉玻璃时材质单选项仍然显示当前值、
   * 仍然可以预先挑好，只是暂时不生效。
   */
  it("关闭玻璃时材质仍保留且可继续选择", () => {
    准备配置("paper", "liquid", false);
    render(<AppearanceSettings />);
    const 材质组 = screen.getByRole("group", { name: "玻璃材质" });
    const 选中 = Array.from(
      材质组.querySelectorAll('input[name="material"]'),
    ).filter((输入) => (输入 as HTMLInputElement).checked);
    expect(选中.map((输入) => (输入 as HTMLInputElement).value)).toEqual(["liquid"]);
  });
});

describe("关闭玻璃", () => {
  it("关掉后隐藏失效的卡片参数，并说明背景仍保留", () => {
    render(<AppearanceSettings />);
    // 开玻璃时有卡片不透明度与额外磨砂
    expect(screen.getByText("卡片不透明度")).toBeTruthy();

    fireEvent.click(screen.getByRole("switch", { name: /关闭玻璃/ }));

    expect(screen.queryByText("卡片不透明度")).toBeNull();
    expect(screen.queryByText("玻璃模糊")).toBeNull();
    expect(screen.getByText(/材质选择已保留/)).toBeTruthy();
    expect(useApp.getState().config?.ui.glass).toBe(false);
    // 背景文件不能因此丢失
    expect(useApp.getState().config?.ui.background.file).toBe("壁纸.png");
  });

  it("重新打开后卡片参数回来，材质不变", () => {
    准备配置("paper", "liquid", false);
    render(<AppearanceSettings />);
    fireEvent.click(screen.getByRole("switch", { name: /关闭玻璃/ }));

    expect(screen.getByText("卡片不透明度")).toBeTruthy();
    expect(useApp.getState().config?.ui.glass).toBe(true);
    expect(useApp.getState().config?.ui.material).toBe("liquid");
  });
});


describe("轻量模式入口", () => {
  it("仅有一个开关，开启保留壁纸、玻璃与材质，关闭恢复原设置", async () => {
    准备配置("paper", "liquid", true);
    const 前 = useApp.getState().config!.ui;
    render(<AppearanceSettings />);
    const 开关 = screen.getByRole("switch", { name: "轻量模式" });
    expect(screen.getAllByRole("switch", { name: "轻量模式" })).toHaveLength(1);
    await act(async () => { fireEvent.click(开关); });
    expect(useApp.getState().config?.ui.lightweight).toBe(true);
    expect(useApp.getState().config?.ui.material).toBe("liquid");
    expect(useApp.getState().config?.ui.glass).toBe(true);
    expect(useApp.getState().config?.ui.background).toEqual(前.background);
    expect(screen.getByText(/轻量模式已开启/)).toBeTruthy();
    await act(async () => { fireEvent.click(开关); });
    expect(useApp.getState().config?.ui.lightweight).toBe(false);
    expect(useApp.getState().config?.ui.background).toEqual(前.background);
  });

  it("设置失败有明确反馈，不留下未处理拒绝", async () => {
    const 原设置 = useApp.getState().setLightweight;
    const 原通知 = useApp.getState().notify;
    const 错误 = vi.fn();
    useApp.setState({
      setLightweight: vi.fn(async () => { throw new Error("磁盘写入失败"); }),
      notify: { ...原通知, error: 错误 },
    });
    try {
      render(<AppearanceSettings />);
      await act(async () => { fireEvent.click(screen.getByRole("switch", { name: "轻量模式" })); });
      expect(错误).toHaveBeenCalledWith(expect.stringContaining("磁盘写入失败"));
    } finally {
      cleanup();
      useApp.setState({ setLightweight: 原设置, notify: 原通知 });
    }
  });
});
