/** 关闭失败弹窗的重试必须实际再次请求，而非只清除错误。 */
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import App from "./App";
import { clearConfigSaveError, useApp } from "./store/app";
import * as api from "./lib/bridge";
import { t } from "./i18n";

type CloseCallback = (event: { preventDefault: () => void }) => Promise<void>;
const windowMock = vi.hoisted(() => ({ close: vi.fn(async () => {}), callback: null as CloseCallback | null, register: vi.fn<(callback: CloseCallback) => Promise<() => void>>(), unlisten: vi.fn() }));
const onDragDropEvent = vi.hoisted(() => vi.fn<() => Promise<() => void>>());
vi.mock("@tauri-apps/api/webview", () => ({ getCurrentWebview: () => ({ onDragDropEvent }) }));
vi.mock("./lib/bridge", async (original) => ({ ...(await original<typeof import("./lib/bridge")>()), IN_TAURI: true, saveConfig: vi.fn(), finishWindowClose: windowMock.close, initStatus: vi.fn(async () => ({ failed: false })) }));
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({ onCloseRequested: windowMock.register }) }));
vi.mock("./lib/visual-lifecycle", () => ({ startVisualLifecycle: () => () => {}, isVisualPaused: () => false, subscribeVisualPaused: () => () => {} }));
vi.mock("./components/Sidebar", () => ({ Sidebar: () => null }));
vi.mock("./components/TopBar", () => ({ TopBar: () => null }));
vi.mock("./components/TitleBar", () => ({ TitleBar: ({ onClose }: { onClose: () => void }) => <button onClick={onClose}>标题栏关闭</button> }));
vi.mock("./components/Wizard", () => ({ Wizard: () => null }));
vi.mock("./components/DataLocationNotice", () => ({ DataLocationNotice: () => null }));
vi.mock("./components/PathCheckDialog", () => ({ PathCheckDialog: () => null }));
vi.mock("./components/ClassifyWorkspace", () => ({ ClassifyWorkspace: () => null }));
vi.mock("./pages/Results", () => ({ Results: () => null }));

beforeEach(() => {
  clearConfigSaveError(); vi.clearAllMocks(); windowMock.callback = null;
  windowMock.close.mockReset().mockResolvedValue(undefined);
  windowMock.register.mockReset().mockImplementation(async (callback) => {
    windowMock.callback = callback;
    return () => { windowMock.callback = null; windowMock.unlisten(); };
  });
  onDragDropEvent.mockReset().mockResolvedValue(() => {});
  useApp.setState({ config: { ui: { theme: "light", background: { enabled: false } }, overrides: [] } as never, loadingConfig: false, init: vi.fn(async () => {}), configError: null, notices: [], importBusy: false, scanning: false, building: false, taskWarnings: [], showWizard: false });
});
afterEach(cleanup);

it("原生拖放监听失败后提示使用手动入口，关闭拖放后不再注册", async () => {
  const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
  try {
    onDragDropEvent.mockRejectedValueOnce(new Error("监听不可用"));
    await act(async () => { render(<App />); });
    await vi.waitFor(() => expect(useApp.getState().notices.some(({ message }) => message.includes("选择目录或导入按钮"))).toBe(true));
    expect(warn).toHaveBeenCalledOnce();
    cleanup();
    useApp.setState({ config: { ui: { theme: "light", allow_drag_drop: false, background: { enabled: false } }, overrides: [] } as never });
    await act(async () => { render(<App />); });
    expect(onDragDropEvent).toHaveBeenCalledOnce();
  } finally { warn.mockRestore(); }
});

it.each([{ kind: "finalizing", total: 5 }, { kind: "copying-output" }] as const)("扫描阶段 $kind 尚未收尾时不会关闭窗口", async (stage) => {
  useApp.setState({ scanning: true, stage });
  render(<App />);
  await vi.waitFor(() => expect(windowMock.callback).not.toBeNull());
  await act(async () => { await windowMock.callback!({ preventDefault: vi.fn() }); });
  expect(windowMock.close).not.toHaveBeenCalled();
  expect(useApp.getState().notices.some(({ message }) => message === t("classify.closeSaving"))).toBe(true);
  await act(async () => {
    useApp.setState({ scanning: false });
    await windowMock.callback!({ preventDefault: vi.fn() });
  });
  expect(windowMock.close).toHaveBeenCalledOnce();
});

it("原生闭合命令在复制收尾竞态中拒绝销毁，且系统事件仍被拦截", async () => {
  const preventDefault = vi.fn();
  windowMock.close.mockImplementationOnce(async () => {
    useApp.setState({ scanning: true, stage: { kind: "copying-output" } });
    await windowMock.callback!({ preventDefault });
    throw new Error("分类任务尚未结束");
  });
  render(<App />);
  await vi.waitFor(() => expect(windowMock.callback).not.toBeNull());
  await act(async () => { await windowMock.callback!({ preventDefault: vi.fn() }); });
  expect(preventDefault).toHaveBeenCalledOnce();
  expect(useApp.getState().notices.some(({ message }) => message === "分类任务尚未结束")).toBe(true);
});

it("首次原生监听注册失败时仍等配置落盘；重试后系统关闭只保留一个监听", async () => {
  windowMock.register.mockRejectedValueOnce(new Error("测试原生注册失败"));
  let saved!: () => void;
  vi.mocked(api.saveConfig).mockImplementationOnce(() => new Promise<void>((resolve) => { saved = resolve; }));
  const patch = useApp.getState().patchConfig((config) => { config.ui.theme = "dark"; });
  const page = render(<App />);
  expect(await screen.findByText(/测试原生注册失败/)).toBeTruthy();
  expect(windowMock.callback).toBeNull();
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: "标题栏关闭" })); });
  await vi.waitFor(() => expect(saved).toBeDefined());
  expect(windowMock.close).not.toHaveBeenCalled();
  await act(async () => { saved(); await patch; });
  await vi.waitFor(() => expect(windowMock.close).toHaveBeenCalledOnce());

  page.unmount();
  windowMock.register.mockRejectedValueOnce(new Error("测试原生注册失败"));
  const restored = render(<App />);
  expect(await screen.findByText(/测试原生注册失败/)).toBeTruthy();
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: t("common.retry") })); });
  await vi.waitFor(() => expect(windowMock.callback).not.toBeNull());
  expect(screen.queryByText(/测试原生注册失败/)).toBeNull();
  expect(windowMock.register).toHaveBeenCalledTimes(3);
  const preventDefault = vi.fn();
  await act(async () => { await windowMock.callback!({ preventDefault }); });
  expect(preventDefault).toHaveBeenCalledOnce();
  expect(windowMock.close).toHaveBeenCalledTimes(2);
  restored.unmount();
  expect(windowMock.unlisten).toHaveBeenCalledOnce();
});

it("生成中关窗先确认且等待请求真正收尾，失败进度不提前关闭", async () => {
  const cancelBuild = vi.fn(async () => {
    useApp.setState({ buildTask: { ...useApp.getState().buildTask, status: "cancelling" } });
  });
  useApp.setState({ building: true, buildTask: { ...useApp.getState().buildTask, status: "running", error: null }, cancelBuild });
  render(<App />);
  await vi.waitFor(() => expect(windowMock.callback).not.toBeNull());
  await act(async () => { await windowMock.callback!({ preventDefault: vi.fn() }); });
  expect(screen.getByRole("dialog").textContent).toContain("正在生成服务端");
  expect(cancelBuild).not.toHaveBeenCalled();
  expect(windowMock.close).not.toHaveBeenCalled();
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: "取消生成并关闭" })); });
  expect(cancelBuild).toHaveBeenCalledTimes(1);
  await act(async () => { useApp.setState({ buildTask: { ...useApp.getState().buildTask, status: "cancelled" } }); });
  expect(windowMock.close).not.toHaveBeenCalled();
  await act(async () => { useApp.setState({ building: false }); });
  await vi.waitFor(() => expect(windowMock.close).toHaveBeenCalledTimes(1));
});

it("取消发送失败保留窗口并提供重试而非直接关闭", async () => {
  useApp.setState({ building: true, buildTask: { ...useApp.getState().buildTask, status: "running", error: null }, cancelBuild: vi.fn(async () => {}) });
  render(<App />);
  await vi.waitFor(() => expect(windowMock.callback).not.toBeNull());
  await act(async () => { await windowMock.callback!({ preventDefault: vi.fn() }); });
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: "取消生成并关闭" })); });
  await vi.waitFor(() => expect(screen.getByRole("button", { name: "重试收尾并关闭" })).toBeTruthy());
  expect(windowMock.close).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "保持窗口打开" }));
  expect(windowMock.close).not.toHaveBeenCalled();
});


it("关闭等待保存期间开始生成时重新确认，不绕过构建收尾", async () => {
  let saved!: () => void;
  vi.mocked(api.saveConfig).mockImplementationOnce(() => new Promise<void>((resolve) => { saved = resolve; }));
  const patch = useApp.getState().patchConfig((config) => { config.ui.theme = "dark"; });
  render(<App />);
  await vi.waitFor(() => expect(windowMock.callback).not.toBeNull());
  let closing!: Promise<void>;
  act(() => { closing = windowMock.callback!({ preventDefault: vi.fn() }); });
  await vi.waitFor(() => expect(saved).toBeDefined());
  await act(async () => {
    useApp.setState({ building: true, buildTask: { ...useApp.getState().buildTask, status: "running" } });
    saved(); await patch; await closing;
  });
  expect(windowMock.close).not.toHaveBeenCalled();
  expect(screen.getByRole("button", { name: "取消生成并关闭" })).toBeTruthy();
});

it("构建警告迟到时不把焦点转移到关闭层后方", async () => {
  useApp.setState({ building: true });
  render(<App />);
  await vi.waitFor(() => expect(windowMock.callback).not.toBeNull());
  await act(async () => { await windowMock.callback!({ preventDefault: vi.fn() }); });
  const foreground = screen.getByRole("button", { name: "保持窗口打开" });
  foreground.focus();
  await act(async () => { useApp.getState().warnTask("迟到构建警告", "build", "等待收尾", "cancelled"); });
  expect(document.activeElement).toBe(foreground);
});

it("磁盘恢复后点击重新保存再次请求原修改并成功关窗", async () => {
  vi.mocked(api.saveConfig).mockRejectedValueOnce(new Error("测试磁盘不可写")).mockResolvedValue(undefined);
  const patch = useApp.getState().patchConfig((config) => { config.ui.theme = "dark"; });
  render(<App />);
  await vi.waitFor(() => expect(windowMock.callback).not.toBeNull());
  await act(async () => { await windowMock.callback!({ preventDefault: vi.fn() }); await patch; });
  expect(screen.getByRole("dialog").textContent).toContain("测试磁盘不可写");
  expect(windowMock.close).not.toHaveBeenCalled();
  expect(api.saveConfig).toHaveBeenCalledTimes(1);
  await act(async () => fireEvent.click(screen.getByRole("button", { name: "重新保存" })));
  await vi.waitFor(() => expect(windowMock.close).toHaveBeenCalledTimes(1));
  expect(api.saveConfig).toHaveBeenCalledTimes(2);
  expect(vi.mocked(api.saveConfig).mock.calls[1]![0].ui.theme).toBe("dark");
});
