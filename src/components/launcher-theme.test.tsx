import { readFileSync } from "node:fs";
import { render, screen, cleanup } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { LauncherEmptyState, LauncherScene } from "./LauncherScene";
import { IconButton, SwitchField } from "./ui";
import { SettingRow } from "../pages/settings/SettingGroup";

const 样式 = readFileSync("src/components/launcher-theme.css", "utf8");
afterEach(cleanup);
describe("启动器共享视觉", () => {
  it("空状态保留真实说明且地形不增加可交互或读屏节点", () => {
    const { container } = render(<LauncherEmptyState title="暂无分类结果" description="请先选择 mods 目录" />);
    expect(screen.getByText("暂无分类结果")).toBeTruthy();
    expect(screen.getByText("请先选择 mods 目录")).toBeTruthy();
    expect(container.querySelector('svg[aria-hidden="true"][focusable="false"]')).toBeTruthy();
    expect(container.querySelectorAll("button, a, [tabindex]").length).toBe(0);
  });
  it("地形为本地矢量且共享层不引用远程资源、不额外压缩文字", () => {
    const { container } = render(<LauncherScene />);
    expect(container.querySelectorAll("image, filter, animate").length).toBe(0);
    expect(样式).not.toMatch(/https?:|@import|zoom\s*:|scale\(/);
    expect(样式).not.toMatch(/(?:^|[;{])\s*(?:color|-webkit-text-fill-color)\s*:/);
    expect(样式).toContain("var(--color-brand)");
  });
  it("图标切换有选中语义，普通图标动作和静态设置不伪装选择", () => {
    render(<><IconButton label="已选视图" active icon={<span />} /><IconButton label="普通动作" icon={<span />} /><SwitchField label="开关说明" checked onChange={() => {}} /><SettingRow title="只读说明" /></>);
    expect(screen.getByRole("button", { name: "已选视图" }).getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByRole("button", { name: "普通动作" }).hasAttribute("aria-pressed")).toBe(false);
    expect(screen.getByRole("button", { name: "开关说明" }).getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByText("只读说明").closest("button")).toBeNull();
  });
  it("窗口正常态为8px且所有弹层随全窗裁切，最大化去圆角", () => {
    expect(readFileSync("src/styles.css", "utf8")).toContain("--window-radius: 8px");
    expect(样式).toContain("body { clip-path: inset(0 round var(--window-radius)); }");
    expect(样式).toContain("html.is-maximized body { clip-path: none; }");
  });
  it("操作按钮各状态为平面且不保留厚底边或内高光", () => {
    const 按钮段 = [...样式.matchAll(/^([^\n{}]*\.ui-button[^{}]*?)\{([^}]+)\}/gm)]
      .filter(([, 选择器]) => !选择器?.includes(":focus"))
      .map(([, , 声明]) => 声明).join("\n");
    expect(按钮段).toContain("background-color: var(--control-primary)");
    expect(按钮段).toContain("background-color: var(--control-primary-hover)");
    expect(按钮段).toContain("background-color: var(--control-primary-active)");
    expect(样式).toMatch(/\.ui-button\[data-variant="primary"\]\s*\{[^}]*--global-text-ink: var\(--control-primary-ink\)/);
    expect(样式).toMatch(/\.ui-switch\[data-state="checked"\],\s*\.ui-checkbox\[data-state="checked"\]\s*\{[^}]*--global-text-ink: var\(--control-primary-ink\)/);
    expect(按钮段).not.toMatch(/box-shadow:|transform:|scale:|gradient\(|surface-highlight/);
    expect(样式).toContain("border-block-end-color: var(--control-focus-edge)");
    const 外观 = readFileSync("src/pages/settings/launcher-appearance.css", "utf8");
    expect(外观.match(/\.appearance-choice-buttons > \.ui-button\[aria-pressed="true"\]\s*\{([^}]+)\}/)?.[1]).toMatch(/border-block-end-color:/);
    expect(外观).not.toContain("--control-indicator");
  });
  it("真实进度只平移填充，不依赖宽度过渡或装饰性循环", () => {
    expect(样式).toMatch(/\.ui-progress-value\s*\{[^}]*inline-size:\s*100%;[^}]*transition:\s*translate var\(--ui-motion-base\)/);
    expect(样式).toMatch(/\.ui-progress-indeterminate\s*\{[^}]*animation:\s*progress-sweep/);
    expect(样式).toMatch(/@media \(prefers-reduced-motion: reduce\) \{[\s\S]*?\.ui-progress-indeterminate \{ animation: none; \}/);
    expect(样式).toMatch(/@media \(forced-colors: active\) \{[\s\S]*?\.ui-progress-fill \{ background: Highlight; \}/);
  });
  it("保留强制色焦点和减少动效分支", () => {
    expect(readFileSync("src/styles.css", "utf8")).toContain('@import "./components/launcher-theme.css"');
    expect(样式).toContain("@media (forced-colors: active)");
    expect(样式).toContain('.ui-button[aria-pressed]:focus-visible');
    expect(样式).toContain('html .appearance-settings .appearance-choice-buttons > .ui-button[aria-pressed]:focus-visible');
    expect(readFileSync("src/styles.css", "utf8")).toContain('.button-group-surface > button:where(');
    expect(样式).toContain("@media (prefers-reduced-motion: reduce)");
    expect(样式).not.toContain("!important");
    expect(样式).not.toMatch(/--app-(?:bg|card)-[^:]+:/);
  });
});
