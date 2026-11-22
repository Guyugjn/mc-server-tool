import { afterEach, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

it("存档查询通过真实桥接传递客户端路径", async () => {
  vi.stubGlobal("__TAURI_INTERNALS__", {});
  vi.resetModules();
  const { invoke } = await import("@tauri-apps/api/core");
  vi.mocked(invoke).mockResolvedValueOnce(["中文世界"]);
  const { listClientWorlds } = await import("./bridge");

  await expect(listClientWorlds("D:/客户端实例")).resolves.toEqual(["中文世界"]);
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

afterEach(() => {
  vi.unstubAllGlobals();
  vi.clearAllMocks();
  vi.resetModules();
});
