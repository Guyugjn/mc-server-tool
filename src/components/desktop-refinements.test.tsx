import { readFileSync } from "node:fs";
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { Button, EmptyState, Section } from "./ui";

const 样式 = readFileSync("src/components/desktop-refinements.css", "utf8");
const 主题 = readFileSync("src/styles.css", "utf8");
afterEach(cleanup);

describe("桌面排版与视觉层级", () => {
  it("从主样式接入统一视觉层与内置字体", () => {
    expect(主题).toContain('@import "./fonts.css"');
    expect(主题).toContain('@import "./components/desktop-refinements.css"');
    expect(主题).toContain('--font-sans: "Noto Sans SC"');
    for (const [名称, 大小] of [["micro", 12], ["meta", 13], ["body", 14], ["title", 15], ["page", 20]]) {
      expect(主题).toContain(`--text-${名称}: ${大小}px`);
    }
  });

  it("主操作的视觉钩子不改变禁用语义或文字颜色约定", () => {
    render(<Button variant="primary" disabled>开始操作</Button>);
    const 按钮 = screen.getByRole("button", { name: "开始操作" }) as HTMLButtonElement;
    expect(按钮.classList.contains("ui-button")).toBe(true);
    expect(按钮.dataset.variant).toBe("primary");
    expect(按钮.disabled).toBe(true);
    expect(样式).toContain('.ui-button[data-variant="primary"]:not(:disabled):hover');
    expect(样式).toContain("border-color: var(--color-brand)");
    expect(样式).not.toMatch(/(?:^|[;{])\s*(?:color|-webkit-text-fill-color)\s*:/);
  });

  it("空状态与设置分区共用排版钩子且保留原内容", () => {
    const { container } = render(<><Section title="设置分区" description="分区说明">设置内容</Section><EmptyState icon={<span />} title="暂无结果" description="请先选择目录" /></>);
    expect(container.querySelector(".ui-section")).toBeTruthy();
    expect(container.querySelector(".ui-empty-state")).toBeTruthy();
    expect(screen.getByText("请先选择目录")).toBeTruthy();
  });

  it("保留皮肤令牌、高对比度选择和紧凑窗口样式", () => {
    expect(样式).toContain("@media (forced-colors: active)");
    expect(样式).toContain("@media (max-width: 1099px)");
    expect(样式).toContain("var(--color-brand-soft)");
    expect(样式).toContain(".app-navigation .app-module-nav > button[aria-current=\"page\"]");
    expect(样式).not.toMatch(/#[\da-f]{3,8}\b/i);
  });
});
