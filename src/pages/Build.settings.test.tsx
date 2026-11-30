import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { Build } from "./Build";
import { useApp } from "../store/app";
import { idleTask, type Config, type ModProfile, type ScanResult } from "../lib/types";
import { t } from "../i18n";
import { listClientWorlds } from "../lib/bridge";

vi.mock("../lib/bridge", async (original) => ({ ...(await original<typeof import("../lib/bridge")>()), IN_TAURI: true, listClientWorlds: vi.fn().mockResolvedValue({ names: [], warnings: [] }) }));
vi.mock("../components/ResultsTable", () => ({ ResultsTable: () => null, DetailPanel: () => null }));

beforeEach(() => vi.mocked(listClientWorlds).mockResolvedValue({ names: [], warnings: [] }));
afterEach(cleanup);

it("生成选项中的真实服务端配置可修改 JVM 内存", async () => {
  const config = {
    paths: { last_build_dir: "D:/输出" },
    server: {
      copy_dirs: [], zip_after: false, verify_launch: false,
      jvm: { xms: "2G", xmx: "4G", use_preset: false, extra_args: [] },
      properties: { port: 25565, max_players: 20, view_distance: 10, simulation_distance: 10, online_mode: true, motd: "" },
    },
  } as unknown as Config;
  const result = {
    run_id: 1, finished_at: "2026-11-07T00:00:00Z", directory: "D:/实例/mods", cancelled: false,
    profiles: [{ id: "模组" } as ModProfile],
    summary: { total: 1, both_sides: 1, display_only: 0, unresolved: 0, contested: 0, damaged: 0, elapsed_ms: 1 },
  } satisfies ScanResult;
  const patchConfig = vi.fn(async (change: (value: Config) => void) => { change(config); });
  useApp.setState({
    config, patchConfig: patchConfig as never,
    clientInstance: { root: "D:/实例", loader: "fabric", loader_version: "0.16.0", game_version: "1.20.1", required_java: 17, mods_count: 1, dirs: [], warnings: [], loader_capabilities: { recognized: true, can_classify: true, auto_install: "supported" } },
    selectedDir: result.directory, result, live: result.profiles, scanning: false,
    javaPath: "C:/Java/bin/java.exe", javaRuntimes: [{ path: "C:/Java/bin/java.exe", major: 17, version: "17", arch: "64", vendor: "测试", source: "registry" }],
    javaLoading: false, javaScanned: true, findJava: vi.fn(), building: false,
    buildResult: null, buildError: null, buildTask: idleTask(), scanTask: idleTask(),
  });
  await act(async () => { render(<Build />); });
  fireEvent.click(screen.getByRole("button", { name: new RegExp(t("build.section.options")) }));
  expect(screen.getByText(t("srv.jvm.title"))).toBeTruthy();
  const input = screen.getByPlaceholderText("4G") as HTMLInputElement;
  expect(input.value).toBe("2G");
  fireEvent.change(input, { target: { value: "3G" } });
  expect(patchConfig).toHaveBeenCalledOnce();
  expect(config.server.jvm.xms).toBe("3G");
});
