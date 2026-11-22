import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useEffect } from "react";
import { readFileSync } from "node:fs";
import { WorkspaceHost } from "./WorkspaceHost";

afterEach(cleanup);

describe("工作台生命周期", () => {
  it("未访问时不提前挂载业务表单", () => {
    const 挂载 = vi.fn();
    function 表单() {
      useEffect(挂载, []);
      return <input aria-label="输出目录" />;
    }
    const { rerender } = render(<WorkspaceHost active={false}><表单 /></WorkspaceHost>);
    expect(挂载).not.toHaveBeenCalled();
    rerender(<WorkspaceHost active><表单 /></WorkspaceHost>);
    expect(挂载).toHaveBeenCalledTimes(1);
  });

  it("切页隐藏时保留输入节点与草稿，并隔离隐藏控件", () => {
    const { rerender, container } = render(
      <WorkspaceHost active><input aria-label="输出目录" defaultValue="" /></WorkspaceHost>,
    );
    const 输入 = screen.getByRole("textbox") as HTMLInputElement;
    fireEvent.change(输入, { target: { value: "D:/中文/服务端" } });
    rerender(<WorkspaceHost active={false}><input aria-label="输出目录" defaultValue="" /></WorkspaceHost>);
    const 容器 = container.querySelector("[data-workspace-host]") as HTMLElement;
    expect(容器.hidden).toBe(true);
    expect(容器.hasAttribute("inert")).toBe(true);
    expect(screen.queryByRole("textbox")).toBeNull();
    rerender(<WorkspaceHost active><input aria-label="输出目录" defaultValue="" /></WorkspaceHost>);
    expect(screen.getByRole("textbox")).toBe(输入);
    expect(输入.value).toBe("D:/中文/服务端");
    expect(容器.hidden).toBe(false);
    expect(容器.hasAttribute("inert")).toBe(false);
  });

  it("普通状态刷新不重复挂载表单", () => {
    const 挂载 = vi.fn();
    function 表单({ batch }: { batch: number }) {
      useEffect(挂载, []);
      return <span>{batch}</span>;
    }
    const { rerender } = render(<WorkspaceHost active><表单 batch={1} /></WorkspaceHost>);
    rerender(<WorkspaceHost active><表单 batch={2} /></WorkspaceHost>);
    expect(挂载).toHaveBeenCalledTimes(1);
    expect(screen.getByText("2")).toBeTruthy();
  });

  it("扫描批次只更新数据，不用于结果或整个模块的挂载key", () => {
    const 源码 = readFileSync("src/App.tsx", "utf8");
    expect(源码).toContain('<WorkspaceHost active={module === "build"}>');
    const 分类工作区 = readFileSync("src/components/ClassifyWorkspace.tsx", "utf8");
    expect(源码).toContain('<ClassifyWorkspace tab={classifyTab} />');
    expect(分类工作区).toContain('<Results viewOnly=');
    expect(分类工作区).not.toMatch(/<Results\b[^>]*\bkey=/);
    expect(源码).toContain('<ViewFade viewKey={`${module}:${settingsTab}`}>');
    expect(源码.match(/viewKey=/g)).toHaveLength(1);
    expect(源码).not.toContain('结果标识');
    expect(源码).not.toContain('<AnimatePresence mode="wait" initial={false}>');
  });
});
