import { readFileSync } from "node:fs";
import { afterEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, render } from "@testing-library/react";
import { AppMark } from "./AppMark";
import { Wizard } from "./Wizard";
import { About } from "../pages/About";
import { t } from "../i18n";

vi.mock("../lib/bridge", () => ({
  IN_TAURI: true,
  formatUserError: (error: unknown) => String(error),
  defaultRules: vi.fn(async () => ({ client_entrypoint_hints: [], rows: [] })),
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));

afterEach(cleanup);
describe("图标与工作区衔接", () => {
  it("外壳不再描边且保留透明圆角与缩放配置", () => {
    const 样式 = readFileSync("src/styles.css", "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
    const 外壳 = 样式.match(/\.app-frame\s*\{([^}]+)\}/)?.[1] ?? "";
    expect(外壳).toContain("box-shadow: none");
    expect(外壳).toContain("border: 0");
    expect(外壳).toContain("outline: 0");
    expect(外壳).toContain("clip-path: inset(0 round var(--window-radius))");
    const 配置 = JSON.parse(readFileSync("src-tauri/tauri.conf.json", "utf8"));
    expect(配置.app.windows[0]).toMatchObject({ decorations: false, shadow: false, resizable: true, transparent: true });
  });
  it("应用标记与标题栏共用本地资源，没有底座或可点击语义", () => {
    const { container } = render(<AppMark size={36} />);
    const 图 = container.querySelector("img")!;
    expect(图.getAttribute("src")).toContain("app-icon.png");
    expect(图.getAttribute("alt")).toBe("");
    expect(图.getAttribute("aria-hidden")).toBe("true");
    expect(图.getAttribute("width")).toBe("36");
    expect(图.getAttribute("height")).toBe("36");
    expect(图.getAttribute("draggable")).toBe("false");
    expect(图.className).not.toMatch(/shadow|bg-|border/);
    expect(container.querySelector("button,a,[tabindex]")).toBeNull();
  });
  it("首次引导保留应用标记，设置内的判定说明不再重复应用品牌", async () => {
    const 引导 = render(<Wizard />);
    const 引导标记 = 引导.container.querySelector("img");
    expect(引导标记?.getAttribute("src")).toContain("app-icon.png");
    expect(引导.getByRole("button", { name: t("wizard.start") })).toBeTruthy();
    expect(引导.container.querySelector("svg.lucide-sparkles")).toBeNull();
    引导.unmount();

    // 「关于」页只解释判定流程，不再重复应用品牌：渲染后查不到标记、装饰图标或品牌容器
    // 「判定流程」来自后端规则表，等异步读取落定再断言，避免测试外的状态更新。
    let 说明!: ReturnType<typeof render>;
    await act(async () => { 说明 = render(<About />); });
    expect(说明.container.querySelector('img[src*="app-icon.png"]')).toBeNull();
    expect(说明.container.querySelector('[class*="brand-mark"]')).toBeNull();
    expect(说明.container.querySelector("svg.lucide-boxes")).toBeNull();
    expect(说明.getByText("判定流程")).toBeTruthy();
  });
  it("三个工作区都不叠满页渐变，各自只保留局部阅读面", () => {
    const 样式 = readFileSync("src/components/build-steps.css", "utf8");
    const 全局样式 = readFileSync("src/styles.css", "utf8");
    const 生成样式 = readFileSync("src/pages/workbench-pages.css", "utf8");
    expect(样式).toMatch(/\.build-workspace-root\.build-launcher-workspace \.build-workspace-main \{[^}]+background: transparent/);
    expect(样式).toContain("background: var(--guide-surface, var(--workflow-surface))");
    expect(样式).toMatch(/html\.has-bg\.panel-glass \.build-launcher-workspace\[data-workspace-layout="guide"\] \{[^}]+--guide-surface: var\(--wallpaper-reading-surface\)/);
    expect(全局样式).not.toMatch(/\[data-workspace-module(?:="[^"]+")?\][^{]*\{[^}]*background:\s*linear-gradient/);
    expect(全局样式).toMatch(/\[data-workspace-module\] > :is\(\.app-page-header, main\) \{[^}]+background: transparent/);
    expect(生成样式).toMatch(/html:not\(\.has-bg\.panel-glass\)[^\n]*\.build-workspace-main:has[^\n]+\n\s*background-image: linear-gradient/);
    expect(readFileSync("src/components/workspace-entry.css", "utf8")).toContain("background-color: var(--workflow-surface)");
    expect(readFileSync("src/components/workspace-entry.css", "utf8")).toMatch(/\[data-workspace-layout="fill"\] \.workspace-entry \{[^}]+var\(--wallpaper-reading-surface\)/);
    expect(全局样式).not.toMatch(/text-shadow:\s*0 0|drop-shadow\(0 0 2px var\(--control-paper\)/);
    expect(全局样式).not.toMatch(/html\.has-bg \.app-shell :is\(\.titlebar,/);
    expect(样式).not.toContain("backdrop-filter:");
    expect(readFileSync("src/components/BuildWorkspace.tsx", "utf8")).not.toContain("border-t border-hairline pt-4");
    expect(readFileSync("src/components/Sidebar.tsx", "utf8")).not.toContain("launcher-sidebar-status");
  });
  it("分类结果的磨砂落在圆角状态卡，步骤轨道与结果使用一致的分档边距", () => {
    const 全局样式 = readFileSync("src/styles.css", "utf8");
    const 步骤样式 = readFileSync("src/components/build-steps.css", "utf8");
    const 磨砂规则 = 全局样式.match(/html\.has-bg\.panel-glass :is\(\.page-heading,[\s\S]*?\{\s*backdrop-filter: var\(--pane-frost\)/)?.[0] ?? "";
    expect(磨砂规则).toContain(".classify-results .results-status-row");
    expect(磨砂规则).not.toContain(".classify-results .results-toolbar");
    expect(步骤样式).toMatch(/data-workspace-layout="fill"\] \.build-steps-list\s*\{\s*width: calc\(100% - 48px\);\s*margin-inline: 24px/);
    expect(步骤样式).toContain("width: calc(100% - 40px); margin-inline: 20px");
    expect(步骤样式).toContain("width: calc(100% - 32px); margin-inline: 16px");
  });
  it("步骤轨道与标题栏保持顶部安全间距，不再将入口推到底部", () => {
    const 步骤样式 = readFileSync("src/components/build-steps.css", "utf8");
    const 入口样式 = readFileSync("src/components/workspace-entry.css", "utf8");
    expect(步骤样式).toMatch(/html\[data-compact-layout\] \.build-steps\.build-steps\s*\{[^}]*padding: 12px 24px 14px/);
    expect(入口样式).not.toContain("margin-block-start: auto");
    expect(入口样式).not.toContain("align-items: end");
  });
});
