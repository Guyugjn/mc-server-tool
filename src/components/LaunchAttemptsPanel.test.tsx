import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { LaunchAttemptsPanel } from "./LaunchAttemptsPanel";
import type { LaunchAttempt } from "../lib/types";

vi.mock("./motion", () => ({
  MotionButton: ({ children, ...props }: React.ButtonHTMLAttributes<HTMLButtonElement>) => <button {...props}>{children}</button>,
}));

const attempt = (extra: Partial<LaunchAttempt> = {}): LaunchAttempt => ({
  attempt_id: "轮次一", phase: "configuration", duration_ms: 1250,
  exit_code: 0, termination_reason: "configuration-generated", log_truncated: false,
  observation_path: "D:/输出/第一轮.json", reached_done: false, eula_generated: true,
  properties_generated: true, forced_stop: false, log_path: "D:/输出/第一轮.txt", failure: null,
  ...extra,
});

afterEach(cleanup);

describe("逐轮启动记录", () => {
  it("空记录不展示面板，也不制造未验证的成功状态", () => {
    const { container } = render(<LaunchAttemptsPanel attempts={[]} onOpenPath={vi.fn()} />);
    expect(container.textContent).toBe("");
  });

  it("分轮展示阶段耗时退出码和终止原因，打开各自日志与观察记录", () => {
    const open = vi.fn();
    render(<LaunchAttemptsPanel attempts={[
      attempt(),
      attempt({ attempt_id: "轮次二", phase: "verification", duration_ms: 2500,
        exit_code: null, termination_reason: "timed-out", log_truncated: true,
        log_path: "D:/输出/第二轮.txt", observation_path: "D:/输出/第二轮.json", failure: "等待就绪超时" }),
    ]} onOpenPath={open} />);
    const rounds = screen.getAllByRole("listitem");
    expect(rounds.length).toBe(2);
    if (!rounds[0] || !rounds[1]) throw new Error("两轮记录都必须存在");
    expect(within(rounds[0]).getByText("生成默认配置")).toBeTruthy();
    expect(within(rounds[0]).getByText("耗时 1.25 秒")).toBeTruthy();
    expect(within(rounds[0]).getByText("默认配置已生成")).toBeTruthy();
    expect(within(rounds[0]).getByText("0")).toBeTruthy();
    expect(within(rounds[1]).getByText("验证启动")).toBeTruthy();
    expect(within(rounds[1]).getByText("启动超时")).toBeTruthy();
    expect(within(rounds[1]).getByText("未提供")).toBeTruthy();
    expect(within(rounds[1]).getByText(/本轮日志已截断/)).toBeTruthy();
    fireEvent.click(within(rounds[1]).getByRole("button", { name: "打开本轮日志" }));
    fireEvent.click(within(rounds[0]).getByRole("button", { name: "打开观察记录" }));
    expect(open.mock.calls).toEqual([["D:/输出/第二轮.txt"], ["D:/输出/第一轮.json"]]);
    expect(screen.queryByRole("button", { name: /删除|重试|自动修复/ })).toBeNull();
  });

  it("缺失路径不提供打开入口，失败原因按文本显示", () => {
    render(<LaunchAttemptsPanel attempts={[attempt({ log_path: "", observation_path: "", termination_reason: "forced-stop", failure: "<script>不执行</script>" })]} onOpenPath={vi.fn()} />);
    expect(screen.queryByRole("button")).toBeNull();
    expect(screen.getByText("强制结束")).toBeTruthy();
    expect(screen.getByText("<script>不执行</script>")).toBeTruthy();
  });

  it("没有游戏输出时只提供观察记录，不显示日志入口", () => {
    const open = vi.fn();
    render(<LaunchAttemptsPanel attempts={[attempt({ log_path: "", exit_code: null, termination_reason: "infrastructure-error", failure: "服务端目录不存在" })]} onOpenPath={open} />);
    expect(screen.getByText("验证基础设施错误")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "打开本轮日志" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "打开观察记录" }));
    expect(open).toHaveBeenCalledExactlyOnceWith("D:/输出/第一轮.json");
  });
});
