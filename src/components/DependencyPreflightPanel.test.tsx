import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { DependencyPreflightPanel } from "./DependencyPreflightPanel";
import type { DependencyPreflightReport, DependencyVersionRequirement } from "../lib/types";
import { t } from "../i18n";

afterEach(cleanup);
const 报告: DependencyPreflightReport = {
  token: "仅后端校验的令牌",
  checked_mods: 3,
  findings: [
    { kind: "missing", severity: "error", mod_id: "示例", file_name: "中文.jar", dependency_id: "前置", required_version: { kind: "all", value: [">=2"] }, actual_version: null, message: "缺少前置" },
    { kind: "unknown", severity: "warning", mod_id: "其他", file_name: "其他.jar", dependency_id: "特殊库", required_version: { kind: "unknown", value: "未知表达式" }, actual_version: "1", message: "无法解释约束，请核对" },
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
  it("409 条发现仍先见确认区，明确失败可见，平台待核对可按需展开到最后一项", () => {
    const platformRows = Array.from({ length: 337 }, (_, index) => ({
      kind: "needs-review", severity: "unknown" as const, mod_id: `模组${index}`, file_name: `模组${index}.jar`,
      is_platform: true, dependency_id: "neoforge", required_version: { kind: "all" as const, value: ["[21.1.169,)"] },
      actual_version: "21.1.241", message: `待核对平台项 ${index + 1}`,
    }));
    const otherRows = Array.from({ length: 70 }, (_, index) => ({ ...platformRows[index]!, is_platform: false, message: `其他待核对 ${index}` }));
    const report = { ...报告, checked_mods: 199, findings: [
      ...platformRows, ...otherRows, { ...报告.findings[0]!, is_platform: true }, 报告.findings[1]!,
    ] };
    render(<DependencyPreflightPanel report={report} confirmed={false} onConfirmChange={vi.fn()} onContinue={vi.fn()} />);
    expect(screen.getByText("已检查 199 个模组 · 错误 1 · 警告 1 · 待核对 407")).toBeTruthy();
    const errors = screen.getByRole("list", { name: "错误（1 条）" });
    expect(errors.textContent).toContain("缺少前置");
    const decision = screen.getByRole("checkbox", { name: t("dependency.confirm") });
    expect(decision.compareDocumentPosition(errors) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    const platformSummary = screen.getByText("平台版本待核对（337 条）");
    expect(screen.queryByText("待核对平台项 337")).toBeNull();
    const details = platformSummary.closest("details")!;
    details.open = true;
    fireEvent(details, new Event("toggle"));
    const panel = within(details);
    expect(panel.getByRole("list").children).toHaveLength(40);
    const next = panel.getByRole("button", { name: t("dependency.nextPage") });
    for (let page = 1; page < 9; page++) fireEvent.click(next);
    expect(panel.getByText("待核对平台项 337")).toBeTruthy();
    expect(panel.getByRole("list").children).toHaveLength(17);
    expect(panel.getAllByText("[21.1.169,)")).toHaveLength(17);
    expect((next as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(panel.getByRole("button", { name: t("dependency.previousPage") }));
    expect(panel.queryByText("待核对平台项 337")).toBeNull();
  });

  it("300 条告警仅挂载一页，确认更新不重新读取或分组原报告", () => {
    const rows = Array.from({ length: 300 }, (_, index) => ({ ...报告.findings[1]!, message: `告警 ${index + 1}` }));
    const readFindings = vi.fn(() => rows);
    const report = { ...报告, get findings() { return readFindings(); } };
    const view = render(<DependencyPreflightPanel report={report} confirmed={false} onConfirmChange={vi.fn()} onContinue={vi.fn()} />);
    const initialReads = readFindings.mock.calls.length;
    expect(initialReads).toBeGreaterThan(0);
    expect(screen.getByRole("list", { name: "警告（300 条）" }).children).toHaveLength(40);
    expect(screen.queryByText("告警 300")).toBeNull();
    view.rerender(<DependencyPreflightPanel report={report} confirmed onConfirmChange={vi.fn()} onContinue={vi.fn()} />);
    expect(readFindings.mock.calls.length).toBe(initialReads);
    for (let page = 1; page < 8; page++) fireEvent.click(screen.getByRole("button", { name: t("dependency.nextPage") }));
    expect(screen.getByText("告警 300")).toBeTruthy();
    expect(screen.getByRole("list", { name: "警告（300 条）" }).children).toHaveLength(20);
  });

  it.each<[DependencyVersionRequirement, string]>([
    [{ kind: "any" }, "不限版本"],
    [{ kind: "all", value: [">=1", "<2"] }, "须同时满足：「>=1」、「<2」"],
    [{ kind: "any-of", value: ["1.x", "3.x"] }, "满足任一：「1.x」、「3.x」"],
    [{ kind: "unknown", value: "原生不明表达式" }, "原生不明表达式"],
    [{ kind: "unknown", value: '{"kind":"新语法"}' }, '{"kind":"新语法"}'],
  ])("展示已知组合要求，原样保留不识别的表达式 %s", (required_version, expected) => {
    render(<DependencyPreflightPanel report={{ ...报告, findings: [{ ...报告.findings[0]!, required_version }] }} confirmed={false} onConfirmChange={vi.fn()} onContinue={vi.fn()} />);
    expect(screen.getByText(expected)).toBeTruthy();
  });
  it.each([{ disabled: true }, { checking: true }])("任务锁或校验进行中不能重复继续", (状态) => {
    render(<DependencyPreflightPanel report={报告} confirmed onConfirmChange={vi.fn()} onContinue={vi.fn()} {...状态} />);
    expect((screen.getByRole("button", { name: t("dependency.continue") }) as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByRole("checkbox", { name: t("dependency.confirm") }) as HTMLButtonElement).disabled).toBe(true);
  });
});
