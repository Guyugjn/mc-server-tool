import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { mockIPC, clearMocks } from "@tauri-apps/api/mocks";
import type { BuildResult, LaunchAttempt, LaunchRepairView } from "../lib/types";

// 桥接在模块加载时确定是否运行于桌面容器；所有命令只进入本测试的模拟器。
vi.hoisted(() => { Object.defineProperty(window, "__TAURI_INTERNALS__", { configurable: true, writable: true, value: {} }); });
import { LaunchRepairPanel } from "./LaunchRepairPanel";
import { idleTask } from "../lib/types";
import { waitForBuildShutdown } from "../store/build-shutdown";
import { useApp } from "../store/app";

function attempt(id: string, reason: LaunchAttempt["termination_reason"] = "abnormal-exit"): LaunchAttempt {
  return { attempt_id: id, phase: "verification", duration_ms: 1000, exit_code: reason === "ready" ? 0 : 1,
    termination_reason: reason, log_truncated: false, observation_path: `记录-${id}.json`, reached_done: reason === "ready",
    eula_generated: true, properties_generated: true, forced_stop: false, log_path: `日志-${id}.txt`, failure: reason === "ready" ? null : "未能启动" };
}
const initial: BuildResult = { run_id: 51, out_dir: "输出", zip_path: "原包.zip", copied_mods: 2, copied_configs: 0, warnings: [],
  launch_verified: false, launch_log: "日志-原始.txt", launch_failed: true, diagnosis: null, repair_available: true, launch_attempts: [attempt("原始")] };
const first = { plan_id: "签发一", kind: "move-aside" as const, file_name: "客户端界面.jar", sha256: "a".repeat(64), reason: "启动日志点名客户端界面", from: "mods/客户端界面.jar", to: "旁置/客户端界面.jar" };
const second = { ...first, plan_id: "签发二", file_name: "缺少库.jar", kind: "restore" as const };
const record = { ...first, round: 1, attempt_id: "原始", undone: false };
const view = (extra: Partial<LaunchRepairView> = {}): LaunchRepairView => ({ run_id: 51, attempt_id: "原始", round: 1,
  max_rounds: 3, action: first, stop_reason: null, undo_plan_id: null, history: [], attempts: [], log_path: "修复记录.json", ...extra });
const afterApply = (extra: Partial<LaunchRepairView> = {}) => view({ attempt_id: "复验一", round: 2, action: second,
  undo_plan_id: "签发一", history: [record], attempts: [attempt("复验一")], ...extra });
const click = (label: string) => fireEvent.click(screen.getByRole("button", { name: label }));

function intercept(...responses: Array<LaunchRepairView | Promise<LaunchRepairView> | Error | boolean>) {
  const calls: Array<[string, unknown]> = [];
  mockIPC(async (cmd, args) => {
    calls.push([cmd, args]);
    const next = responses.shift();
    if (next === undefined) throw new Error(`意料之外的请求：${cmd}`);
    if (next instanceof Error) throw next;
    return await next;
  });
  return calls;
}

beforeEach(() => {
  useApp.setState({ buildResult: initial, building: false, buildTask: idleTask(), launchRepair: null,
    scanning: false, importBusy: false });
});
afterEach(() => { cleanup(); clearMocks(); });

describe("启动修复的用户授权与逐轮记录", () => {
  it("默认只读，可拒绝；每次预览均不修改文件或发起验证", async () => {
    const calls = intercept(view());
    render(<LaunchRepairPanel result={initial} />);
    expect(calls).toEqual([]);
    expect(screen.queryByText("确认应用并重新验证")).toBeNull();
    click("预览本轮修复");
    await screen.findByText(first.sha256);
    expect(screen.getByText(first.from)).toBeTruthy();
    expect(screen.getByText(first.to)).toBeTruthy();
    expect(screen.getByText(first.reason)).toBeTruthy();
    click("本轮不处理");
    expect(screen.queryByText("确认应用并重新验证")).toBeNull();
    expect(calls).toEqual([["preview_launch_repair", { runId: 51, attemptId: "原始" }]]);
  });

  it("预览让键盘焦点落到候选说明，拒绝后返回预览按钮", async () => {
    const calls = intercept(view());
    render(<LaunchRepairPanel result={initial} />);
    screen.getByRole("button", { name: "预览本轮修复" }).focus();
    click("预览本轮修复");
    const heading = await screen.findByRole("heading", { name: /客户端界面.jar/ });
    expect(document.activeElement).toBe(heading);
    screen.getByRole("button", { name: "本轮不处理" }).focus();
    click("本轮不处理");
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "预览本轮修复" }));
    expect(calls).toHaveLength(1);
  });

  it("等待预览时已转向其他控件，不在回执到达时强抢焦点", async () => {
    let finish!: (value: LaunchRepairView) => void;
    intercept(new Promise<LaunchRepairView>((resolve) => { finish = resolve; }));
    render(<><button>另一个入口</button><LaunchRepairPanel result={initial} /></>);
    screen.getByRole("button", { name: "预览本轮修复" }).focus();
    click("预览本轮修复");
    const other = screen.getByRole("button", { name: "另一个入口" });
    other.focus();
    await act(async () => finish(view()));
    expect(screen.getByRole("heading", { name: /客户端界面.jar/ })).toBeTruthy();
    expect(document.activeElement).toBe(other);
  });

  it("申请仅含标识；失败后的下一轮必须手动预览，切页保留历史与撤销入口", async () => {
    const calls = intercept(view(), afterApply(), afterApply(), afterApply({ action: null, undo_plan_id: null,
      stop_reason: "已撤销操作，不再验证", history: [{ ...record, undone: true }] }));
    const page = render(<LaunchRepairPanel result={initial} />);
    click("预览本轮修复");
    await screen.findByText("确认应用并重新验证");
    click("确认应用并重新验证");
    await screen.findByText("文件操作记录");
    expect(screen.queryByText("确认应用并重新验证")).toBeNull();
    expect(screen.getByText("异常退出")).toBeTruthy();
    page.unmount();
    render(<LaunchRepairPanel result={initial} />);
    expect(screen.getByText("已有 ZIP 不会随修复或撤销更新。")).toBeTruthy();
    click("预览本轮修复");
    await screen.findByText("补回缺少的模组：缺少库.jar");
    click("撤销最近一轮文件操作");
    await screen.findByText("已撤销");
    expect(screen.queryByText("预览本轮修复")).toBeNull();
    expect(calls).toEqual([
      ["preview_launch_repair", { runId: 51, attemptId: "原始" }],
      ["apply_launch_repair", { runId: 51, attemptId: "原始", planId: "签发一" }],
      ["preview_launch_repair", { runId: 51, attemptId: "复验一" }],
      ["undo_launch_repair", { runId: 51, attemptId: "复验一", planId: "签发一" }],
    ]);
  });

  it("已就绪或达到上限时仍可核对记录和撤销，不给下一轮确认", async () => {
    const calls = intercept(view(), afterApply({ attempts: [attempt("复验一", "ready")], round: 4, stop_reason: "已验证就绪" }));
    render(<LaunchRepairPanel result={initial} />);
    click("预览本轮修复");
    await screen.findByText("确认应用并重新验证");
    click("确认应用并重新验证");
    await screen.findByText("已就绪并正常结束");
    expect(screen.queryByText("确认应用并重新验证")).toBeNull();
    expect(screen.queryByText("预览本轮修复")).toBeNull();
    expect(screen.getByRole("button", { name: "撤销最近一轮文件操作" })).toBeTruthy();
    expect(calls).toHaveLength(2);
  });

  it("动作拒绝后不重放旧计划，必须重新预览才允许确认", async () => {
    const calls = intercept(view(), new Error("文件内容已变化"), view({ action: null, stop_reason: "没有安全候选" }));
    render(<LaunchRepairPanel result={initial} />);
    click("预览本轮修复");
    await screen.findByText("确认应用并重新验证");
    click("确认应用并重新验证");
    expect((await screen.findByRole("alert")).textContent).toContain("文件内容已变化");
    expect(screen.queryByText("确认应用并重新验证")).toBeNull();
    click("预览本轮修复");
    await screen.findByText(/停止逐轮修复：没有安全候选/);
    expect(calls).toHaveLength(3);
  });

  it("撤销回执丢失时不重用旧撤销标识；重新预览以最新操作记录为准", async () => {
    const calls = intercept(afterApply(), new Error("未收到撤销回执"), afterApply({ action: null, undo_plan_id: null,
      stop_reason: "已撤销操作", history: [{ ...record, undone: true }] }));
    render(<LaunchRepairPanel result={initial} />);
    click("预览本轮修复");
    await screen.findByText("撤销最近一轮文件操作");
    click("撤销最近一轮文件操作");
    await screen.findByRole("alert");
    expect(screen.queryByText("撤销最近一轮文件操作")).toBeNull();
    await useApp.getState().runLaunchRepair("undo", 51, "复验一", "签发一");
    click("预览本轮修复");
    await screen.findByText("已撤销");
    expect(calls.map(([cmd]) => cmd)).toEqual(["preview_launch_repair", "undo_launch_repair", "preview_launch_repair"]);
  });

  it("复验占用全局构建守卫，重复点按不启动第二次；停止请求等待真实结束", async () => {
    let complete!: (value: LaunchRepairView) => void;
    const deferred = new Promise<LaunchRepairView>((resolve) => { complete = resolve; });
    const calls = intercept(view(), deferred, true);
    const originalTask = { ...idleTask(), status: "failed" as const, error: "初始验证失败，不是停止失败" };
    useApp.setState({ buildTask: originalTask });
    render(<LaunchRepairPanel result={initial} />);
    click("预览本轮修复");
    await screen.findByText("确认应用并重新验证");
    click("确认应用并重新验证");
    await useApp.getState().runLaunchRepair("apply", 51, "原始", "签发一");
    expect(useApp.getState().building).toBe(true);
    await act(async () => { await useApp.getState().cancelBuild(); });
    expect(useApp.getState().buildTask.status).toBe("cancelling");
    expect(useApp.getState().building).toBe(true);
    const closed = waitForBuildShutdown(2000);
    await act(async () => complete(afterApply({ attempts: [attempt("复验一", "cancelled")], stop_reason: "本轮验证已停止" })));
    await closed;
    expect(useApp.getState().building).toBe(false);
    expect(useApp.getState().buildTask).toBe(originalTask);
    expect(screen.getByText("已取消")).toBeTruthy();
    expect(calls.map(([cmd]) => cmd)).toEqual(["preview_launch_repair", "apply_launch_repair", "cancel_build"]);
  });

  it("构建替换时丢弃迟到的预览；没有会话和非失败构建不显示可操作入口", async () => {
    let finish!: (value: LaunchRepairView) => void;
    intercept(new Promise<LaunchRepairView>((resolve) => { finish = resolve; }));
    const page = render(<LaunchRepairPanel result={initial} />);
    click("预览本轮修复");
    const other = { ...initial, run_id: 52, repair_available: false };
    act(() => useApp.setState({ buildResult: other }));
    page.rerender(<LaunchRepairPanel result={other} />);
    await act(async () => finish(view()));
    expect(useApp.getState().launchRepair).toBeNull();
    expect(screen.getByText(/本次没有可用的修复会话/)).toBeTruthy();
    expect(screen.queryByRole("button")).toBeNull();
    page.rerender(<LaunchRepairPanel result={{ ...other, launch_failed: false }} />);
    await waitFor(() => expect(page.container.textContent).toBe(""));
  });
});
