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

import { describe, expect, it, beforeEach, afterEach } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { ResultsTable } from "./ResultsTable";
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
    const search = screen.getByPlaceholderText(/搜索/);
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
    expect(screen.getByPlaceholderText(/搜索/)).toBe(search);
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
    fireEvent.keyDown(document, { key: "ArrowDown" });
    expect(useApp.getState().inspectingId).toBe("id-0");
    fireEvent.keyDown(document, { key: "ArrowDown" });
    expect(useApp.getState().inspectingId).toBe("id-1");
  });

  it("隐藏宿主内的详情不阻断活动结果表快捷键", () => {
    render(<><div hidden><div role="dialog" aria-modal="true" /></div><ResultsTable /></>);
    fireEvent.keyDown(document, { key: "ArrowDown" });
    expect(useApp.getState().inspectingId).toBe("id-0");
  });

  it("路径确认 alertdialog 打开时不拦截 Ctrl+F 与方向键", () => {
    render(<><ResultsTable /><div role="alertdialog" aria-modal="true"><input aria-label="确认路径" /></div></>);
    const input = screen.getByRole("textbox", { name: "确认路径" });
    input.focus();
    fireEvent.keyDown(input, { key: "f", ctrlKey: true });
    fireEvent.keyDown(document, { key: "ArrowDown" });
    expect(document.activeElement).toBe(input);
    expect(useApp.getState().inspectingId).toBeNull();
  });

  it("Ctrl+F 把焦点送进搜索框", async () => {
    render(<ResultsTable />);
    await screen.findAllByRole("button", { name: /展开详情/ });

    const input = screen.getByPlaceholderText(/搜索/) as HTMLInputElement;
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
    await screen.findByText("模组120");
    expect(container.querySelectorAll("tbody tr.anim-row")).toHaveLength(0);
  }, 30000);

  it("↓ 从无选中开始，选中第一条", async () => {
    render(<ResultsTable />);
    await screen.findAllByRole("button", { name: /展开详情/ });

    expect(useApp.getState().inspectingId).toBeNull();

    await act(async () => {
      fireEvent.keyDown(document, { key: "ArrowDown" });
    });

    expect(useApp.getState().inspectingId).toBe("id-0");
  });

  it("连续 ↓ 逐条下移，↑ 回退", async () => {
    render(<ResultsTable />);
    await screen.findAllByRole("button", { name: /展开详情/ });

    await act(async () => {
      fireEvent.keyDown(document, { key: "ArrowDown" });
      fireEvent.keyDown(document, { key: "ArrowDown" });
    });
    expect(useApp.getState().inspectingId).toBe("id-1");

    await act(async () => {
      fireEvent.keyDown(document, { key: "ArrowUp" });
    });
    expect(useApp.getState().inspectingId).toBe("id-0");
  });

  it("End 跳最后一条，Home 跳第一条", async () => {
    render(<ResultsTable />);
    await screen.findAllByRole("button", { name: /展开详情/ });

    await act(async () => {
      fireEvent.keyDown(document, { key: "End" });
    });
    expect(useApp.getState().inspectingId).toBe("id-4");

    await act(async () => {
      fireEvent.keyDown(document, { key: "Home" });
    });
    expect(useApp.getState().inspectingId).toBe("id-0");
  });

  it("↓ 到末尾不会越界", async () => {
    render(<ResultsTable />);
    await screen.findAllByRole("button", { name: /展开详情/ });

    await act(async () => {
      for (let i = 0; i < 20; i++) fireEvent.keyDown(document, { key: "ArrowDown" });
    });

    // 5 条数据，最多停在第 5 条
    expect(useApp.getState().inspectingId).toBe("id-4");
  });

  it("焦点在搜索框里时 ↑↓ 不抢（文本编辑语义优先）", async () => {
    render(<ResultsTable />);
    await screen.findAllByRole("button", { name: /展开详情/ });

    const input = screen.getByPlaceholderText(/搜索/) as HTMLInputElement;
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
      fireEvent.keyDown(document, { key: "ArrowDown" });
    });
    expect(useApp.getState().inspectingId).toBe("id-0");

    // 造一个模态：与 DetailPanel 声明的属性一致
    const modal = document.createElement("div");
    modal.setAttribute("role", "dialog");
    modal.setAttribute("aria-modal", "true");
    document.body.appendChild(modal);

    try {
      await act(async () => {
        fireEvent.keyDown(document, { key: "ArrowDown" });
        fireEvent.keyDown(document, { key: "ArrowUp" });
        fireEvent.keyDown(document, { key: "End" });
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
      fireEvent.keyDown(document, { key: "ArrowDown" });
    });

    expect(useApp.getState().inspectingId).toBe("id-0");
  });
});
