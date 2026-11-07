/** 标题栏只能依据已保存的材质采样。 */
import { readFileSync } from "node:fs";
import { afterEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, render } from "@testing-library/react";

vi.mock("../lib/bridge", () => ({
  IN_TAURI: false,
  saveConfig: vi.fn(async () => {}),
  getTitlebarTone: vi.fn(async () => "on-light"),
  getAdaptiveText: vi.fn(async () => null),
  formatUserError: (error: unknown) => String(error),
}));
import * as api from "../lib/bridge";
import { clearConfigSaveError, useApp } from "../store/app";
import { TitleBar } from "./TitleBar";
import { Card } from "./ui";

afterEach(async () => {
  cleanup();
  await useApp.getState().flushConfig();
  vi.useRealTimers();
});

describe("应用图标", () => {
  it("标题栏使用可拖拽区域中的应用图标", () => {
    useApp.setState({ backgroundUrl: null, appInfo: null });
    const { container } = render(<TitleBar />);
    const 图标 = container.querySelector('img[aria-hidden="true"]');
    expect(图标?.getAttribute("src")).toContain("app-icon.png");
    expect(图标?.getAttribute("draggable")).toBe("false");
    expect(图标?.closest('[data-tauri-drag-region="deep"]')).not.toBeNull();
  });

  it("标题栏和发行资源共用图案，ICO 包含完整尺寸", () => {
    const 标题栏图 = readFileSync("src/assets/app-icon.png");
    expect(readFileSync("src-tauri/icons/32x32.png")).toEqual(标题栏图);
    const 图标 = readFileSync("src-tauri/icons/icon.ico");
    expect(图标.readUInt16LE(0)).toBe(0);
    expect(图标.readUInt16LE(2)).toBe(1);
    const 数量 = 图标.readUInt16LE(4);
    const 尺寸: number[] = [];
    for (let 序号 = 0; 序号 < 数量; 序号++) {
      const 项 = 6 + 序号 * 16;
      const 宽 = 图标[项] || 256;
      const 高 = 图标[项 + 1] || 256;
      const 长度 = 图标.readUInt32LE(项 + 8);
      const 偏移 = 图标.readUInt32LE(项 + 12);
      expect(高).toBe(宽);
      const 帧 = 图标.subarray(偏移, 偏移 + 长度);
      expect(帧.subarray(0, 8)).toEqual(Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]));
      expect(帧.readUInt32BE(16)).toBe(宽);
      expect(帧.readUInt32BE(20)).toBe(高);
      if (宽 === 32) expect(帧).toEqual(标题栏图);
      尺寸.push(宽);
    }
    expect(尺寸).toEqual([16, 24, 32, 48, 64, 128, 256]);
  });
});

describe("玻璃骨架与数据卡", () => {
  it("普通数据卡不使用浮层浓度和重复模糊", () => {
    const { container } = render(<Card>数据区</Card>);
    expect(container.firstElementChild?.classList.contains("surface-data")).toBe(true);
    expect(container.firstElementChild?.classList.contains("surface-card")).toBe(false);
  });

  it("从关闭玻璃切换后等待保存完成才读取标题栏明暗", async () => {
    vi.useFakeTimers();
    vi.clearAllMocks();
    clearConfigSaveError();
    let 完成写盘!: () => void;
    vi.mocked(api.saveConfig).mockReturnValueOnce(new Promise((resolve) => { 完成写盘 = resolve; }));
    useApp.setState({
      config: { ui: { glass: false, skin: "abyss", material: "frosted", theme: "dark", background: { enabled: true, opacity: 0.85, dim: 0.28, card_opacity: 0.62 } }, overrides: [] } as never,
      backgroundUrl: "http://bg.localhost/test.png",
      appInfo: null,
    });
    render(<TitleBar />);
    let 切换!: Promise<void>;
    await act(async () => {
      切换 = useApp.getState().setGlass(true);
    });
    try {
      expect(api.getTitlebarTone).not.toHaveBeenCalled();
      expect(api.saveConfig).toHaveBeenCalledTimes(1);
    } finally {
      await act(async () => {
        await vi.advanceTimersByTimeAsync(300);
        完成写盘();
        await 切换;
      });
    }
    expect(api.getTitlebarTone).toHaveBeenCalledTimes(1);
  });
});
