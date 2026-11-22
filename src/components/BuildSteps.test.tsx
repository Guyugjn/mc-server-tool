import { readFileSync } from "node:fs";
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { BuildSteps, type BuildWorkspaceStep } from "./BuildSteps";
import { t } from "../i18n";

const steps: BuildWorkspaceStep[] = [
  { id: "instance", title: "选择客户端实例", state: "done" },
  { id: "classify", title: "分类模组", state: "current" },
  { id: "java", title: "选择 Java", state: "pending" },
  { id: "options", title: "配置生成选项", state: "pending" },
  { id: "generate", title: "生成服务端", state: "pending" },
];

function show(activeStep = 2, reachableStep = 2) {
  const onSelect = vi.fn();
  const view = render(<BuildSteps steps={steps} activeStep={activeStep} reachableStep={reachableStep} onSelect={onSelect} blockedReason="请完成当前分类" />);
  const nav = screen.getByRole("navigation", { name: t("build.workspace.currentStep") });
  const buttons = within(nav).getAllByRole("button") as HTMLButtonElement[];
  return { ...view, nav, buttons, onSelect };
}

afterEach(cleanup);

describe("生成服务端五步导航", () => {
  it("完成、当前、未开始都有可见文字且只有正在查看的步骤带aria-current", () => {
    const { nav, buttons } = show();
    expect(buttons).toHaveLength(5);
    expect(buttons[0]!.textContent).toContain(t("build.status.done"));
    expect(buttons[1]!.textContent).toContain(t("build.status.current"));
    for (const button of buttons.slice(2)) expect(button.textContent).toContain(t("build.steps.pending"));
    expect(nav.querySelectorAll('[aria-current="step"]')).toHaveLength(1);
    expect(buttons[1]!.getAttribute("aria-current")).toBe("step");
    expect(buttons.map((button) => button.getAttribute("aria-controls"))).toEqual([1, 2, 3, 4, 5].map((n) => `build-stage-${n}`));
    expect(buttons.map((button) => button.disabled)).toEqual([false, false, true, true, true]);
    const reasonId = buttons[2]!.getAttribute("aria-describedby")!;
    expect(document.getElementById(reasonId)?.textContent).toBe("请完成当前分类");
  });

  it("查看已完成步骤时保留完成事实与真正的当前阶段", () => {
    const { buttons } = show(1);
    expect(buttons[0]!.getAttribute("aria-current")).toBe("step");
    expect(buttons[0]!.textContent).toContain(t("build.status.done"));
    expect(buttons[0]!.textContent).toContain(t("build.steps.viewing"));
    expect(buttons[1]!.getAttribute("aria-current")).toBeNull();
    expect(buttons[1]!.textContent).toContain(t("build.status.current"));
    expect(buttons[0]!.getAttribute("aria-label")).toContain(t("build.steps.viewing"));
  });

  it("方向键和首尾键只移动可达按钮焦点，不自动改动流程", () => {
    const { buttons, onSelect } = show(2, 3);
    buttons[0]!.focus();
    fireEvent.keyDown(buttons[0]!, { key: "ArrowRight" });
    expect(document.activeElement).toBe(buttons[1]);
    fireEvent.keyDown(buttons[1]!, { key: "End" });
    expect(document.activeElement).toBe(buttons[2]);
    fireEvent.keyDown(buttons[2]!, { key: "ArrowRight" });
    expect(document.activeElement).toBe(buttons[2]);
    fireEvent.keyDown(buttons[2]!, { key: "ArrowUp" });
    expect(document.activeElement).toBe(buttons[1]);
    fireEvent.keyDown(buttons[1]!, { key: "Home" });
    expect(document.activeElement).toBe(buttons[0]);
    fireEvent.keyDown(buttons[0]!, { key: "Tab" });
    expect(buttons.filter((button) => !button.disabled).every((button) => button.tabIndex === 0)).toBe(true);
    expect(onSelect).not.toHaveBeenCalled();
    fireEvent.click(buttons[0]!);
    fireEvent.click(buttons[3]!);
    expect(onSelect).toHaveBeenCalledExactlyOnceWith(1);
  });

  it("只有一个可达阶段时Home和End都留在该阶段，原生键盘激活语义不被截获", () => {
    const { buttons, onSelect } = show(1, 1);
    buttons[0]!.focus();
    fireEvent.keyDown(buttons[0]!, { key: "End" });
    expect(document.activeElement).toBe(buttons[0]);
    expect(fireEvent.keyDown(buttons[0]!, { key: "Enter" })).toBe(true);
    expect(fireEvent.keyDown(buttons[0]!, { key: " " })).toBe(true);
    expect(onSelect).not.toHaveBeenCalled();
    expect(buttons[0]!.type).toBe("button");
  });

  it("全部完成时仍保留五个阶段入口且不展示失效的阻断原因", () => {
    const allDone = steps.map((step) => ({ ...step, state: "done" as const }));
    const { container } = render(<BuildSteps steps={allDone} activeStep={5} reachableStep={5} onSelect={vi.fn()} blockedReason="旧原因" />);
    const buttons = screen.getAllByRole("button") as HTMLButtonElement[];
    expect(buttons.every((button) => !button.disabled)).toBe(true);
    expect(buttons.every((button) => button.textContent?.includes(t("build.status.done")))).toBe(true);
    expect(container.querySelector(".build-steps-blocked")).toBeNull();
  });

  it("连接轨道不再使用五张步骤卡，紧凑布局仍保持轻量尺寸", () => {
    const css = readFileSync("src/components/build-steps.css", "utf8");
    const { container } = show();
    expect(container.querySelectorAll(".build-steps-copy")).toHaveLength(5);
    expect(container.querySelectorAll(".build-steps-topline")).toHaveLength(0);
    expect(css).toContain('.build-steps-cell:not(:last-child)::after');
    expect(css).toContain('html[data-compact-layout] .build-steps .build-steps-button { min-height: 52px;');
    expect(css).toContain('html[data-compact-layout] .build-steps .build-steps-number { width: 24px; height: 24px; }');
    expect(css).not.toMatch(/min-height:\s*(?:68|80)px/);
    expect(Array.from(css.matchAll(/box-shadow:\s*([^;]+);/g), (match) => match[1]!.trim()).every((shadow) => shadow === "none")).toBe(true);
    expect(css).not.toMatch(/transform:\s*(?:translate|scale)/);
  });

  it("专用样式不强制横向最小宽度或截断标题，颜色全部使用主题令牌并禁用减少动效过渡", () => {
    const css = readFileSync("src/components/build-steps.css", "utf8");
    const { container } = show();
    expect(container.querySelector<HTMLOListElement>("ol")!.style.minWidth).toBe("");
    expect(css).toContain("overflow-wrap: anywhere");
    expect(css).not.toMatch(/white-space:\s*nowrap|text-overflow:\s*ellipsis|min-width:\s*\d{2,}px/);
    expect(css).not.toMatch(/#[\da-f]{3,8}\b|rgba?\(|hsla?\(/i);
    expect(css).toMatch(/@media\s*\(prefers-reduced-motion:\s*reduce\)\s*\{\s*\.build-steps-button\s*\{\s*transition:\s*none;/);
    expect(css).toContain("@media (forced-colors: active)");
  });
});
