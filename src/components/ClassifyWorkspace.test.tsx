import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { ClassifyWorkspace } from "./ClassifyWorkspace";
import { TopBar } from "./TopBar";
import { WorkspaceHost } from "./WorkspaceHost";
import { useApp } from "../store/app";
import { idleTask, type ModProfile, type ScanResult } from "../lib/types";
import type { ClassifyLogEntry } from "../lib/bridge";
import { t } from "../i18n";
import { checkPath, invalidatePathCheck } from "../lib/path-check";

vi.mock("../lib/bridge", async (original) => ({ ...(await original<typeof import("../lib/bridge")>()), IN_TAURI: true }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));
vi.mock("../lib/path-check", () => ({ checkPath: vi.fn(async () => true), invalidatePathCheck: vi.fn() }));

const 目录 = "D:/中文实例/mods";
const 日志: ClassifyLogEntry = {
  run_id: 1, seq: 1, elapsed_ms: 10, level: "warn", category: "query", mod_id: "test",
  file_name: "测试.jar", source: "mcmod", message: "中文分类记录",
};
const 模组: ModProfile = {
  id: "test", file_name: "测试.jar", file_path: `${目录}/测试.jar`, file_size: 1,
  loader: "fabric", metadata_origin: "fabric.mod.json", descriptor_read: true,
  warnings: [], nested_jars: 0, mod_id: "test", display_name: "测试模组",
  description: "", version: "1", declared_environment: null, entrypoints: [],
  dependency_sides: [], readable: true, read_error: null, overridden: false,
  verdict: { requirement: "unresolved", supporting: [], dissenting: [], inconclusive: [] },
};
const 快照: ScanResult = {
  run_id: 1, finished_at: "2026-11-22T00:00:00Z", directory: 目录, profiles: [模组], cancelled: false,
  summary: { total: 1, both_sides: 0, display_only: 0, unresolved: 1, contested: 0, damaged: 0, elapsed_ms: 1000 },
};
const 测试配置 = { ui: {}, overrides: [] } as unknown as NonNullable<ReturnType<typeof useApp.getState>["config"]>;
const 导航 = () => screen.getByRole("navigation", { name: "分类步骤" });
const 步骤 = (name: string) => within(导航()).getByRole<HTMLButtonElement>("button", { name: new RegExp(`^${name} ·`) });
const 日志开关 = () => screen.getByRole("button", { name: t("classify.tab.logs") });

function 更多操作() {
  const summary = screen.getByText(t("results.moreActions"));
  if (!summary.parentElement?.hasAttribute("open")) fireEvent.click(summary);
  return summary;
}

beforeEach(() => {
  vi.clearAllMocks();
  useApp.setState({
    module: "classify", classifyTab: "flow", selectedDir: "", config: 测试配置,
    result: null, live: [], scanning: false, restored: false, inspectingId: null, building: false, importBusy: false,
    search: "", filter: "all", scanTask: idleTask(), scanRead: 0, scanPending: null, scanEta: null, stage: null,
    classifyLog: [日志], classifyLogDropped: 0, notify: { error: vi.fn() } as never, cancel: vi.fn(), openPathSafe: vi.fn(),
    runScan: vi.fn(async () => { useApp.setState({ scanning: true, scanTask: { ...idleTask(), status: "running" } }); }),
  });
});
afterEach(cleanup);

function 结果草稿() {
  const [value, setValue] = useState("");
  return <div data-results-scroll><input aria-label="结果筛选草稿" value={value} onChange={(e) => setValue(e.target.value)} /></div>;
}

function 页面({ draft = false }: { draft?: boolean } = {}) {
  const tab = useApp((s) => s.classifyTab);
  const module = useApp((s) => s.module);
  return <><TopBar /><WorkspaceHost active={module === "classify"}><ClassifyWorkspace tab={tab}>{draft ? <结果草稿 /> : null}</ClassifyWorkspace></WorkspaceHost></>;
}

it("三步轨道不重复显示前后按钮，选目录进入扫描，成功后自动进入结果", async () => {
  vi.mocked(open).mockResolvedValue(目录);
  const { container } = render(<页面 draft />);
  const list = 导航().querySelector(".build-steps-list")! as HTMLElement;
  expect(list.style.gridTemplateColumns).toBe("repeat(3, minmax(0, 1fr))");
  expect(Array.from(list.querySelectorAll("button"), (item) => item.disabled)).toEqual([false, true, true]);
  expect(步骤("选择目录").getAttribute("aria-controls")).toBe("classify-stage-1");
  expect(步骤("选择目录").getAttribute("aria-current")).toBe("step");
  expect(container.querySelector(".build-workspace-footer")).toBeNull();
  const 目录区 = screen.getByRole("region", { name: "选择目录" });
  const 目录标题 = within(目录区).getByRole("heading", { level: 2, name: "选择目录" });
  expect(目录区.getAttribute("aria-labelledby")).toBe(目录标题.id);
  expect(within(目录区).getByText(t("classify.steps.pickHint"))).toBeTruthy();
  expect(screen.getAllByRole("button", { name: "浏览目录" })).toHaveLength(1);
  expect(within(目录区).getAllByRole("button")).toHaveLength(1);
  await act(async () => { fireEvent.click(within(目录区).getByRole("button", { name: "浏览目录" })); });
  expect(useApp.getState().selectedDir).toBe(目录);
  expect(within(目录区).getByText(目录).classList.contains("selectable")).toBe(true);
  expect(screen.getAllByRole("button", { name: "开始分类" })).toHaveLength(1);
  expect(日志开关().getAttribute("aria-expanded")).toBe("false");
  expect(screen.queryByRole("textbox", { name: t("log.searchPlaceholder") })).toBeNull();
  fireEvent.click(日志开关());
  const 内嵌日志 = document.getElementById(日志开关().getAttribute("aria-controls")!)!;
  expect(within(内嵌日志).getByRole("button", { name: "全部（1）", pressed: true })).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "开始分类" }));
  expect(useApp.getState().runScan).toHaveBeenCalledExactlyOnceWith({ autoOutput: true });
  act(() => useApp.setState({ classifyLog: [日志, { ...日志, seq: 2, level: "info", message: "正在读取模组" }] }));
  expect(within(内嵌日志).getAllByRole("listitem")[0]?.textContent).toContain("正在读取模组");
  expect(步骤("分类结果").disabled).toBe(true);
  act(() => useApp.setState({ scanning: false, scanTask: { ...idleTask(), status: "success", stage: "已完成" }, result: 快照 }));
  expect(步骤("分类结果").getAttribute("aria-current")).toBe("step");
  expect(步骤("分类结果").getAttribute("data-state")).toBe("done");
  expect(screen.queryByRole("button", { name: /下一步/ })).toBeNull();
});

it("回到已选择的目录可前往扫描，回到已完成的扫描可直接看结果，两者均不启动扫描", () => {
  useApp.setState({ selectedDir: 目录, classifyTab: "pick", result: 快照 });
  render(<页面 />);
  const 继续 = screen.getByRole("button", { name: t("classify.steps.goScan") });
  expect(继续.getAttribute("data-variant")).toBe("primary");
  fireEvent.click(继续);
  expect(document.activeElement).toBe(screen.getByRole("region", { name: t("classify.steps.scan") }));
  const 回看 = screen.getByRole("button", { name: t("classify.steps.goResults") });
  expect(回看.getAttribute("data-variant")).toBe("primary");
  fireEvent.click(回看);
  expect(document.activeElement).toBe(screen.getByRole("region", { name: t("classify.tab.results") }));
  expect(useApp.getState().runScan).not.toHaveBeenCalled();
});

it("选择目录失败可重试；在途双击与离开模块后的迟到回执均不提交目录", async () => {
  vi.mocked(open).mockRejectedValueOnce(new Error("目录选择不可用"));
  let resolve!: (value: string) => void;
  vi.mocked(open).mockReturnValueOnce(new Promise((done) => { resolve = done; }));
  render(<页面 />);
  const button = screen.getByRole<HTMLButtonElement>("button", { name: "浏览目录" });
  await act(async () => { fireEvent.click(button); });
  expect(useApp.getState().notify.error).toHaveBeenCalledOnce();
  expect(button.disabled).toBe(false);
  fireEvent.click(button);
  fireEvent.click(button);
  expect(open).toHaveBeenCalledTimes(2);
  act(() => useApp.setState({ module: "settings" }));
  await act(async () => { resolve(目录); });
  expect(useApp.getState().selectedDir).toBe("");
});

it("选择目录后离开结果步骤即作废校验，来回切换也不提交旧路径", async () => {
  useApp.setState({ selectedDir: 目录, result: 快照, classifyTab: "results" });
  vi.mocked(open).mockResolvedValueOnce("D:/不应采用/mods");
  let resolve!: (accepted: boolean) => void;
  vi.mocked(checkPath).mockReturnValueOnce(new Promise((done) => { resolve = done; }));
  render(<页面 />);
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: t("results.changeDirectory") })); });
  expect(checkPath).toHaveBeenCalledWith("D:/不应采用/mods", "mods", { scope: "classify-directory-picker" });
  act(() => {
    useApp.getState().setClassifyTab("scan");
    useApp.getState().setClassifyTab("results");
  });
  expect(invalidatePathCheck).toHaveBeenCalledWith("classify-directory-picker");
  await act(async () => resolve(true));
  expect(useApp.getState().selectedDir).toBe(目录);
  expect(useApp.getState().result).toBe(快照);
});

it("默认步骤收到迟到的历史快照时，把扫描区焦点移到结果区", () => {
  useApp.setState({ selectedDir: 目录 });
  render(<页面 />);
  screen.getByRole("button", { name: "开始分类" }).focus();
  act(() => useApp.setState({ result: 快照, restored: true }));
  expect(document.activeElement).toBe(screen.getByRole("region", { name: t("classify.tab.results") }));
});

it("日志默认折叠，结果及日志的筛选和滚动在两步骤往返中保持", () => {
  useApp.setState({ selectedDir: 目录, result: 快照 });
  const { container } = render(<页面 draft />);
  const 结果输入 = screen.getByRole<HTMLInputElement>("textbox", { name: "结果筛选草稿" });
  fireEvent.change(结果输入, { target: { value: "仅看前置库" } });
  const 结果滚动 = container.querySelector<HTMLElement>("[data-results-scroll]")!;
  结果滚动.scrollTop = 137;
  fireEvent.click(步骤("扫描模组"));
  expect(screen.queryByRole("textbox", { name: "结果筛选草稿" })).toBeNull();
  expect(结果输入.closest("[data-workspace-host]")?.hasAttribute("inert")).toBe(true);
  expect(useApp.getState().classifyTab).toBe("scan");
  expect(日志开关().getAttribute("aria-expanded")).toBe("false");
  fireEvent.click(日志开关());
  const 日志输入 = screen.getByRole<HTMLInputElement>("textbox", { name: t("log.searchPlaceholder") });
  fireEvent.change(日志输入, { target: { value: "中文" } });
  const 日志滚动 = container.querySelector<HTMLElement>(".classify-log-scroll")!;
  日志滚动.scrollTop = 250;
  expect(日志滚动.tabIndex).toBe(0);
  expect(screen.getByText(/中文分类记录/)).toBeTruthy();
  fireEvent.click(日志开关());
  expect(screen.queryByRole("textbox", { name: t("log.searchPlaceholder") })).toBeNull();
  fireEvent.click(日志开关());
  fireEvent.click(步骤("分类结果"));
  expect(screen.getByRole("textbox", { name: "结果筛选草稿" })).toBe(结果输入);
  expect(结果输入.value).toBe("仅看前置库");
  expect(结果滚动.scrollTop).toBe(137);
  expect(screen.queryByRole("textbox", { name: t("log.searchPlaceholder") })).toBeNull();
  act(() => useApp.getState().setClassifyTab("scan"));
  expect(screen.getByRole("textbox", { name: t("log.searchPlaceholder") })).toBe(日志输入);
  expect(日志输入.value).toBe("中文");
  expect(日志滚动.scrollTop).toBe(250);
});

it("恢复快照自动打开分类结果，改判记录的旧 results 路由可定位详情，切步骤后回看", () => {
  useApp.setState({ selectedDir: 目录, result: 快照, restored: true });
  render(<页面 />);
  expect(步骤("分类结果").getAttribute("aria-current")).toBe("step");
  act(() => {
    useApp.getState().setModule("settings");
    useApp.getState().inspect(模组.id);
    useApp.getState().setClassifyTab("results");
    useApp.getState().setModule("classify");
  });
  const 对话框 = screen.getByRole("dialog", { name: "测试模组" });
  expect(within(对话框).getByText(t("detail.override"))).toBeTruthy();
  act(() => useApp.getState().setClassifyTab("scan"));
  expect(screen.queryByRole("dialog")).toBeNull();
  act(() => useApp.getState().setClassifyTab("results"));
  expect(screen.getByRole("dialog", { name: "测试模组" })).toBe(对话框);
});

it("失败时留在扫描步骤并可继续浏览日志", async () => {
  useApp.setState({ selectedDir: 目录, classifyTab: "scan", config: null, scanTask: { ...idleTask(), status: "failed", error: "扫描失败" } });
  render(<页面 />);
  expect(screen.getByText("扫描失败")).toBeTruthy();
  fireEvent.click(日志开关());
  act(() => useApp.setState({ classifyLog: [日志, { ...日志, seq: 2, message: "新的错误记录" }] }));
  expect(screen.getByText(/新的错误记录/)).toBeTruthy();
});

it.each([
  { label: "取消", result: { ...快照, cancelled: true }, status: "cancelled" as const },
  { label: "局部重扫失败后旧完整结果", result: 快照, status: "failed" as const },
])("$label 仅可回看部分详情", ({ result, status }) => {
  useApp.setState({ selectedDir: 目录, classifyTab: "results", result, scanTask: { ...idleTask(), status }, inspectingId: 模组.id });
  render(<页面 />);
  expect(screen.getByText(t("classify.steps.readOnly"))).toBeTruthy();
  if (status === "failed") expect(screen.getByText(t("results.status.previousBatch", { total: 1 }))).toBeTruthy();
  const 对话框 = screen.getByRole("dialog", { name: "测试模组" });
  expect(within(对话框).queryByText(t("detail.override"))).toBeNull();
  expect(screen.queryByRole("button", { name: t("results.export") })).toBeNull();
  expect(screen.getByRole("button", { name: t("build.classify.rerun") }).getAttribute("data-variant")).toBe("primary");
});

it("空扫描进入结果但不显示输出入口，更换目录后不再展示旧结果", () => {
  useApp.setState({ selectedDir: 目录, classifyTab: "scan", result: { ...快照, profiles: [], summary: { ...快照.summary, total: 0 } } });
  render(<页面 />);
  expect(步骤("分类结果").getAttribute("aria-current")).toBe("step");
  expect(screen.getByText(t("results.noMods"))).toBeTruthy();
  expect(screen.getByText(t("results.next.empty"))).toBeTruthy();
  expect(screen.getByRole("button", { name: t("results.changeDirectory") }).getAttribute("data-variant")).toBe("primary");
  expect(screen.getByText(t("table.empty.title")).closest(".classify-results-empty")).toBeTruthy();
  expect(screen.queryByText(t("table.empty.desc"))).toBeNull();
  expect(screen.queryByRole("button", { name: t("results.openAutoOutput") })).toBeNull();
  act(() => useApp.getState().setSelectedDir("D:/另一个实例/mods"));
  expect(步骤("扫描模组").getAttribute("aria-current")).toBe("step");
  expect(步骤("分类结果").disabled).toBe(true);
});

it("自动输出部分失败保留结果及本轮目录，且能展开失败文件", () => {
  const output_directory = "D:/工具/data/2026年11月22日15时27分";
  const output_report = { copied: [], skipped: [], failed: [{ file_name: "测试.jar", reason: "无权限" }], total_bytes: 0, cancelled: false };
  useApp.setState({ selectedDir: 目录, classifyTab: "results", result: { ...快照, output_directory, output_report, output_error: "无法写入目标" } });
  render(<页面 />);
  expect(screen.getByRole("heading", { level: 2, name: t("classify.tab.results") })).toBeTruthy();
  expect(screen.getByRole("alert").textContent).toContain("无法写入目标");
  expect(screen.getByText(t("results.next.archiveError"))).toBeTruthy();
  expect(screen.getByText("测试.jar：无权限")).toBeTruthy();
  const 本次输出 = screen.getByRole("button", { name: t("results.openAutoOutput") });
  expect(本次输出.parentElement?.classList.contains("button-group-surface")).toBe(false);
  fireEvent.click(本次输出);
  expect(useApp.getState().openPathSafe).toHaveBeenCalledWith(output_directory);
});

it("成功自动归档用后端本批目录；取消后不显示归档入口", () => {
  const output_directory = "D:/工具/data/输出/分类模组/本批";
  const archived = { ...快照, output_directory, output_report: {
    copied: [{ file_name: "测试.jar", file_size: 4, from: `${目录}/测试.jar`, to: `${output_directory}/服务端/测试.jar`, requirement: "both-sides" as const }],
    skipped: [], failed: [], total_bytes: 4, cancelled: false,
  } };
  useApp.setState({ selectedDir: 目录, classifyTab: "results", result: archived });
  render(<页面 />);
  fireEvent.click(screen.getByRole("button", { name: t("results.openAutoOutput") }));
  expect(useApp.getState().openPathSafe).toHaveBeenCalledExactlyOnceWith(output_directory);
  expect(useApp.getState().config).toBe(测试配置);
  act(() => useApp.setState({ result: { ...archived, cancelled: true }, scanTask: { ...idleTask(), status: "cancelled" } }));
  expect(screen.queryByRole("button", { name: t("results.openAutoOutput") })).toBeNull();
});

it("结果可直接重扫，扫描完成后焦点回到结果区", () => {
  useApp.setState({ selectedDir: 目录, result: 快照, classifyTab: "results" });
  render(<页面 />);
  const 更多 = 更多操作();
  expect(更多.parentElement?.hasAttribute("open")).toBe(true);
  expect(screen.getByRole("button", { name: t("results.export") })).toBeTruthy();
  fireEvent.keyDown(screen.getByRole("button", { name: t("results.export") }), { key: "Escape" });
  expect(更多.parentElement?.hasAttribute("open")).toBe(false);
  expect(document.activeElement).toBe(更多);
  更多操作();
  const 重扫 = screen.getByRole("button", { name: t("build.classify.rerun") });
  重扫.focus();
  fireEvent.click(重扫);
  expect(useApp.getState().runScan).toHaveBeenCalledExactlyOnceWith({ autoOutput: true });
  expect(document.activeElement).toBe(screen.getByRole("region", { name: t("classify.steps.scan") }));
  act(() => useApp.setState({ scanning: false, result: { ...快照, run_id: 2 }, scanTask: { ...idleTask(), status: "success" } }));
  expect(document.activeElement).toBe(screen.getByRole("region", { name: t("classify.tab.results") }));
});

it("结果可直接打开目录选择，取消不离开，选中后不自动重扫", async () => {
  useApp.setState({ selectedDir: 目录, result: 快照, classifyTab: "results" });
  vi.mocked(open).mockResolvedValueOnce(null).mockResolvedValueOnce("D:/另一个实例/mods");
  render(<页面 />);
  const 更换 = screen.getByRole("button", { name: t("results.changeDirectory") });
  await act(async () => { fireEvent.click(更换); });
  expect(useApp.getState().result).toBe(快照);
  expect(useApp.getState().classifyTab).toBe("results");
  await act(async () => { fireEvent.click(更换); });
  expect(useApp.getState().selectedDir).toBe("D:/另一个实例/mods");
  expect(useApp.getState().runScan).not.toHaveBeenCalled();
  expect(document.activeElement).toBe(screen.getByRole("region", { name: t("classify.steps.scan") }));
});

it("核验、复制各有独立文案，复制已提交时不暴露可用停止动作", () => {
  useApp.setState({ selectedDir: 目录, classifyTab: "scan", scanning: true, scanTask: { ...idleTask(), status: "running" }, stage: { kind: "finalizing", total: 3 } });
  render(<页面 />);
  expect(screen.getByText(t("classify.steps.saving"))).toBeTruthy();
  expect(screen.getByRole<HTMLButtonElement>("button", { name: t("classify.stop") }).disabled).toBe(false);
  act(() => useApp.setState({ stage: { kind: "copying-output" } }));
  expect(screen.getByText(t("stage.copyingOutput"))).toBeTruthy();
  expect(screen.getByText(t("classify.steps.copyingLocked"))).toBeTruthy();
  expect(screen.queryByRole("button", { name: t("classify.stop") })).toBeNull();
  const 复制 = screen.getByRole<HTMLButtonElement>("button", { name: t("classify.steps.copying") });
  expect(复制.disabled).toBe(true);
  fireEvent.click(复制);
  expect(useApp.getState().cancel).not.toHaveBeenCalled();
});

it("局部重扫留在结果，隐藏的文本输入不抢日志快捷键", () => {
  useApp.setState({ selectedDir: 目录, result: 快照, classifyTab: "results", scanTask: { ...idleTask(), status: "success" } });
  render(<页面 />);
  act(() => useApp.setState({ scanning: true, scanTask: { ...idleTask(), status: "running", stage: "复筛", percent: 62.4 } }));
  expect(步骤("分类结果").getAttribute("aria-current")).toBe("step");
  const bar = screen.getByRole("progressbar", { name: t("task.scanTitle") });
  expect(bar.getAttribute("aria-valuenow")).toBe("62");
  expect(screen.getAllByRole("button", { name: "停止" })).toHaveLength(1);
  fireEvent.click(screen.getByRole("button", { name: "停止" }));
  expect(useApp.getState().cancel).toHaveBeenCalledOnce();
  act(() => useApp.setState({ scanning: false, result: { ...快照, run_id: 2, partial: true }, scanTask: { ...idleTask(), status: "success" } }));
  act(() => useApp.getState().setClassifyTab("scan"));
  fireEvent.click(日志开关());
  const 输入 = screen.getByRole("textbox", { name: t("log.searchPlaceholder") });
  输入.focus();
  fireEvent.keyDown(输入, { key: "f", ctrlKey: true });
  expect(document.activeElement).toBe(输入);
});

it.each(["building", "importBusy"] as const)("其他任务 %s 占用时不能扫描、选目录或改判", (忙碌字段) => {
  useApp.setState({ selectedDir: 目录, result: 快照, classifyTab: "results", [忙碌字段]: true });
  render(<页面 />);
  fireEvent.click(步骤("选择目录"));
  expect(screen.getByRole<HTMLButtonElement>("button", { name: "浏览目录" }).disabled).toBe(true);
  expect(screen.getByRole<HTMLButtonElement>("button", { name: "清空结果" }).disabled).toBe(true);
  fireEvent.click(步骤("扫描模组"));
  expect(screen.getByRole<HTMLButtonElement>("button", { name: "重新分类" }).disabled).toBe(true);
  fireEvent.click(步骤("分类结果"));
  expect(screen.queryByRole("button", { name: t("results.export") })).toBeNull();
});

it("扫描动作状态保留节点，失败后重试和原生日志、目录入口可用", () => {
  useApp.setState({ selectedDir: 目录, classifyTab: "scan" });
  const { container } = render(<页面 />);
  const 状态行 = container.querySelector(".classify-task-line");
  const 按钮 = screen.getByRole<HTMLButtonElement>("button", { name: "开始分类" });
  act(() => useApp.setState({ scanning: true, scanRead: 202, scanPending: 7, scanTask: { ...idleTask(), status: "running", stage: "联网核查", percent: 62.4 } }));
  expect(screen.getByRole("button", { name: "停止" })).toBe(按钮);
  expect(container.querySelector(".classify-task-line")).toBe(状态行);
  expect(container.querySelector("[data-scan-read]")?.textContent).toBe("已读 202 个");
  expect(container.querySelector("[data-scan-pending]")?.textContent).toBe("待确认 7");
  act(() => useApp.setState({ scanTask: { ...idleTask(), status: "cancelling" } }));
  expect(screen.getByRole("button", { name: "正在停止…" })).toBe(按钮);
  expect(按钮.disabled).toBe(true);
  act(() => useApp.setState({ scanning: false, scanTask: { ...idleTask(), status: "failed", error: "读取失败，请检查目录权限", retryable: true, logPath: "D:/日志.txt" } }));
  expect(screen.queryByRole("progressbar")).toBeNull();
  expect(状态行?.textContent).toBe("读取失败，请检查目录权限");
  fireEvent.click(screen.getByRole("button", { name: "查看日志" }));
  fireEvent.click(screen.getByRole("button", { name: "打开目录" }));
  expect(useApp.getState().openPathSafe).toHaveBeenNthCalledWith(1, "D:/日志.txt");
  expect(useApp.getState().openPathSafe).toHaveBeenNthCalledWith(2, 目录);
  fireEvent.click(screen.getByRole("button", { name: "重试" }));
  expect(useApp.getState().runScan).toHaveBeenCalledOnce();
});

it("将中文长目录留在独立可选字段，不在每次阶段变更时重复播报", () => {
  const 路径 = `D:/实例/${"中文超长目录-".repeat(30)}/mods`;
  useApp.setState({ selectedDir: 路径, classifyTab: "scan" });
  render(<页面 />);
  const 扫描区 = screen.getByRole("region", { name: "扫描模组" });
  const 原路径 = within(扫描区).getByTitle(路径);
  expect(原路径.textContent).toBe(路径);
  expect(原路径.classList.contains("selectable")).toBe(true);
  expect(within(扫描区).getByText(t("classify.directory.current"))).toBeTruthy();
  expect(within(扫描区).getByRole("status").textContent).toBe(t("classify.steps.ready"));
  act(() => useApp.setState({ scanning: true, scanTask: { ...idleTask(), status: "running", stage: "联网核查", percent: 54 } }));
  expect(within(扫描区).getByTitle(路径)).toBe(原路径);
  expect(within(扫描区).getByRole("status").textContent).toBe("联网核查");
});

it("阶段失效显式提示并保持 ETA 槽位", () => {
  vi.useFakeTimers({ toFake: ["performance", "setTimeout", "clearTimeout"] });
  try {
    useApp.setState({ selectedDir: 目录, scanning: true, scanTask: { ...idleTask(), status: "running", stage: "联网核查" },
      scanEta: { state: "estimated", remainingMs: 16_000, expiresAt: 500 } });
    render(<页面 />);
    const 槽位 = screen.getByText(/本阶段预计剩余约 20\s*秒/);
    act(() => vi.advanceTimersByTime(499));
    expect(screen.getByText(/本阶段预计剩余约 20\s*秒/)).toBe(槽位);
    act(() => vi.advanceTimersByTime(2));
    expect(screen.getByText(t("task.etaStalled"))).toBe(槽位);
    expect(槽位.getAttribute("data-scan-eta")).toBe("stalled");
    act(() => useApp.setState({ scanEta: { state: "sampling", expiresAt: 1_500 } }));
    expect(screen.getByText(t("task.etaCalculating"))).toBe(槽位);
  } finally { vi.useRealTimers(); }
});
