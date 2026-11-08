/** 表格优先结果页的紧凑状态、功能保留与稳定高度链。 */
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { Results } from "./Results";
import { WorkspaceHost } from "../components/WorkspaceHost";
import { useApp } from "../store/app";
import { t } from "../i18n";
import type { ModProfile, ScanResult } from "../lib/types";

vi.mock("../lib/bridge", async (original) => ({ ...(await original<typeof import("../lib/bridge")>()), IN_TAURI: true }));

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
  result: 结果, live: 结果.profiles, scanning: false, restored: false, inspectingId: null, filter: "all", search: "",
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
  act(() => useApp.setState({ result: 结果, live: 结果.profiles, scanning: false }));
  expect(container.querySelector(".results-workspace")).toBe(根);
  expect(container.querySelector(".results-table-shell")).toBe(主体);
  act(() => useApp.setState({ result: null, live: [], scanning: false }));
  expect(container.querySelector(".results-workspace")).toBe(根);
  expect(container.querySelector(".results-table-shell")).toBe(主体);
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
  act(() => useApp.setState({ classifyTab: "logs" }));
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
  const 最后一个 = within(对话框).getByRole("button", { name: t("results.exportPickDir") });
  第一个.focus();
  fireEvent.keyDown(document, { key: "Tab", shiftKey: true });
  expect(document.activeElement).toBe(最后一个);
  fireEvent.keyDown(document, { key: "Tab" });
  expect(document.activeElement).toBe(第一个);
  fireEvent.keyDown(document, { key: "Escape" });
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(document.activeElement).toBe(打开);
});
