import { afterEach, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn() }));

it("存档查询通过真实桥接传递客户端路径", async () => {
  vi.stubGlobal("__TAURI_INTERNALS__", {});
  vi.resetModules();
  const { invoke } = await import("@tauri-apps/api/core");
  const listing = { names: ["中文世界"], warnings: ["无法打开另一项存档"] };
  vi.mocked(invoke).mockResolvedValueOnce(listing);
  const { listClientWorlds } = await import("./bridge");

  await expect(listClientWorlds("D:/客户端实例")).resolves.toEqual(listing);
  expect(invoke).toHaveBeenCalledWith("list_client_worlds", { clientRoot: "D:/客户端实例" });
});

it("预检独立传递两种选择，可选默认保留", async () => {
  vi.stubGlobal("__TAURI_INTERNALS__", {});
  vi.resetModules();
  const { invoke } = await import("@tauri-apps/api/core");
  const { preflightDependencies } = await import("./bridge");
  await preflightDependencies("D:/实例", false);
  expect(invoke).toHaveBeenLastCalledWith("preflight_dependencies", { clientRoot: "D:/实例", includeUnresolved: false, includeOptional: true });
  await preflightDependencies("D:/实例", true, false);
  expect(invoke).toHaveBeenLastCalledWith("preflight_dependencies", { clientRoot: "D:/实例", includeUnresolved: true, includeOptional: false });
});

it("扫描桥接只订阅批事件，按原样传递稀疏下标并返回清理函数", async () => {
  vi.stubGlobal("__TAURI_INTERNALS__", {});
  vi.resetModules();
  const { listen } = await import("@tauri-apps/api/event");
  const stop = vi.fn();
  vi.mocked(listen).mockResolvedValueOnce(stop);
  const { onScanRows } = await import("./bridge");
  const handler = vi.fn();
  const unlisten = await onScanRows(handler);
  expect(listen).toHaveBeenCalledExactlyOnceWith("scan-rows", expect.any(Function));
  const payload = [{ run_id: 10, index: 2, total: 1500 }, { run_id: 10, index: 510, total: 1500 }];
  vi.mocked(listen).mock.calls[0]![1]({ event: "scan-rows", id: 1, payload });
  expect(handler).toHaveBeenCalledExactlyOnceWith(payload);
  unlisten();
  expect(stop).toHaveBeenCalledOnce();
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.clearAllMocks();
  vi.resetModules();
});

it("生成进度只使用本阶段计数，未知总量和命令收尾不冒充百分比", async () => {
  const { describeBuildStage } = await import("./bridge");
  expect(describeBuildStage({ kind: "install-server", message: "解压运行库" }).percent).toBeNull();
  expect(describeBuildStage({ kind: "packaging", message: "正在打包" }).percent).toBeNull();
  const unknown = describeBuildStage({ kind: "download-installer", done: 1_048_576, total: 0, url: "" });
  expect(unknown).toMatchObject({ text: expect.stringContaining("1.0 MB"), percent: null });
  expect(unknown.text).not.toContain("0%");
  const measured = describeBuildStage({ kind: "download-installer", done: 999, total: 1_000, url: "" });
  expect(measured).toMatchObject({ percent: 99, progressLabel: "安装器下载进度" });
  expect(describeBuildStage({ kind: "copy-mods", done: 2, total: 4 })).toMatchObject({ percent: 50, progressLabel: "模组复制进度" });
  expect(describeBuildStage({ kind: "copy-configs", done: 0, total: 0, current: "" }).percent).toBeNull();
  expect(describeBuildStage({ kind: "done", zip: null, out_dir: "D:/输出" }).percent).toBeNull();
});
