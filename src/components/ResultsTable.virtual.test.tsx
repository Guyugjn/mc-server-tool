/**
 * 虚拟滚动的回归测试。
 *
 * 钉三件事：
 *
 * 1. **小列表不虚拟化** —— 120 行以内必须全部渲染。
 *    虚拟化对小列表没有收益，却会引入「上下占位行」这个额外结构；
 *    一旦阈值判断写错，小列表也会被窗口化，表现为「滚动时行在跳」。
 *
 * 2. **大列表确实只渲染一部分** —— 这是虚拟化唯一的意义。
 *    如果这条不成立，说明库根本没接管（例如 `getScrollElement` 拿不到元素），
 *    而界面上看不出区别：照样能滚、照样能点，只是照样卡。
 *
 * 3. **窗口化不改变可见行的内容与顺序** —— 虚拟化只能省 DOM，
 *    不能改变「第 N 行是哪个模组」。这条错了就是数据错位，比卡顿严重得多。
 */

import { describe, expect, it, beforeEach, afterEach, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { Profiler } from "react";
import { t } from "../i18n";
import { useApp } from "../store/app";
import type { ModProfile, ScanResult } from "../lib/types";

function makeProfile(i: number): ModProfile {
  return {
    id: `id-${i}`,
    file_name: `mod-${String(i).padStart(3, "0")}-1.20.1-fabric-1.0.jar`,
    file_path: `D:/mods/x${i}.jar`,
    file_size: 1024,
    loader: "fabric",
    metadata_origin: "fabric.mod.json",
    descriptor_read: true,
    warnings: [],
    nested_jars: 0,
    mod_id: `mod${i}`,
    // 名字里带序号，方便断言「第 N 行是哪个」
    display_name: `模组${String(i).padStart(3, "0")}`,
    description: "",
    version: "1.0.0",
    declared_environment: null,
    entrypoints: [],
    dependency_sides: [],
    readable: true,
    read_error: null,
    verdict: {
      requirement: "both-sides",
      supporting: [
        {
          provider: "modrinth",
          provider_label: "Modrinth",
          supports: "both-sides",
          confidence: "certain",
          rationale: "作者声明两端都需要",
          elapsed_ms: 120,
        },
      ],
      dissenting: [],
      inconclusive: [],
    },
    overridden: false,
  };
}

function makeResult(count: number): ScanResult {
  return {
    run_id: 1,
    profiles: Array.from({ length: count }, (_, i) => makeProfile(i)),
    summary: {
      total: count,
      both_sides: count,
      display_only: 0,
      unresolved: 0,
      contested: 0,
      damaged: 0,
      elapsed_ms: 1000,
    },
    cancelled: false,
    finished_at: "2026-11-02T00:00:00Z",
    directory: "D:/mods",
  };
}

/** 造一个「有高度、能滚动」的容器，让虚拟化库真的接管 */
function stubLayout() {
  // jsdom 没有 ResizeObserver，库会直接放弃测量并退回全量渲染。
  // 这里补一个空实现，让 `observeElementRect` 走到「同步调一次 handler」
  // 那条路（它在注册 observer 之前会先量一次）。
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );

  /*
   * ⚠ 关键点：库量的是 `clientHeight` / `clientWidth`，**不是**
   * `getBoundingClientRect()`。见 @tanstack/virtual-core 的 `getRect`：
   *
   *     const { clientWidth, clientHeight } = element;
   *     return { width: clientWidth, height: clientHeight };
   *
   * 而 jsdom 里 `clientHeight` 恒为 0（它不做布局）。所以桩必须打在
   * `clientHeight` 上——只 mock `getBoundingClientRect` 完全没用，
   * 虚拟化会算出「可视区 0 行」，然后我的实现退回全量渲染，
   * 表现就是「测试里 600 行全部渲染」。
   *
   * 这一条是实测出来的：先按 `getBoundingClientRect` 打桩，测试失败
   * （600 行全渲染）；读库源码后才定位到它量的是 clientHeight。
   */
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(600);
  vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(800);
}

beforeEach(() => {
  act(() => {
    useApp.setState({
      live: [],
      result: null,
      scanning: false,
      inspectingId: null,
      filter: "all",
      search: "",
      config: null,
    });
  });
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  act(() => {
    useApp.setState({ live: [], result: null, scanning: false });
  });
});

describe("结果表：虚拟滚动", () => {
  /**
   * 这组测试要渲染 100–600 行的真实组件，jsdom 下每次挂载都在秒级。
   *
   * 默认 5 秒超时在机器有其它负载时（比如同时跑 cargo test）会偶发超时——
   * 断言本身没问题，只是渲染没跑完。放宽到 30 秒：**不改任何断言**，
   * 只给渲染留时间。
   */
  const SLOW_RENDER_TIMEOUT = 30_000;

  it("120 行以内全部渲染（不虚拟化）", async () => {
    stubLayout();
    const { ResultsTable } = await import("./ResultsTable");

    act(() => {
      useApp.setState({ result: makeResult(100), live: makeResult(100).profiles });
    });

    render(<ResultsTable />);

    // 100 个展开按钮 = 100 行全部在 DOM 里
    expect(screen.getAllByRole("button", { name: /展开详情/ })).toHaveLength(100);
  }, SLOW_RENDER_TIMEOUT);

  it.each([300, 1500, 10000])("%s 行首提交及隐藏零高恢复均保持有界、表格索引完整", async (total) => {
    stubLayout();
    vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(0);
    const { ResultsTable } = await import("./ResultsTable");
    const result = makeResult(total);
    act(() => useApp.setState({ result, live: result.profiles }));
    const commits: number[] = [];
    const { container, rerender } = render(<Profiler id="结果表" onRender={() => {
      commits.push(document.querySelectorAll("tbody tr[data-index]").length);
    }}><div hidden><ResultsTable /></div></Profiler>);
    expect(commits[0]).toBeGreaterThan(0);
    expect(Math.max(...commits)).toBeLessThanOrEqual(60);
    expect(container.querySelector("table")?.getAttribute("aria-rowcount")).toBe(String(total + 1));
    for (const row of container.querySelectorAll("tbody tr[data-index]")) {
      expect(row.getAttribute("aria-rowindex")).toBe(String(Number(row.getAttribute("data-index")) + 2));
      expect(row.querySelectorAll(".results-row-action")).toHaveLength(2);
    }
    for (const spacer of container.querySelectorAll("tbody tr[aria-hidden] > td")) {
      expect(spacer.getAttribute("colspan")).toBe("5");
      expect(spacer.querySelector("button")).toBeNull();
    }
    rerender(<Profiler id="结果表" onRender={() => commits.push(document.querySelectorAll("tbody tr[data-index]").length)}><div><ResultsTable /></div></Profiler>);
    const panel = screen.getByRole("tabpanel");
    panel.focus();
    fireEvent.keyDown(panel, { key: "End" });
    expect(useApp.getState().inspectingId).not.toBeNull();
    expect(Math.max(...commits)).toBeLessThanOrEqual(60);
  }, SLOW_RENDER_TIMEOUT);

  it("超过阈值时只渲染可视区附近的行", async () => {
    stubLayout();
    const { ResultsTable } = await import("./ResultsTable");

    const total = 600;
    const result = makeResult(total);
    act(() => {
      useApp.setState({ result, live: result.profiles });
    });

    render(<ResultsTable />);

    const rendered = screen.getAllByRole("button", { name: /展开详情/ }).length;

    // 600 行必须显著少于全量——这条不成立就说明虚拟化根本没生效
    expect(rendered).toBeGreaterThan(0);
    expect(rendered).toBeLessThan(total);
    // 600px 高 ÷ 32px 行高 ≈ 19 行可见，加 overscan 8×2，上限给 60 足够宽松
    expect(rendered).toBeLessThanOrEqual(60);
  }, SLOW_RENDER_TIMEOUT);

  it("窗口化后可见行的内容与顺序不变（第 0 行仍是第 0 个模组）", async () => {
    stubLayout();
    const { ResultsTable } = await import("./ResultsTable");

    const result = makeResult(300);
    act(() => {
      useApp.setState({ result, live: result.profiles });
    });

    render(<ResultsTable />);

    // 排序规则是「待确认优先，然后按名字」——这批全是 both-sides，
    // 所以顺序就是名字升序，第一个应该是 模组000
    const firstRow = document.querySelector("tbody tr[data-active], tbody tr");
    expect(firstRow).not.toBeNull();
    expect(firstRow!.textContent).toContain("模组000");
  }, SLOW_RENDER_TIMEOUT);

  it("本地关键词搜索与分类叠加，保留已有次序和虚拟窗口，按 Escape 只清搜索", async () => {
    stubLayout();
    const { ResultsTable } = await import("./ResultsTable");
    const result = makeResult(600);
    result.profiles = [...result.profiles].reverse().map((profile, index) => index < 100 ? {
      ...profile, verdict: { ...profile.verdict, requirement: "display-only" },
    } : profile);
    act(() => useApp.setState({ result, filter: "both-sides" }));
    const { container } = render(<ResultsTable compactEmpty />);
    const 搜索 = screen.getByRole<HTMLInputElement>("textbox", { name: t("table.searchLabel") });
    fireEvent.change(搜索, { target: { value: " 模组、Ｆａｂｒｉｃ，Ｍｏｄｒｉｎｔｈ " } });
    expect(screen.getByText(t("table.searchMatches", { count: 500 }))).toBeTruthy();
    expect(screen.getByRole("table").getAttribute("aria-rowcount")).toBe("501");
    expect(screen.getAllByRole("button", { name: /展开详情/ }).length).toBeLessThanOrEqual(60);
    expect(container.querySelector("tr[data-index='0']")?.textContent).toContain("模组000");
    expect(container.querySelector("tr[data-index='1']")?.textContent).toContain("模组001");
    fireEvent.change(搜索, { target: { value: "模组599" } });
    expect(screen.getByText(t("table.noMatch.title"))).toBeTruthy();
    fireEvent.keyDown(搜索, { key: "Escape", isComposing: true });
    expect(搜索.value).toBe("模组599");
    fireEvent.keyDown(搜索, { key: "Escape" });
    expect(搜索.value).toBe("");
    expect(document.activeElement).toBe(搜索);
    expect(useApp.getState().filter).toBe("both-sides");
    expect(screen.getByRole("table").getAttribute("aria-rowcount")).toBe("501");
  }, SLOW_RENDER_TIMEOUT);
});
