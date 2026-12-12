import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useApp } from "../../store/app";
import { PathsSettings } from "./Paths";
import { openOutputRoot, openPath, resetAllData } from "../../lib/bridge";
import { t } from "../../i18n";

vi.mock("../../lib/bridge", () => ({ IN_TAURI: true, formatUserError: String, openOutputRoot: vi.fn(), openPath: vi.fn(), resetAllData: vi.fn() }));

beforeEach(() => {
  vi.clearAllMocks();
  useApp.setState({ config: { paths: { server_out_dir: "D:/旧配置目标" } } as never, settingsTarget: null,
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
  expect(screen.getByRole("alert").textContent).toContain("输出目录不可写");
});

it("程序日志使用后端数据目录，打开失败可重试并清除旧提示", async () => {
  vi.mocked(openPath).mockRejectedValueOnce(new Error("目录暂不可用")).mockResolvedValueOnce(undefined);
  render(<PathsSettings />);
  expect(screen.getByText("D:/程序/data/logs")).toBeTruthy();
  expect(openPath).not.toHaveBeenCalled();
  const 按钮 = screen.getByRole("button", { name: t("paths.logs.open") });
  await act(async () => { fireEvent.click(按钮); });
  expect(screen.getByRole("alert").textContent).toContain("目录暂不可用");
  await act(async () => { fireEvent.click(按钮); });
  expect(openPath).toHaveBeenNthCalledWith(2, "D:/程序/data/logs");
  expect(screen.queryByRole("alert")).toBeNull();
});

it("数据文件说明默认折叠，恢复出厂仍要求明确确认且取消还原焦点", () => {
  render(<PathsSettings />);
  expect(screen.getByText(t("paths.files.details")).closest("details")?.open).toBe(false);
  fireEvent.click(screen.getByRole("button", { name: t("reset.button") }));
  expect(resetAllData).not.toHaveBeenCalled();
  const 取消 = screen.getByRole("button", { name: t("common.cancel") });
  expect(document.activeElement).toBe(取消);
  fireEvent.keyDown(取消, { key: "Escape" });
  expect(document.activeElement).toBe(screen.getByRole("button", { name: t("reset.button") }));
  expect(screen.queryByRole("button", { name: t("reset.confirmYes") })).toBeNull();
  expect(resetAllData).not.toHaveBeenCalled();
});
