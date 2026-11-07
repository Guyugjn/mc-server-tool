/**
 * 输入框宽度约束的回归测试。
 *
 * ── 这条守着什么 ──
 *
 * `Input` 渲染「包装盒 + input」两层。包装盒原来是 `relative flex`，
 * 没有任何宽度约束——在 `flex items-center gap-2` 行里，
 * flex 项的 `flex-basis: auto` + `flex-shrink: 1` 会让它缩到内容宽度，
 * 而 `<input>` 的固有宽度是浏览器默认的约 173px。
 *
 * 后果是 **placeholder 被裁掉**。用户截图实测：
 *   「选择 .mrpack / .zip，或一…」  原文是「…或一个已解压的客户端目录」
 *   「整合包名称，例如 Fabuł…」      原文是「…例如 Fabulously Optimized」
 * 看到的是半句话，而且不知道被裁掉了什么。
 *
 * ── 为什么用类名断言而不是量像素 ──
 *
 * jsdom 不做布局：`offsetWidth` 恒为 0，`getBoundingClientRect` 返回全零。
 * 所以「真实宽度」在单测里量不出来（memory.md 也记过：这类问题只能真机看）。
 *
 * 但**布局意图是可以在单测里钉住的**：包装盒必须带 `flex-1` 与 `min-w-0`。
 * 这两个类正是修复的全部内容——有人把它们删掉，这条就红。
 * 真实观感另用真机/截图确认，测试不假装能替代它。
 */

import { describe, expect, it } from "vitest";
import { render } from "@testing-library/react";
import { Input } from "./ui";

describe("Input：包装盒必须有宽度约束", () => {
  /** 取 `Input` 渲染出来的最外层 div（包装盒） */
  function wrapper(container: HTMLElement): HTMLElement {
    const el = container.firstElementChild;
    if (!(el instanceof HTMLElement)) throw new Error("没渲染出包装盒");
    return el;
  }

  it("默认撑满可用宽度，并且能收缩", () => {
    const { container } = render(<Input placeholder="很长很长的一段提示文字" />);
    const box = wrapper(container);

    expect(
      box.className,
      "缺少 flex-1：包装盒会缩到 input 的固有宽度（约 173px），placeholder 被裁",
    ).toContain("flex-1");

    expect(
      box.className,
      "缺少 min-w-0：flex 子项的最小尺寸是内容宽度，长 placeholder 会把整行撑破而不是自己省略",
    ).toContain("min-w-0");
  });

  it("wrapperClassName 能覆盖默认宽度（用于固定宽度场景）", () => {
    const { container } = render(
      <Input placeholder="版本号" wrapperClassName="w-24 shrink-0" />,
    );
    const box = wrapper(container);

    expect(box.className).toContain("w-24");
    expect(box.className).toContain("shrink-0");
  });

  it("className 作用于内层 input，不影响包装盒", () => {
    const { container } = render(
      <Input placeholder="x" className="font-mono text-micro" />,
    );
    const box = wrapper(container);
    const input = container.querySelector("input");
    if (!input) throw new Error("没渲染出 input");

    // 内层拿到业务样式
    expect(input.className).toContain("font-mono");
    // 包装盒不该拿到它（否则宽度约束会被业务类盖掉）
    expect(box.className).not.toContain("font-mono");
  });

  it("带 leading 图标时包装盒仍然撑满", () => {
    const { container } = render(
      <Input placeholder="带图标的搜索" leading={<span>s</span>} />,
    );
    const box = wrapper(container);

    expect(box.className).toContain("flex-1");
    expect(box.className).toContain("min-w-0");
  });
});
