import { cleanup, fireEvent, render } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { PackDropHint } from "./PackDropHint";
import { useApp } from "../store/app";
import { t } from "../i18n";

const mocks = vi.hoisted(() => ({ listen: vi.fn(), tauri: true }));
vi.mock("../lib/bridge", async (original) => ({ ...(await original<typeof import("../lib/bridge")>()), get IN_TAURI() { return mocks.tauri; } }));
vi.mock("@tauri-apps/api/webview", () => ({ getCurrentWebview: () => ({ onDragDropEvent: mocks.listen }) }));
const warning = vi.fn();

beforeEach(() => {
  vi.clearAllMocks();
  mocks.tauri = true;
  useApp.setState({ module: "build", config: { ui: { allow_drag_drop: true } } as never, notify: { ...useApp.getState().notify, warning } });
});
afterEach(() => cleanup());

describe("整合包拖放提示", () => {
  it("浏览器拖入压缩包只提示，不读取文件", () => {
    mocks.tauri = false;
    render(<PackDropHint />);
    const read = vi.fn();
    fireEvent.drop(window, { dataTransfer: { files: [{ name: "中文整合包.MRPACK", text: read }], types: ["Files"] } });
    expect(warning).toHaveBeenCalledWith(t("build.packDropHint"));
    expect(read).not.toHaveBeenCalled();
  });
  it("桌面拖放只由全局监听处理，不重复注册", () => {
    render(<PackDropHint />);
    expect(mocks.listen).not.toHaveBeenCalled();
  });
  it("关闭拖放设置后不提示", () => {
    mocks.tauri = false;
    useApp.setState({ config: { ui: { allow_drag_drop: false } } as never });
    render(<PackDropHint />);
    fireEvent.drop(window, { dataTransfer: { files: [{ name: "包.zip" }], types: ["Files"] } });
    expect(warning).not.toHaveBeenCalled();
  });
});
