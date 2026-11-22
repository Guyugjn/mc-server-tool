/** 通知展示与应用适配的边界和行动失败反馈。 */
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { AppNotices } from "./AppNotices";
import { NoticeStack } from "./ui";
import { useApp } from "../store/app";

beforeEach(() => { useApp.setState({ notices: [] }); });
afterEach(cleanup);

it("空栈保持常驻，每条通知独立选择播报级别并支持退出", () => {
  const dismiss = vi.fn();
  const { container, rerender } = render(<NoticeStack notices={[]} dismissNotice={dismiss} onActionError={vi.fn()} />);
  const host = container.firstElementChild;
  rerender(<NoticeStack notices={[{ id: 1, level: "error", message: "失败" }, { id: 2, level: "success", message: "成功" }]} dismissNotice={dismiss} onActionError={vi.fn()} />);
  expect(screen.getByText("失败").closest('[role="status"]')?.getAttribute("aria-live")).toBe("assertive");
  expect(screen.getByText("成功").closest('[role="status"]')?.getAttribute("aria-live")).toBe("polite");
  fireEvent.click(screen.getAllByRole("button", { name: "关闭提示" })[0]!);
  expect(dismiss).toHaveBeenCalledWith(1);
  rerender(<NoticeStack notices={[]} dismissNotice={dismiss} onActionError={vi.fn()} />);
  expect(container.firstElementChild).toBe(host);
});

it.each([false, true])("通知行动同步/异步失败均经应用适配给出错误（异步=%s）", async (asyncFailure) => {
  useApp.setState({ notices: [{ id: 3, level: "warning", message: "需要处理", action: { label: "执行", run: () => {
    if (asyncFailure) return Promise.reject(new Error("测试动作失败"));
    throw new Error("测试动作失败");
  } } }] });
  render(<AppNotices />);
  await act(async () => fireEvent.click(screen.getByRole("button", { name: "执行" })));
  expect(screen.getByText(/打开失败.*测试动作失败/)).toBeTruthy();
});
