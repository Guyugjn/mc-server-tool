import { readFileSync } from "node:fs";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
vi.mock("../lib/bridge", async (original) => ({ ...(await original<typeof import("../lib/bridge")>()), probePath: vi.fn() }));
import { PathCheckDialog } from "./PathCheckDialog";
import { probePath } from "../lib/bridge";
import { checkPath } from "../lib/path-check";
import { TaskWarningDialog } from "../App";
import { useApp } from "../store/app";

afterEach(() => { cleanup(); useApp.setState({ taskWarnings: [], taskWarningSeen: [], taskWarningDetails: {} }); });

it("路径确认上方出现任务警告时 ESC 不关闭底层", async () => {
  vi.mocked(probePath).mockResolvedValue({ severity: "warning", message: "疑似误选", suggested_path: null, can_continue: true });
  render(<><PathCheckDialog /><TaskWarningDialog /></>);
  let action!: Promise<boolean>;
  await act(async () => { action = checkPath("D:/实例", "mods", { scope: "layer-test" }); await Promise.resolve(); });
  expect(screen.getAllByRole("alertdialog")).toHaveLength(1);
  act(() => useApp.getState().warnTask("叠层", "scan", "扫描失败"));
  expect(screen.getAllByRole("alertdialog")).toHaveLength(2);
  fireEvent.keyDown(document, { key: "Escape" });
  expect(screen.getAllByRole("alertdialog")).toHaveLength(2);
  fireEvent.click(screen.getByRole("button", { name: "确认" }));
  expect(screen.getAllByRole("alertdialog")).toHaveLength(1);
  fireEvent.keyDown(document, { key: "Escape" });
  expect(await action).toBe(false);
});

it("路径提示展示建议，焦点循环并通过 Escape 取消后恢复", async () => {
  vi.mocked(probePath).mockResolvedValue({ severity: "warning", message: "疑似误选", suggested_path: "D:/实例/mods", can_continue: true });
  render(<><button>原入口</button><PathCheckDialog /></>);
  const original = screen.getByText("原入口");
  original.focus();
  let action!: Promise<boolean>;
  await act(async () => { action = checkPath("D:/实例", "mods", { scope: "dialog-test" }); await Promise.resolve(); });
  expect(screen.getByText(/D:\/实例\/mods/)).toBeTruthy();
  const 弹窗 = screen.getByRole("alertdialog");
  expect(弹窗.classList.contains("ui-dialog-panel")).toBe(true);
  expect(readFileSync("src/components/launcher-theme.css", "utf8"))
    .toMatch(/\.ui-dialog-panel \{[^}]*max-block-size: 100%;[^}]*overflow: auto;/);
  const first = screen.getByText("重新选择");
  const last = screen.getByText("仍使用此路径");
  expect(document.activeElement).toBe(first);
  fireEvent.keyDown(document, { key: "Tab", shiftKey: true });
  expect(document.activeElement).toBe(last);
  fireEvent.keyDown(document, { key: "Escape" });
  expect(await action).toBe(false);
  expect(document.activeElement).toBe(original);
});
