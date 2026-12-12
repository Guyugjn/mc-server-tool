/** 使用真实 App 宿主验证初始化与扫描不会重挂结果工作区。 */
import { StrictMode, useEffect } from "react";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import App, { useInitStatus } from "./App";
import { useApp } from "./store/app";
import { idleTask, type ScanResult } from "./lib/types";
import * as api from "./lib/bridge";
import { t } from "./i18n";

const 记录 = vi.hoisted(() => ({ 挂载: vi.fn(), 卸载: vi.fn(), 结果渲染: vi.fn(), 设置故障: false }));
vi.mock("./lib/bridge", async (original) => ({
  ...(await original<typeof import("./lib/bridge")>()), IN_TAURI: false,
  initStatus: vi.fn(), retryInit: vi.fn(),
}));
vi.mock("./components/Sidebar", () => ({ Sidebar: () => (
  <nav><button onClick={() => useApp.setState({ module: "classify" })}>分类导航</button></nav>
) }));
vi.mock("./components/TopBar", () => ({ TopBar: () => null }));
vi.mock("./components/TitleBar", () => ({ TitleBar: () => null }));
vi.mock("./components/Wizard", () => ({ Wizard: () => null }));
vi.mock("./components/DataLocationNotice", () => ({ DataLocationNotice: () => null }));
vi.mock("./components/PathCheckDialog", () => ({ PathCheckDialog: () => null }));
vi.mock("./components/ClassifyLogPanel", () => ({ ClassifyLogPanel: () => <div>日志页</div> }));
vi.mock("./pages/Build", () => ({ Build: () => <input aria-label="生成草稿" defaultValue="" /> }));
vi.mock("./pages/settings/Sources", () => ({ SourcesSettings: () => {
  if (记录.设置故障) throw new Error("设置分区渲染失败");
  return <input aria-label="该分区草稿" />;
} }));
vi.mock("./pages/settings/Scan", () => ({ ScanSettings: () => <input aria-label="扫描分区草稿" /> }));
vi.mock("./pages/Results", () => ({ Results: () => {
  记录.结果渲染();
  const scanning = useApp((s) => s.scanning);
  const result = useApp((s) => s.result);
  useEffect(() => { 记录.挂载(); return () => { 记录.卸载(); }; }, []);
  return <div data-testid="结果宿主">{scanning ? "当前扫描" : result ? `批次${result.run_id}` : "尚无结果"}<input aria-label="结果草稿" defaultValue="" /></div>;
} }));

beforeEach(() => {
  vi.clearAllMocks();
  记录.设置故障 = false;
  useApp.setState({ module: "classify", classifyTab: "results", settingsTab: "sources", selectedDir: "D:/mods", loadingConfig: false, init: vi.fn(async () => {}), config: null, configError: null, appInfo: null, scanError: null, scanning: false, scanTask: idleTask(), building: false, taskWarnings: [], taskWarningSeen: [], result: null, live: [], showWizard: false, notices: [] });
});
afterEach(cleanup);

const 批次 = (run_id: number) => ({ run_id, finished_at: `2026-11-08T00:00:0${run_id}Z`, profiles: [{ id: "测试" }], directory: "D:/mods", cancelled: false } as unknown as ScanResult);

it("扫描开始、首行、完成和取消只更新同一个结果宿主", () => {
  act(() => useApp.setState({ result: 批次(1) }));
  render(<App />);
  const 宿主 = screen.getByTestId("结果宿主");
  const 输入 = screen.getByRole("textbox", { name: "结果草稿" }) as HTMLInputElement;
  输入.value = "保留当前筛选";
  act(() => useApp.setState({ scanning: true, result: null, live: [] }));
  expect(screen.getByTestId("结果宿主")).toBe(宿主);
  expect(screen.queryByRole("textbox", { name: "结果草稿" })).toBeNull();
  expect(宿主.textContent).toContain("当前扫描");
  expect(宿主.textContent).not.toContain("批次1");
  act(() => useApp.setState({ live: [{ id: "首行" }] as never }));
  act(() => useApp.setState({ scanning: false, result: 批次(2) }));
  expect(screen.getByTestId("结果宿主")).toBe(宿主);
  act(() => useApp.setState({ scanning: true, result: null }));
  act(() => useApp.setState({ scanning: false, result: { ...批次(3), cancelled: true } }));
  expect(screen.getByTestId("结果宿主")).toBe(宿主);
  expect(输入.value).toBe("保留当前筛选");
  expect(记录.挂载).toHaveBeenCalledTimes(1);
  expect(记录.卸载).not.toHaveBeenCalled();
});

it("首次初始化结束才挂载结果，配置重试不会再替换为加载骨架", () => {
  useApp.setState({ loadingConfig: true });
  const { container } = render(<App />);
  expect(screen.queryByTestId("结果宿主")).toBeNull();
  expect(container.querySelector(".stats-grid")).toBeNull();
  expect(记录.挂载).not.toHaveBeenCalled();
  act(() => useApp.setState({ loadingConfig: false, result: 批次(1) }));
  const 宿主 = screen.getByTestId("结果宿主");
  act(() => useApp.setState({ loadingConfig: true }));
  expect(screen.getByTestId("结果宿主")).toBe(宿主);
  act(() => useApp.setState({ loadingConfig: false, configError: "读取失败" }));
  expect(screen.getByTestId("结果宿主")).toBe(宿主);
  expect(记录.挂载).toHaveBeenCalledTimes(1);
});

it("应用外壳首帧不再从透明或偏移状态开始，扫描步骤打开日志", () => {
  useApp.setState({ result: 批次(1) });
  const { container } = render(<App />);
  const 外壳 = container.querySelector<HTMLElement>(".app-frame")!;
  expect(外壳.style.opacity).toBe("");
  expect(外壳.style.transform).toBe("");
  const 宿主 = screen.getByTestId("结果宿主");
  act(() => useApp.setState({ classifyTab: "scan" }));
  expect(screen.queryByText("日志页")).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: t("classify.tab.logs") }));
  expect(screen.getByText("日志页")).toBeTruthy();
  expect(screen.queryByRole("textbox", { name: "结果草稿" })).toBeNull();
  act(() => useApp.setState({ classifyTab: "results" }));
  expect(screen.getByTestId("结果宿主")).toBe(宿主);
});

it("后台日志不可写时在App显示完整警告，不依赖控制台", () => {
  useApp.setState({ appInfo: { logging_warning: "无法写入 D:/隔离目录/logs" } as never });
  render(<App />);
  expect(screen.getByText("日志文件不可用：无法写入 D:/隔离目录/logs")).toBeTruthy();
});

it("生成工作区首次访问才懒加载，切换模块后保留同一份草稿", async () => {
  render(<App />);
  expect(screen.queryByRole("textbox", { name: "生成草稿" })).toBeNull();
  await act(async () => useApp.setState({ module: "build" }));
  const 输入 = await screen.findByRole("textbox", { name: "生成草稿" }) as HTMLInputElement;
  输入.value = "保留生成配置";
  act(() => useApp.setState({ module: "classify" }));
  expect(screen.queryByRole("textbox", { name: "生成草稿" })).toBeNull();
  act(() => useApp.setState({ module: "build" }));
  expect(screen.getByRole("textbox", { name: "生成草稿" })).toBe(输入);
  expect(输入.value).toBe("保留生成配置");
});

it("切换设置子分区不重渲染已隐藏的分类和生成工作区", async () => {
  const 渲染生成 = vi.fn(() => <input aria-label="生成草稿" />);
  const 载入生成 = async () => ({ default: 渲染生成 });
  useApp.setState({ result: 批次(1) });
  render(<App loadBuildPage={载入生成} />);
  expect(screen.getByTestId("结果宿主")).toBeTruthy();
  await act(async () => useApp.setState({ module: "build" }));
  const 原表单 = await screen.findByRole("textbox", { name: "生成草稿" });
  await act(async () => useApp.setState({ module: "settings" }));
  expect(await screen.findByRole("textbox", { name: "该分区草稿" })).toBeTruthy();
  渲染生成.mockClear();
  记录.结果渲染.mockClear();
  await act(async () => useApp.setState({ settingsTab: "scan" }));
  expect(await screen.findByRole("textbox", { name: "扫描分区草稿" })).toBeTruthy();
  expect(渲染生成).not.toHaveBeenCalled();
  expect(记录.结果渲染).not.toHaveBeenCalled();
  act(() => useApp.setState({ module: "build" }));
  expect(screen.getByRole("textbox", { name: "生成草稿" })).toBe(原表单);
});

it("生成模块加载拒绝时只隔离该工作区，重试重新调用加载器", async () => {
  const 错误记录 = vi.spyOn(console, "error").mockImplementation(() => {});
  const 加载 = vi.fn<() => Promise<{ default: () => React.JSX.Element }>>()
    .mockRejectedValueOnce(new Error("生成模块导入失败"))
    .mockResolvedValue({ default: () => <input aria-label="生成草稿" /> });
  try {
    useApp.setState({ module: "build", scanning: true });
    render(<App loadBuildPage={加载} />);
    expect(await screen.findByText(t("error.workspaceFailed"))).toBeTruthy();
    expect(screen.getByText("扫描期间请勿更改、移动或删除正在扫描的文件。")).toBeTruthy();
    expect(screen.getByRole("button", { name: t("error.copyWorkspaceDiagnostic") })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "分类导航" }));
    expect(screen.getByRole("navigation", { name: "分类步骤" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: t("classify.tab.logs") }));
    expect(screen.getByText("日志页")).toBeTruthy();
    expect(screen.queryByRole("button", { name: t("error.copyWorkspaceDiagnostic") })).toBeNull();
    act(() => useApp.setState({ module: "build" }));
    fireEvent.click(screen.getByRole("button", { name: t("common.retry") }));
    expect(await screen.findByRole("textbox", { name: "生成草稿" })).toBeTruthy();
    expect(加载).toHaveBeenCalledTimes(2);
  } finally {
    错误记录.mockRestore();
  }
});

it("设置分区渲染失败可重试，普通父级更新不重挂正常分区", async () => {
  const 错误记录 = vi.spyOn(console, "error").mockImplementation(() => {});
  try {
    记录.设置故障 = true;
    useApp.setState({ module: "settings" });
    render(<App />);
    expect(await screen.findByText(t("error.workspaceFailed"))).toBeTruthy();
    记录.设置故障 = false;
    fireEvent.click(screen.getByRole("button", { name: t("common.retry") }));
    const 草稿 = await screen.findByRole<HTMLInputElement>("textbox", { name: "该分区草稿" });
    草稿.value = "未提交设置";
    act(() => useApp.setState({ building: true }));
    expect(screen.getByRole("textbox", { name: "该分区草稿" })).toBe(草稿);
    expect(草稿.value).toBe("未提交设置");
    act(() => useApp.setState({ settingsTab: "scan" }));
    expect(await screen.findByRole("textbox", { name: "扫描分区草稿" })).toBeTruthy();
  } finally {
    错误记录.mockRestore();
  }
});

it("后台缓存准备不阻塞首屏，随后失败只通知一次且重试核验恢复后清除旧通知", async () => {
  const 健康 = { failed: false, stage: null, detail: null, at: null, http_ready: true, cache_pending: false };
  const 缓存错误 = { stage: "初始化查询缓存", detail: "磁盘缓存只读", at: "2026-12-03T00:00:00Z" };
  const 失败 = { ...健康, ...缓存错误, failed: true, cache_warning: 缓存错误 };
  vi.mocked(api.initStatus).mockReset().mockResolvedValueOnce({ ...健康, cache_pending: true })
    .mockResolvedValueOnce(失败).mockResolvedValueOnce(失败).mockResolvedValue(健康);
  vi.mocked(api.retryInit).mockReset().mockResolvedValueOnce(false).mockResolvedValue(true);
  function 健康观察() { useInitStatus(true); return <div>首屏可用</div>; }
  vi.useFakeTimers();
  try {
    useApp.setState({ config: {} as never });
    await act(async () => { render(<StrictMode><健康观察 /></StrictMode>); });
    expect(screen.getByText("首屏可用")).toBeTruthy();
    expect(useApp.getState().notices).toEqual([]);
    expect(api.initStatus).toHaveBeenCalledTimes(1);
    await act(async () => vi.advanceTimersByTimeAsync(1000));
    const 通知 = useApp.getState().notices[0]!;
    expect(通知.message).toBe(t("error.cacheStartupFailed", { detail: "磁盘缓存只读" }));
    expect(通知.action?.label).toBe(t("common.retry"));
    await act(async () => vi.advanceTimersByTimeAsync(3000));
    expect(api.initStatus).toHaveBeenCalledTimes(2);
    await act(async () => 通知.action?.run());
    expect(useApp.getState().notices).toEqual([通知]);
    await act(async () => 通知.action?.run());
    expect(useApp.getState().notices.map((item) => item.message)).toEqual([t("notice.initRetried")]);
    expect(api.initStatus).toHaveBeenCalledTimes(4);
  } finally {
    cleanup();
    vi.useRealTimers();
  }
});

it("缓存持续准备时查询有次数上限，重新挂载后也能在卸载时取消复查", async () => {
  vi.mocked(api.initStatus).mockReset().mockResolvedValue({
    failed: false, stage: null, detail: null, at: null, http_ready: true, cache_pending: true,
  });
  function 健康观察() { useInitStatus(true); return null; }
  vi.useFakeTimers();
  try {
    useApp.setState({ config: {} as never });
    const 首次 = render(<健康观察 />);
    await act(async () => vi.advanceTimersByTimeAsync(120_000));
    expect(api.initStatus).toHaveBeenCalledTimes(61);
    expect(useApp.getState().notices).toEqual([]);
    首次.unmount();
    vi.mocked(api.initStatus).mockClear();
    const 再次 = render(<健康观察 />);
    await act(async () => vi.advanceTimersByTimeAsync(0));
    再次.unmount();
    await act(async () => vi.advanceTimersByTimeAsync(3000));
    expect(api.initStatus).toHaveBeenCalledTimes(1);
  } finally {
    cleanup();
    vi.useRealTimers();
  }
});


it("任务提醒和确认框跨模块导航始终挂在真实应用宿主", async () => {
  render(<App />);
  act(() => useApp.setState({ scanning: true }));
  expect(screen.getByText("扫描期间请勿更改、移动或删除正在扫描的文件。")).toBeTruthy();
  await act(async () => useApp.setState({ module: "build" }));
  await screen.findByRole("textbox", { name: "生成草稿" });
  expect(screen.getByText("扫描期间请勿更改、移动或删除正在扫描的文件。")).toBeTruthy();
  act(() => { useApp.setState({ scanning: false, building: true }); });
  expect(screen.getByText("生成期间请勿更改、移动或删除输入文件及输出目录中的文件。")).toBeTruthy();
  act(() => { useApp.setState({ module: "classify", building: false }); useApp.getState().warnTask("跨页测试", "build", "生成失败"); });
  const 弹窗 = screen.getByRole("alertdialog");
  expect(弹窗.textContent).toContain("输出目录中的文件可能不完整");
  act(() => useApp.setState({ module: "build" }));
  expect(screen.getByRole("alertdialog")).toBe(弹窗);
  fireEvent.keyDown(document, { key: "Escape" });
  expect(screen.getByRole("alertdialog")).toBe(弹窗);
  fireEvent.click(screen.getByRole("button", { name: "确认" }));
  expect(screen.queryByRole("alertdialog")).toBeNull();
});

it("拖动区按下不再降级，隐藏时业务状态继续同步且恢复不重挂宿主", () => {
  useApp.setState({ result: 批次(1) });
  const { container } = render(<App />);
  const host = screen.getByTestId("结果宿主");
  const drag = document.createElement("div");
  drag.dataset.tauriDragRegion = "deep";
  container.append(drag);
  fireEvent.mouseDown(drag);
  expect(document.documentElement.classList.contains("is-dragging")).toBe(false);
  const visibility = vi.spyOn(document, "visibilityState", "get");
  visibility.mockReturnValue("hidden");
  act(() => document.dispatchEvent(new Event("visibilitychange")));
  expect(document.documentElement.dataset.visualPaused).toBe("true");
  act(() => useApp.setState({ scanning: false, result: 批次(8) }));
  expect(host.textContent).toContain("批次8");
  visibility.mockReturnValue("visible");
  act(() => document.dispatchEvent(new Event("visibilitychange")));
  expect(document.documentElement.dataset.visualPaused).toBeUndefined();
  expect(screen.getByTestId("结果宿主")).toBe(host);
  visibility.mockRestore();
});
