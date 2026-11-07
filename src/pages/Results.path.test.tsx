import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { open } from "@tauri-apps/plugin-dialog";
import { checkPath, wasPathWarningAccepted } from "../lib/path-check";
import * as api from "../lib/bridge";
import { useApp } from "../store/app";
import { Results } from "./Results";
import { t } from "../i18n";

vi.mock("../components/ResultsTable", () => ({ ResultsTable: () => null, DetailPanel: () => null }));
vi.mock("../lib/path-check", () => ({ checkPath: vi.fn(), invalidatePathCheck: vi.fn(), wasPathWarningAccepted: vi.fn() }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));
vi.mock("../lib/bridge", async (original) => ({ ...(await original<typeof import("../lib/bridge")>()), IN_TAURI: true, exportReport: vi.fn() }));

beforeEach(() => {
  vi.clearAllMocks();
  const profile = { id: "模组", readable: true, verdict: { requirement: "both-sides", dissenting: [] } };
  const result = { run_id: 1, directory: "D:/实例/mods", cancelled: false, profiles: [profile], summary: { total: 1, both_sides: 1, display_only: 0, unresolved: 0, contested: 0, damaged: 0, elapsed_ms: 1 } };
  useApp.setState({ result: result as never, live: [profile] as never, scanning: false, restored: false, config: { output: { write_csv: true, write_json: false, write_summary: false, write_html: false, write_markdown: false } } as never, patchConfig: vi.fn() as never });
  vi.mocked(open).mockResolvedValue("D:/报告");
  vi.mocked(checkPath).mockResolvedValue(false);
  vi.mocked(wasPathWarningAccepted).mockReturnValue(false);
  useApp.setState({ probeClient: vi.fn(async () => {}), setModule: vi.fn() });
});
afterEach(cleanup);

it("报告导出目标确认被拒绝时不写报告", async () => {
  render(<Results />);
  fireEvent.click(screen.getAllByRole("button", { name: t("results.export") })[0]!);
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: t("results.exportPickDir") })); });
  expect(checkPath).toHaveBeenCalledWith("D:/报告", "output", { scope: "results-report-output", sourcePath: "D:/实例/mods" });
  expect(api.exportReport).not.toHaveBeenCalled();
});

it.each([false, true])("客户端目录通过检查时仅按确认状态传参 %s", async (warningAccepted) => {
  vi.mocked(checkPath).mockResolvedValue(true);
  vi.mocked(wasPathWarningAccepted).mockReturnValue(warningAccepted);
  render(<Results />);
  await act(async () => { fireEvent.click(screen.getAllByRole("button", { name: "生成服务端" })[0]!); });
  expect(checkPath).toHaveBeenCalledWith("D:/实例", "client", { scope: "results-client" });
  expect(useApp.getState().probeClient).toHaveBeenCalledWith("D:/实例", warningAccepted);
  expect(useApp.getState().setModule).toHaveBeenCalledWith("build");
});

it("拒绝客户端路径时不跳转也不探测", async () => {
  render(<Results />);
  await act(async () => { fireEvent.click(screen.getAllByRole("button", { name: "生成服务端" })[0]!); });
  expect(useApp.getState().probeClient).not.toHaveBeenCalled();
  expect(useApp.getState().setModule).not.toHaveBeenCalled();
});

it("客户端检查期间扫描结果发生变化时不应用旧结果", async () => {
  let resolve!: (value: boolean) => void;
  vi.mocked(checkPath).mockReturnValue(new Promise((done) => { resolve = done; }));
  render(<Results />);
  fireEvent.click(screen.getAllByRole("button", { name: "生成服务端" })[0]!);
  act(() => { useApp.setState({ result: { ...useApp.getState().result!, directory: "D:/新实例/mods" } }); });
  await act(async () => { resolve(true); });
  expect(useApp.getState().probeClient).not.toHaveBeenCalled();
  expect(useApp.getState().setModule).not.toHaveBeenCalled();
});
