/** 表格优先结果页的紧凑状态、功能保留与稳定高度链。 */
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { Results } from "./Results";
import { TitleBar } from "../components/TitleBar";
import { WorkspaceHost } from "../components/WorkspaceHost";
import { useApp } from "../store/app";
import { t } from "../i18n";
import type { ModProfile, ScanResult } from "../lib/types";

vi.mock("../lib/bridge", async (original) => ({ ...(await original<typeof import("../lib/bridge")>()), IN_TAURI: true }));
const { minimize } = vi.hoisted(() => ({ minimize: vi.fn(async () => {}) }));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({
    minimize, isMaximized: async () => false, isFocused: async () => true,
    onResized: async () => () => {}, onFocusChanged: async () => () => {},
  }),
}));

const 模组: ModProfile = {
  id: "a", file_name: "甲模组.jar", file_path: "D:/实例/mods/甲模组.jar", file_size: 1,
  loader: "fabric", metadata_origin: "fabric.mod.json", descriptor_read: true,
  warnings: [], nested_jars: 0, mod_id: "a", display_name: "甲模组", description: "",
  version: "1", declared_environment: null, entrypoints: [], dependency_sides: [],
  readable: true, read_error: null, overridden: false,
  verdict: { requirement: "both-sides", supporting: [], dissenting: [], inconclusive: [] },
};
const 待确认: ModProfile = { ...模组, id: "b", mod_id: "b", display_name: "乙模组", file_name: "乙模组.jar", verdict: { ...模组.verdict, requirement: "unresolved" } };
const 结果: ScanResult = {
  run_id: 8, directory: "D:/实例/mods", finished_at: "2026-11-08T07:00:00Z", cancelled: false,
  profiles: [模组, 待确认],
  summary: { total: 2, both_sides: 1, display_only: 0, unresolved: 1, contested: 0, damaged: 0, elapsed_ms: 1500 },
};
beforeEach(() => useApp.setState({
  module: "classify", classifyTab: "results",
  result: 结果, live: 结果.profiles, scanning: false, scanRead: 0, restored: false, inspectingId: null, filter: "all", search: "",
  config: { overrides: [], ui: { density: "comfortable" }, output: { write_csv: true, write_json: false, write_summary: false, write_html: false, write_markdown: false } } as never,
  copySummary: vi.fn(async () => true),
}));
afterEach(cleanup);

it("默认只有一条紧凑状态与操作，没有大横幅、重复统计和多层异常区", () => {
  const { container } = render(<Results />);
  const 工具区 = container.querySelector<HTMLElement>(".results-toolbar")!;
  const 状态行 = container.querySelector<HTMLElement>(".results-status-row")!;
  expect(Array.from(工具区.children)).toEqual([状态行]);
  expect(container.querySelector(".finish-banner")).toBeNull();
  expect(container.querySelector(".stats-grid")).toBeNull();
  expect(container.querySelector(".anim-page, .anim-pop")).toBeNull();
  expect(within(状态行).getByRole("status").textContent).toBe(t("results.status.complete", { total: 2, seconds: "1.5" }));
  expect(within(状态行).getByText(t("results.check.partUnresolved", { count: 1 }))).toBeTruthy();
  expect(screen.getByRole("tab", { name: /全部.*2/ })).toBeTruthy();
  expect(screen.getByRole("tab", { name: /两端都需要.*1/ })).toBeTruthy();
  expect(screen.getByRole("tab", { name: /待确认.*1/ })).toBeTruthy();
  expect(screen.getAllByRole("button", { name: t("results.export") })).toHaveLength(1);
  expect(screen.getAllByRole("button", { name: t("results.copySummary") })).toHaveLength(1);
  expect(screen.getAllByRole("button", { name: t("results.complete.gotoBuild") })).toHaveLength(1);
});

it.each([false, true])("独立和嵌入结果使用同一连续描边容器（嵌入：%s）", (嵌入) => {
  const { container } = render(<Results embedded={嵌入} />);
  const 外框 = container.querySelector(".results-table-shell > .results-frame")!;
  expect(外框).toBeTruthy();
  expect(外框.classList.contains("relative")).toBe(true);
  expect(外框.classList.contains("card-module")).toBe(true);
  expect(外框.contains(screen.getByRole("table"))).toBe(true);
  expect(外框.contains(screen.getByRole("tab", { name: /全部.*2/ }))).toBe(true);
});

it("状态和扫描结果变化不替换工作区根与主表格高度链", () => {
  const { container } = render(<Results />);
  const 根 = container.querySelector(".results-workspace");
  const 主体 = container.querySelector<HTMLElement>(".results-table-shell")!;
  const 卡片 = 主体.firstElementChild as HTMLElement;
  expect(主体.classList.contains("min-h-0")).toBe(true);
  expect(主体.classList.contains("flex-1")).toBe(true);
  expect(卡片.classList.contains("min-h-0")).toBe(true);
  expect(卡片.classList.contains("flex-1")).toBe(true);
  act(() => useApp.setState({ result: null, live: [], scanning: true, inspectingId: null }));
  expect(container.querySelector(".results-workspace")).toBe(根);
  expect(container.querySelector(".results-table-shell")).toBe(主体);
  expect(screen.getByText(t("results.status.scanning", { total: 0 }))).toBeTruthy();
  act(() => useApp.setState({ scanRead: 202, live: [模组, 待确认] }));
  expect(screen.getByText(t("results.status.scanning", { total: 202 }))).toBeTruthy();
  expect(screen.getByText(t("results.check.partUnresolved", { count: 1 }))).toBeTruthy();
  act(() => useApp.setState({ result: 结果, live: 结果.profiles, scanning: false }));
  expect(container.querySelector(".results-workspace")).toBe(根);
  expect(container.querySelector(".results-table-shell")).toBe(主体);
  act(() => useApp.setState({ result: null, live: [], scanning: false }));
  expect(container.querySelector(".results-workspace")).toBe(根);
  expect(container.querySelector(".results-table-shell")).toBe(主体);
});

it("局部重扫区分本轮读取与上次结果的待确认数", () => {
  useApp.setState({ scanning: true, scanRead: 1 });
  render(<Results />);
  expect(screen.getByText(t("results.status.scanning", { total: 1 }))).toBeTruthy();
  expect(screen.getByText(t("results.check.previousUnresolved", { count: 1 }))).toBeTruthy();
  expect(screen.queryByText(t("results.check.partUnresolved", { count: 1 }))).toBeNull();
});

it("上次结果与取消状态如实表达，不误报本轮完成", () => {
  render(<Results />);
  act(() => useApp.setState({ restored: true }));
  expect(screen.getByText(t("results.status.restored", { total: 2, seconds: "1.5" }))).toBeTruthy();
  act(() => useApp.setState({ restored: false, result: { ...结果, cancelled: true } }));
  expect(screen.getByText(t("results.status.cancelled", { total: 2, seconds: "1.5" }))).toBeTruthy();
});

it("需检查筛选、复制和模组详情仍可触发", () => {
  render(<Results />);
  fireEvent.click(screen.getByRole("button", { name: t("results.check.only") }));
  expect(screen.queryByText("甲模组")).toBeNull();
  expect(screen.getByText("乙模组")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: t("results.copySummary") }));
  expect(useApp.getState().copySummary).toHaveBeenCalledOnce();
  fireEvent.click(screen.getByRole("button", { name: /展开详情/ }));
  expect(useApp.getState().inspectingId).toBe("b");
  expect(screen.getByRole("dialog")).toBeTruthy();
});

it("详情遮罩脱离结果表隔离层，与标题栏共用外壳且窗口按钮仍可操作", async () => {
  const { container } = render(<div className="app-shell"><TitleBar /><main><Results /></main></div>);
  const 外壳 = container.firstElementChild!;
  const 品牌 = 外壳.querySelector(".titlebar-brand")!;
  const 最小化 = screen.getByRole("button", { name: t("titlebar.minimize") });
  const 触发 = within(screen.getByRole("row", { name: /甲模组/ })).getByRole("button", { name: /展开详情/ });
  expect(外壳.querySelector(".detail-modal-scrim")).toBeNull();
  触发.focus();
  fireEvent.click(触发);
  const 对话框 = screen.getByRole("dialog", { name: "甲模组" });
  const 模态层 = 对话框.closest(".detail-modal")!;
  const 遮罩 = 模态层.querySelector(".detail-modal-scrim")!;
  expect(模态层.parentElement?.parentElement).toBe(外壳);
  expect(模态层.closest(".results-frame, main")).toBeNull();
  expect(品牌.closest(".app-shell")).toBe(外壳);
  expect(遮罩.getAttribute("aria-hidden")).toBe("true");
  expect(document.activeElement).toBe(within(对话框).getByRole("heading", { level: 2, name: "甲模组" }));
  fireEvent.click(最小化);
  await waitFor(() => expect(minimize).toHaveBeenCalledOnce());
  expect(screen.getByRole("dialog", { name: "甲模组" })).toBe(对话框);
  fireEvent.mouseDown(遮罩);
  expect(screen.queryByRole("dialog")).toBeNull();
  await waitFor(() => expect(document.activeElement).toBe(触发));
});

it("常驻结果标签隐藏时不显示详情，返回后保留备注草稿和模态焦点", () => {
  function 宿主() {
    const tab = useApp((state) => state.classifyTab);
    return <div className="app-shell"><WorkspaceHost active={tab === "results"}><Results /></WorkspaceHost></div>;
  }
  render(<宿主 />);
  fireEvent.click(within(screen.getByRole("row", { name: /甲模组/ })).getByRole("button", { name: /展开详情/ }));
  const 对话框 = screen.getByRole("dialog", { name: "甲模组" });
  const 备注 = within(对话框).getByRole("textbox") as HTMLTextAreaElement;
  fireEvent.change(备注, { target: { value: "待核对的备注" } });
  act(() => useApp.setState({ classifyTab: "scan" }));
  expect(screen.queryByRole("dialog")).toBeNull();
  fireEvent.keyDown(document, { key: "Escape" });
  expect(useApp.getState().inspectingId).toBe("a");
  act(() => useApp.setState({ classifyTab: "results" }));
  expect(screen.getByRole("dialog", { name: "甲模组" })).toBe(对话框);
  expect(document.activeElement).toBe(within(对话框).getByRole("heading", { level: 2, name: "甲模组" }));
  expect(备注.value).toBe("待核对的备注");
});

it("隐藏结果时不遍历新扫描档案，再显示时读取最新状态且保留表格节点和筛选输入", () => {
  let reads = 0;
  const 新档案: ModProfile = {
    ...模组,
    id: "c", mod_id: "c", display_name: "甲模组新版",
    get verdict() { reads++; return 模组.verdict; },
  };
  const { rerender } = render(<WorkspaceHost active><Results /></WorkspaceHost>);
  const 搜索框 = screen.getByRole("textbox", { name: t("table.searchPlaceholder") }) as HTMLInputElement;
  fireEvent.change(搜索框, { target: { value: "甲模组" } });
  const 表格 = screen.getByRole("table");
  rerender(<WorkspaceHost active={false}><Results /></WorkspaceHost>);
  act(() => useApp.setState({ result: null, live: [新档案], scanning: true, scanRead: 3 }));
  act(() => useApp.setState({ live: [新档案], scanRead: 4 }));
  expect(reads).toBe(0);
  rerender(<WorkspaceHost active><Results /></WorkspaceHost>);
  expect(screen.getByRole("table")).toBe(表格);
  expect(screen.getByRole("textbox", { name: t("table.searchPlaceholder") })).toBe(搜索框);
  expect(搜索框.value).toBe("甲模组");
  expect(screen.getByText("甲模组新版")).toBeTruthy();
  expect(screen.getByText(t("results.status.scanning", { total: 4 }))).toBeTruthy();
  expect(reads).toBeGreaterThan(0);
});

it("常驻结果标签被隐藏时收起导出浮层，不抢回隐藏控件焦点", () => {
  function 宿主() {
    const tab = useApp((state) => state.classifyTab);
    return <WorkspaceHost active={tab === "results"}><Results /></WorkspaceHost>;
  }
  render(<宿主 />);
  const 打开 = screen.getByRole("button", { name: t("results.export") });
  打开.focus();
  fireEvent.click(打开);
  expect(screen.getByRole("dialog")).toBeTruthy();
  act(() => useApp.setState({ classifyTab: "scan" }));
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(document.activeElement).not.toBe(打开);
});

it("导出格式在独立浮层中显示，取消与Escape关闭并恢复原焦点", () => {
  const { container } = render(<Results />);
  const 打开 = screen.getByRole("button", { name: t("results.export") });
  打开.focus();
  fireEvent.click(打开);
  const 对话框 = screen.getByRole("dialog", { name: t("results.exportTitle") });
  expect(对话框.getAttribute("aria-modal")).toBe("true");
  expect(container.querySelector(".results-toolbar")?.contains(对话框)).toBe(false);
  expect(对话框.classList.contains("overflow-y-auto")).toBe(true);
  const 第一个 = within(对话框).getByRole("button", { name: t("common.close") });
  const 最后一个 = within(对话框).getByRole("button", { name: t("results.exportNow") });
  第一个.focus();
  fireEvent.keyDown(document, { key: "Tab", shiftKey: true });
  expect(document.activeElement).toBe(最后一个);
  fireEvent.keyDown(document, { key: "Tab" });
  expect(document.activeElement).toBe(第一个);
  fireEvent.keyDown(document, { key: "Escape" });
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(document.activeElement).toBe(打开);
});
