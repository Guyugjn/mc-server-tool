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

afterEach(() => {
  vi.unstubAllGlobals();
  vi.clearAllMocks();
  vi.resetModules();
});
