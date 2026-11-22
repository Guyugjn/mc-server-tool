/** 使用真实 App 宿主验证初始化与扫描不会重挂结果工作区。 */
import { useEffect } from "react";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import App from "./App";
import { useApp } from "./store/app";
import { idleTask, type ScanResult } from "./lib/types";

const 记录 = vi.hoisted(() => ({ 挂载: vi.fn(), 卸载: vi.fn() }));
vi.mock("./lib/bridge", async (original) => ({ ...(await original<typeof import("./lib/bridge")>()), IN_TAURI: false }));
vi.mock("./components/Sidebar", () => ({ Sidebar: () => null }));
vi.mock("./components/TopBar", () => ({ TopBar: () => null }));
vi.mock("./components/TitleBar", () => ({ TitleBar: () => null }));
vi.mock("./components/Wizard", () => ({ Wizard: () => null }));
vi.mock("./components/DataLocationNotice", () => ({ DataLocationNotice: () => null }));
vi.mock("./components/PathCheckDialog", () => ({ PathCheckDialog: () => null }));
vi.mock("./components/ClassifyLogPanel", () => ({ ClassifyLogPanel: () => <div>日志页</div> }));
vi.mock("./pages/Build", () => ({ Build: () => <input aria-label="生成草稿" defaultValue="" /> }));
vi.mock("./pages/Settings", () => ({ Settings: () => null }));
vi.mock("./pages/Results", () => ({ Results: () => {
  const scanning = useApp((s) => s.scanning);
  const result = useApp((s) => s.result);
  useEffect(() => { 记录.挂载(); return () => { 记录.卸载(); }; }, []);
  return <div data-testid="结果宿主">{scanning ? "当前扫描" : result ? `批次${result.run_id}` : "尚无结果"}<input aria-label="结果草稿" defaultValue="" /></div>;
} }));

beforeEach(() => {
  vi.clearAllMocks();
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
