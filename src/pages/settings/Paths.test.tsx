import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useApp } from "../../store/app";
import { PathsSettings } from "./Paths";
import { checkPath, confirmPathAction, invalidatePathCheck } from "../../lib/path-check";
import { open } from "@tauri-apps/plugin-dialog";

vi.mock("../../lib/path-check", () => ({ checkPath: vi.fn(), confirmPathAction: vi.fn(async () => true), invalidatePathCheck: vi.fn() }));
vi.mock("../../lib/bridge", () => ({ IN_TAURI: true, formatUserError: String, resetAllData: vi.fn(), saveConfig: vi.fn() }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));

const 修改配置 = vi.fn();
beforeEach(() => {
  vi.clearAllMocks();
  vi.mocked(checkPath).mockResolvedValue(true);
  useApp.setState({ config: { paths: { server_out_dir: null, client_out_dir: null, pending_out_dir: null, output_mode: "subdir" } } as never, selectedDir: "D:/实例/mods", patchConfig: 修改配置 as never, appInfo: null });
});
afterEach(() => cleanup());

describe("设置输出路径确认", () => {
  it("手动输入只在失焦时探测并保留自定义目录", async () => {
    render(<PathsSettings />);
    const input = screen.getByRole("textbox", { name: "服务端" });
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: "D:/自定义目录" } });
    expect(checkPath).not.toHaveBeenCalled();
    expect(修改配置).not.toHaveBeenCalled();
    await act(async () => { fireEvent.blur(input); });
    expect(checkPath).toHaveBeenCalledWith("D:/自定义目录", "output", { scope: "settings-output-server", sourcePath: "D:/实例/mods" });
    expect(修改配置).toHaveBeenCalledOnce();
    const config = { paths: { server_out_dir: null } };
    修改配置.mock.calls[0]![0](config);
    expect(config.paths.server_out_dir).toBe("D:/自定义目录");
  });
  it("浏览目录也要先确认再保存", async () => {
    vi.mocked(open).mockResolvedValueOnce("D:/选择的目录");
    render(<PathsSettings />);
    await act(async () => { fireEvent.click(screen.getAllByRole("button", { name: "浏览…" })[0]!); });
    expect(checkPath).toHaveBeenCalledWith("D:/选择的目录", "output", { scope: "settings-output-server", sourcePath: "D:/实例/mods" });
    expect(修改配置).toHaveBeenCalledOnce();
  });
  it("输出目录与其他输出重叠时先提示，拒绝后不保存", async () => {
    const config = useApp.getState().config!;
    useApp.setState({ config: { ...config, paths: { ...config.paths, client_out_dir: "D:/输出/客户端" } } });
    vi.mocked(confirmPathAction).mockResolvedValueOnce(false);
    render(<PathsSettings />);
    const input = screen.getByRole("textbox", { name: "服务端" });
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: "D:/输出" } });
    await act(async () => { fireEvent.blur(input); });
    expect(confirmPathAction).toHaveBeenCalledOnce();
    expect(修改配置).not.toHaveBeenCalled();
  });
  it("清空路径直接恢复自动推导，不进行探测", async () => {
    render(<PathsSettings />);
    const input = screen.getByRole("textbox", { name: "服务端" });
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: "  " } });
    await act(async () => { fireEvent.blur(input); });
    expect(checkPath).not.toHaveBeenCalled();
    expect(修改配置).toHaveBeenCalledOnce();
  });
  it("旧检查完成时不能覆盖用户的新输入", async () => {
    let 完成!: (accepted: boolean) => void;
    vi.mocked(checkPath).mockReturnValueOnce(new Promise((resolve) => { 完成 = resolve; }));
    render(<PathsSettings />);
    const input = screen.getByRole("textbox", { name: "服务端" });
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: "D:/旧目录" } });
    fireEvent.blur(input);
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: "D:/新目录" } });
    await act(async () => { 完成(true); });
    expect(修改配置).not.toHaveBeenCalled();
    expect((input as HTMLInputElement).value).toBe("D:/新目录");
    expect(invalidatePathCheck).toHaveBeenCalledWith("settings-output-server");
  });
});
