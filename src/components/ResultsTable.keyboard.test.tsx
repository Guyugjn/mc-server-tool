/**
 * 键盘导航的回归测试。
 *
 * 钉三件事：
 *
 * 1. **Ctrl+F 聚焦搜索框** —— 桌面工具的通用习惯。没有它，
 *    键盘用户要先找到搜索框才能用鼠标点。
 * 2. **↑↓ 移动选中行** —— 移动的是 `inspectingId`（选中），不是展开详情。
 * 3. **在输入框里按 ↑↓ 不抢焦点** —— 那是文本编辑语义。
 *    这条最容易写错：一个 `document` 上的 keydown 监听就全抢走了，
 *    表现为「在搜索框里按上下键，选中的行乱跳、光标却不动」。
 */

import { describe, expect, it, beforeEach, afterEach, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { ResultsTable } from "./ResultsTable";
import { t } from "../i18n";
import { useApp } from "../store/app";
import type { ModProfile, ScanResult } from "../lib/types";

function makeProfile(i: number): ModProfile {
  return {
    id: `id-${i}`,
    file_name: `mod-${i}.jar`,
    file_path: `D:/mods/x${i}.jar`,
    file_size: 1024,
    loader: "fabric",
    metadata_origin: "fabric.mod.json",
    descriptor_read: true,
    warnings: [],
    nested_jars: 0,
    mod_id: `mod${i}`,
    display_name: `模组${i}`,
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

function focusResults(): HTMLElement {
  const panel = screen.getByRole("tabpanel");
  panel.focus();
  expect(document.activeElement).toBe(panel);
  return panel;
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

beforeEach(() => {
  const result = makeResult(5);
  act(() => {
    useApp.setState({
      result,
      live: result.profiles,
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
  act(() => {
    useApp.setState({ live: [], result: null, scanning: false, inspectingId: null });
  });
});

describe("结果表：键盘导航", () => {
  it("空表、准备、首行、完成与清空始终复用表格和搜索节点", () => {
    act(() => useApp.setState({ result: null, live: [] }));
    const { container } = render(<ResultsTable />);
    const table = screen.getByRole("table");
    const heading = container.querySelector("thead");
    const search = screen.getByRole("textbox", { name: t("table.searchPlaceholder") });
    act(() => useApp.setState({ scanning: true }));
    expect(screen.getByRole("table")).toBe(table);
    expect(screen.getByText("准备中…")).toBeTruthy();
    const result = makeResult(2);
    act(() => useApp.setState({ live: result.profiles }));
    expect(screen.getByRole("table")).toBe(table);
    act(() => useApp.setState({ scanning: false, result }));
    expect(screen.getByRole("table")).toBe(table);
    act(() => useApp.setState({ result: null, live: [] }));
    expect(screen.getByRole("table")).toBe(table);
    expect(container.querySelector("thead")).toBe(heading);
    expect(screen.getByRole("textbox", { name: t("table.searchPlaceholder") })).toBe(search);
  });

  it("两张常驻结果表并存时隐藏表不抢搜索焦点且方向键只走一格", () => {
    const { container } = render(<>
      <div hidden inert aria-hidden="true" style={{ display: "none" }}><ResultsTable /></div>
      <div><ResultsTable /></div>
    </>);
    const inputs = container.querySelectorAll<HTMLInputElement>("input");
    fireEvent.keyDown(document, { key: "f", ctrlKey: true });
    expect(document.activeElement).toBe(inputs[1]);
    inputs[1]!.blur();
    fireEvent.keyDown(focusResults(), { key: "ArrowDown" });
    expect(useApp.getState().inspectingId).toBe("id-0");
    fireEvent.keyDown(focusResults(), { key: "ArrowDown" });
    expect(useApp.getState().inspectingId).toBe("id-1");
  });

  it("隐藏宿主内的详情不阻断活动结果表快捷键", () => {
    render(<><div hidden><div role="dialog" aria-modal="true" /></div><ResultsTable /></>);
    fireEvent.keyDown(focusResults(), { key: "ArrowDown" });
    expect(useApp.getState().inspectingId).toBe("id-0");
  });

  it("路径确认 alertdialog 打开时不拦截 Ctrl+F 与方向键", () => {
    render(<><ResultsTable /><div role="alertdialog" aria-modal="true"><input aria-label="确认路径" /></div></>);
    const panel = focusResults();
    const input = screen.getByRole("textbox", { name: "确认路径" });
    input.focus();
    fireEvent.keyDown(input, { key: "f", ctrlKey: true });
    fireEvent.keyDown(panel, { key: "ArrowDown" });
    expect(document.activeElement).toBe(input);
    expect(useApp.getState().inspectingId).toBeNull();
  });

  it("Ctrl+F 把焦点送进搜索框", async () => {
    render(<ResultsTable />);
    await screen.findAllByRole("button", { name: /展开详情/ });

    const input = screen.getByRole<HTMLInputElement>("textbox", { name: t("table.searchPlaceholder") });
    expect(document.activeElement).not.toBe(input);

    await act(async () => {
      fireEvent.keyDown(document, { key: "f", ctrlKey: true });
    });

    expect(document.activeElement).toBe(input);
  });

  it("模态打开时 Ctrl+F 不把焦点送到背景搜索框", async () => {
    render(<ResultsTable />);
    await screen.findAllByRole("button", { name: /展开详情/ });
    const 模态 = document.createElement("div");
    模态.setAttribute("role", "dialog");
    模态.setAttribute("aria-modal", "true");
    const 备注 = document.createElement("input");
    模态.appendChild(备注);
    document.body.appendChild(模态);
    try {
      备注.focus();
      fireEvent.keyDown(备注, { key: "f", ctrlKey: true });
      expect(document.activeElement).toBe(备注);
    } finally {
      模态.remove();
    }
  });

  it("扫描开始结束及筛选不会触发整批行淡入", async () => {
    const { container } = render(<ResultsTable />);
    await screen.findAllByRole("button", { name: /展开详情/ });
    const first = container.querySelector("tbody tr");
    expect(container.querySelectorAll("tbody tr.anim-row")).toHaveLength(0);
    act(() => { useApp.setState({ scanning: true }); });
    expect(container.querySelector("tbody tr")).toBe(first);
    act(() => { useApp.setState({ scanning: false }); });
    expect(container.querySelector("tbody tr")).toBe(first);
    expect(container.querySelectorAll("tbody tr.anim-row")).toHaveLength(0);
    act(() => { useApp.setState({ search: "模组1" }); });
    expect(container.querySelectorAll("tbody tr.anim-row")).toHaveLength(0);
    const 大结果 = makeResult(121);
    act(() => { useApp.setState({ result: 大结果, live: 大结果.profiles, search: "" }); });
    await screen.findByText("模组0");
    expect(container.querySelectorAll("tbody tr[data-index]").length).toBeLessThanOrEqual(60);
    expect(container.querySelectorAll("tbody tr.anim-row")).toHaveLength(0);
  }, 30000);

  it("↓ 从无选中开始，选中第一条", async () => {
    render(<ResultsTable />);
    await screen.findAllByRole("button", { name: /展开详情/ });

    expect(useApp.getState().inspectingId).toBeNull();

    await act(async () => {
      fireEvent.keyDown(focusResults(), { key: "ArrowDown" });
    });

    expect(useApp.getState().inspectingId).toBe("id-0");
  });

  it("连续 ↓ 逐条下移，↑ 回退", async () => {
    render(<ResultsTable />);
    await screen.findAllByRole("button", { name: /展开详情/ });

    await act(async () => {
      fireEvent.keyDown(focusResults(), { key: "ArrowDown" });
      fireEvent.keyDown(focusResults(), { key: "ArrowDown" });
    });
    expect(useApp.getState().inspectingId).toBe("id-1");

    await act(async () => {
      fireEvent.keyDown(focusResults(), { key: "ArrowUp" });
    });
    expect(useApp.getState().inspectingId).toBe("id-0");
  });

  it("筛选标签独占左右键和首尾键，只有活动标签可按 Tab 到达", () => {
    render(<ResultsTable />);
    const tabs = screen.getAllByRole("tab");
    const panel = screen.getByRole("tabpanel");
    const [first, second, third, optional, last] = tabs as HTMLButtonElement[];
    expect(first?.tabIndex).toBe(0);
    expect(last?.tabIndex).toBe(-1);
    first?.focus();
    for (const [key, next] of [["End", last], ["ArrowRight", first], ["ArrowRight", second], ["ArrowLeft", first], ["ArrowLeft", last], ["Home", first]] as const) {
      fireEvent.keyDown(document.activeElement!, { key });
      expect(document.activeElement).toBe(next);
      expect(next?.getAttribute("aria-selected")).toBe("true");
      expect(next?.getAttribute("aria-controls")).toBe(panel.id);
      expect(panel.getAttribute("aria-labelledby")).toBe(next?.id);
      expect(tabs.filter((tab) => tab.tabIndex === 0)).toEqual([next]);
      expect(useApp.getState().inspectingId).toBeNull();
    }
    fireEvent.keyDown(first!, { key: "ArrowDown" });
    expect(useApp.getState().inspectingId).toBeNull();
    fireEvent.click(optional!);
    expect(useApp.getState().filter).toBe("server-optional");
    fireEvent.click(third!);
    expect(useApp.getState().filter).toBe("display-only");
  });

  it("外部按钮和文档上的首尾键不触发行导航，行内按钮仍可导航", () => {
    render(<><button type="button">外部操作</button><ResultsTable /></>);
    const outside = screen.getByRole("button", { name: "外部操作" });
    outside.focus();
    fireEvent.keyDown(outside, { key: "Home" });
    fireEvent.keyDown(document, { key: "End" });
    expect(useApp.getState().inspectingId).toBeNull();
    const trigger = screen.getAllByRole("button", { name: /展开详情/ })[0]!;
    trigger.focus();
    fireEvent.keyDown(trigger, { key: "End" });
    expect(useApp.getState().inspectingId).toBe("id-4");
  });

  it("End 跳最后一条，Home 跳第一条", async () => {
    render(<ResultsTable />);
    await screen.findAllByRole("button", { name: /展开详情/ });

    await act(async () => {
      fireEvent.keyDown(focusResults(), { key: "End" });
    });
    expect(useApp.getState().inspectingId).toBe("id-4");

    await act(async () => {
      fireEvent.keyDown(focusResults(), { key: "Home" });
    });
    expect(useApp.getState().inspectingId).toBe("id-0");
  });

  it("↓ 到末尾不会越界", async () => {
    render(<ResultsTable />);
    await screen.findAllByRole("button", { name: /展开详情/ });

    await act(async () => {
      for (let i = 0; i < 20; i++) fireEvent.keyDown(focusResults(), { key: "ArrowDown" });
    });

    // 5 条数据，最多停在第 5 条
    expect(useApp.getState().inspectingId).toBe("id-4");
  });

  it("1500 行连续搜索、分类筛选和只看问题不会重复进行中文排序", () => {
    const collate = vi.spyOn(Intl.Collator.prototype, "compare", "get");
    const result = makeResult(1500);
    const profiles = result.profiles.map((profile, index) => ({ ...profile, display_name: `世界生成 ${1500 - index}` }));
    act(() => useApp.setState({ result: { ...result, profiles } }));
    try {
      const { rerender } = render(<ResultsTable />);
      expect(collate.mock.calls.length).toBeGreaterThan(0);
      const first = screen.getAllByRole("button", { name: /展开详情/ })[0]!.dataset.expandFor;
      collate.mockClear();
      const input = screen.getByRole("textbox", { name: t("table.searchPlaceholder") });
      for (const value of ["世", "世界", "世界生", "世界生成"]) {
        fireEvent.change(input, { target: { value } });
        expect(screen.getAllByRole("button", { name: /展开详情/ })[0]!.dataset.expandFor).toBe(first);
      }
      fireEvent.click(screen.getByRole("tab", { name: /两端都需要/ }));
      rerender(<ResultsTable attentionOnly />);
      expect(collate).not.toHaveBeenCalled();
    } finally {
      collate.mockRestore();
    }
  }, 30000);

  it("扫描保留输入顺序，完成与改判后重排并保留同名顺序", () => {
    const [a, b, c, d, e] = makeResult(5).profiles as [ModProfile, ModProfile, ModProfile, ModProfile, ModProfile];
    const profiles = [
      { ...a, display_name: "", file_name: "乙.jar" },
      { ...b, display_name: "甲" },
      { ...c, display_name: "甲" },
      { ...d, verdict: { ...d.verdict, requirement: "display-only" as const } },
      { ...e, verdict: { ...e.verdict, requirement: "unresolved" as const } },
    ];
    const result = { ...makeResult(5), profiles };
    act(() => useApp.setState({ scanning: true, live: profiles, result }));
    render(<ResultsTable />);
    const visible = () => screen.getAllByRole("button", { name: /展开详情/ }).map((button) => button.dataset.expandFor);
    expect(visible()).toEqual([a.id, b.id, c.id, d.id, e.id]);
    act(() => useApp.setState({ scanning: false }));
    expect(visible()).toEqual([e.id, b.id, c.id, a.id, d.id]);
    act(() => useApp.setState({
      result: { ...result, profiles: profiles.map((row) => row.id === b.id
        ? { ...row, verdict: { ...row.verdict, requirement: "display-only" } }
        : row) },
    }));
    expect(visible()).toEqual([e.id, c.id, a.id, b.id, d.id]);
  });

  it("焦点在搜索框里时 ↑↓ 不抢（文本编辑语义优先）", async () => {
    render(<ResultsTable />);
    await screen.findAllByRole("button", { name: /展开详情/ });

    const input = screen.getByRole<HTMLInputElement>("textbox", { name: t("table.searchPlaceholder") });
    input.focus();

    await act(async () => {
      fireEvent.keyDown(input, { key: "ArrowDown" });
    });

    expect(useApp.getState().inspectingId).toBeNull();
  });

  /**
   * 详情模态开着时，↑↓ 不能切换记录。
   *
   * 详情面板里有「改判备注」输入框，而备注只在点改判时才落盘。
   * 面板开着、用户敲了半句、此时按 ↓：原来会直接切到下一条模组，
   * 面板整块重新挂载（`key={inspecting.id}`），备注**无声消失**——
   * 没有任何提示，也没地方能找回来。
   *
   * 这条测试用一个假的 `[role=dialog][aria-modal=true]` 元素模拟面板
   * 存在，断言方向键被让开。它守的是「键盘逻辑会看模态」这个契约，
   * 而不是面板的具体实现——面板换成抽屉或侧栏时这条仍然成立。
   */
  it("详情模态开着时 ↑↓ 不切换记录（避免备注无声丢失）", async () => {
    render(<ResultsTable />);
    await screen.findAllByRole("button", { name: /展开详情/ });

    // 先选中第一条，模拟「打开详情面板」
    await act(async () => {
      fireEvent.keyDown(focusResults(), { key: "ArrowDown" });
    });
    expect(useApp.getState().inspectingId).toBe("id-0");

    // 造一个模态：与 DetailPanel 声明的属性一致
    const modal = document.createElement("div");
    modal.setAttribute("role", "dialog");
    modal.setAttribute("aria-modal", "true");
    document.body.appendChild(modal);

    try {
      await act(async () => {
        fireEvent.keyDown(focusResults(), { key: "ArrowDown" });
        fireEvent.keyDown(focusResults(), { key: "ArrowUp" });
        fireEvent.keyDown(focusResults(), { key: "End" });
      });

      // 三条都没生效：选中项仍是第一条
      expect(useApp.getState().inspectingId).toBe("id-0");
    } finally {
      modal.remove();
    }
  });

  it("模态关掉之后 ↑↓ 恢复工作", async () => {
    render(<ResultsTable />);
    await screen.findAllByRole("button", { name: /展开详情/ });

    const modal = document.createElement("div");
    modal.setAttribute("role", "dialog");
    modal.setAttribute("aria-modal", "true");
    document.body.appendChild(modal);
    modal.remove();

    await act(async () => {
      fireEvent.keyDown(focusResults(), { key: "ArrowDown" });
    });

    expect(useApp.getState().inspectingId).toBe("id-0");
  });
});
