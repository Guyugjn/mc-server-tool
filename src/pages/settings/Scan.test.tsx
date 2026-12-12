import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { readFileSync } from "node:fs";
import { ScanSettings } from "./Scan";
import { clearConfigSaveError, useApp } from "../../store/app";
import * as api from "../../lib/bridge";
import { idleTask, type Config } from "../../lib/types";
import { t } from "../../i18n";

vi.mock("../../lib/bridge", async (original) => ({
  ...(await original<typeof import("../../lib/bridge")>()),
  IN_TAURI: true,
  cacheInfo: vi.fn(), clientListStatus: vi.fn(), saveConfig: vi.fn(async () => {}), clearQueryCache: vi.fn(),
}));

const originalActions = { patchConfig: useApp.getState().patchConfig, notify: useApp.getState().notify };

function deferred() {
  let resolve!: () => void;
  const promise = new Promise<void>((done) => { resolve = done; });
  return { promise, resolve };
}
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
  vi.mocked(api.saveConfig).mockReset().mockResolvedValue(undefined);
  clearConfigSaveError();
  vi.mocked(api.clearQueryCache).mockResolvedValue({ memory_entries: 2, disk_files: 3, disk_bytes: 1024, disk_entries: 120 });
  useApp.setState({ config: config(3 * 86400), sources: [], scanTask: idleTask(), configError: null, patchConfig: vi.fn(async (update) => {
    const next = structuredClone(useApp.getState().config!);
    update(next);
    useApp.setState({ config: next });
  }), notify: { success: vi.fn(), warning: vi.fn(), error: vi.fn() } });
});
afterEach(() => { cleanup(); vi.unstubAllGlobals(); useApp.setState(originalActions); });

it("联网顺序由后端目录提供，而不是沿用用户的旧排序或固定文字", async () => {
  const source = { label: "本地名单", id: "builtin", local: true, enabled: true, order: 4, note: "", default_enabled: true, verdict_priority: "curated" as const, proxy_may_be_needed: false, may_require_verification: false, concurrency: 1, concurrency_min: 1, concurrency_max: 12 };
  useApp.setState({ sources: [
    { ...source, scan_order: null },
    { ...source, id: "second", label: "后查来源", local: false, order: 1, scan_order: 1 },
    { ...source, id: "first", label: "先查来源", local: false, order: 9, scan_order: 0 },
  ] });
  await act(async () => { render(<ScanSettings />); });
  expect(screen.getByText("本地 → 先查来源 → 后查来源")).toBeTruthy();
});

describe("COR-BD03F：缓存时长精确显示", () => {
  it.each([30, 7])("后端返回 %d 天时准确选中，渲染不写盘", async (selected) => {
    useApp.setState({ config: config(selected * 86400) });
    await act(async () => { render(<ScanSettings />); });
    for (const days of [3, 7, 30, 90]) expect(screen.getByRole("button", { name: `${days} 天` }).getAttribute("aria-pressed")).toBe(String(days === selected));
    expect(api.saveConfig).not.toHaveBeenCalled();
    expect(useApp.getState().patchConfig).not.toHaveBeenCalled();
  });

  it("非预设秒数精确显示为自定义，不能误选相邻档位或无意写回", async () => {
    useApp.setState({ config: config(3 * 86400 + 1) });
    await act(async () => { render(<ScanSettings />); });
    const custom = screen.getByRole("button", { name: "自定义（259201 秒）" });
    expect(custom.getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByRole("button", { name: "3 天" }).getAttribute("aria-pressed")).toBe("false");
    fireEvent.click(custom);
    expect(api.saveConfig).not.toHaveBeenCalled();
    expect(useApp.getState().config?.cache_ttl_secs).toBe(259201);
  });

  it("缓存时长落盘失败回滚、显示错误且不发送成功通知", async () => {
    useApp.setState({ patchConfig: originalActions.patchConfig });
    vi.mocked(api.saveConfig).mockRejectedValueOnce(new Error("缓存配置保存失败"));
    await act(async () => { render(<ScanSettings />); });
    fireEvent.click(screen.getByRole("button", { name: "7 天" }));
    await act(async () => { await useApp.getState().flushConfig(); });
    expect(useApp.getState().config?.cache_ttl_secs).toBe(259200);
    expect(api.saveConfig).toHaveBeenCalledOnce();
    expect(screen.getByRole("alert").textContent).toContain("缓存配置保存失败");
    expect(useApp.getState().notify.success).not.toHaveBeenCalled();
  });

  it("用户主动选择三天只通过普通配置入口写入一次", async () => {
    useApp.setState({ config: config(30 * 86400), patchConfig: originalActions.patchConfig });
    await act(async () => { render(<ScanSettings />); });
    fireEvent.click(screen.getByRole("button", { name: "3 天" }));
    await act(async () => { await useApp.getState().flushConfig(); });
    expect(api.saveConfig).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ cache_ttl_secs: 259200 }));
  });

  it("七天保存挂起时选三十天，新选择不越过旧写入，最终写入三十天", async () => {
    const first = deferred();
    const second = deferred();
    vi.mocked(api.saveConfig).mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise);
    useApp.setState({ patchConfig: originalActions.patchConfig });
    await act(async () => { render(<ScanSettings />); });
    let flushed!: Promise<void>;
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "7 天" }));
      flushed = useApp.getState().flushConfig();
    });
    try {
      fireEvent.click(screen.getByRole("button", { name: "30 天" }));
      expect(screen.getByRole("button", { name: "30 天" }).getAttribute("aria-pressed")).toBe("true");
      expect(api.saveConfig).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ cache_ttl_secs: 7 * 86400 }));
      await act(async () => { first.resolve(); });
      expect(api.saveConfig).toHaveBeenCalledTimes(2);
      expect(api.saveConfig).toHaveBeenLastCalledWith(expect.objectContaining({ cache_ttl_secs: 30 * 86400 }));
    } finally {
      await act(async () => { first.resolve(); second.resolve(); await flushed; });
    }
    expect(useApp.getState().config?.cache_ttl_secs).toBe(30 * 86400);
  });
});

describe("扫描设置离散选项的可读状态", () => {
  it.each(["fast", "full"] as const)("旧模式 %s 不冒用固定来源文字且不改写配置", async (scan_mode) => {
    useApp.setState({ config: { ...config(259200), scan_mode } });
    await act(async () => { render(<ScanSettings />); });
    expect(screen.getByRole("heading", { name: "分类查询顺序" })).toBeTruthy();
    expect(screen.getByText("本地优先；联网顺序由桌面端提供。")).toBeTruthy();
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
    expect(api.saveConfig).not.toHaveBeenCalled();
    const selected = within(retries).getByRole("button", { name: `${count} 次` });
    expect(selected.getAttribute("aria-pressed")).toBe("true");
    expect(within(selected).getByText("已选")).toBeTruthy();
  });

  it("缓存每个预设选中后都有勾选与文字，配置使用秒数", async () => {
    await act(async () => { render(<ScanSettings />); });
    const group = screen.getByRole("group", { name: "保留时长" });
    for (const days of [3, 7, 30, 90]) {
      const choice = within(group).getByRole("button", { name: `${days} 天` });
      fireEvent.click(choice);
      expect(useApp.getState().config?.cache_ttl_secs).toBe(days * 86400);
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
    expect(api.saveConfig).not.toHaveBeenCalled();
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

  it("打开清理确认后如果扫描启动，不能提交；取消时不调用清理", async () => {
    await act(async () => { render(<ScanSettings />); });
    fireEvent.click(screen.getByRole("button", { name: t("scan.cache.clear") }));
    const 取消 = screen.getByRole("button", { name: t("common.cancel") });
    expect(document.activeElement).toBe(取消);
    await act(async () => { useApp.setState({ scanTask: { ...idleTask(), status: "running" } }); });
    const 确认 = screen.getByRole<HTMLButtonElement>("button", { name: t("scan.cache.clearConfirmYes") });
    expect(确认.disabled).toBe(true);
    expect(screen.getByRole("status").textContent).toBe(t("scan.cache.busy"));
    fireEvent.click(确认);
    expect(api.clearQueryCache).not.toHaveBeenCalled();
    await act(async () => { useApp.setState({ scanTask: idleTask() }); });
    fireEvent.keyDown(取消, { key: "Escape" });
    expect(document.activeElement).toBe(screen.getByRole("button", { name: t("scan.cache.clear") }));
    expect(api.clearQueryCache).not.toHaveBeenCalled();
  });

  it("缓存统计错误可以重试且不调用清空缓存", async () => {
    vi.mocked(api.cacheInfo).mockRejectedValueOnce(new Error("缓存信息暂不可读"));
    await act(async () => { render(<ScanSettings />); });
    expect(screen.getByRole("alert").textContent).toContain("缓存信息暂不可读");
    fireEvent.click(screen.getByRole("button", { name: t("common.retry") }));
    await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
    expect(api.cacheInfo).toHaveBeenCalledTimes(2);
    expect(api.clearQueryCache).not.toHaveBeenCalled();
  });
});

describe("REL-E0346：内存缓存不可用时给出原因", () => {
  it("HTTP 客户端不可用时不把内存缓存装成 0，而是显示后端给出的原因", async () => {
    vi.mocked(api.cacheInfo).mockResolvedValue({
      dir: "D:/缓存", entries: 3, bytes: 1024,
      memory_entries: 0, memory_error: "HTTP 客户端不可用：TLS 初始化失败", ttl_secs: 259200,
    });
    await act(async () => { render(<ScanSettings />); });
    expect(screen.getByText("HTTP 客户端不可用：TLS 初始化失败")).toBeTruthy();
    // 磁盘统计照常显示，不受内存缓存不可用影响。
    expect(screen.getByText(/3 个缓存文件/)).toBeTruthy();
  });

  it("没有 memory_error 时不显示任何不可用提示", async () => {
    vi.mocked(api.cacheInfo).mockResolvedValue({
      dir: "D:/缓存", entries: 0, bytes: 0, memory_entries: 0, ttl_secs: 259200,
    });
    await act(async () => { render(<ScanSettings />); });
    expect(screen.queryByText(/客户端不可用/)).toBeNull();
    expect(screen.getByText("（暂无缓存文件）")).toBeTruthy();
  });
});

it("磁盘统计失败仍显示持久化降级，刷新成功后移除告警", async () => {
  const base = { dir: "D:/缓存", entries: 0, bytes: 0, memory_entries: 2, ttl_secs: 259200 };
  vi.mocked(api.cacheInfo).mockResolvedValueOnce({
    ...base,
    disk_usage_error: "无法读取磁盘占用",
    cache_warning: { stage: "写入磁盘缓存", detail: "磁盘缓存写入失败，已暂用内存缓存。", at: "2026-12-09T01:00:00Z" },
  }).mockResolvedValueOnce({ ...base, entries: 1, bytes: 1024, disk_usage_error: null, cache_warning: null });
  await act(async () => { render(<ScanSettings />); });
  expect(screen.getByRole("status").textContent).toContain("已暂用内存缓存");
  expect(screen.getByRole("alert").textContent).toContain("无法读取磁盘占用");
  expect(screen.queryByText(t("scan.cache.empty"))).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: t("scan.cache.refresh") }));
  await waitFor(() => expect(screen.getByText(/1 个缓存文件/)).toBeTruthy());
  expect(screen.queryByText(/已暂用内存缓存/)).toBeNull();
  expect(screen.queryByRole("alert")).toBeNull();
  expect(api.clearQueryCache).not.toHaveBeenCalled();
});

it("分开报告磁盘文件数量和清空的库内记录", async () => {
  vi.mocked(api.cacheInfo).mockResolvedValue({ dir: "D:/缓存", entries: 1, bytes: 1024, ttl_secs: 259200 });
  await act(async () => { render(<ScanSettings />); });
  expect(screen.getByText(/1 个缓存文件/)).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "清空缓存" }));
  fireEvent.click(screen.getByRole("button", { name: "确认清空" }));
  await waitFor(() => expect(useApp.getState().notify.success).toHaveBeenCalledWith(expect.stringContaining("120 条库内记录")));
});
