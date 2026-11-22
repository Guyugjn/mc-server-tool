import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { readFileSync } from "node:fs";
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
  vi.mocked(api.clearQueryCache).mockResolvedValue({ memory_entries: 2, disk_files: 3, disk_bytes: 1024, disk_entries: 120 });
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

describe("扫描设置离散选项的可读状态", () => {
  it.each(["fast", "full"] as const)("旧模式 %s 统一显示固定来源顺序且不改写配置", async (scan_mode) => {
    useApp.setState({ config: { ...config(259200), scan_mode } });
    await act(async () => { render(<ScanSettings />); });
    expect(screen.getByRole("heading", { name: "分类查询顺序" })).toBeTruthy();
    expect(screen.getByText("本地 → 麦块 → Modrinth → MC 百科 → CurseForge")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "完整核对" })).toBeNull();
    expect(useApp.getState().patchConfig).not.toHaveBeenCalled();
  });
  it("重试0至5次直接可选，当前次数及推荐保持完整，选中态不只靠颜色", async () => {
    await act(async () => { render(<ScanSettings />); });
    const retries = screen.getByRole("group", { name: "失败重试" });
    const choices = within(retries).getAllByRole("button");
    expect(choices).toHaveLength(6);
    for (const count of [0, 1, 2, 3, 4, 5]) {
      const choice = within(retries).getByRole("button", { name: `${count} 次` });
      expect(choice.getAttribute("aria-pressed")).toBe(String(count === 2));
    }
    const selected = within(retries).getByRole("button", { name: "2 次" });
    expect(within(selected).getByText("已选")).toBeTruthy();
    expect(selected.querySelector("svg")).toBeTruthy();
    const summary = document.querySelector(".scan-retries-summary");
    expect(summary?.textContent).toContain("2 次");
    expect(summary?.textContent).toContain("推荐");
    expect(screen.queryByRole("slider")).toBeNull();
    expect(useApp.getState().patchConfig).not.toHaveBeenCalled();
  });

  it.each([0, 1, 2, 3, 4, 5])("选择%d次只更新原重试配置", async (count) => {
    await act(async () => { render(<ScanSettings />); });
    const retries = screen.getByRole("group", { name: "失败重试" });
    fireEvent.click(within(retries).getByRole("button", { name: `${count} 次` }));
    await waitFor(() => expect(useApp.getState().config?.scan.retries).toBe(count));
    expect(useApp.getState().config?.cache_ttl_secs).toBe(259200);
    expect(api.setCacheTtl).not.toHaveBeenCalled();
    const selected = within(retries).getByRole("button", { name: `${count} 次` });
    expect(selected.getAttribute("aria-pressed")).toBe("true");
    expect(within(selected).getByText("已选")).toBeTruthy();
  });

  it("缓存每个预设选中后都有勾选与文字，保留后端天数契约", async () => {
    await act(async () => { render(<ScanSettings />); });
    const group = screen.getByRole("group", { name: "保留时长" });
    for (const days of [3, 7, 30, 90]) {
      const choice = within(group).getByRole("button", { name: `${days} 天` });
      fireEvent.click(choice);
      await waitFor(() => expect(api.setCacheTtl).toHaveBeenLastCalledWith(days));
      await waitFor(() => expect(choice.getAttribute("aria-pressed")).toBe("true"));
      expect(within(choice).getByText("已选")).toBeTruthy();
      expect(choice.querySelector("svg")).toBeTruthy();
      expect(group.querySelectorAll('[aria-pressed="true"]')).toHaveLength(1);
    }
  });

  it("自定义秒数保留显式选中标记，选择预设前不改写", async () => {
    useApp.setState({ config: config(259201) });
    await act(async () => { render(<ScanSettings />); });
    const group = screen.getByRole("group", { name: "保留时长" });
    const custom = within(group).getByRole("button", { name: "自定义（259201 秒）" });
    expect(within(custom).getByText("已选")).toBeTruthy();
    fireEvent.click(custom);
    expect(api.setCacheTtl).not.toHaveBeenCalled();
    expect(useApp.getState().patchConfig).not.toHaveBeenCalled();
    fireEvent.click(within(group).getByRole("button", { name: "7 天" }));
    await waitFor(() => expect(useApp.getState().config?.cache_ttl_secs).toBe(7 * 86400));
    expect(within(group).queryByRole("button", { name: "自定义（259201 秒）" })).toBeNull();
  });

  it("专用样式使用主题墨色、非颜色轮廓、键盘焦点和不拆字布局", () => {
    const css = readFileSync("src/pages/settings/scan-controls.css", "utf8");
    expect(css).toContain("var(--color-ink)");
    expect(css).toContain("border-color: currentColor");
    expect(css).toContain(":focus-visible");
    expect(css).toContain("white-space: nowrap");
    expect(css).toContain("flex-wrap: wrap");
    expect(css).toContain("overflow-wrap: anywhere");
    expect(css).not.toMatch(/#[0-9a-f]{3,8}\b|rgba?\(|hsla?\(/i);
  });
});

describe("旧复筛配置兼容", () => {
  it("保留旧额外来源数据但不展示为生效策略，也不因渲染保存", async () => {
    const old = config(259200);
    old.recheck.extra_sources = ["历史额外来源测试标识"];
    useApp.setState({ config: old });
    await act(async () => { render(<ScanSettings />); });
    expect(screen.queryByText(/历史额外来源测试标识/)).toBeNull();
    expect(useApp.getState().config?.recheck.extra_sources).toEqual(["历史额外来源测试标识"]);
    expect(useApp.getState().patchConfig).not.toHaveBeenCalled();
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

it("分开报告磁盘文件数量和清空的库内记录", async () => {
  vi.mocked(api.cacheInfo).mockResolvedValue({ dir: "D:/缓存", entries: 1, bytes: 1024, ttl_secs: 259200 });
  await act(async () => { render(<ScanSettings />); });
  expect(screen.getByText(/1 个缓存文件/)).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "清空缓存" }));
  fireEvent.click(screen.getByRole("button", { name: "确认清空" }));
  await waitFor(() => expect(useApp.getState().notify.success).toHaveBeenCalledWith(expect.stringContaining("120 条库内记录")));
});
