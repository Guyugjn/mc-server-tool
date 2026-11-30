/** 配置写盘的串行性、等待边界与失败回滚。 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("../lib/bridge", () => ({
  IN_TAURI: false,
  saveConfig: vi.fn(async () => {}),
  formatUserError: (e: unknown) => e instanceof Error ? e.message : String(e),
}));

import * as api from "../lib/bridge";
import { clearConfigSaveError, pendingSaveState, useApp } from "./app";

function deferred() {
  let resolve!: () => void;
  let reject!: (reason: Error) => void;
  const promise = new Promise<void>((ok, fail) => { resolve = ok; reject = fail; });
  return { promise, resolve, reject };
}

function patchTheme(theme: "light" | "dark") {
  return useApp.getState().patchConfig((c) => { c.ui.theme = theme; });
}

describe("配置保存队列", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.mocked(api.saveConfig).mockReset().mockResolvedValue(undefined);
    clearConfigSaveError();
    useApp.setState({
      config: { ui: { theme: "light" }, overrides: [] } as never,
      configError: null,
    });
  });

  afterEach(async () => {
    await useApp.getState().flushConfig();
    vi.useRealTimers();
  });

  it("定时器取走队列后，关窗仍能识别并等待正在写盘的请求", async () => {
    const disk = deferred();
    vi.mocked(api.saveConfig).mockReturnValueOnce(disk.promise);
    const patch = patchTheme("dark");
    await vi.advanceTimersByTimeAsync(300);
    try {
      expect(pendingSaveState().hasPending).toBe(true);
      let closed = false;
      const close = useApp.getState().flushConfig().then(() => { closed = true; });
      await Promise.resolve();
      expect(closed).toBe(false);
      disk.resolve();
      await Promise.all([patch, close]);
      expect(pendingSaveState().hasPending).toBe(false);
    } finally {
      disk.resolve();
      await patch;
    }
  });

  it("后续配置不能越过正在写盘的旧配置，也不能提前结束等待", async () => {
    const firstDisk = deferred();
    const secondDisk = deferred();
    vi.mocked(api.saveConfig)
      .mockReturnValueOnce(firstDisk.promise)
      .mockReturnValueOnce(secondDisk.promise);
    const first = patchTheme("dark");
    await vi.advanceTimersByTimeAsync(300);
    let secondSaved = false;
    const second = patchTheme("light").then(() => { secondSaved = true; });
    await vi.advanceTimersByTimeAsync(300);
    expect(api.saveConfig).toHaveBeenCalledTimes(1);
    firstDisk.resolve();
    await vi.advanceTimersByTimeAsync(0);
    expect(api.saveConfig).toHaveBeenCalledTimes(2);
    expect(secondSaved).toBe(false);
    expect(vi.mocked(api.saveConfig).mock.calls[1]![0].ui.theme).toBe("light");
    secondDisk.resolve();
    await Promise.all([first, second]);
  });

  it("旧保存失败时不回滚后续修改，后续成功后清除失败提示", async () => {
    const firstDisk = deferred();
    vi.mocked(api.saveConfig).mockReturnValueOnce(firstDisk.promise);
    const first = patchTheme("dark");
    await vi.advanceTimersByTimeAsync(300);
    const second = useApp.getState().patchConfig((c) => { c.ui.density = "compact"; });
    firstDisk.reject(new Error("磁盘暂时不可写"));
    await vi.advanceTimersByTimeAsync(0);
    await Promise.all([first, second]);
    expect(useApp.getState().config?.ui.density).toBe("compact");
    expect(useApp.getState().config?.ui.theme).toBe("dark");
    expect(useApp.getState().configError).toBeNull();
    expect(pendingSaveState().error).toBeNull();
  });

  it("连续两批写入均失败时回到最后成功的缓存期限", async () => {
    const firstDisk = deferred();
    const secondDisk = deferred();
    const origin = 3 * 86400;
    useApp.setState((s) => ({ config: { ...s.config!, cache_ttl_secs: origin } }));
    vi.mocked(api.saveConfig).mockReturnValueOnce(firstDisk.promise).mockReturnValueOnce(secondDisk.promise);
    const first = useApp.getState().patchConfig((c) => { c.cache_ttl_secs = 7 * 86400; });
    const flushed = useApp.getState().flushConfig();
    const second = useApp.getState().patchConfig((c) => { c.cache_ttl_secs = 30 * 86400; });
    try {
      await vi.advanceTimersByTimeAsync(0);
      firstDisk.reject(new Error("首批写入失败"));
      await vi.advanceTimersByTimeAsync(0);
      expect(useApp.getState().config?.cache_ttl_secs).toBe(30 * 86400);
    } finally {
      firstDisk.reject(new Error("首批写入失败"));
      secondDisk.reject(new Error("后批写入失败"));
      await Promise.all([first, second, flushed]);
    }
    expect(useApp.getState().config?.cache_ttl_secs).toBe(origin);
    expect(useApp.getState().configError).toBe("后批写入失败");
  });

  it("失败后明确重试会重新提交原修改，成功前不清除错误", async () => {
    vi.mocked(api.saveConfig).mockRejectedValueOnce(new Error("磁盘不可写"));
    const patch = patchTheme("dark");
    await useApp.getState().flushConfig(); await patch;
    const disk = deferred();
    vi.mocked(api.saveConfig).mockReturnValueOnce(disk.promise);
    const retry = useApp.getState().retryConfigSave();
    await Promise.resolve();
    expect(api.saveConfig).toHaveBeenCalledTimes(2);
    expect(vi.mocked(api.saveConfig).mock.calls[1]![0].ui.theme).toBe("dark");
    expect(pendingSaveState().error).toBe("磁盘不可写");
    disk.resolve(); await retry;
    expect(pendingSaveState().error).toBeNull();
    expect(useApp.getState().config?.ui.theme).toBe("dark");
  });

  it("失败后新修改优先，未再次编辑的失败字段仍保留并与新改判合并", async () => {
    vi.mocked(api.saveConfig).mockRejectedValueOnce(new Error("磁盘不可写"));
    const first = patchTheme("dark");
    await useApp.getState().flushConfig(); await first;
    useApp.setState((s) => ({ config: { ...s.config!, overrides: [{ mod_id: "新改判" }] as never } }));
    const second = useApp.getState().patchConfig((c) => { c.ui.density = "compact"; });
    await useApp.getState().flushConfig(); await second;
    expect(vi.mocked(api.saveConfig).mock.calls[1]![0]).toMatchObject({ ui: { theme: "dark", density: "compact" }, overrides: [{ mod_id: "新改判" }] });
    const third = patchTheme("light");
    await useApp.getState().flushConfig(); await third;
    expect(vi.mocked(api.saveConfig).mock.calls[2]![0].ui.theme).toBe("light");
  });

  it("重试在途时新修改不会被失败快照覆盖", async () => {
    vi.mocked(api.saveConfig).mockRejectedValueOnce(new Error("磁盘不可写"));
    const first = patchTheme("dark");
    await useApp.getState().flushConfig(); await first;
    const disk = deferred();
    vi.mocked(api.saveConfig).mockReturnValueOnce(disk.promise);
    const retry = useApp.getState().retryConfigSave();
    await Promise.resolve();
    const newer = patchTheme("light");
    disk.resolve(); await Promise.all([retry, newer]);
    expect(vi.mocked(api.saveConfig).mock.calls.at(-1)![0].ui.theme).toBe("light");
    expect(useApp.getState().config?.ui.theme).toBe("light");
  });

  it("新编辑明确选回原值时覆盖先前失败值，重试再次失败也不假报成功", async () => {
    vi.mocked(api.saveConfig).mockRejectedValueOnce(new Error("首次失败"));
    const first = patchTheme("dark");
    await useApp.getState().flushConfig(); await first;
    vi.mocked(api.saveConfig).mockRejectedValueOnce(new Error("第二次失败"));
    const newer = patchTheme("light");
    await useApp.getState().flushConfig(); await newer;
    expect(vi.mocked(api.saveConfig).mock.calls[1]![0].ui.theme).toBe("light");
    vi.mocked(api.saveConfig).mockRejectedValueOnce(new Error("仍不可写"));
    await useApp.getState().retryConfigSave();
    expect(pendingSaveState().error).toBe("仍不可写");
    expect(api.saveConfig).toHaveBeenCalledTimes(3);
  });

  it("没有后续修改时，保存失败仍回滚并保留可见错误", async () => {
    vi.mocked(api.saveConfig).mockRejectedValueOnce(new Error("磁盘不可写"));
    const patch = patchTheme("dark");
    await useApp.getState().flushConfig();
    await patch;
    expect(useApp.getState().config?.ui.theme).toBe("light");
    expect(pendingSaveState().error).toBe("磁盘不可写");
    expect(useApp.getState().configError).toBe("磁盘不可写");
  });
});
