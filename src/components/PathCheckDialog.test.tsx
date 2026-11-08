import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
vi.mock("../lib/bridge", () => ({ probePath: vi.fn() }));
import { PathCheckDialog } from "./PathCheckDialog";
import { probePath } from "../lib/bridge";
import { checkPath } from "../lib/path-check";

afterEach(() => cleanup());

it("路径提示展示建议，焦点循环并通过 Escape 取消后恢复", async () => {
  vi.mocked(probePath).mockResolvedValue({ severity: "warning", message: "疑似误选", suggested_path: "D:/实例/mods", can_continue: true });
  render(<><button>原入口</button><PathCheckDialog /></>);
  const original = screen.getByText("原入口");
  original.focus();
  let action!: Promise<boolean>;
  await act(async () => { action = checkPath("D:/实例", "mods", { scope: "dialog-test" }); await Promise.resolve(); });
  expect(screen.getByText(/D:\/实例\/mods/)).toBeTruthy();
  const 弹窗 = screen.getByRole("alertdialog");
  expect(弹窗.classList.contains("overflow-y-auto")).toBe(true);
  expect(弹窗.classList.contains("max-h-[calc(100dvh-48px)]")).toBe(true);
  const first = screen.getByText("重新选择");
  const last = screen.getByText("仍使用此路径");
  expect(document.activeElement).toBe(first);
  fireEvent.keyDown(document, { key: "Tab", shiftKey: true });
  expect(document.activeElement).toBe(last);
  fireEvent.keyDown(document, { key: "Escape" });
  expect(await action).toBe(false);
  expect(document.activeElement).toBe(original);
});
