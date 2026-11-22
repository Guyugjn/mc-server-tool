import { beforeEach, describe, expect, it, vi } from "vitest";
import * as api from "../lib/bridge";
import { useApp } from "./app";
import { idleTask } from "../lib/types";
import type { ClientInstance, PackImportProgress, PackImportResult } from "../lib/types";
import { t } from "../i18n";

vi.mock("../lib/bridge", () => ({
  IN_TAURI: true, NOT_IN_TAURI_HINT: "", formatUserError: String, reportActionError: vi.fn(),
  onPackImportProgress: vi.fn(), importPack: vi.fn(), cancelPackImport: vi.fn(),
  probeClientInstance: vi.fn(), pickJavaFor: vi.fn(async () => null),
}));

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no; });
  return { promise, resolve, reject };
}
function progress(run: number, phase: PackImportProgress["phase"] = "downloading", completed = 1): PackImportProgress {
  return { run_id: run, phase, completed, total: 10, reused: 0, current: `文件${completed}`, workspace: "D:/隔离导入" };
}
function result(run: number): PackImportResult {
  return { run_id: run, workspace: "D:/隔离导入", instance_root: "D:/隔离导入/实例", format: "mrpack", name: "测试整合包", game_version: "1.20.1", loader: "fabric", loader_version: "测试加载器", files: 10, reused: 2, warnings: [] };
}
const originalImport = useApp.getState().importPack;
const originalCancel = useApp.getState().cancelPackImport;
let nextRun = 100;
let handlers: ((payload: PackImportProgress) => void)[];
let stops: ReturnType<typeof vi.fn>[];
function instance(root: string): ClientInstance {
  return { root, loader: "fabric", loader_version: "0.16.0", game_version: "1.20.1", mods_count: 10,
    required_java: 17, dirs: [], loader_capabilities: { recognized: true, can_classify: true, auto_install: "supported" }, warnings: [] };
}

beforeEach(() => {
  handlers = []; stops = [];
  vi.mocked(api.probeClientInstance).mockReset().mockImplementation(async (root) => instance(root));
  vi.mocked(api.importPack).mockReset();
  vi.mocked(api.cancelPackImport).mockReset().mockResolvedValue(true);
  vi.mocked(api.onPackImportProgress).mockReset().mockImplementation(async (handler) => {
    handlers.push(handler);
    const stop = vi.fn(); stops.push(stop); return stop;
  });
  useApp.setState({ importPack: originalImport, cancelPackImport: originalCancel, clientInstance: null, config: null,
    importBusy: false, importTask: idleTask(), importArchivePath: null, importResult: null, importError: null,
    importInstance: { status: "idle" }, importCancelError: null,
    scanning: false, building: false, applyTask: idleTask(), notices: [] });
});

describe("整合包导入状态隔离", () => {
  it("成功后注销监听并切换实例，迟到事件不能覆盖完成状态", async () => {
    const run = ++nextRun;
    const pending = deferred<PackImportResult>();
    vi.mocked(api.importPack).mockReturnValue(pending.promise);
    const operation = useApp.getState().importPack("D:/测试.mrpack");
    await Promise.resolve();
    handlers[0]!(progress(run));
    pending.resolve(result(run));
    await operation;
    expect(useApp.getState().importTask.status).toBe("success");
    expect(api.probeClientInstance).toHaveBeenCalledWith("D:/隔离导入/实例", false);
    expect(useApp.getState().importInstance).toEqual({ status: "loaded", root: "D:/隔离导入/实例" });
    expect(stops[0]).toHaveBeenCalledOnce();
    handlers[0]!(progress(run, "downloading", 9));
    expect(useApp.getState().importTask.status).toBe("success");
    expect(useApp.getState().importTask.done).toBe(10);
  });

  it("失败可重试且旧run及旧监听不会污染下一轮", async () => {
    const oldRun = ++nextRun;
    const first = deferred<PackImportResult>();
    vi.mocked(api.importPack).mockReturnValueOnce(first.promise);
    const failed = useApp.getState().importPack("D:/测试.zip");
    await Promise.resolve(); handlers[0]!(progress(oldRun));
    first.reject({ message: "测试下载失败", retryable: true, cancelled: false, completed: 1, total: 10, reused: 0, workspace: "D:/隔离导入" });
    await failed;
    expect(useApp.getState().importError?.retryable).toBe(true);
    expect(useApp.getState().importBusy).toBe(false);
    expect(stops[0]).toHaveBeenCalledOnce();
    const newer = deferred<PackImportResult>();
    vi.mocked(api.importPack).mockReturnValueOnce(newer.promise);
    const retry = useApp.getState().importPack("D:/测试.zip");
    await Promise.resolve();
    handlers[1]!(progress(oldRun, "verifying", 8));
    expect(useApp.getState().importTask.done).toBe(0);
    const newRun = ++nextRun;
    handlers[1]!(progress(newRun, "downloading", 3));
    handlers[0]!(progress(newRun + 20, "verifying", 9));
    handlers[1]!(progress(newRun + 1, "verifying", 9));
    expect(useApp.getState().importTask.done).toBe(3);
    newer.resolve(result(newRun)); await retry;
    expect(stops[1]).toHaveBeenCalledOnce();
  });

  it("监听准备期间取消不启动后端并清理迟到监听", async () => {
    const subscribe = deferred<() => void>();
    const stop = vi.fn();
    vi.mocked(api.onPackImportProgress).mockReturnValueOnce(subscribe.promise);
    const operation = useApp.getState().importPack("D:/测试.zip");
    await useApp.getState().cancelPackImport();
    expect(useApp.getState().importTask.status).toBe("cancelling");
    subscribe.resolve(stop); await operation;
    expect(api.importPack).not.toHaveBeenCalled();
    expect(api.cancelPackImport).not.toHaveBeenCalled();
    expect(useApp.getState().importTask.status).toBe("cancelled");
    expect(useApp.getState().importBusy).toBe(false);
    expect(stop).toHaveBeenCalledOnce();
  });

  it("preparing期间后端尚未接受取消时首个进度重新发送", async () => {
    const run = ++nextRun;
    const pending = deferred<PackImportResult>();
    vi.mocked(api.importPack).mockReturnValueOnce(pending.promise);
    vi.mocked(api.cancelPackImport).mockResolvedValueOnce(false).mockResolvedValue(true);
    const operation = useApp.getState().importPack("D:/测试.zip");
    await Promise.resolve();
    await useApp.getState().cancelPackImport();
    handlers[0]!(progress(run, "preparing", 0));
    await Promise.resolve();
    expect(api.cancelPackImport).toHaveBeenCalledTimes(2);
    expect(useApp.getState().importTask.status).toBe("cancelling");
    pending.reject({ message: "测试取消", retryable: true, cancelled: true, completed: 0, total: 10, reused: 0, workspace: null });
    await operation;
    expect(useApp.getState().importTask.status).toBe("cancelled");
    expect(stops[0]).toHaveBeenCalledOnce();
  });

  it("首条进度先于早期取消回执到达时依然补发一次", async () => {
    const run = ++nextRun;
    const pending = deferred<PackImportResult>();
    const early = deferred<boolean>();
    vi.mocked(api.importPack).mockReturnValueOnce(pending.promise);
    vi.mocked(api.cancelPackImport).mockReturnValueOnce(early.promise).mockResolvedValue(true);
    const operation = useApp.getState().importPack("D:/测试.zip");
    await Promise.resolve();
    const stopping = useApp.getState().cancelPackImport();
    handlers[0]!(progress(run, "preparing", 0));
    handlers[0]!(progress(run, "extracting", 0));
    expect(api.cancelPackImport).toHaveBeenCalledOnce();
    early.resolve(true);
    await stopping;
    expect(api.cancelPackImport).toHaveBeenCalledTimes(2);
    handlers[0]!(progress(run, "verifying", 9));
    expect(api.cancelPackImport).toHaveBeenCalledTimes(2);
    pending.reject({ message: "测试取消", retryable: true, cancelled: true });
    await operation;
    expect(useApp.getState().importTask.status).toBe("cancelled");
  });

  it.each(["拒绝", "异常"])("校验中停止%s时恢复按钮，不依赖后续进度", async (failure) => {
    const run = ++nextRun;
    const pending = deferred<PackImportResult>();
    vi.mocked(api.importPack).mockReturnValueOnce(pending.promise);
    const cancel = vi.mocked(api.cancelPackImport);
    if (failure === "拒绝") cancel.mockResolvedValueOnce(false);
    else cancel.mockRejectedValueOnce(new Error("测试停止失败"));
    const operation = useApp.getState().importPack("D:/测试.zip");
    await Promise.resolve();
    handlers[0]!(progress(run, "verifying", 9));
    await useApp.getState().cancelPackImport();
    expect(useApp.getState().importTask).toMatchObject({ status: "running", stage: t("packImport.phase.verifying"), done: 9 });
    expect(useApp.getState().importCancelError).toContain(failure === "拒绝" ? "未能停止导入" : "测试停止失败");
    await useApp.getState().cancelPackImport();
    expect(cancel).toHaveBeenCalledTimes(2);
    expect(useApp.getState().importTask.status).toBe("cancelling");
    expect(useApp.getState().importCancelError).toBeNull();
    pending.reject({ message: "测试取消", retryable: true, cancelled: true });
    await operation;
  });

  it("旧导入的取消异常晚于新一轮时不污染新状态", async () => {
    const oldRun = ++nextRun;
    const oldImport = deferred<PackImportResult>();
    const oldCancel = deferred<boolean>();
    vi.mocked(api.importPack).mockReturnValueOnce(oldImport.promise);
    vi.mocked(api.cancelPackImport).mockReturnValueOnce(oldCancel.promise);
    const first = useApp.getState().importPack("D:/旧包.zip");
    await Promise.resolve();
    handlers[0]!(progress(oldRun));
    const stopping = useApp.getState().cancelPackImport();
    oldImport.resolve(result(oldRun));
    await first;
    expect(useApp.getState().notices.some((notice) => notice.message === t("task.warning.cancelTooLate"))).toBe(true);
    useApp.setState({ notices: [] });
    const newImport = deferred<PackImportResult>();
    const newRun = ++nextRun;
    vi.mocked(api.importPack).mockReturnValueOnce(newImport.promise);
    const second = useApp.getState().importPack("D:/新包.zip");
    await Promise.resolve();
    handlers[1]!(progress(newRun, "verifying", 9));
    await useApp.getState().cancelPackImport();
    oldCancel.reject(new Error("上一轮停止迟到"));
    await stopping;
    expect(useApp.getState().importTask.status).toBe("cancelling");
    expect(useApp.getState().importCancelError).toBeNull();
    expect(useApp.getState().notices).toEqual([]);
    newImport.reject({ message: "测试取消", retryable: true, cancelled: true });
    await second;
  });

  it("文件已导入但仍在载入时保持锁定；失败保留原实例，重试只探测实例", async () => {
    const imported = result(++nextRun);
    const previous = instance("D:/旧客户端");
    useApp.setState({ clientInstance: previous });
    vi.mocked(api.importPack).mockResolvedValueOnce(imported);
    const probe = deferred<ClientInstance>();
    vi.mocked(api.probeClientInstance).mockReturnValueOnce(probe.promise);
    const operation = useApp.getState().importPack("D:/测试.zip");
    await vi.waitFor(() => expect(api.probeClientInstance).toHaveBeenCalledOnce());
    expect(useApp.getState()).toMatchObject({ importTask: { status: "success" }, importInstance: { status: "loading" }, importBusy: true, clientInstance: previous });
    expect(stops[0]).toHaveBeenCalledOnce();
    await useApp.getState().cancelPackImport();
    await useApp.getState().importPack("D:/不能覆盖.zip");
    expect(api.cancelPackImport).not.toHaveBeenCalled();
    probe.reject(new Error("测试探测失败"));
    await operation;
    expect(useApp.getState()).toMatchObject({ importTask: { status: "success" }, importInstance: { status: "failed", error: "Error: 测试探测失败" },
      importBusy: false, importError: null, importResult: imported, clientInstance: previous });

    const retryProbe = deferred<ClientInstance>();
    vi.mocked(api.probeClientInstance).mockReturnValueOnce(retryProbe.promise);
    const retry = useApp.getState().retryImportedInstance();
    await useApp.getState().retryImportedInstance();
    expect(api.probeClientInstance).toHaveBeenCalledTimes(2);
    expect(api.importPack).toHaveBeenCalledOnce();
    expect(useApp.getState().importInstance).toEqual({ status: "loading" });
    const loaded = instance("D:\\隔离导入\\实例");
    retryProbe.resolve(loaded);
    await retry;
    expect(useApp.getState()).toMatchObject({ importBusy: false, importInstance: { status: "loaded", root: loaded.root }, clientInstance: loaded });
  });

  it("订阅失败恢复空闲且不启动导入，同任务不会重复启动", async () => {
    vi.mocked(api.onPackImportProgress).mockRejectedValueOnce(new Error("测试订阅失败"));
    await useApp.getState().importPack("D:/测试.zip");
    expect(api.importPack).not.toHaveBeenCalled();
    expect(useApp.getState().importBusy).toBe(false);
    const run = ++nextRun;
    const pending = deferred<PackImportResult>();
    vi.mocked(api.importPack).mockReturnValueOnce(pending.promise);
    const operation = useApp.getState().importPack("D:/测试.zip");
    await Promise.resolve();
    await useApp.getState().importPack("D:/另一个.zip");
    expect(api.importPack).toHaveBeenCalledOnce();
    pending.resolve(result(run)); await operation;
    expect(stops[0]).toHaveBeenCalledOnce();
  });
});
