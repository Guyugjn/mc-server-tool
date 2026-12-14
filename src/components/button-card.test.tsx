import { readFileSync } from "node:fs";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { BuildWorkspace } from "./BuildWorkspace";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Badge, Button, Checkbox, IconButton, Input, Radio, SliderField, Switch, Textarea } from "./ui";

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("卡片式按钮", () => {
  it.each(["primary", "secondary", "soft", "ghost", "danger"] as const)("%s 不再使用深色强调底", (variant) => {
    render(<Button variant={variant}>测试按钮</Button>);
    const button = screen.getByRole("button", { name: "测试按钮" });
    expect(button.className).not.toMatch(/\bbg-(brand-solid|brand-soft|danger)\b|active:(?:scale|translate)|shadow|transform/);
  });

  it("调用方可独立覆盖按钮字号、颜色与横向内边距", () => {
    render(<Button className="text-title text-danger px-5">自定按钮</Button>);
    const 类名 = screen.getByRole("button", { name: "自定按钮" }).className.split(" ");
    expect(类名).toEqual(expect.arrayContaining(["text-title", "text-danger", "px-5"]));
    expect(类名).not.toEqual(expect.arrayContaining(["text-body"]));
    expect(类名).not.toContain("text-ink");
    expect(类名).not.toContain("px-3.5");
  });

  it("输入、表单选择和滑块直接使用项目令牌且保留语义", () => {
    vi.stubGlobal("ResizeObserver", class {
      observe() {}
      unobserve() {}
      disconnect() {}
    });
    const { container } = render(<>
      <Input aria-label="普通输入" /><Input ghost aria-label="搜索输入" />
      <Textarea aria-label="多行输入" />
      <Switch checked onChange={vi.fn()} label="来源开关" />
      <Checkbox checked onChange={vi.fn()} label="复制模组" />
      <Radio checked onChange={vi.fn()} label="当前方案" />
      <SliderField label="轨道数值" value={30} min={0} max={100} onChange={vi.fn()} />
      <Badge tone="danger" dot>失败</Badge>
    </>);
    expect(screen.getByRole("switch", { name: "来源开关" }).getAttribute("aria-checked")).toBe("true");
    expect(screen.getByRole("checkbox", { name: "复制模组" }).getAttribute("aria-checked")).toBe("true");
    expect((screen.getByRole("radio", { name: "当前方案" }) as HTMLInputElement).checked).toBe(true);
    expect(screen.getByRole("slider", { name: "轨道数值" }).getAttribute("aria-valuenow")).toBe("30");
    expect(screen.getByRole("textbox", { name: "搜索输入" }).className).toContain("focus:border-brand-solid");
    expect(screen.getByRole("textbox", { name: "普通输入" }).className).toContain("var(--color-brand-solid)");
    expect(screen.getByRole("textbox", { name: "多行输入" }).className).toContain("var(--color-brand-solid)");
    expect(screen.getByText("失败").className).toContain("text-danger");
    for (const 元素 of container.querySelectorAll("[class]")) {
      expect(元素.getAttribute("class") ?? "").not.toMatch(/(?:text|bg|border|ring)-(?:primary|destructive|muted-foreground)\b/);
    }
  });

  it("保留按钮的禁用语义和图标按钮的可访问名称", () => {
    const onClick = vi.fn();
    render(<><Button disabled onClick={onClick}>不可用</Button><IconButton label="关闭" icon={<span>×</span>} /></>);
    expect((screen.getByRole("button", { name: "不可用" }) as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByRole("button", { name: "关闭" }).getAttribute("title")).toBe("关闭");
  });

  it("加载不误提交，禁用原因和既有说明同时可读", () => {
    render(<form><span id="操作说明">仅处理副本</span><Button loading disabledReason="请稍候" aria-describedby="操作说明">生成</Button></form>);
    const 按钮 = screen.getByRole("button", { name: "生成", description: "仅处理副本 请稍候" }) as HTMLButtonElement;
    expect(按钮.disabled).toBe(true);
    expect(按钮.type).toBe("button");
    expect(按钮.getAttribute("aria-busy")).toBe("true");
  });

  it.each([
    ["void", false], ["graphite", false], ["harbor", false], ["moss", false], ["clay", false], ["carbon", false], ["aurora", false],
    ["paper", true], ["frost", true], ["blush", true], ["cream", true], ["lavender", true], ["sakura", true],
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

  it("步骤独立状态卡保持每一步交互和状态", () => {
    const onSelect = vi.fn();
    render(<BuildWorkspace steps={[
      { id: "first", title: "第一步", state: "done" },
      { id: "second", title: "第二步", state: "current" },
      { id: "third", title: "第三步", state: "pending" },
    ]} activeStep={2} reachableStep={2} onSelect={onSelect} blockedReason="请先完成当前步骤">内容</BuildWorkspace>);
    const first = screen.getByRole("button", { name: /第一步/ });
    const second = screen.getByRole("button", { name: /第二步/ });
    const third = screen.getByRole("button", { name: /^第三步 ·/ });
    const group = first.closest(".build-steps-list");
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
    expect(css).toMatch(/\.button-group-surface > li > button:not\(\[data-variant="primary"\]\):not\(:disabled\):hover\s*\{\s*background-color:\s*var\(--control-hover\);/);
    expect(css).toContain('[aria-current="step"]');
    expect(css).toContain('[aria-pressed="true"]');
    expect(css).toMatch(/\[aria-current="step"\]\)\s*\{\s*background-color: var\(--control-active\);\s*border-block-end-color: var\(--control-focus-edge\);/);
    expect(css).not.toContain("--control-indicator");
  });

  it("默认不为所有按钮铺色，按操作语义提供悬停、焦点与选中反馈", () => {
    const css = readFileSync("src/styles.css", "utf8");
    const 交互 = readFileSync("src/components/launcher-theme.css", "utf8");
    expect(css).not.toContain(':where(button:not([role="switch"]):not([role="checkbox"]):not([role="radio"]):not([role="combobox"]))');
    expect(css).not.toContain("color-mix(in srgb, var(--card-tint) 97%, black 3%)");
    expect(交互).toContain("background-color: var(--control-hover)");
    expect(交互).toContain('.ui-button:not([data-variant="primary"])[aria-pressed="true"]');
    expect(交互).toContain("background-color: var(--control-active)");
    expect(交互).toContain("outline: 2px solid var(--control-focus-edge)");
    expect(交互).toContain("--control-focus-shadow: 0 0 0 2px var(--control-focus-back)");
  });
});
