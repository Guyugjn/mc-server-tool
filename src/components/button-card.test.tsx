import { readFileSync } from "node:fs";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { BuildWorkspace } from "./BuildWorkspace";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Button, IconButton } from "./ui";

afterEach(cleanup);

describe("卡片式按钮", () => {
  it.each(["primary", "secondary", "soft", "ghost", "danger"] as const)("%s 不再使用深色强调底", (variant) => {
    render(<Button variant={variant}>测试按钮</Button>);
    const button = screen.getByRole("button", { name: "测试按钮" });
    expect(button.className).not.toMatch(/bg-primary|bg-brand-soft|bg-destructive/);
  });

  it("保留按钮的禁用语义和图标按钮的可访问名称", () => {
    const onClick = vi.fn();
    render(<><Button disabled onClick={onClick}>不可用</Button><IconButton label="关闭" icon={<span>×</span>} /></>);
    expect((screen.getByRole("button", { name: "不可用" }) as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByRole("button", { name: "关闭" }).getAttribute("title")).toBe("关闭");
  });

  it.each([
    ["graphite", false], ["harbor", false], ["moss", false], ["clay", false], ["carbon", false],
    ["paper", true], ["frost", true], ["blush", true], ["cream", true], ["lavender", true],
  ])("%s 皮肤默认按钮文字保持可读", (skin, light) => {
    const css = readFileSync("src/styles.css", "utf8");
    const block = css.match(new RegExp(`html\\[data-skin="${skin}"\\]\\s*\\{([\\s\\S]*?)\\n\\}`))?.[1];
    const channels = block?.match(/--surface-rgb:\s*(\d+)\s+(\d+)\s+(\d+)/);
    expect(channels).toBeTruthy();
    const rgb = channels!.slice(1).map((value) => Number(value) * 0.94 / 255);
    const linear = rgb.map((value) => value <= 0.04045 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4);
    const luminance = 0.2126 * linear[0]! + 0.7152 * linear[1]! + 0.0722 * linear[2]!;
    const contrast = light ? (luminance + 0.05) / 0.05 : 1.05 / (luminance + 0.05);
    expect(contrast).toBeGreaterThanOrEqual(4.5);
  });

  it("步骤共享一层背景且保持每一步独立交互和状态", () => {
    const onSelect = vi.fn();
    render(<BuildWorkspace steps={[
      { id: "first", title: "第一步", state: "done" },
      { id: "second", title: "第二步", state: "current" },
      { id: "third", title: "第三步", state: "pending" },
    ]} activeStep={2} reachableStep={2} onSelect={onSelect} blockedReason="请先完成当前步骤">内容</BuildWorkspace>);
    const first = screen.getByRole("button", { name: /第一步/ });
    const second = screen.getByRole("button", { name: /第二步/ });
    const third = screen.getByRole("button", { name: /^第三步 ·/ });
    const group = first.closest(".button-group-surface");
    expect(group).toBeTruthy();
    expect(within(group as HTMLElement).getAllByRole("button")).toHaveLength(3);
    expect(second.getAttribute("aria-current")).toBe("step");
    expect((third as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(first);
    expect(onSelect).toHaveBeenCalledWith(1);
    fireEvent.click(third);
    expect(onSelect).toHaveBeenCalledTimes(1);
  });

  it("共享背景保留壁纸、选中和悬停状态的独立样式", () => {
    const css = readFileSync("src/styles.css", "utf8");
    expect(css).toContain(".button-group-surface {");
    expect(css).toContain("html.panel-glass.has-bg .button-group-surface");
    expect(css).toContain(".button-group-surface > li > button:not(:disabled):hover");
    expect(css).toContain('[aria-current="step"]');
    expect(css).toContain('[aria-pressed="true"]');
  });

  it("侧栏外观入口常态透明且保留悬停反馈", () => {
    const css = readFileSync("src/styles.css", "utf8");
    expect(css).toMatch(/\.appearance-shortcut\s*\{\s*background-color:\s*transparent;/);
    expect(css).toMatch(/\.appearance-shortcut:not\(:disabled\):hover\s*\{\s*background-color:\s*var\(--color-faint-strong\);/);
  });

  it("默认按钮采用低优先级的卡片底色，不压过导航和统计状态", () => {
    const css = readFileSync("src/styles.css", "utf8");
    expect(css).toContain(':where(button:not([role="switch"]):not([role="checkbox"]):not([role="radio"]):not([role="combobox"]))');
    expect(css).toContain("color-mix(in srgb, var(--card-tint) 97%, black 3%)");
    expect(css).toContain("color-mix(in srgb, var(--card-tint) 94%, black 6%)");
    expect(css).toContain("color-mix(in srgb, var(--card-tint) 90%, black 10%)");
    expect(css).not.toContain('html body button:not([role="switch"])');
    expect(css).toContain(":focus-visible");
  });
});
