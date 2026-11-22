import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { open } from "@tauri-apps/plugin-dialog";
import { checkPath, invalidatePathCheck } from "../../lib/path-check";
import { useApp } from "../../store/app";
import { AppearanceSettings } from "./Appearance";

vi.mock("../../lib/bridge", () => ({ IN_TAURI: true, saveConfig: vi.fn(), formatUserError: String }));
vi.mock("../../lib/path-check", () => ({ checkPath: vi.fn(), invalidatePathCheck: vi.fn() }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));

const 原动作 = {
  chooseBackground: useApp.getState().chooseBackground,
  resetAppearance: useApp.getState().resetAppearance,
  notify: useApp.getState().notify,
};
const 选择图片 = vi.fn<(路径: string) => Promise<void>>(async () => {});
const 恢复外观 = vi.fn(async () => {});
const 成功通知 = vi.fn();
const 错误通知 = vi.fn();

function 延迟结果<T>() {
  let 完成!: (值: T) => void;
  let 失败!: (错误: Error) => void;
  const promise = new Promise<T>((resolve, reject) => { 完成 = resolve; 失败 = reject; });
  return { promise, 完成, 失败 };
}

beforeEach(() => {
  vi.clearAllMocks();
  vi.stubGlobal("ResizeObserver", class { observe() {} unobserve() {} disconnect() {} });
  选择图片.mockReset().mockResolvedValue(undefined);
  恢复外观.mockReset().mockResolvedValue(undefined);
  vi.mocked(open).mockResolvedValue("D:/图片.png");
  vi.mocked(checkPath).mockResolvedValue(true);
  useApp.setState({
    config: { ui: { theme: "light", density: "comfortable", skin: "paper", background: { enabled: true, file: null, fit: "cover", dim: 0.28, opacity: 0.85, backdrop_blur: 0 } }, overrides: [] } as never,
    appInfo: null, selfCheck: null, palette: null, backgroundUrl: null,
    chooseBackground: 选择图片, resetAppearance: 恢复外观,
    notify: { ...原动作.notify, success: 成功通知, error: 错误通知 },
  });
});
afterEach(() => { cleanup(); useApp.setState(原动作); vi.unstubAllGlobals(); });

function 设置已有图片() {
  const 配置 = useApp.getState().config!;
  useApp.setState({ config: { ...配置, ui: { ...配置.ui, background: { ...配置.ui.background, file: "原图.png" } } } });
}

async function 点击选择() {
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: /选择图片|更换图片/ })); });
}

describe("背景图片路径确认", () => {
  it("选择图片经确认后才应用并通知成功", async () => {
    render(<AppearanceSettings />);
    await 点击选择();
    expect(checkPath).toHaveBeenCalledWith("D:/图片.png", "image", { scope: "settings-background-image" });
    expect(选择图片).toHaveBeenCalledWith("D:/图片.png");
    expect(成功通知).toHaveBeenCalledWith("背景已更新");
  });

  it("拒绝确认后不会修改背景，也不误报成功或失败", async () => {
    vi.mocked(checkPath).mockResolvedValue(false);
    render(<AppearanceSettings />);
    await 点击选择();
    expect(选择图片).not.toHaveBeenCalled();
    expect(成功通知).not.toHaveBeenCalled();
    expect(screen.queryByText(/选择图片失败/)).toBeNull();
  });

  it("取消文件选择后恢复按钮且不进行路径确认", async () => {
    vi.mocked(open).mockResolvedValue(null);
    render(<AppearanceSettings />);
    await 点击选择();
    expect(checkPath).not.toHaveBeenCalled();
    expect(选择图片).not.toHaveBeenCalled();
    expect((screen.getByRole("button", { name: /选择图片/ }) as HTMLButtonElement).disabled).toBe(false);
  });

  it.each(["对话框", "路径确认", "保存"])("%s 失败提供可读反馈并可重试", async (阶段) => {
    if (阶段 === "对话框") vi.mocked(open).mockRejectedValueOnce(new Error("图片失败"));
    if (阶段 === "路径确认") vi.mocked(checkPath).mockRejectedValueOnce(new Error("图片失败"));
    if (阶段 === "保存") 选择图片.mockRejectedValueOnce(new Error("图片失败"));
    render(<AppearanceSettings />);
    await 点击选择();
    expect(screen.getByText(/选择图片失败.*图片失败/)).toBeTruthy();
    expect(成功通知).not.toHaveBeenCalled();
    await 点击选择();
    expect(screen.queryByText(/选择图片失败/)).toBeNull();
    expect(成功通知).toHaveBeenCalledOnce();
  });

  it("等待路径确认时移除背景，迟到确认不能重新应用旧图", async () => {
    设置已有图片();
    const 等待 = 延迟结果<boolean>();
    vi.mocked(checkPath).mockReturnValueOnce(等待.promise);
    render(<AppearanceSettings />);
    await 点击选择();
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "移除背景" })); });
    await act(async () => { 等待.完成(true); });
    expect(选择图片.mock.calls).toEqual([[""]]);
    expect(成功通知).not.toHaveBeenCalled();
    expect(invalidatePathCheck).toHaveBeenCalledWith("settings-background-image");
  });

  it("等待文件对话框时恢复默认，迟到选择不能修改背景", async () => {
    const 等待 = 延迟结果<string | null>();
    vi.mocked(open).mockReturnValueOnce(等待.promise);
    render(<AppearanceSettings />);
    await 点击选择();
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "恢复默认外观" })); });
    await act(async () => { 等待.完成("D:/旧图.png"); });
    expect(恢复外观).toHaveBeenCalledOnce();
    expect(checkPath).not.toHaveBeenCalled();
    expect(选择图片).not.toHaveBeenCalled();
  });

  it("旧请求失败不能覆盖新请求或提前结束新请求等待", async () => {
    设置已有图片();
    const 旧等待 = 延迟结果<boolean>();
    const 新等待 = 延迟结果<boolean>();
    vi.mocked(checkPath).mockReturnValueOnce(旧等待.promise).mockReturnValueOnce(新等待.promise);
    render(<AppearanceSettings />);
    await 点击选择();
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "移除背景" })); });
    await 点击选择();
    await act(async () => { 旧等待.失败(new Error("过期错误")); });
    expect(screen.queryByText(/过期错误/)).toBeNull();
    expect((screen.getByRole("button", { name: /更换图片/ }) as HTMLButtonElement).disabled).toBe(true);
    await act(async () => { 新等待.完成(true); });
    expect(选择图片.mock.calls).toEqual([[""], ["D:/图片.png"]]);
    expect(成功通知).toHaveBeenCalledOnce();
  });

  it("页面卸载会使尚未确认的选择失效", async () => {
    const 等待 = 延迟结果<boolean>();
    vi.mocked(checkPath).mockReturnValueOnce(等待.promise);
    const 页面 = render(<AppearanceSettings />);
    await 点击选择();
    页面.unmount();
    await act(async () => { 等待.完成(true); });
    expect(选择图片).not.toHaveBeenCalled();
    expect(成功通知).not.toHaveBeenCalled();
  });
});
