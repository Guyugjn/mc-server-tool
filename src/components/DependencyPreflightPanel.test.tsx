import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { DependencyPreflightPanel } from "./DependencyPreflightPanel";
import type { DependencyPreflightReport } from "../lib/types";
import { t } from "../i18n";

afterEach(cleanup);
const 报告: DependencyPreflightReport = {
  token: "仅后端校验的令牌",
  checked_mods: 3,
  findings: [
    { kind: "missing", severity: "error", mod_id: "示例", file_name: "中文.jar", dependency_id: "前置", required_version: ">=2", actual_version: null, message: "缺少前置" },
    { kind: "unknown", severity: "warning", mod_id: "其他", file_name: "其他.jar", dependency_id: "特殊库", required_version: "未知表达式", actual_version: "1", message: "无法解释约束，请核对" },
  ],
};

describe("依赖预检确认", () => {
  it("全部展示错误与未知警告，未明确勾选不可继续", () => {
    const 继续 = vi.fn();
    render(<DependencyPreflightPanel report={报告} confirmed={false} onConfirmChange={vi.fn()} onContinue={继续} />);
    expect(screen.getByText("缺少前置")).toBeTruthy();
    expect(screen.getByText("无法解释约束，请核对")).toBeTruthy();
    expect(screen.getByText("未知表达式")).toBeTruthy();
    const button = screen.getByRole("button", { name: t("dependency.continue") }) as HTMLButtonElement;
    expect(button.disabled).toBe(true);
    fireEvent.click(button);
    expect(继续).not.toHaveBeenCalled();
  });
  it("确认由父级控制，勾选后才能发出继续意图", () => {
    const 确认 = vi.fn();
    const 继续 = vi.fn();
    const view = render(<DependencyPreflightPanel report={报告} confirmed={false} onConfirmChange={确认} onContinue={继续} />);
    fireEvent.click(screen.getByRole("checkbox", { name: t("dependency.confirm") }));
    expect(确认).toHaveBeenCalledWith(true);
    view.rerender(<DependencyPreflightPanel report={报告} confirmed onConfirmChange={确认} onContinue={继续} />);
    fireEvent.click(screen.getByRole("button", { name: t("dependency.continue") }));
    expect(继续).toHaveBeenCalledOnce();
  });
  it.each([{ disabled: true }, { checking: true }])("任务锁或校验进行中不能重复继续", (状态) => {
    render(<DependencyPreflightPanel report={报告} confirmed onConfirmChange={vi.fn()} onContinue={vi.fn()} {...状态} />);
    expect((screen.getByRole("button", { name: t("dependency.continue") }) as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByRole("checkbox", { name: t("dependency.confirm") }) as HTMLButtonElement).disabled).toBe(true);
  });
});
