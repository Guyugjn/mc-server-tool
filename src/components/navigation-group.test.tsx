import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { Sidebar } from "./Sidebar";
import { TopBar } from "./TopBar";
import { useApp } from "../store/app";

beforeEach(() => {
  vi.stubGlobal("matchMedia", (query: string) => ({
    matches: false, media: query, onchange: null,
    addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {}, dispatchEvent: () => false,
  }));
  useApp.setState({ module: "classify", classifyTab: "results", settingsTab: "sources", result: null, scanning: false, selectedDir: "", config: { overrides: [] } as never });
});

afterEach(() => { cleanup(); vi.unstubAllGlobals(); });

describe("导航共享背景分组", () => {
  it("三个主导航项连续共用背景，并保留顺序与选中状态", () => {
    const { container } = render(<Sidebar />);
    const 分类 = screen.getByRole("button", { name: /分类模组/ });
    const 生成 = screen.getByRole("button", { name: /生成服务端/ });
    const 组 = 分类.parentElement!;
    expect(组.classList.contains("button-group-surface")).toBe(true);
    expect(生成.parentElement).toBe(组);
    expect(组.querySelector("p")).toBeNull();
    const 设置 = screen.getByRole("button", { name: "设置" });
    expect(设置.parentElement).toBe(组);
    expect(Array.from(组.children)).toEqual([分类, 生成, 设置]);
    expect(screen.queryByText("功能")).toBeNull();
    expect(screen.queryByText("系统")).toBeNull();
    expect(screen.getByRole("button", { name: "外观设置" }).classList.contains("appearance-shortcut")).toBe(true);
    fireEvent.click(生成);
    expect(生成.getAttribute("aria-current")).toBe("page");
    expect(分类.getAttribute("aria-current")).toBeNull();
    expect(container.querySelectorAll('span[aria-hidden][class*="w-[3px]"]')).toHaveLength(1);
  });

  it("设置导航连续共用表面，筛选、切换与空状态正常", () => {
    useApp.setState({ module: "settings", settingsTab: "sources" });
    const { container } = render(<Sidebar />);
    const 导航 = screen.getByRole("navigation");
    expect(导航.className).toContain("overflow-y-auto");
    const 按钮 = within(导航).getAllByRole("button");
    const 组 = 按钮[0]!.parentElement!;
    expect(组.classList.contains("button-group-surface")).toBe(true);
    expect(按钮.map((按钮) => 按钮.textContent)).toEqual(["数据源", "扫描行为", "改判记录", "常规设置", "外观", "关于"]);
    expect(按钮.every((按钮) => 按钮.parentElement === 组)).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "常规设置" }));
    expect(screen.getByRole("button", { name: "常规设置" }).getAttribute("aria-current")).toBe("page");
    expect(container.querySelectorAll('span[aria-hidden][class*="w-[3px]"]')).toHaveLength(1);
    const 搜索 = screen.getByRole("searchbox");
    expect(搜索.closest(".button-group-surface")).toBe(组);
    // 搜索框常驻同一表面，其清除按钮也是 button，统计导航项时要排除。
    const 导航项 = () => within(导航).getAllByRole("button").filter((项) => 项.hasAttribute("title"));
    fireEvent.change(搜索, { target: { value: "路径" } });
    expect(导航项()).toHaveLength(1);
    expect(within(导航).getByRole("button", { name: "常规设置" }).parentElement?.classList.contains("button-group-surface")).toBe(true);
    fireEvent.change(搜索, { target: { value: "没有这样的设置xyz" } });
    expect(导航项()).toHaveLength(0);
    expect(screen.getByRole("searchbox")).toBe(搜索);
    expect(导航.querySelector(".button-group-surface")).not.toBeNull();
    expect(导航.textContent).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "清除搜索" }));
    expect(导航项()).toHaveLength(6);
  });

  it("外观快捷入口仍可通过键盘聚焦并进入外观设置", () => {
    render(<Sidebar />);
    const 快捷入口 = screen.getByRole("button", { name: "外观设置" });
    快捷入口.focus();
    expect(document.activeElement).toBe(快捷入口);
    expect(快捷入口.getAttribute("tabindex")).not.toBe("-1");
    fireEvent.click(快捷入口);
    expect(useApp.getState().module).toBe("settings");
    expect(useApp.getState().settingsTab).toBe("appearance");
    expect(screen.getByRole("button", { name: "外观" }).getAttribute("aria-current")).toBe("page");
  });

  it("顶部标签共用一组而设置按钮独立，标签切换保留语义", () => {
    render(<TopBar />);
    const 标签组 = screen.getByRole("tablist");
    const 标签 = within(标签组).getAllByRole("tab");
    expect(标签).toHaveLength(4);
    expect(标签.map((项) => 项.textContent)).toEqual(["分类结果", "分类日志", "复制到目录", "判定说明"]);
    expect(标签[0]!.parentElement?.classList.contains("button-group-surface")).toBe(true);
    expect(标签.every((项) => 项.parentElement === 标签[0]!.parentElement)).toBe(true);
    expect(标签[0]!.getAttribute("aria-selected")).toBe("true");
    fireEvent.click(标签[1]!);
    expect(标签[1]!.getAttribute("aria-selected")).toBe("true");
    expect(within(标签组).getByRole("button").parentElement).not.toBe(标签[0]!.parentElement);
  });

  it("目录与清除按钮保持常驻，不因扫描状态变更伸缩工具行", () => {
    const { container } = render(<TopBar />);
    const 目录 = screen.getByRole("button", { name: /选择一个.*目录/ });
    const 清除 = screen.getByRole("button", { name: "清空结果" }) as HTMLButtonElement;
    const 工具行 = container.querySelector(".classify-path-row");
    expect(清除.disabled).toBe(true);
    act(() => useApp.setState({ result: { summary: { total: 1, unresolved: 0 }, finished_at: "2026-01-01T00:00:00Z" } as never }));
    expect(清除.disabled).toBe(false);
    expect(目录.parentElement).toBe(工具行);
    act(() => useApp.setState({ scanning: true }));
    expect(screen.getByRole("button", { name: "清空结果" })).toBe(清除);
    expect(清除.disabled).toBe(true);
    expect(工具行?.querySelectorAll(":scope > button")).toHaveLength(2);
  });
});
