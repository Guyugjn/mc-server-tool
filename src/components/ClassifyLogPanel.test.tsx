import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useApp } from "../store/app";
import { ClassifyLogPanel } from "./ClassifyLogPanel";
import type { ClassifyLogEntry } from "../lib/bridge";

vi.mock("../lib/bridge", () => ({
  IN_TAURI: true,
  formatUserError: String,
  exportClassifyLog: vi.fn(),
}));

vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));

const entry = (
  seq: number,
  level: ClassifyLogEntry["level"],
  message: string,
  extra: Partial<ClassifyLogEntry> = {},
): ClassifyLogEntry => ({
  seq,
  elapsed_ms: seq * 100,
  level,
  category: "query",
  mod_id: "",
  file_name: "",
  source: "",
  message,
  ...extra,
});

beforeEach(() => {
  useApp.setState({
    classifyLog: [],
    classifyLogDropped: 0,
    classifyLogDroppedAtLeast: false,
    exportClassifyLog: vi.fn() as never,
    notify: { success: vi.fn(), error: vi.fn() } as never,
  });
});
afterEach(cleanup);

describe("分类日志面板", () => {
  it("没有日志时给出可操作的空状态", () => {
    render(<ClassifyLogPanel />);
    expect(screen.getByText(/还没有日志/)).toBeTruthy();
  });

  it("默认只看问题，切到全部才显示信息级", () => {
    useApp.setState({
      classifyLog: [
        entry(0, "info", "读取到描述符 fabric.mod.json"),
        entry(1, "warn", "试过「星光」，搜索没有命中"),
      ],
    });
    render(<ClassifyLogPanel />);

    // 默认过滤掉 info
    expect(screen.queryByText(/读取到描述符/)).toBeNull();
    expect(screen.getByText(/搜索没有命中/)).toBeTruthy();

    fireEvent.click(screen.getByText(/全部/));
    expect(screen.getByText(/读取到描述符/)).toBeTruthy();
  });

  it("按模组名筛选，且同时匹配文件名与正文", () => {
    useApp.setState({
      classifyLog: [
        entry(0, "warn", "没有命中", { mod_id: "jei", file_name: "jei-1.20.jar" }),
        entry(1, "warn", "没有命中", { mod_id: "sodium", file_name: "sodium.jar" }),
      ],
    });
    render(<ClassifyLogPanel />);

    const box = screen.getByLabelText("按模组名或内容搜索");
    fireEvent.change(box, { target: { value: "jei" } });
    expect(screen.getByText(/jei/)).toBeTruthy();
    expect(screen.queryByText(/sodium/)).toBeNull();
  });

  it("超长列表只渲染最近若干条并如实提示", () => {
    const many = Array.from({ length: 620 }, (_, i) =>
      entry(i, "warn", `第 ${i} 条`),
    );
    useApp.setState({ classifyLog: many });
    render(<ClassifyLogPanel />);

    expect(screen.getByText(/仅检索最近 500 条/)).toBeTruthy();
    // 最新的一条在，最早的被截断
    expect(screen.getByText(/第 619 条/)).toBeTruthy();
    expect(screen.queryByText(/第 0 条/)).toBeNull();
  });

  it("PRF-B5118：先截最近500条再筛选，旧问题不混入窗口", () => {
    useApp.setState({ classifyLog: [entry(0, "warn", "窗口外警告"), ...Array.from({ length: 500 }, (_, i) => entry(i + 1, "info", `正常${i}`))] });
    render(<ClassifyLogPanel />);
    expect(screen.queryByText("窗口外警告")).toBeNull();
    expect(screen.getByText(/仅检索最近 500 条/)).toBeTruthy();
    fireEvent.change(screen.getByLabelText("按模组名或内容搜索"), { target: { value: "窗口外" } });
    expect(screen.queryByText("窗口外警告")).toBeNull();
    expect(screen.getByText(/仅检索最近 500 条/)).toBeTruthy();
  });

  it("PRF-B5118：搜索只访问尾部窗口，不读取窗口外消息", () => {
    const old = entry(0, "warn", "旧消息");
    Object.defineProperty(old, "message", { get: () => { throw new Error("不应检索窗口外消息"); } });
    useApp.setState({ classifyLog: [old, ...Array.from({ length: 500 }, (_, i) => entry(i + 1, "warn", `最新${i}`))] });
    render(<ClassifyLogPanel />);
    fireEvent.change(screen.getByLabelText("按模组名或内容搜索"), { target: { value: "最新499" } });
    expect(screen.getByText("最新499")).toBeTruthy();
  });

  it("兼容真实旧IPC省略空主体字段的scan日志，搜索不崩溃", () => {
    const payload = { seq: 0, elapsed_ms: 0, level: "warn", category: "scan", message: "开始扫描" } as ClassifyLogEntry;
    useApp.setState({ classifyLog: [payload] });
    render(<ClassifyLogPanel />);
    fireEvent.change(screen.getByLabelText("按模组名或内容搜索"), { target: { value: "扫描" } });
    expect(screen.getByText("开始扫描")).toBeTruthy();
  });

  it("计数预算耗尽时明确显示至少数量与正在校准", () => {
    useApp.setState({ classifyLogDropped: 7, classifyLogDroppedAtLeast: true });
    render(<ClassifyLogPanel />);
    expect(screen.getByText(/至少 7 条.*校准/)).toBeTruthy();
  });

  it("丢弃过旧日志时如实告知，不假装日志完整", () => {
    useApp.setState({
      classifyLog: [entry(0, "warn", "x")],
      classifyLogDropped: 12,
    });
    render(<ClassifyLogPanel />);
    expect(screen.getByText(/更早的 12 条/)).toBeTruthy();
  });
});
