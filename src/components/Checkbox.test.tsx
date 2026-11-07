/** 复选框名称、说明和点击命中范围。 */
import { afterEach, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { Checkbox } from "./ui";

afterEach(cleanup);

it("屏幕阅读器能通过可见文字识别复选框，并读出说明", () => {
  render(<Checkbox checked={false} onChange={() => {}} label="同意许可协议" hint="生成时写入协议文件" />);
  const input = screen.getByRole("checkbox", { name: "同意许可协议" });
  const hint = input.getAttribute("aria-describedby");
  expect(hint).not.toBeNull();
  expect(document.getElementById(hint!)?.textContent).toBe("生成时写入协议文件");
});

it("点击勾选框或文字都只切换一次，禁用时文字不触发操作", () => {
  const change = vi.fn();
  const { rerender } = render(<Checkbox checked={false} onChange={change} label="复制配置" />);
  fireEvent.click(screen.getByRole("checkbox", { name: "复制配置" }));
  expect(change).toHaveBeenCalledTimes(1);
  change.mockClear();
  fireEvent.click(screen.getByText("复制配置"));
  expect(change).toHaveBeenCalledExactlyOnceWith(true);
  change.mockClear();
  rerender(<Checkbox checked={false} disabled onChange={change} label="复制配置" />);
  fireEvent.click(screen.getByText("复制配置"));
  expect(change).not.toHaveBeenCalled();
});
