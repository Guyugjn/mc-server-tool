/**
 * 侧栏选中指示器的回归测试。
 *
 * ── 这一组守的是什么 ──
 *
 * 侧栏的「当前在哪一页」由**一条滑动竖线**表达。它看起来是纯视觉的，
 * 但它坏掉时用户会直接读错状态，所以必须钉住几条语义：
 *
 * 1. **任何时刻只有一条竖线。** 曾经用 `motion.span` + `layoutId`
 *    让竖线在项之间滑动，想法很好——但设置导航按 group 分了三组，
 *    跨组切换时新旧两条线在不同父容器里，motion 会做 crossfade，
 *    屏幕上**短暂出现两条**。真实窗口截图确认过这个现象。
 *
 * 2. **`aria-current="page"` 始终在选中项上。** 这是屏幕阅读器唯一
 *    能知道「你在哪」的途径；竖线与会话状态都不能替代它。
 *
 * 3. **同一时刻只有一个 `aria-current`。** 若两个都有，说明选中判定写错了
 *    ——那是数据错误，不只是视觉错误。
 *
 * ⚠ 本文件的 `render` 直接同步调用，**不用 `await import()`**。
 * 早先写过动态导入，结果全量并行跑时首次导入 Sidebar 要 5.1 秒，
 * 正好撞上 vitest 默认的 5000ms 单测超时，表现为「单跑过、全量挂」。
 * 那不是断言问题，是超时问题——把导入改回静态即可，不需要调超时。
 */

import { describe, expect, it, beforeEach, afterEach, vi } from "vitest";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import * as geometry from "../lib/indicator-geometry";
import { useApp } from "../store/app";
import { Sidebar } from "./Sidebar";
import type { Config } from "../lib/types";
import { t } from "../i18n";

/** 最小可用的配置：侧栏要读 theme 与 overrides */
function makeConfig(): Config {
  return {
    ui: {
      theme: "light",
      density: "comfortable",
      surface: "glass",
      background: {
        enabled: false,
        path: null,
        opacity: 0.85,
        dim: 0.28,
        blur: 0.12,
        fit: "cover",
      },
      first_run_done: true,
      allow_drag_drop: true,
    },
    sources: { order: [], enabled: {} },
    overrides: [],
    rules: [],
    paths: {},
    server_defaults: {},
    cache: { dir: null, max_mb: 256 },
    concurrency: 3,
  } as unknown as Config;
}

beforeEach(() => {
  vi.stubGlobal(
    "matchMedia",
    (query: string) => ({
      matches: false,
      media: query,
      onchange: null,
      addEventListener: () => {},
      removeEventListener: () => {},
      addListener: () => {},
      removeListener: () => {},
      dispatchEvent: () => false,
    }),
  );

  useApp.setState({
    module: "classify",
    settingsTab: "sources",
    settingsTarget: null,
    settingsReturnModule: "classify",
    config: makeConfig(),
    result: null,
    live: [],
    scanning: false,
  });
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("侧栏：待确认计数", () => {
  it.each([0, 2, 128])("待确认数量为 %i 时只在分类导航显示完整数字", (count) => {
    useApp.setState({
      result: {
        run_id: 1, profiles: [], cancelled: false,
        finished_at: "2026-11-20T00:00:00Z", directory: "D:/示例/mods",
        summary: { total: count, unresolved: count, both_sides: 0, display_only: 0, contested: 0, damaged: 0, elapsed_ms: 0 },
      },
    });
    render(<Sidebar />);

    const nav = screen.getByRole("navigation");
    const classify = within(nav).getByRole("button", { name: "分类模组" });
    if (count > 0) {
      const description = `${count} 个待确认`;
      const badge = within(classify).getByTitle(description);
      expect(badge.textContent).toBe(String(count));
      expect(badge.getAttribute("aria-hidden")).toBe("true");
      expect(classify.getAttribute("aria-description")).toBe(description);
      expect(within(nav).getAllByTitle(description)).toHaveLength(1);
    } else {
      expect(within(classify).queryByText("0")).toBeNull();
      expect(classify.hasAttribute("aria-description")).toBe(false);
    }
  });
});

describe("侧栏：选中态语义", () => {
  it("不再显示手动明暗切换，仍可进入外观设置", () => {
    render(<Sidebar />);
    expect(screen.queryByRole("button", { name: "切换到深色" })).toBeNull();
    expect(screen.queryByRole("button", { name: "切换到浅色" })).toBeNull();
    expect(screen.queryByRole("button", { name: "外观设置" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "设置" }));
    expect(screen.getByRole("button", { name: "外观" })).toBeTruthy();
  });

  it("主导航不显示本地导入入口", () => {
    render(<Sidebar />);
    expect(screen.queryByRole("button", { name: /导入整合包/ })).toBeNull();
  });

  it("主视图同一时刻只有一个 aria-current=page", () => {
    render(<Sidebar />);

    const nav = screen.getByRole("navigation");
    const 当前 = within(nav)
      .getAllByRole("button")
      .filter((b) => b.getAttribute("aria-current") === "page");

    expect(当前).toHaveLength(1);
    expect(当前[0]!.textContent).toContain("分类");
  });

  it("切到设置模块后，设置导航里同样只有一个 aria-current=page", () => {
    useApp.setState({ module: "settings", settingsTab: "sources" });
    render(<Sidebar />);

    const 全部 = screen
      .getAllByRole("button")
      .filter((b) => b.getAttribute("aria-current") === "page");

    expect(全部).toHaveLength(1);
    expect(全部[0]!.textContent).toContain("数据源");
  });

  it("设置模块下不应出现模块导航项（两套列表是二选一，不能同时渲染）", () => {
    useApp.setState({ module: "settings", settingsTab: "paths" });
    render(<Sidebar />);

    expect(screen.queryByText("导入整合包")).toBeNull();
    // 设置导航项在
    expect(screen.getByText(t("settings.tab.paths"))).toBeTruthy();
  });

  it("主导航里的指示器容器只渲染一次（不是每项各挂一条）", () => {
    const { container } = render(<Sidebar />);

    /*
     * 竖线是一个 aria-hidden 的 span，带 `bg-brand` 与固定宽度 3px。
     * 用「同时满足 aria-hidden 与 w-[3px]」来找它。
     *
     * jsdom 默认没有真实布局；此处仅验证单指示器结构。
     * 非零坐标接线由下方回归与几何测试验证，最终位置另做原生核验。
     */
    const 竖线 = container.querySelectorAll('span[aria-hidden][class*="w-[3px]"]');
    expect(竖线).toHaveLength(1);
  });
});


it.each(["classify", "settings"] as const)("%s导航竖线使用外层内容坐标并居中", (module) => {
  useApp.setState({ module, settingsTab: "appearance" });
  const measure = vi.spyOn(geometry, "indicatorGeometry").mockReturnValue({ left: 8, top: 48.25, width: 160, height: 36 });
  try {
    const { container } = render(<Sidebar />);
    const root = container.querySelector('nav')!;
    const active = root.querySelector('[data-nav-active="true"]')!;
    expect(measure).toHaveBeenCalledWith(root, active);
    const line = root.querySelector('span.absolute[aria-hidden]') as HTMLElement;
    expect(line.style.transform).toBe("translateY(58.25px)");
    expect(line.style.top).toBe("");
    expect(line.style.height).toBe("16px");
  } finally { measure.mockRestore(); }
});
