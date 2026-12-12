/** 工作流程的共享控件与布局约束回归。 */
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { readFileSync } from "node:fs";
import { Button, Radio, TaskBar } from "./ui";
import type { TaskState } from "../lib/types";

afterEach(cleanup);

const 任务: TaskState = {
  status: "failed", stage: "生成服务端", percent: null, current: null,
  error: "安装失败\n请检查输出目录的写入权限，并重新选择可写目录。",
  retryable: true, logPath: null, done: 0, total: 2,
};

describe("流程共享控件", () => {
  it("禁用原因作为描述朗读，不混入按钮名称", () => {
    render(<Button disabled disabledReason="请先完成分类">开始生成</Button>);
    expect(screen.getByRole("button", { name: "开始生成", description: "请先完成分类" })).toBeTruthy();
  });

  it("隐藏单选框以标签为定位祖先，避免点击后滚动整个窗口", () => {
    const 切换 = vi.fn();
    render(<Radio checked={false} onChange={切换} label="使用 Java 21" />);
    const 单选 = screen.getByRole("radio", { name: "使用 Java 21" });
    expect(单选.closest("label")?.classList.contains("relative")).toBe(true);
    fireEvent.click(screen.getByText("使用 Java 21"));
    expect(切换).toHaveBeenCalledTimes(1);
  });

  it("任务进度未知时不播报为零，更新真实数值时保留进度节点", () => {
    const { rerender } = render(<TaskBar task={{ ...任务, status: "running" }} title="生成服务端" />);
    const 进度 = screen.getByRole("progressbar", { name: "生成服务端" });
    expect(进度.getAttribute("aria-valuenow")).toBeNull();
    expect(进度.firstElementChild?.classList.contains("ui-progress-indeterminate")).toBe(true);
    rerender(<TaskBar task={{ ...任务, status: "running", percent: 37 }} title="生成服务端" />);
    expect(screen.getByRole("progressbar", { name: "生成服务端" })).toBe(进度);
    expect(进度.getAttribute("aria-valuenow")).toBe("37");
    expect(进度.firstElementChild?.classList.contains("ui-progress-value")).toBe(true);
  });

  it("生成只显示本阶段百分比，停止中不再展示旧阶段数值", () => {
    const state: TaskState = { ...任务, status: "running", percent: 100, progressLabel: "安装器下载进度" };
    const { rerender } = render(<TaskBar task={state} title="生成服务端" stageAsTitle />);
    expect(screen.getByText("本阶段 100%")).toBeTruthy();
    const progress = screen.getByRole("progressbar", { name: "安装器下载进度" });
    expect(progress.getAttribute("aria-valuenow")).toBe("100");
    rerender(<TaskBar task={{ ...state, status: "cancelling" }} title="生成服务端" stageAsTitle />);
    expect(screen.getByRole("progressbar", { name: "生成服务端" })).toBe(progress);
    expect(progress.getAttribute("aria-valuenow")).toBeNull();
    expect(screen.queryByText("本阶段 100%")).toBeNull();
  });

  it("任务失败原因完整换行显示，重试入口保持可用", () => {
    const 重试 = vi.fn();
    render(<TaskBar task={任务} title="生成服务端" onRetry={重试} />);
    const 原因 = screen.getByTitle((_value, element) => element?.getAttribute("title") === 任务.error);
    expect(原因.classList.contains("truncate")).toBe(false);
    expect(原因.classList.contains("whitespace-pre-wrap")).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "重试" }));
    expect(重试).toHaveBeenCalledTimes(1);
  });
});

describe("工作区布局约束", () => {
  const 样式 = readFileSync("src/styles.css", "utf8");
  it("表格独立描边覆盖子内容但不截获指针，玻璃模式也不叠加阴影边线", () => {
    expect(样式).toMatch(/\.results-frame::after\s*\{[^}]*position:\s*absolute;[^}]*inset:\s*0;[^}]*z-index:\s*20;[^}]*border:\s*1px solid var\(--color-hairline-strong\);[^}]*border-radius:\s*inherit;[^}]*pointer-events:\s*none;/);
    expect(样式).toMatch(/html\.panel-glass\.has-bg \.results-table-shell > \.results-frame\s*\{[^}]*isolation:\s*isolate;[^}]*box-shadow:\s*none;/);
  });

  it("步骤按钮等宽居中，连接线脱离布局且窄窗保持内容宽度", () => {
    expect(样式).toMatch(/\.build-step-group\s*\{[^}]*display:\s*grid;[^}]*width:\s*100%/);
    expect(样式).toMatch(/\.build-step-cell\s*\{[^}]*position:\s*relative;[^}]*justify-content:\s*center/);
    expect(样式).toMatch(/\.build-step-connector\s*\{[^}]*position:\s*absolute;[^}]*inset-inline-start:\s*-8px;[^}]*top:\s*50%;[^}]*width:\s*16px/);
    expect(样式).toMatch(/\.build-step-item\s*\{[^}]*justify-content:\s*center;[^}]*width:\s*calc\(100% - 16px\);[^}]*white-space:\s*nowrap/);
    expect(样式).toMatch(/\.build-workspace-track\s*\{[^}]*overflow-x:\s*auto/);
  });

  it("生成内容使用全宽单列，不再为常驻帮助预留固定侧栏", () => {
    expect(样式).toMatch(/\.build-workspace-body\s*\{[^}]*grid-template-columns:\s*minmax\(0, 1fr\);/);
    expect(样式).not.toMatch(/\.build-workspace-body\s*\{[^}]*grid-template-columns:[^;]*240px/);
    expect(样式).not.toMatch(/\.build-context-bar\s*\{[^}]*display:\s*none/);
  });
  it("首屏解除换色隔离不会重新触发工作区淡入", () => {
    expect(样式).not.toContain("@keyframes workspace-enter");
    expect(样式).not.toMatch(/\.workspace-host-active\s*\{[^}]*animation/);
    expect(样式).toMatch(/\.results-workspace \.anim-page\s*\{[^}]*animation:\s*none/);
    expect(样式).not.toMatch(/html\[data-booting\][^{]*\{[^}]*animation:/);
  });

  it("结果工具区为紧凑固定行，不再分配大块滚动区，表格保留可操作高度", () => {
    expect(样式).toMatch(/\.results-workspace > \.results-toolbar\s*\{[^}]*flex-shrink:\s*0/);
    expect(样式).not.toMatch(/\.results-workspace > \.results-toolbar\s*\{[^}]*max-height/);
    expect(样式).toMatch(/\.results-status-row\s*\{[^}]*min-height:\s*32px/);
    expect(样式).toMatch(/\.results-table-shell\s*\{[^}]*min-height:\s*160px/);
  });
});
