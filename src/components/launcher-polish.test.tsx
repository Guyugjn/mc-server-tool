import { readFileSync } from "node:fs";
import { afterEach, describe, expect, it } from "vitest";
import { cleanup, render } from "@testing-library/react";
import { AppMark } from "./AppMark";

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
  it("首次引导保留应用标记，设置内的判定说明不再重复应用品牌", () => {
    const 说明 = readFileSync("src/pages/About.tsx", "utf8");
    const 引导 = readFileSync("src/components/Wizard.tsx", "utf8");
    expect(说明).not.toContain("<AppMark");
    expect(引导).toContain("<AppMark size={32} />");
    expect(说明).not.toContain("<Boxes");
    expect(引导).not.toContain("<Sparkles");
    expect(引导).not.toContain('className="brand-mark');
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
