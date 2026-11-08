import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { open } from "@tauri-apps/plugin-dialog";
import { TopBar } from "./TopBar";
import { useApp } from "../store/app";
import { t } from "../i18n";
import { idleTask } from "../lib/types";

vi.mock("../lib/bridge", async (original) => ({ ...(await original<typeof import("../lib/bridge")>()), IN_TAURI: true }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));
vi.mock("../lib/path-check", () => ({ checkPath: vi.fn(async () => true), invalidatePathCheck: vi.fn() }));

beforeEach(() => {
  vi.clearAllMocks();
  useApp.setState({ module: "classify", selectedDir: "", scanning: false, result: null, restored: false, classifyTab: "results", scanTask: { status: "idle" } as never, notify: { error: vi.fn() } as never });
});
afterEach(cleanup);

it("分类目录选择失败有反馈且可重试", async () => {
  vi.mocked(open).mockRejectedValue(new Error("目录选择不可用"));
  render(<TopBar />);
  const button = screen.getByRole("button", { name: /选择一个 mods 目录/ });
  await act(async () => { fireEvent.click(button); });
  expect(useApp.getState().notify.error).toHaveBeenCalled();
  expect((button as HTMLButtonElement).disabled).toBe(false);
});

it("目录选择在途时不重复打开，切换模块后丢弃旧目录", async () => {
  let resolve!: (value: string) => void;
  vi.mocked(open).mockReturnValue(new Promise((done) => { resolve = done; }));
  render(<TopBar />);
  const button = screen.getByRole("button", { name: /选择一个 mods 目录/ });
  fireEvent.click(button);
  fireEvent.click(button);
  expect(open).toHaveBeenCalledTimes(1);
  act(() => useApp.setState({ module: "settings" }));
  await act(async () => { resolve("D:/新实例/mods"); });
  expect(useApp.getState().selectedDir).toBe("");
});

it("扫描准备、运行、取消和完成只更新常驻行，不插入整块进度面板", () => {
  useApp.setState({ selectedDir: "D:/实例/mods", scanTask: idleTask(), runScan: vi.fn(), cancel: vi.fn() });
  const { container } = render(<TopBar />);
  const 状态行 = container.querySelector(".classify-task-line");
  const 按钮 = screen.getByRole("button", { name: "开始分类" });
  const 总节点 = container.querySelectorAll("*").length;
  act(() => useApp.setState({ scanning: true, scanTask: { ...idleTask(), status: "running", stage: "正在读取", done: 2, total: 8 } }));
  expect(container.querySelector(".classify-task-line")).toBe(状态行);
  expect(screen.getByRole("button", { name: "停止" })).toBe(按钮);
  expect(状态行?.textContent).toContain("正在读取");
  expect(container.querySelectorAll("*").length).toBe(总节点);
  act(() => useApp.setState({ scanTask: { ...idleTask(), status: "cancelling" } }));
  expect(screen.getByRole("button", { name: "正在停止…" })).toBe(按钮);
  expect((按钮 as HTMLButtonElement).disabled).toBe(true);
  act(() => useApp.setState({ scanning: false, scanTask: { ...idleTask(), status: "success" } }));
  expect(screen.getByRole("button", { name: "开始分类" })).toBe(按钮);
  expect(container.querySelector(".classify-task-line")).toBe(状态行);
});

it("失败原因仍保留，并提供重试与日志、目录入口", () => {
  const 重试 = vi.fn();
  const 打开 = vi.fn();
  useApp.setState({ selectedDir: "D:/实例/mods", runScan: 重试, openPathSafe: 打开, scanTask: { ...idleTask(), status: "failed", error: "读取失败，请检查目录权限", retryable: true, logPath: "D:/日志.txt" } });
  render(<TopBar />);
  expect(screen.getByRole("status").textContent).toContain("读取失败，请检查目录权限");
  fireEvent.click(screen.getByRole("button", { name: "重试" }));
  fireEvent.click(screen.getByRole("button", { name: "查看日志" }));
  fireEvent.click(screen.getByRole("button", { name: "打开目录" }));
  expect(重试).toHaveBeenCalledTimes(1);
  expect(打开).toHaveBeenNthCalledWith(1, "D:/日志.txt");
  expect(打开).toHaveBeenNthCalledWith(2, "D:/实例/mods");
});

it("主操作保留自身高度，不再让按钮溢出标题槽", () => {
  const { container } = render(<TopBar />);
  expect(container.querySelector(".page-heading-actions")?.classList.contains("h-6")).toBe(false);
  expect(screen.getByRole("button", { name: t("classify.startScan") })).toBeTruthy();
});
