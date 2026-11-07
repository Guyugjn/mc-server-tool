/** 配置写盘的串行性、等待边界与失败回滚。 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("../lib/bridge", () => ({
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
