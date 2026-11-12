/** 关于页的网络动作必须由点击触发，失败不得伪装最新。 */
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { ProgramAbout } from "./ProgramAbout";
import { useApp } from "../../store/app";
import * as api from "../../lib/bridge";
vi.mock("../../lib/bridge", () => ({
  IN_TAURI: true, checkForUpdates: vi.fn(), formatUserError: (e: unknown) => String(e),
}));
const openPath = vi.fn();
beforeEach(() => {
  vi.clearAllMocks();
  useApp.setState({ appInfo: { name: "MC服务器工具", version: "0.1.0", platform: "windows", data_dir: "隔离数据" }, openPathSafe: openPath });
});
afterEach(cleanup);
it("展示作者与版本，进入页面不自动查询", () => {
  render(<ProgramAbout />);
  expect(screen.getByText("guyuGY")).toBeTruthy();
  expect(screen.getByText("v0.1.0")).toBeTruthy();
  expect(api.checkForUpdates).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "打开仓库" }));
  expect(openPath).toHaveBeenCalledWith("https://github.com/Guyugjn/mc-server-tool");
});
it("内置字体的完整许可随关于页展示且默认折叠", () => {
  const { container } = render(<ProgramAbout />);
  const 展开 = screen.getByText("查看完整字体许可");
  const 折叠 = 展开.closest("details");
  expect(折叠?.open).toBe(false);
  expect(container.querySelector("pre")?.textContent).toContain("SIL OPEN FONT LICENSE Version 1.1");
  expect(container.querySelector("pre")?.textContent).toContain("Copyright 2014-2021 Adobe");
});
it("仅点击检查，期间不能重复发起，结果提示新版本", async () => {
  let finish!: (r: {current_version: string; latest_version: string; has_update: boolean}) => void;
  vi.mocked(api.checkForUpdates).mockReturnValue(new Promise(resolve => { finish = resolve; }));
  render(<ProgramAbout />);
  fireEvent.click(screen.getByRole("button", { name: "检查更新" }));
  expect((screen.getByRole("button", { name: "正在检查更新…" }) as HTMLButtonElement).disabled).toBe(true);
  await act(async () => finish({current_version:"0.1.0",latest_version:"0.2.0",has_update:true}));
  expect(screen.getByText(/发现新版本 v0.2.0/)).toBeTruthy();
  expect(api.checkForUpdates).toHaveBeenCalledTimes(1);
});
it("请求失败不显示已是最新，保留发布页入口", async () => {
  vi.mocked(api.checkForUpdates).mockRejectedValue(new Error("仓库可能为私有，无法判断是否有更新"));
  render(<ProgramAbout />);
  await act(async () => fireEvent.click(screen.getByRole("button", { name: "检查更新" })));
  expect(screen.getByText(/仓库可能为私有/)).toBeTruthy();
  expect(screen.queryByText(/未发现更高版本/)).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "打开发布页面" }));
  expect(openPath).toHaveBeenCalledWith("https://github.com/Guyugjn/mc-server-tool/releases");
});
it("无更新明确指向公开正式版本，不自动打开下载", async () => {
  vi.mocked(api.checkForUpdates).mockResolvedValue({current_version:"0.1.0",latest_version:"0.1.0",has_update:false});
  render(<ProgramAbout />);
  await act(async () => fireEvent.click(screen.getByRole("button", { name: "检查更新" })));
  expect(screen.getByText(/公开正式版为 v0.1.0，未发现更高版本/)).toBeTruthy();
  expect(openPath).not.toHaveBeenCalled();
});
