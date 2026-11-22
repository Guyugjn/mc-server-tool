import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useApp } from "../../store/app";
import { PathsSettings } from "./Paths";
import { openOutputRoot } from "../../lib/bridge";

vi.mock("../../lib/bridge", () => ({ IN_TAURI: true, formatUserError: String, openOutputRoot: vi.fn(), resetAllData: vi.fn() }));

beforeEach(() => {
  vi.clearAllMocks();
  useApp.setState({ config: { paths: { server_out_dir: "D:/旧配置目标" } } as never,
    appInfo: { data_dir: "D:/程序/data" } as never, patchConfig: vi.fn(), notify: { error: vi.fn() } as never });
});
afterEach(cleanup);

it("只显示固定输出位置，打开时由后端定位或创建目录", async () => {
  vi.mocked(openOutputRoot).mockResolvedValueOnce(undefined);
  render(<PathsSettings />);
  expect(screen.getByText("D:/程序/data/输出")).toBeTruthy();
  expect(screen.queryByText("D:/旧配置目标")).toBeNull();
  expect(screen.queryByRole("textbox", { name: "服务端" })).toBeNull();
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: "打开总输出目录" })); });
  expect(openOutputRoot).toHaveBeenCalledExactlyOnceWith();
  expect(useApp.getState().patchConfig).not.toHaveBeenCalled();
});

it("无法打开总输出目录时反馈原因", async () => {
  vi.mocked(openOutputRoot).mockRejectedValueOnce(new Error("输出目录不可写"));
  render(<PathsSettings />);
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: "打开总输出目录" })); });
  expect(useApp.getState().notify.error).toHaveBeenCalledWith(expect.stringContaining("输出目录不可写"));
});
