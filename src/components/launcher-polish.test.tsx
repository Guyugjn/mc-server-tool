import { readFileSync } from "node:fs";
import { afterEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, render } from "@testing-library/react";
import { AppMark } from "./AppMark";
import { Wizard } from "./Wizard";
import { About } from "../pages/About";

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
    // 引导面板：渲染后确实带应用标记，并且是真正的引导（有「选择目录并开始」）
    const 引导 = render(<Wizard />);
    const 引导标记 = 引导.container.querySelector("img");
    expect(引导标记?.getAttribute("src")).toContain("app-icon.png");
    expect(引导.getByRole("button", { name: "选择目录并开始" })).toBeTruthy();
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
  it("生成主区与导航共享画布，底部动作不再铺托盘或跨栏边线", () => {
    const 样式 = readFileSync("src/components/build-steps.css", "utf8");
    const 主区 = 样式.match(/\.build-workspace-root\.build-launcher-workspace \.build-workspace-main \{([^}]+)\}/)?.[1] ?? "";
    const 底部 = 样式.match(/\.build-workspace-root\.build-launcher-workspace \.build-workspace-footer \{([^}]+)\}/)?.[1] ?? "";
    expect(主区).toContain("background: transparent");
    expect(主区).toContain("box-shadow: none");
    expect(底部).toContain("border-block-start: 0");
    expect(底部).toContain("background: transparent");
    expect(readFileSync("src/components/BuildWorkspace.tsx", "utf8")).not.toContain("border-t border-hairline pt-4");
    expect(readFileSync("src/components/Sidebar.tsx", "utf8")).not.toContain("launcher-sidebar-status");
  });
});
