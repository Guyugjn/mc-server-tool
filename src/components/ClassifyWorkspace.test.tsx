/** 分类结果与日志标签的空间、状态和隐藏交互隔离。 */
import { afterEach, beforeEach, expect, it } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { useState } from "react";
import { ClassifyWorkspace } from "./ClassifyWorkspace";
import { TopBar } from "./TopBar";
import { ResultsTable } from "./ResultsTable";
import { useApp } from "../store/app";
import { idleTask, type ModProfile } from "../lib/types";
import type { ClassifyLogEntry } from "../lib/bridge";
import { t } from "../i18n";

const 日志: ClassifyLogEntry = {
  seq: 1, elapsed_ms: 10, level: "warn", category: "query", mod_id: "test",
  file_name: "测试.jar", source: "mcmod", message: "中文分类记录",
};

beforeEach(() => {
  useApp.setState({
    module: "classify", classifyTab: "results", selectedDir: "", config: null,
    result: null, live: [], scanning: false, restored: false, inspectingId: null,
    search: "", filter: "all", scanTask: idleTask(), classifyLog: [日志], classifyLogDropped: 0,
  });
});
afterEach(cleanup);

function 结果草稿() {
  const [value, setValue] = useState("");
  return <div data-results-scroll><input aria-label="结果筛选草稿" value={value} onChange={(e) => setValue(e.target.value)} /></div>;
}

function 页面({ table = false }: { table?: boolean }) {
  const tab = useApp((s) => s.classifyTab);
  return <><TopBar /><ClassifyWorkspace tab={tab}>{table ? <ResultsTable /> : <结果草稿 />}</ClassifyWorkspace></>;
}

it("结果和日志为同级标签，各自独占内容区并保留输入及滚动", () => {
  const { container } = render(<页面 />);
  const 结果输入 = screen.getByRole("textbox", { name: "结果筛选草稿" }) as HTMLInputElement;
  fireEvent.change(结果输入, { target: { value: "仅看前置库" } });
  const 结果滚动 = container.querySelector<HTMLElement>("[data-results-scroll]")!;
  结果滚动.scrollTop = 137;
  expect(screen.queryByPlaceholderText(t("log.searchPlaceholder"))).toBeNull();

  fireEvent.click(screen.getByRole("tab", { name: "分类日志" }));
  expect(screen.getByRole("tab", { name: "分类日志" }).getAttribute("aria-selected")).toBe("true");
  expect(screen.queryByRole("textbox", { name: "结果筛选草稿" })).toBeNull();
  expect(结果输入.closest("[data-workspace-host]")?.hasAttribute("inert")).toBe(true);
  const 日志输入 = screen.getByPlaceholderText(t("log.searchPlaceholder")) as HTMLInputElement;
  fireEvent.change(日志输入, { target: { value: "中文" } });
  const 日志滚动 = container.querySelector<HTMLElement>(".classify-log-scroll")!;
  日志滚动.scrollTop = 250;
  expect(日志滚动.classList.contains("flex-1")).toBe(true);
  expect(日志滚动.classList.contains("max-h-80")).toBe(false);
  expect(screen.getByText(/中文分类记录/)).toBeTruthy();

  fireEvent.click(screen.getByRole("tab", { name: "分类结果" }));
  expect(screen.getByRole("textbox", { name: "结果筛选草稿" })).toBe(结果输入);
  expect(结果输入.value).toBe("仅看前置库");
  expect(结果滚动.scrollTop).toBe(137);
  expect(screen.queryByRole("textbox", { name: t("log.searchPlaceholder") })).toBeNull();
  fireEvent.click(screen.getByRole("tab", { name: "分类日志" }));
  expect(screen.getByPlaceholderText(t("log.searchPlaceholder"))).toBe(日志输入);
  expect(日志输入.value).toBe("中文");
  expect(日志滚动.scrollTop).toBe(250);
});

it("懒加载判定说明和复制页后，返回结果仍保持原草稿节点", async () => {
  const { rerender } = render(<ClassifyWorkspace tab="results"><结果草稿 /></ClassifyWorkspace>);
  const 输入 = screen.getByRole("textbox", { name: "结果筛选草稿" }) as HTMLInputElement;
  fireEvent.change(输入, { target: { value: "懒加载切换仍保留" } });
  // 等待真实动态模块及 Suspense 重试，不把测试库默认的 1 秒当作模块加载预算。
  await act(async () => {
    rerender(<ClassifyWorkspace tab="about"><结果草稿 /></ClassifyWorkspace>);
    await import("../pages/About");
  });
  expect(await screen.findByText(t("about.description"), {}, { timeout: 5_000 })).toBeTruthy();
  await act(async () => {
    rerender(<ClassifyWorkspace tab="output"><结果草稿 /></ClassifyWorkspace>);
    await import("../pages/Output");
  });
  await waitFor(() => expect(document.querySelector(".lucide-copy")).not.toBeNull(), { timeout: 5_000 });
  expect(screen.getByText(t("common.loading"))).toBeTruthy();
  rerender(<ClassifyWorkspace tab="results"><结果草稿 /></ClassifyWorkspace>);
  expect(screen.getByRole("textbox", { name: "结果筛选草稿" })).toBe(输入);
  expect(输入.value).toBe("懒加载切换仍保留");
}, 20_000);

it("无分类结果或扫描失败时，日志标签仍可查看并持续接收日志", () => {
  useApp.setState({ classifyTab: "logs", scanTask: { ...idleTask(), status: "failed", error: "扫描失败" } });
  render(<页面 />);
  expect(screen.getByText(/中文分类记录/)).toBeTruthy();
  act(() => useApp.setState({ classifyLog: [日志, { ...日志, seq: 2, message: "新的错误记录" }] }));
  expect(screen.getByText(/新的错误记录/)).toBeTruthy();
  expect(screen.getByRole("tabpanel", { name: "分类日志" })).toBeTruthy();
});

it("日志标签激活时，隐藏结果表不抢快捷键；返回结果后恢复导航", () => {
  const profile: ModProfile = {
    id: "test", file_name: "测试.jar", file_path: "D:/mods/测试.jar", file_size: 1,
    loader: "fabric", metadata_origin: "fabric.mod.json", descriptor_read: true,
    warnings: [], nested_jars: 0, mod_id: "test", display_name: "测试模组",
    description: "", version: "1", declared_environment: null, entrypoints: [],
    dependency_sides: [], readable: true, read_error: null, overridden: false,
    verdict: { requirement: "both-sides", supporting: [], dissenting: [], inconclusive: [] },
  };
  useApp.setState({ live: [profile] });
  render(<页面 table />);
  fireEvent.click(screen.getByRole("tab", { name: "分类日志" }));
  const 输入 = screen.getByPlaceholderText(t("log.searchPlaceholder"));
  输入.focus();
  fireEvent.keyDown(输入, { key: "f", ctrlKey: true });
  expect(document.activeElement).toBe(输入);
  fireEvent.keyDown(document, { key: "ArrowDown" });
  expect(useApp.getState().inspectingId).toBeNull();
  fireEvent.click(screen.getByRole("tab", { name: "分类结果" }));
  fireEvent.keyDown(document, { key: "ArrowDown" });
  expect(useApp.getState().inspectingId).toBe("test");
});
