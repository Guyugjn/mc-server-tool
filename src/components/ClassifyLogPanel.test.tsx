import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Profiler } from "react";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { open } from "@tauri-apps/plugin-dialog";
import { t } from "../i18n";
import { useApp } from "../store/app";
import { ClassifyLogPanel } from "./ClassifyLogPanel";
import { WorkspaceHost } from "./WorkspaceHost";
import { ClassifyLogBuffer } from "../store/classify-log";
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
  run_id: 1,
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
    classifyLogProblems: 0,
    classifyLogDropped: 0,
    classifyLogDroppedAtLeast: false,
    exportClassifyLog: vi.fn(async () => ({ directory: "D:/报告", files: ["D:/报告/分类日志.txt"], failures: [] })),
    notify: { success: vi.fn(), warning: vi.fn(), error: vi.fn() } as never,
  });
});
afterEach(cleanup);

describe("分类日志面板", () => {
  it("没有日志时给出可操作的空状态，滚动区始终可由键盘聚焦", () => {
    render(<ClassifyLogPanel />);
    const 滚动区 = screen.getByRole("region", { name: t("log.entries") });
    expect(滚动区.textContent).toContain("还没有日志");
    expect(滚动区.tabIndex).toBe(0);
    expect(screen.queryByRole("button", { name: t("log.focus") })).toBeNull();
  });

  it("专注日志不重挂滚动区或筛选；在列表按 Escape 还原焦点", () => {
    const 日志 = entry(1, "warn", `长路径：D:/模组/${"long-path-".repeat(40)}.jar`);
    useApp.setState({ classifyLog: [日志] });
    render(<ClassifyLogPanel standalone />);
    const 专注按钮 = screen.getByRole("button", { name: t("log.focus"), pressed: false });
    const 搜索框 = screen.getByRole("textbox", { name: t("log.searchPlaceholder") }) as HTMLInputElement;
    const 滚动区 = screen.getByRole("region", { name: t("log.entries") });
    const 日志卡 = 滚动区.closest(".classify-log-card")!;
    expect(专注按钮.getAttribute("aria-controls")).toBe(滚动区.id);
    expect(搜索框.getAttribute("aria-controls")).toBe(滚动区.id);
    expect(日志卡.classList.contains("card-module")).toBe(false);
    const 全部 = screen.getByRole("button", { name: "全部（1）", pressed: true });
    expect(全部.getAttribute("aria-controls")).toBe(滚动区.id);
    expect(全部.getAttribute("data-variant")).toBe("ghost");
    fireEvent.change(搜索框, { target: { value: "长路径" } });
    fireEvent.click(专注按钮);
    expect(专注按钮.getAttribute("aria-pressed")).toBe("true");
    expect(日志卡.getAttribute("data-log-focused")).toBe("true");
    expect(滚动区.textContent).toContain(日志.message);
    滚动区.focus();
    fireEvent.keyDown(滚动区, { key: "Escape" });
    expect(专注按钮.getAttribute("aria-pressed")).toBe("false");
    expect(日志卡.hasAttribute("data-log-focused")).toBe(false);
    expect(document.activeElement).toBe(专注按钮);
    expect(screen.getByRole("region", { name: t("log.entries") })).toBe(滚动区);
    expect(搜索框.value).toBe("长路径");
  });

  it("默认显示全部级别且按序号倒序，新增日志置顶，只看问题可选", () => {
    const start = entry(0, "info", "读取到描述符 fabric.mod.json", { elapsed_ms: 1_000 });
    const miss = entry(1, "warn", "试过「星光」，搜索没有命中", { elapsed_ms: 200 });
    const failure = entry(2, "error", "来源连接失败", { elapsed_ms: 500 });
    useApp.setState({ classifyLog: [start, miss], classifyLogProblems: 1 });
    render(<ClassifyLogPanel />);

    const messages = () => screen.getAllByRole("listitem").map((item) => item.lastElementChild?.textContent);
    expect(screen.getByRole("button", { name: "全部（2）", pressed: true })).toBeTruthy();
    expect(messages()).toEqual([miss.message, start.message]);
    act(() => useApp.setState({ classifyLog: [start, miss, failure], classifyLogProblems: 2 }));
    expect(messages()).toEqual([failure.message, miss.message, start.message]);
    expect(useApp.getState().classifyLog).toEqual([start, miss, failure]);

    fireEvent.click(screen.getByRole("button", { name: "只看问题（2）", pressed: false }));
    expect(messages()).toEqual([failure.message, miss.message]);
    fireEvent.click(screen.getByRole("button", { name: "全部（3）", pressed: false }));
    expect(messages()).toEqual([failure.message, miss.message, start.message]);
  });

  it("500 行窗口增量刷新只读取新增行的展示内容，旧行仍可交互和更新", () => {
    const reads = vi.fn();
    const rows = Array.from({ length: 500 }, (_, seq) => {
      const row = entry(seq, "info", `消息 ${seq}`);
      Object.defineProperty(row, "elapsed_ms", { get: () => { reads(seq); return seq * 100; } });
      return row;
    });
    useApp.setState({ classifyLog: rows });
    render(<ClassifyLogPanel />);
    expect(reads).toHaveBeenCalledTimes(500);
    reads.mockClear();
    const appended = entry(500, "warn", "追加");
    act(() => useApp.setState({ classifyLog: [...rows, appended] }));
    expect(reads).not.toHaveBeenCalled();
    expect(screen.getAllByRole("listitem")).toHaveLength(500);
    expect(screen.getAllByRole("listitem")[0]?.textContent).toContain("追加");
    act(() => useApp.setState({ classifyLog: [...rows.slice(0, 499), entry(499, "error", "补齐后的消息"), appended] }));
    expect(screen.getByText("补齐后的消息")).toBeTruthy();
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
    const rows = screen.getAllByRole("listitem");
    expect(rows).toHaveLength(500);
    expect(rows[0]?.textContent).toContain("第 619 条");
    expect(rows.at(-1)?.textContent).toContain("第 120 条");
    expect(screen.queryByText(/第 119 条/)).toBeNull();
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

  it("完整诊断须选中，仅用于本次导出", async () => {
    useApp.setState({ classifyLog: [entry(0, "warn", "来源名单未匹配")] });
    render(<ClassifyLogPanel />);
    const submit = screen.getByRole("button", { name: t("log.export") });
    const options = screen.getByText(t("log.exportOptions")).closest("details")!;
    expect(options.open).toBe(false);
    await act(async () => { fireEvent.click(submit); });
    expect(useApp.getState().exportClassifyLog).toHaveBeenLastCalledWith("share", 1);
    fireEvent.click(options.querySelector("summary")!);
    expect(options.open).toBe(true);
    const diagnostic = screen.getByRole("checkbox", { name: t("log.exportDiagnostic") });
    fireEvent.click(diagnostic);
    expect(options.querySelector("summary")?.textContent).toBe(t("log.exportDiagnostic"));
    await act(async () => { fireEvent.click(submit); });
    expect(useApp.getState().exportClassifyLog).toHaveBeenLastCalledWith("diagnostic", 1);
    expect(open).not.toHaveBeenCalled();
    expect(diagnostic.getAttribute("aria-checked")).toBe("false");
    fireEvent.keyDown(diagnostic, { key: "Escape" });
    expect(options.open).toBe(false);
    expect(document.activeElement).toBe(options.querySelector("summary"));
  });

  it("部分完成显示已落盘文件和失败原因却不标成功", async () => {
    const exportLog = vi.fn(async () => ({
      directory: "D:/报告",
      files: ["D:/报告/分类日志.txt"],
      failures: [{ format: "jsonl" as const, reason: "写入未完成" }],
    }));
    useApp.setState({ classifyLog: [entry(0, "warn", "等待核对")], exportClassifyLog: exportLog });
    render(<ClassifyLogPanel />);
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: t("log.export") })); });
    expect(screen.getByRole("alert").textContent).toContain("JSONL");
    expect(screen.getByRole("alert").textContent).toContain("写入未完成");
    expect(screen.getByText(/D:\/报告\/分类日志\.txt/)).toBeTruthy();
    expect(useApp.getState().notify.success).not.toHaveBeenCalled();
  });

  it("丢弃过旧日志时如实告知，不假装日志完整", () => {
    useApp.setState({
      classifyLog: [entry(0, "warn", "x")],
      classifyLogDropped: 12,
    });
    render(<ClassifyLogPanel />);
    expect(screen.getByText(/更早的 12 条/)).toBeTruthy();
  });

  it("隐藏后 100 次后台发布不提交面板更新，恢复时保留草稿并读取最新日志与计数", () => {
    const buffer = new ClassifyLogBuffer();
    for (let seq = 0; seq < 15_000; seq += 1) buffer.add(entry(seq, "info", `原始 ${seq}`));
    useApp.setState(buffer.snapshot());
    const 提交 = vi.fn();
    const 视图 = (active: boolean) => <WorkspaceHost active={active}>
      <Profiler id="分类日志" onRender={提交}><ClassifyLogPanel standalone /></Profiler>
    </WorkspaceHost>;
    const { rerender } = render(视图(true));
    const 搜索 = screen.getByRole<HTMLInputElement>("textbox", { name: t("log.searchPlaceholder") });
    const 滚动 = screen.getByRole("region", { name: t("log.entries") });
    fireEvent.change(搜索, { target: { value: "匹配" } });
    fireEvent.click(screen.getByRole("button", { name: t("log.focus") }));
    滚动.scrollTop = 80;
    rerender(视图(false));
    提交.mockClear();
    for (let offset = 1; offset <= 100; offset += 1) {
      act(() => {
        buffer.add(entry(15_000 + offset, offset % 2 ? "info" : "warn", `匹配 ${offset}`));
        useApp.setState(buffer.snapshot());
      });
    }
    expect(提交).not.toHaveBeenCalled();
    act(() => {
      buffer.merge([entry(15_000, "error", "匹配 补齐")], 2);
      useApp.setState(buffer.snapshot());
    });
    expect(提交).not.toHaveBeenCalled();
    rerender(视图(true));
    expect(提交).toHaveBeenCalled();
    expect(screen.getByRole("region", { name: t("log.entries") })).toBe(滚动);
    expect(滚动.scrollTop).toBe(80);
    expect(screen.getByRole("textbox", { name: t("log.searchPlaceholder") })).toBe(搜索);
    expect(搜索.value).toBe("匹配");
    expect(screen.getByRole("button", { name: t("log.focus"), pressed: true })).toBeTruthy();
    expect(screen.getByRole("button", { name: "只看问题（51）" })).toBeTruthy();
    const rows = screen.getAllByRole("listitem");
    expect(rows[0]?.textContent).toContain("匹配 100");
    expect(rows.at(-1)?.textContent).toContain("匹配 补齐");
  });
});
