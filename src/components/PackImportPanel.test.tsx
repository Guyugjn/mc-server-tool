import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { PackImportPanel } from "./PackImportPanel";
import { useApp } from "../store/app";
import { idleTask } from "../lib/types";
import type { ClientInstance, PackImportResult } from "../lib/types";
import { TaskBar } from "./ui";
import { t } from "../i18n";
import { open } from "@tauri-apps/plugin-dialog";

vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn().mockResolvedValue(null) }));
vi.mock("../lib/bridge", async (original) => ({ ...(await original<typeof import("../lib/bridge")>()), IN_TAURI: true }));
const 导入 = vi.fn(async () => {});
const 停止 = vi.fn(async () => {});
const 载入 = vi.fn(async () => {});
const 打开 = vi.fn(async () => true);
const 已导入: PackImportResult = { run_id: 1, workspace: "D:/隔离", instance_root: "D:/隔离/实例", format: "mrpack", name: "中文包",
  game_version: "1.20.1", loader: "fabric", loader_version: "0.16.0", files: 2, reused: 1, warnings: ["部分客户端文件未导入"] };

beforeEach(() => {
  vi.clearAllMocks();
  vi.mocked(open).mockResolvedValue(null);
  useApp.setState({ importBusy: false, importTask: idleTask(), importResult: null, importError: null, importArchivePath: null,
    clientInstance: null, importInstance: { status: "idle" }, importCancelError: null, retryImportedInstance: 载入,
    importPack: 导入, cancelPackImport: 停止, openPathSafe: 打开, scanning: false, building: false });
});
afterEach(cleanup);

describe("整合包导入面板", () => {
  it("选择中文真路径调用全局导入而不读取包", async () => {
    vi.mocked(open).mockResolvedValue("D:/整合包/中文包.mrpack");
    render(<PackImportPanel />);
    fireEvent.click(screen.getByRole("button", { name: t("packImport.choose") }));
    await waitFor(() => expect(导入).toHaveBeenCalledWith("D:/整合包/中文包.mrpack"));
    expect(open).toHaveBeenCalledWith(expect.objectContaining({ filters: [{ name: t("packImport.filter"), extensions: ["zip", "mrpack"] }] }));
  });
  it("选择框返回前新任务开始，不再导入", async () => {
    let 返回!: (path: string) => void;
    vi.mocked(open).mockImplementationOnce(() => new Promise((resolve) => { 返回 = resolve; }));
    render(<PackImportPanel />);
    fireEvent.click(screen.getByRole("button", { name: t("packImport.choose") }));
    await act(async () => { useApp.setState({ scanning: true }); 返回("D:/迟到.zip"); });
    expect(导入).not.toHaveBeenCalled();
  });
  it("卸载后选择框迟到不会发起导入", async () => {
    let 返回!: (path: string) => void;
    vi.mocked(open).mockImplementationOnce(() => new Promise((resolve) => { 返回 = resolve; }));
    const view = render(<PackImportPanel />);
    fireEvent.click(screen.getByRole("button", { name: t("packImport.choose") }));
    view.unmount();
    await act(async () => { 返回("D:/迟到.zip"); });
    expect(导入).not.toHaveBeenCalled();
  });
  it.each(["扫描", "构建", "导入"]) ("%s中选择入口锁定", (任务) => {
    useApp.setState({ scanning: 任务 === "扫描", building: 任务 === "构建", importBusy: 任务 === "导入" });
    render(<PackImportPanel />);
    expect((screen.getByRole("button", { name: t("packImport.choose") }) as HTMLButtonElement).disabled).toBe(true);
  });
  it("失败显示已完成复用数与工作区，可重试同一源文件", async () => {
    useApp.setState({ importArchivePath: "D:/包.zip", importError: { message: "下载失败", retryable: true, cancelled: false, workspace: "D:/隔离工作区", completed: 3, total: 5, reused: 2 } });
    render(<PackImportPanel />);
    expect(screen.getByText("下载失败")).toBeTruthy();
    expect(screen.getByText(t("packImport.counts", { completed: 3, total: 5, reused: 2 }))).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: t("packImport.retry") }));
    await waitFor(() => expect(导入).toHaveBeenCalledWith("D:/包.zip"));
    fireEvent.click(screen.getByRole("button", { name: t("packImport.openWorkspace") }));
    expect(打开).toHaveBeenCalledWith("D:/隔离工作区");
  });
  it("不能重试的清单只提供重新选包入口", async () => {
    useApp.setState({ importArchivePath: "D:/包.zip", importError: { message: "请选择另一份有效的整合包。", retryable: false, cancelled: false, workspace: null, completed: 0, total: 0, reused: 0 } });
    vi.mocked(open).mockResolvedValue("D:/新包.zip");
    render(<PackImportPanel />);
    expect(screen.queryByRole("button", { name: t("packImport.retry") })).toBeNull();
    expect(screen.getByText("请选择另一份有效的整合包。")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: t("packImport.choose") }));
    await waitFor(() => expect(导入).toHaveBeenCalledExactlyOnceWith("D:/新包.zip"));
  });
  it("运行状态显示导入进度，停止失败不禁用按钮", async () => {
    useApp.setState({ importBusy: true, importCancelError: "停止失败，请重试",
      importTask: { ...idleTask(), status: "running", stage: "下载中", done: 2, total: 4 } });
    render(<PackImportPanel />);
    expect(screen.getByText(t("task.completedCount", { title: t("packImport.title"), done: 2, total: 4 }))).toBeTruthy();
    expect(screen.getByText("下载中")).toBeTruthy();
    expect(screen.queryByText(/正在扫描/)).toBeNull();
    expect(screen.getByRole("alert").textContent).toBe("停止失败，请重试");
    const button = screen.getByRole<HTMLButtonElement>("button", { name: t("classify.stop") });
    expect(button.disabled).toBe(false);
    fireEvent.click(button);
    await waitFor(() => expect(停止).toHaveBeenCalledOnce());
  });
  it("复制任务的共享进度不使用扫描文案", () => {
    render(<TaskBar title={t("packImport.title")} task={{ ...idleTask(), status: "running", done: 0, total: 4 }} />);
    expect(screen.getByText(t("task.completedCount", { title: t("packImport.title"), done: 0, total: 4 }))).toBeTruthy();
    expect(screen.queryByText(/正在扫描/)).toBeNull();
  });
  it("已停止状态不伪报成功且保留重试入口", () => {
    useApp.setState({ importArchivePath: "D:/包.zip", importTask: { ...idleTask(), status: "cancelled" }, importError: { message: "停止后保留已校验文件", retryable: true, cancelled: true, workspace: "D:/隔离", completed: 1, total: 4, reused: 0 } });
    render(<PackImportPanel />);
    expect(screen.getByText(t("packImport.cancelled"))).toBeTruthy();
    expect(screen.queryByText(t("packImport.success"))).toBeNull();
    expect(screen.getByRole("button", { name: t("packImport.retry") })).toBeTruthy();
  });
  it("文件成功与实例载入分开展示，只有选中已载入实例才提示继续分类", async () => {
    useApp.setState({ importBusy: true, importTask: { ...idleTask(), status: "success" }, importResult: 已导入,
      importInstance: { status: "loading" } });
    const first = render(<PackImportPanel />);
    expect(screen.getByText(t("packImport.loadingInstance"))).toBeTruthy();
    expect(screen.queryByText(t("packImport.next"))).toBeNull();
    expect(screen.queryByRole("button", { name: t("classify.stop") })).toBeNull();
    await act(async () => { useApp.setState({ importBusy: false, importInstance: { status: "failed", error: "没找到实例" } }); });
    expect(screen.getByText(t("packImport.loadFailed"))).toBeTruthy();
    expect(screen.getByText("没找到实例")).toBeTruthy();
    expect(screen.queryByText(t("packImport.failed"))).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: t("packImport.retryLoad") }));
    await waitFor(() => expect(载入).toHaveBeenCalledOnce());
    expect(导入).not.toHaveBeenCalled();

    first.unmount();
    const root = "D:\\隔离\\实例";
    useApp.setState({ clientInstance: { root } as ClientInstance, importInstance: { status: "loaded", root } });
    render(<PackImportPanel />);
    expect(screen.getByText(t("packImport.next"))).toBeTruthy();
    expect(screen.getByText("部分客户端文件未导入")).toBeTruthy();
    await act(async () => { useApp.setState({ clientInstance: { root: "D:/另一实例" } as ClientInstance }); });
    expect(screen.queryByText(t("packImport.next"))).toBeNull();
    expect(screen.getByText(t("packImport.loadInactive"))).toBeTruthy();
  });
});
