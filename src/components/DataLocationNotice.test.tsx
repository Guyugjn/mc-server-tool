import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { DataLocationNotice } from "./DataLocationNotice";
import App from "../App";
import * as api from "../lib/bridge";
import { idleTask } from "../lib/types";
import { useApp } from "../store/app";

vi.mock("../lib/bridge", async (original) => ({
  ...(await original<typeof import("../lib/bridge")>()),
  IN_TAURI: true,
  dataLocationSeen: vi.fn(),
  probeDataDir: vi.fn(),
  markDataLocationSeen: vi.fn(),
  getAppInfo: vi.fn(async () => ({ logging_warning: null })),
  initStatus: vi.fn(async () => ({ failed: false })),
  retryInit: vi.fn(async () => true),
}));

// 应用外壳里与「说明 → 引导」时序无关的重模块换成替身，
// 这样这个文件只盯「说明没退出之前引导不许挂载」这一条行为。
const 引导 = vi.hoisted(() => ({ 挂载: vi.fn() }));
vi.mock("./Wizard", () => ({
  Wizard: () => {
    引导.挂载();
    return <div data-testid="新手引导" />;
  },
}));
vi.mock("./Sidebar", () => ({ Sidebar: () => null }));
vi.mock("./TopBar", () => ({ TopBar: () => null }));
vi.mock("./TitleBar", () => ({ TitleBar: () => null }));
vi.mock("./PathCheckDialog", () => ({ PathCheckDialog: () => null }));
vi.mock("./ClassifyWorkspace", () => ({ ClassifyWorkspace: () => null }));
vi.mock("../pages/Build", () => ({ Build: () => null }));
vi.mock("../pages/Settings", () => ({ Settings: () => null }));
vi.mock("../lib/visual-lifecycle", async (original) => ({
  ...(await original<typeof import("../lib/visual-lifecycle")>()),
  startVisualLifecycle: () => () => {},
}));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({
    close: vi.fn(async () => {}),
    onCloseRequested: vi.fn(async () => () => {}),
  }),
}));
vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({ onDragDropEvent: vi.fn(async () => () => {}) }),
}));

beforeEach(() => {
  vi.clearAllMocks();
  vi.stubGlobal("ResizeObserver", class { observe() {} unobserve() {} disconnect() {} });
  vi.mocked(api.markDataLocationSeen).mockResolvedValue(undefined);
  vi.mocked(api.probeDataDir).mockResolvedValue({
    exeDir: "D:/启动验收", dataDir: "D:/启动验收/data", known: [], unknown: [], sibling: [],
    siblingTruncated: false, dataDirExisted: false, totalBytes: 0,
  });
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("首次启动说明顺序", () => {
  it("已提示过时直接通知后续引导继续", async () => {
    vi.mocked(api.dataLocationSeen).mockResolvedValue(true);
    const 继续 = vi.fn();
    render(<DataLocationNotice onSettled={继续} />);
    await waitFor(() => expect(继续).toHaveBeenCalledTimes(1));
    expect(api.probeDataDir).not.toHaveBeenCalled();
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("首次说明关闭并退出后才通知后续引导", async () => {
    vi.mocked(api.dataLocationSeen).mockResolvedValue(false);
    const 继续 = vi.fn();
    render(<DataLocationNotice onSettled={继续} />);
    await screen.findByRole("dialog", { name: "数据存储位置" });
    expect(继续).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "知道了" }));
    await waitFor(() => expect(继续).toHaveBeenCalledTimes(1));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(api.markDataLocationSeen).toHaveBeenCalledTimes(1);
  });

  it("说明检查失败不阻塞后续引导", async () => {
    vi.mocked(api.dataLocationSeen).mockRejectedValueOnce(new Error("读取失败"));
    const 继续 = vi.fn();
    render(<DataLocationNotice onSettled={继续} />);
    await waitFor(() => expect(继续).toHaveBeenCalledTimes(1));
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("应用要等说明检查与退出完成，才挂载新手引导", async () => {
    vi.mocked(api.dataLocationSeen).mockResolvedValue(false);
    useApp.setState({
      module: "classify",
      classifyTab: "results",
      selectedDir: "D:/mods",
      // 配置还在加载：说明不弹，引导也不许挂载
      loadingConfig: true,
      showWizard: true,
      init: vi.fn(async () => {}),
      config: null,
      configError: null,
      appInfo: null,
      scanError: null,
      scanning: false,
      scanTask: idleTask(),
      building: false,
      taskWarnings: [],
      taskWarningSeen: [],
      result: null,
      live: [],
      notices: [],
    });

    render(<App />);
    expect(screen.queryByRole("dialog", { name: "数据存储位置" })).toBeNull();
    expect(screen.queryByTestId("新手引导")).toBeNull();

    // 配置加载完先弹说明；说明还开着，引导继续等
    await act(async () => { useApp.setState({ loadingConfig: false }); });
    await screen.findByRole("dialog", { name: "数据存储位置" });
    expect(screen.queryByTestId("新手引导")).toBeNull();
    expect(引导.挂载).not.toHaveBeenCalled();

    // 说明关闭并播完退出动画之后，才轮到新手引导
    fireEvent.click(screen.getByRole("button", { name: "知道了" }));
    await waitFor(() => expect(screen.getByTestId("新手引导")).toBeTruthy());
  });
});

describe("数据位置说明的占用展示", () => {
  it("总占用与条目大小统一走 formatSize，不再各自格式化", async () => {
    vi.mocked(api.dataLocationSeen).mockResolvedValue(false);
    vi.mocked(api.probeDataDir).mockResolvedValue({
      exeDir: "D:/启动验收",
      dataDir: "D:/启动验收/data",
      known: [
        { name: "mods", isDir: true, size: 0 },
        { name: "config.zip", isDir: false, size: 1536 },
      ],
      unknown: [],
      sibling: [],
      siblingTruncated: false,
      dataDirExisted: true,
      totalBytes: 1024 ** 3,
    });

    render(<DataLocationNotice />);
    await screen.findByRole("dialog", { name: "数据存储位置" });
    // 1 GiB → "1.00 GB"；1536 B → "1.5 KB"：两处都必须与共享的 formatSize 一致
    expect(screen.getByText("已占用 1.00 GB")).toBeTruthy();
    expect(screen.getByText(/config\.zip · 1\.5 KB/)).toBeTruthy();
    // 目录条目不显示 0 字节
    expect(screen.getByText("mods")).toBeTruthy();
  });
});
