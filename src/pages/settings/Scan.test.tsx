import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { ScanSettings } from "./Scan";
import { useApp } from "../../store/app";
import * as api from "../../lib/bridge";
import { idleTask, type Config } from "../../lib/types";

vi.mock("../../lib/bridge", async (original) => ({
  ...(await original<typeof import("../../lib/bridge")>()),
  IN_TAURI: true,
  cacheInfo: vi.fn(), clientListStatus: vi.fn(), setCacheTtl: vi.fn(), clearQueryCache: vi.fn(),
}));

const originalActions = { patchConfig: useApp.getState().patchConfig, notify: useApp.getState().notify };
const config = (seconds: number): Config => ({
  scan: { retries: 2 }, cache_ttl_secs: seconds,
  recheck: { enabled: true, extra_sources: [] },
  ui: { allow_drag_drop: true }, client_list: { enabled: true },
} as unknown as Config);

beforeEach(() => {
  vi.clearAllMocks();
  vi.stubGlobal("ResizeObserver", class { observe() {} unobserve() {} disconnect() {} });
  vi.mocked(api.cacheInfo).mockResolvedValue({ dir: "D:/缓存", entries: 0, bytes: 0, ttl_secs: 259200 });
  vi.mocked(api.clientListStatus).mockResolvedValue({ active: 3, excepted: 0 } as never);
  vi.mocked(api.setCacheTtl).mockImplementation(async (days) => days * 86400);
  vi.mocked(api.clearQueryCache).mockResolvedValue({ memory_entries: 2, disk_files: 3, disk_bytes: 1024 });
  useApp.setState({ config: config(3 * 86400), scanTask: idleTask(), patchConfig: vi.fn(async (update) => {
    const next = structuredClone(useApp.getState().config!);
    update(next);
    useApp.setState({ config: next });
  }), notify: { success: vi.fn(), warning: vi.fn(), error: vi.fn() } });
});
afterEach(() => { cleanup(); vi.unstubAllGlobals(); useApp.setState(originalActions); });

describe("COR-BD03F：缓存时长精确显示", () => {
  it("默认三天准确选中，不因渲染改写配置，保留7/30/90天选项", async () => {
    await act(async () => { render(<ScanSettings />); });
    expect(screen.getByRole("button", { name: "3 天" }).getAttribute("aria-pressed")).toBe("true");
    for (const days of [7, 30, 90]) expect(screen.getByRole("button", { name: `${days} 天` }).getAttribute("aria-pressed")).toBe("false");
    expect(api.setCacheTtl).not.toHaveBeenCalled();
    expect(useApp.getState().patchConfig).not.toHaveBeenCalled();
  });

  it("非预设秒数精确显示为自定义，不能误选相邻档位或无意写回", async () => {
    useApp.setState({ config: config(3 * 86400 + 1) });
    await act(async () => { render(<ScanSettings />); });
    const custom = screen.getByRole("button", { name: "自定义（259201 秒）" });
    expect(custom.getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByRole("button", { name: "3 天" }).getAttribute("aria-pressed")).toBe("false");
    fireEvent.click(custom);
    expect(api.setCacheTtl).not.toHaveBeenCalled();
    expect(useApp.getState().config?.cache_ttl_secs).toBe(259201);
  });

  it("缓存时长落盘失败不修改当前值或发送成功通知", async () => {
    vi.mocked(api.setCacheTtl).mockRejectedValueOnce(new Error("缓存配置保存失败"));
    await act(async () => { render(<ScanSettings />); });
    fireEvent.click(screen.getByRole("button", { name: "7 天" }));
    await waitFor(() => expect(useApp.getState().notify.error).toHaveBeenCalled());
    expect(useApp.getState().config?.cache_ttl_secs).toBe(259200);
    expect(useApp.getState().patchConfig).not.toHaveBeenCalled();
    expect(useApp.getState().notify.success).not.toHaveBeenCalled();
  });

  it("用户主动选择三天才写入，并同步后端返回的真实秒数", async () => {
    useApp.setState({ config: config(30 * 86400) });
    await act(async () => { render(<ScanSettings />); });
    fireEvent.click(screen.getByRole("button", { name: "3 天" }));
    await waitFor(() => expect(api.setCacheTtl).toHaveBeenCalledWith(3));
    await waitFor(() => expect(useApp.getState().config?.cache_ttl_secs).toBe(259200));
  });
});

describe("缓存清理结果", () => {
  it("磁盘为空也允许清理内存缓存，并如实展示结构化统计", async () => {
    await act(async () => { render(<ScanSettings />); });
    const clear = screen.getByRole("button", { name: "清空缓存" });
    expect((clear as HTMLButtonElement).disabled).toBe(false);
    fireEvent.click(clear);
    fireEvent.click(screen.getByRole("button", { name: "确认清空" }));
    await waitFor(() => expect(api.clearQueryCache).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(useApp.getState().notify.success).toHaveBeenCalledWith(expect.stringMatching(/2.*3.*1/)));
    expect(useApp.getState().notify.error).not.toHaveBeenCalled();
  });

  it("清理失败不发成功提示，保留可见错误", async () => {
    vi.mocked(api.clearQueryCache).mockRejectedValueOnce(new Error("磁盘缓存文件删除失败"));
    await act(async () => { render(<ScanSettings />); });
    fireEvent.click(screen.getByRole("button", { name: "清空缓存" }));
    fireEvent.click(screen.getByRole("button", { name: "确认清空" }));
    await waitFor(() => expect(screen.getByText("磁盘缓存文件删除失败")).toBeTruthy());
    expect(useApp.getState().notify.success).not.toHaveBeenCalled();
  });
});
