import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { Sidebar } from "./Sidebar";
import { useApp } from "../store/app";
import { t } from "../i18n";

beforeEach(() => {
  vi.stubGlobal("matchMedia", (query: string) => ({
    matches: false, media: query, onchange: null,
    addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {}, dispatchEvent: () => false,
  }));
  useApp.setState({ module: "classify", classifyTab: "results", settingsTab: "sources", settingsTarget: null,
    settingsReturnModule: "classify", result: null, scanning: false, selectedDir: "", config: { overrides: [] } as never });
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
    expect(screen.queryByRole("button", { name: "外观设置" })).toBeNull();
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
    expect(按钮.map((按钮) => 按钮.textContent)).toEqual(["数据源", "扫描行为", "改判记录", t("settings.tab.paths"), "外观", "关于"]);
    expect(按钮.every((按钮) => 按钮.parentElement === 组)).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: t("settings.tab.paths") }));
    expect(screen.getByRole("button", { name: t("settings.tab.paths") }).getAttribute("aria-current")).toBe("page");
    expect(container.querySelectorAll('span[aria-hidden][class*="w-[3px]"]')).toHaveLength(1);
    const 搜索 = screen.getByRole("searchbox");
    expect(搜索.closest(".button-group-surface")).toBe(组);
    // 搜索框常驻同一表面，其清除按钮也是 button，统计导航项时要排除。
    const 导航项 = () => within(导航).getAllByRole("button").filter((项) => 项.hasAttribute("title"));
    fireEvent.change(搜索, { target: { value: "路径" } });
    expect(导航项()).toHaveLength(1);
    expect(within(导航).getByRole("button", { name: t("settings.tab.paths") }).parentElement?.classList.contains("button-group-surface")).toBe(true);
    fireEvent.change(搜索, { target: { value: "没有这样的设置xyz" } });
    expect(导航项()).toHaveLength(0);
    expect(screen.getByRole("searchbox")).toBe(搜索);
    expect(screen.getByRole("status").textContent).toBe(t("settings.nav.searchEmpty"));
    expect(导航.querySelector(".button-group-surface")).not.toBeNull();
    expect(导航.textContent).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "清除搜索" }));
    expect(导航项()).toHaveLength(6);
    expect(document.activeElement).toBe(搜索);
  });

  it("外观统一从设置进入，设置分区仍可获得键盘焦点", () => {
    render(<Sidebar />);
    fireEvent.click(screen.getByRole("button", { name: "设置" }));
    const 外观 = screen.getByRole("button", { name: "外观" });
    外观.focus();
    expect(document.activeElement).toBe(外观);
    fireEvent.click(外观);
    expect(useApp.getState().module).toBe("settings");
    expect(useApp.getState().settingsTab).toBe("appearance");
    expect(screen.getByRole("button", { name: "外观" }).getAttribute("aria-current")).toBe("page");
  });

  it("从生成进入设置后，返回恢复生成视图和导航焦点", () => {
    useApp.setState({ module: "build" });
    render(<Sidebar />);
    fireEvent.click(screen.getByRole("button", { name: "设置" }));
    expect(document.activeElement).toBe(screen.getByRole("searchbox"));
    fireEvent.click(screen.getByRole("button", { name: "返回" }));
    const 生成 = screen.getByRole("button", { name: "生成服务端" });
    expect(useApp.getState().module).toBe("build");
    expect(生成.getAttribute("aria-current")).toBe("page");
    expect(document.activeElement).toBe(生成);
  });

  it.each([
    [" ＪＡＶＡ　 自检 ", "ap.check.title", "environment", "paths"],
    ["判定 规则", "rules.title", "rules", "scan"],
    ["程序 日志", "paths.logs.title", "logs", "paths"],
  ] as const)("设置搜索 %s 可用键盘到达实际目标", (query, label, section, tab) => {
    render(<Sidebar />);
    fireEvent.click(screen.getByRole("button", { name: "设置" }));
    const 搜索 = screen.getByRole("searchbox");
    fireEvent.change(搜索, { target: { value: query } });
    const 结果 = screen.getByRole("button", { name: t(label) });
    fireEvent.keyDown(搜索, { key: "ArrowDown" });
    expect(document.activeElement).toBe(结果);
    fireEvent.keyDown(结果, { key: "ArrowUp" });
    expect(document.activeElement).toBe(搜索);
    fireEvent.keyDown(搜索, { key: "Enter", isComposing: true });
    expect(useApp.getState().settingsTarget).toBeNull();
    fireEvent.keyDown(搜索, { key: "Enter" });
    expect(useApp.getState().settingsTab).toBe(tab);
    expect(useApp.getState().settingsTarget?.section).toBe(section);
    expect(screen.getByRole("button", { name: t(label) }).getAttribute("aria-current")).toBe("page");
    fireEvent.keyDown(结果, { key: "Escape" });
    expect((搜索 as HTMLInputElement).value).toBe("");
    expect(document.activeElement).toBe(搜索);
  });

  it("开服搜索不自动离开设置，必须显式选择前往服务端", () => {
    render(<Sidebar />);
    fireEvent.click(screen.getByRole("button", { name: "设置" }));
    const 搜索 = screen.getByRole("searchbox");
    fireEvent.change(搜索, { target: { value: "开服" } });
    const 前往 = screen.getByRole("button", { name: t("settings.search.buildLabel") });
    fireEvent.keyDown(搜索, { key: "Enter" });
    expect(document.activeElement).toBe(前往);
    expect(useApp.getState().module).toBe("settings");
    fireEvent.click(前往);
    expect(useApp.getState().module).toBe("build");
  });

});
