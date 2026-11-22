import { mockIPC, clearMocks } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ModProfile } from "../lib/types";

vi.hoisted(() => {
  Object.defineProperty(window, "__TAURI_INTERNALS__", { configurable: true, writable: true, value: {} });
});

import { ResultsTable } from "./ResultsTable";
import { useApp } from "../store/app";

const 中文模组: ModProfile = {
  id: "世界",
  file_name: "world-1.0.jar",
  file_path: "D:/合成样本/mods/world-1.0.jar",
  file_size: 1024,
  loader: "fabric",
  metadata_origin: "fabric.mod.json",
  descriptor_read: true,
  warnings: [],
  nested_jars: 0,
  mod_id: "world",
  display_name: "方块 🧱 + #?&filter=9 https://example.invalid/",
  description: "",
  version: "1.0",
  declared_environment: null,
  entrypoints: [],
  dependency_sides: [],
  readable: true,
  read_error: null,
  verdict: { requirement: "unresolved", supporting: [], dissenting: [], inconclusive: [] },
  overridden: false,
};

const 无名模组: ModProfile = {
  ...中文模组,
  id: "回退",
  display_name: " \t",
  file_name: "无显示名.jar",
};

let 调用: Array<[string, unknown]>;

beforeEach(() => {
  调用 = [];
  mockIPC((命令, 参数) => {
    调用.push([命令, 参数]);
    if (命令 !== "copy_to_clipboard" && 命令 !== "open_path") throw new Error(`意料之外的请求：${命令}`);
  });
  useApp.setState({ result: null, live: [中文模组, 无名模组], scanning: false, filter: "all", search: "", inspectingId: null, notices: [] });
});

afterEach(() => {
  cleanup();
  clearMocks();
});

function 行操作(名称: string) {
  const 复制 = screen.getByRole<HTMLButtonElement>("button", { name: `复制模组名：${名称}` });
  const 行 = 复制.closest("tr")!;
  return { 行, 复制, 搜索: within(行).getByRole<HTMLButtonElement>("button", { name: `在 MC 百科搜索：${名称}` }) };
}

describe("结果表行快捷操作", () => {
  it("渲染、筛选、扫描切换与展开不调用系统复制或外链", () => {
    render(<ResultsTable />);
    const { 行 } = 行操作(中文模组.display_name);
    fireEvent.click(within(行).getByRole("button", { name: "展开详情" }));
    expect(useApp.getState().inspectingId).toBe(中文模组.id);
    act(() => useApp.setState({ scanning: true, search: "方块" }));
    expect(行操作(中文模组.display_name).行).toBe(行);
    expect(调用).toEqual([]);
  });

  it("两个原生按钮可获得焦点；仅显式激活才执行各自操作，不选中行", async () => {
    render(<ResultsTable />);
    const { 行, 复制, 搜索 } = 行操作(中文模组.display_name);
    expect(复制.parentElement).toBe(搜索.parentElement);
    expect(within(行).getAllByRole("cell")).toHaveLength(5);

    for (const 按钮 of [复制, 搜索]) {
      expect(按钮).toBeInstanceOf(HTMLButtonElement);
      expect(按钮.type).toBe("button");
      expect(按钮.tabIndex).toBe(0);
      按钮.focus();
      expect(document.activeElement).toBe(按钮);
      expect(按钮.title).toBe(按钮.getAttribute("aria-label"));
    }
    fireEvent.click(复制.parentElement!);
    expect(调用).toEqual([]);
    expect(useApp.getState().inspectingId).toBeNull();

    // jsdom 不合成原生按钮的 Enter/空格点击；从键盘走的原生 click 同样经过本处理器。
    await act(async () => { fireEvent.click(复制, { detail: 0 }); });
    expect(调用).toEqual([["copy_to_clipboard", { text: 中文模组.display_name }]]);
    expect(useApp.getState().notices.at(-1)?.message).toBe("已复制到剪贴板");
    expect(useApp.getState().inspectingId).toBeNull();

    await act(async () => { fireEvent.click(搜索); });
    expect(调用).toEqual([
      ["copy_to_clipboard", { text: 中文模组.display_name }],
      ["open_path", { path: "https://search.mcmod.cn/s?key=%E6%96%B9%E5%9D%97+%F0%9F%A7%B1+%2B+%23%3F%26filter%3D9+https%3A%2F%2Fexample.invalid%2F" }],
    ]);
    expect(useApp.getState().inspectingId).toBeNull();
    expect(within(行).getByRole("button", { name: "展开详情" }).getAttribute("aria-expanded")).toBe("false");
  });

  it("空或全空白显示名按文件名复制并搜索，且不会切换其他已选行", async () => {
    useApp.setState({ inspectingId: 中文模组.id });
    render(<ResultsTable />);
    const { 复制, 搜索 } = 行操作(无名模组.file_name);
    await act(async () => {
      fireEvent.click(复制);
      fireEvent.click(搜索);
    });
    expect(调用).toEqual([
      ["copy_to_clipboard", { text: 无名模组.file_name }],
      ["open_path", { path: "https://search.mcmod.cn/s?key=%E6%97%A0%E6%98%BE%E7%A4%BA%E5%90%8D.jar" }],
    ]);
    expect(useApp.getState().inspectingId).toBe(中文模组.id);
  });

  it("旧扫描结果里的损坏名称改用模组 ID 搜索", async () => {
    useApp.setState({ live: [{ ...中文模组, mod_id: "thefool_biome_improvements", display_name: "???��????" }] });
    render(<ResultsTable />);
    await act(async () => { fireEvent.click(行操作("thefool_biome_improvements").搜索); });
    expect(screen.queryByText("???��????")).toBeNull();
    expect(调用).toEqual([["open_path", { path: "https://search.mcmod.cn/s?key=thefool_biome_improvements" }]]);
  });

  it("系统请求失败给出提示，失败不选中行也不误报复制成功", async () => {
    mockIPC(() => { throw new Error("系统拒绝请求"); });
    render(<ResultsTable />);
    const { 复制, 搜索 } = 行操作(中文模组.display_name);
    fireEvent.click(复制);
    fireEvent.click(搜索);
    await waitFor(() => {
      const 通知 = useApp.getState().notices;
      expect(通知.map(({ level }) => level)).toEqual(["error", "error"]);
      expect(通知.map(({ message }) => message)).toEqual(expect.arrayContaining([
        "复制失败：系统拒绝请求",
        "打开失败：系统拒绝请求",
      ]));
    });
    expect(useApp.getState().inspectingId).toBeNull();
  });
});
