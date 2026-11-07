import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { open } from "@tauri-apps/plugin-dialog";
import { checkPath } from "../../lib/path-check";
import { useApp } from "../../store/app";
import { AppearanceSettings } from "./Appearance";

vi.mock("../../lib/bridge", () => ({ IN_TAURI: true, saveConfig: vi.fn(), formatUserError: String }));
vi.mock("../../lib/path-check", () => ({ checkPath: vi.fn(), invalidatePathCheck: vi.fn() }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));

const 选择图片 = vi.fn(async () => {});
beforeEach(() => {
  vi.clearAllMocks();
  vi.mocked(open).mockResolvedValue("D:/图片.png");
  vi.mocked(checkPath).mockResolvedValue(true);
  useApp.setState({
    config: { ui: { theme: "light", density: "comfortable", skin: "paper", material: "frosted", glass: true, background: { enabled: true, file: null, fit: "cover", dim: 0.28, blur: 0.12, opacity: 0.85, card_opacity: 0.62, backdrop_blur: 0 } }, overrides: [] } as never,
    appInfo: null, selfCheck: null, palette: null, backgroundUrl: null, chooseBackground: 选择图片,
  });
});
afterEach(cleanup);

describe("背景图片路径确认", () => {
  it("选择图片经确认后才应用", async () => {
    render(<AppearanceSettings />);
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: /选择图片/ })); });
    expect(checkPath).toHaveBeenCalledWith("D:/图片.png", "image", { scope: "settings-background-image" });
    expect(选择图片).toHaveBeenCalledWith("D:/图片.png");
  });
  it("拒绝确认后不会修改背景", async () => {
    vi.mocked(checkPath).mockResolvedValue(false);
    render(<AppearanceSettings />);
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: /选择图片/ })); });
    expect(选择图片).not.toHaveBeenCalled();
  });
});
