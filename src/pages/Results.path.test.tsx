import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { open } from "@tauri-apps/plugin-dialog";
import { checkPath, wasPathWarningAccepted } from "../lib/path-check";
import * as api from "../lib/bridge";
import { useApp } from "../store/app";
import { Results } from "./Results";
import { t } from "../i18n";

vi.mock("../components/ResultsTable", () => ({ ResultsTable: () => null, DetailPanel: () => null }));
vi.mock("../lib/path-check", () => ({ checkPath: vi.fn(), invalidatePathCheck: vi.fn(), wasPathWarningAccepted: vi.fn() }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));
vi.mock("../lib/bridge", async (original) => ({ ...(await original<typeof import("../lib/bridge")>()), IN_TAURI: true, exportReport: vi.fn() }));

beforeEach(() => {
  vi.clearAllMocks();
  const profile = { id: "模组", readable: true, verdict: { requirement: "both-sides", dissenting: [] } };
  const result = { run_id: 1, directory: "D:/实例/mods", cancelled: false, profiles: [profile], summary: { total: 1, both_sides: 1, display_only: 0, unresolved: 0, contested: 0, damaged: 0, elapsed_ms: 1 } };
  useApp.setState({ result: result as never, live: [profile] as never, scanning: false, restored: false, config: { output: { write_csv: true, write_json: false, write_summary: false, write_html: false, write_markdown: false } } as never, patchConfig: vi.fn() as never });
  vi.mocked(open).mockResolvedValue("D:/报告");
  vi.mocked(checkPath).mockResolvedValue(false);
  vi.mocked(wasPathWarningAccepted).mockReturnValue(false);
  useApp.setState({ probeClient: vi.fn(async () => {}), setModule: vi.fn() });
});
afterEach(cleanup);

it("从更多操作打开导出时先读标题，关闭后回到原入口", () => {
  render(<Results classification />);
  fireEvent.click(screen.getByText(t("results.moreActions")));
  const 入口 = screen.getByRole("button", { name: t("results.export") });
  fireEvent.click(入口);
  expect(document.activeElement).toBe(screen.getByRole("heading", { name: t("results.exportTitle") }));
  fireEvent.keyDown(document, { key: "Escape" });
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(document.activeElement).toBe(入口);
});

it("更多操作不遮挡后续点击，按在列表内不会误收起", () => {
  render(<Results classification />);
  const 触发器 = screen.getByText(t("results.moreActions"));
  const 列表 = 触发器.closest("details")!;
  fireEvent.click(触发器);
  fireEvent.pointerDown(screen.getByRole("button", { name: t("results.export") }));
  expect(列表.open).toBe(true);
  fireEvent.pointerDown(document.body);
  expect(列表.open).toBe(false);
});

it("设置尚不可读时，导出按钮明确说明不可用", () => {
  useApp.setState({ config: null });
  render(<Results />);
  const 导出 = screen.getByRole<HTMLButtonElement>("button", { name: t("results.export") });
  expect(导出.disabled).toBe(true);
  expect(导出.title).toBe(t("results.exportConfigUnavailable"));
});

it("不选格式时禁用导出，不打开目录选择器", () => {
  useApp.setState({ config: { output: { write_csv: false, write_json: false, write_summary: false, write_html: false, write_markdown: false } } as never });
  render(<Results />);
  fireEvent.click(screen.getAllByRole("button", { name: t("results.export") })[0]!);
  const button = within(screen.getByRole("dialog")).getByRole("button", { name: t("results.exportNow") }) as HTMLButtonElement;
  expect(button.disabled).toBe(true);
  fireEvent.click(button);
  expect(open).not.toHaveBeenCalled();
});

it("导出失败时显示持久错误并恢复导出按钮", async () => {
  vi.mocked(api.exportReport).mockRejectedValueOnce(new Error("输出目录不可写"));
  render(<Results />);
  fireEvent.click(screen.getAllByRole("button", { name: t("results.export") })[0]!);
  await act(async () => { fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: t("results.exportNow") })); });
  expect(screen.getByText("输出目录不可写")).toBeTruthy();
  expect((within(screen.getByRole("dialog")).getByRole("button", { name: t("results.exportNow") }) as HTMLButtonElement).disabled).toBe(false);
});

it("正在导出时防止重复提交，结束后可再次导出", async () => {
  let resolve!: (value: api.ExportResult) => void;
  vi.mocked(api.exportReport).mockReturnValueOnce(new Promise((done) => { resolve = done; }));
  render(<Results />);
  fireEvent.click(screen.getByRole("button", { name: t("results.export") }));
  const button = within(screen.getByRole("dialog")).getByRole<HTMLButtonElement>("button", { name: t("results.exportNow") });
  fireEvent.click(button);
  fireEvent.click(button);
  expect(api.exportReport).toHaveBeenCalledTimes(1);
  expect(button.disabled).toBe(true);
  await act(async () => { resolve({ directory: null, files: [], failures: [] }); });
  expect(screen.queryByRole("dialog")).toBeNull();
});

it("新一轮扫描中禁用复制摘要，避免复制上一轮结果", () => {
  useApp.setState({ scanning: true });
  render(<Results />);
  expect((screen.getByRole("button", { name: /复制摘要/ }) as HTMLButtonElement).disabled).toBe(true);
});

it("分类结果页不再嵌入日志，表格独占结果工作区", () => {
  const { container } = render(<Results />);
  expect(container.querySelector("details.results-log-disclosure")).toBeNull();
  expect(screen.queryByText(t("log.title"))).toBeNull();
  expect(container.querySelector(".results-workspace .results-table-shell")).toBeTruthy();
});

it("同批次改判不清导出草稿，新扫描批次会清草稿且不替换工作区根", () => {
  const { container } = render(<Results />);
  const root = container.querySelector(".results-workspace");
  fireEvent.click(screen.getByRole("button", { name: t("results.export") }));
  fireEvent.click(screen.getByRole("checkbox", { name: "JSON" }));
  act(() => useApp.setState({ result: { ...useApp.getState().result!, profiles: [...useApp.getState().result!.profiles] } }));
  expect(screen.getByRole("checkbox", { name: "JSON" }).getAttribute("aria-checked")).toBe("true");
  act(() => useApp.setState({ scanning: true, result: null, live: [] }));
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(container.querySelector(".results-workspace")).toBe(root);
});

it("新结果批次清除旧导出成功反馈", async () => {
  vi.mocked(checkPath).mockResolvedValue(true);
  vi.mocked(api.exportReport).mockResolvedValueOnce({ directory: "D:/报告", files: ["D:/报告/旧批次.csv"], failures: [] });
  render(<Results />);
  fireEvent.click(screen.getByRole("button", { name: t("results.export") }));
  await act(async () => { fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: t("results.exportNow") })); });
  expect(screen.getByText(t("results.exported", { count: 1 }))).toBeTruthy();
  act(() => useApp.setState({ result: { ...useApp.getState().result!, run_id: 2 } }));
  expect(screen.queryByText(t("results.exported", { count: 1 }))).toBeNull();
});

it("重扫后迟到的旧导出响应不回填完成反馈", async () => {
  vi.mocked(checkPath).mockResolvedValue(true);
  let finish!: (batch: api.ExportResult) => void;
  vi.mocked(api.exportReport).mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
  render(<Results />);
  fireEvent.click(screen.getByRole("button", { name: t("results.export") }));
  await act(async () => { fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: t("results.exportNow") })); });
  await waitFor(() => expect(finish).toBeDefined());
  act(() => useApp.setState({ scanning: true, result: null, live: [] }));
  await act(async () => { finish({ directory: "D:/报告", files: ["D:/报告/旧批次.csv"], failures: [] }); });
  expect(screen.queryByText(t("results.exported", { count: 1 }))).toBeNull();
  expect(screen.queryByRole("dialog")).toBeNull();
});

it("旧代导出的finally不能解锁新代正在执行的导出", async () => {
  vi.mocked(checkPath).mockResolvedValue(true);
  let finishOld!: (batch: api.ExportResult) => void;
  let finishNew!: (batch: api.ExportResult) => void;
  vi.mocked(api.exportReport)
    .mockImplementationOnce(() => new Promise((resolve) => { finishOld = resolve; }))
    .mockImplementationOnce(() => new Promise((resolve) => { finishNew = resolve; }));
  render(<Results />);
  fireEvent.click(screen.getByRole("button", { name: t("results.export") }));
  await act(async () => { fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: t("results.exportNow") })); });
  await waitFor(() => expect(finishOld).toBeDefined());
  act(() => useApp.setState({ result: { ...useApp.getState().result!, run_id: 2 } }));
  fireEvent.click(screen.getByRole("button", { name: t("results.export") }));
  await act(async () => { fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: t("results.exportNow") })); });
  await waitFor(() => expect(finishNew).toBeDefined());
  const submit = within(screen.getByRole("dialog")).getByRole("button", { name: t("results.exportNow") }) as HTMLButtonElement;
  expect(submit.disabled).toBe(true);
  await act(async () => { finishOld({ directory: "D:/报告", files: ["D:/报告/旧批次.csv"], failures: [] }); });
  expect(submit.disabled).toBe(true);
  expect(screen.queryByText(t("results.exported", { count: 1 }))).toBeNull();
  await act(async () => { finishNew({ directory: "D:/报告", files: ["D:/报告/新批次.csv"], failures: [] }); });
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(screen.getByText(t("results.exported", { count: 1 }))).toBeTruthy();
});

it("默认使用分享版，显式选诊断后才提交诊断模式", async () => {
  vi.mocked(checkPath).mockResolvedValue(true);
  vi.mocked(api.exportReport).mockResolvedValue({ directory: "D:/报告", files: ["D:/报告/批次/报告.csv"], failures: [] });
  render(<Results />);
  const exportButton = screen.getByRole("button", { name: t("results.export") });
  fireEvent.click(exportButton);
  await act(async () => { fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: t("results.exportNow") })); });
  expect(api.exportReport).toHaveBeenLastCalledWith(expect.objectContaining({ mode: "share" }));
  fireEvent.click(exportButton);
  fireEvent.click(screen.getByRole("checkbox", { name: t("results.exportDiagnostic") }));
  await act(async () => { fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: t("results.exportNow") })); });
  expect(api.exportReport).toHaveBeenLastCalledWith(expect.objectContaining({ mode: "diagnostic" }));
  fireEvent.click(exportButton);
  expect(screen.getByRole("checkbox", { name: t("results.exportDiagnostic") }).getAttribute("aria-checked")).toBe("false");
});

it("写入开始后不能关闭对话框而丢失部分结果", async () => {
  vi.mocked(checkPath).mockResolvedValue(true);
  let finish!: (batch: api.ExportResult) => void;
  vi.mocked(api.exportReport).mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
  render(<Results />);
  fireEvent.click(screen.getByRole("button", { name: t("results.export") }));
  await act(async () => { fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: t("results.exportNow") })); });
  const cancel = screen.getByRole("button", { name: t("common.cancel") }) as HTMLButtonElement;
  expect(cancel.disabled).toBe(true);
  fireEvent.keyDown(document, { key: "Escape" });
  expect(screen.getByRole("dialog")).toBeTruthy();
  await act(async () => { finish({ directory: null, files: [], failures: [{ format: "csv", reason: "写入未完成" }] }); });
  expect(screen.getByRole("alert").textContent).toContain("写入未完成");
  expect(screen.queryByRole("dialog")).toBeNull();
});

it("部分完成显示实际文件和失败格式，且不弹成功通知", async () => {
  vi.mocked(checkPath).mockResolvedValue(true);
  const notify = { success: vi.fn(), warning: vi.fn(), error: vi.fn() };
  useApp.setState({ notify: notify as never });
  vi.mocked(api.exportReport).mockResolvedValueOnce({ directory: "D:/报告", files: ["D:/报告/批次/报告.csv"], failures: [{ format: "json", reason: "无法写入" }] });
  render(<Results />);
  fireEvent.click(screen.getByRole("button", { name: t("results.export") }));
  await act(async () => { fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: t("results.exportNow") })); });
  expect(screen.getByRole("alert").textContent).toContain("JSON");
  expect(screen.getByRole("alert").textContent).toContain("无法写入");
  expect(screen.getByText("D:/报告/批次/报告.csv")).toBeTruthy();
  expect(notify.warning).toHaveBeenCalled();
  expect(notify.success).not.toHaveBeenCalled();
});

it("报告直接导出，不提交目标目录并能打开后端回执目录", async () => {
  const directory = "D:/便携/data/输出/分类报告/本批";
  const openPathSafe = vi.fn(async () => true);
  useApp.setState({ openPathSafe });
  vi.mocked(api.exportReport).mockResolvedValueOnce({ directory, files: [`${directory}/报告.csv`], failures: [] });
  render(<Results />);
  fireEvent.click(screen.getByRole("button", { name: t("results.export") }));
  await act(async () => { fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: t("results.exportNow") })); });
  expect(open).not.toHaveBeenCalled();
  expect(checkPath).not.toHaveBeenCalled();
  expect(vi.mocked(api.exportReport).mock.calls[0]![0]).not.toHaveProperty("directory");
  fireEvent.click(screen.getByRole("button", { name: t("export.openFolder") }));
  expect(openPathSafe).toHaveBeenCalledExactlyOnceWith(directory);
});

it.each([false, true])("客户端目录通过检查时仅按确认状态传参 %s", async (warningAccepted) => {
  vi.mocked(checkPath).mockResolvedValue(true);
  vi.mocked(wasPathWarningAccepted).mockReturnValue(warningAccepted);
  render(<Results />);
  await act(async () => { fireEvent.click(screen.getAllByRole("button", { name: "生成服务端" })[0]!); });
  expect(checkPath).toHaveBeenCalledWith("D:/实例", "client", { scope: "results-client" });
  expect(useApp.getState().probeClient).toHaveBeenCalledWith("D:/实例", warningAccepted);
  expect(useApp.getState().setModule).toHaveBeenCalledWith("build");
});

it("拒绝客户端路径时不跳转也不探测", async () => {
  render(<Results />);
  await act(async () => { fireEvent.click(screen.getAllByRole("button", { name: "生成服务端" })[0]!); });
  expect(useApp.getState().probeClient).not.toHaveBeenCalled();
  expect(useApp.getState().setModule).not.toHaveBeenCalled();
});

it("客户端检查期间扫描结果发生变化时不应用旧结果", async () => {
  let resolve!: (value: boolean) => void;
  vi.mocked(checkPath).mockReturnValue(new Promise((done) => { resolve = done; }));
  render(<Results />);
  fireEvent.click(screen.getAllByRole("button", { name: "生成服务端" })[0]!);
  act(() => { useApp.setState({ result: { ...useApp.getState().result!, directory: "D:/新实例/mods" } }); });
  await act(async () => { resolve(true); });
  expect(useApp.getState().probeClient).not.toHaveBeenCalled();
  expect(useApp.getState().setModule).not.toHaveBeenCalled();
});
