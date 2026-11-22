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
  useApp.setState({ module: "build", config: { ui: { allow_drag_drop: true } } as never, scanning: false, building: false, importBusy: false, applyTask: { ...useApp.getState().applyTask, status: "idle" }, notify: { ...useApp.getState().notify, warning } });
});
afterEach(() => cleanup());

describe("整合包拖放提示", () => {
  it("浏览器拖入压缩包只提示，不读取文件", () => {
    mocks.tauri = false;
    render(<PackDropHint />);
    const read = vi.fn();
    fireEvent.drop(window, { dataTransfer: { files: [{ name: "中文整合包.MRPACK", text: read }], types: ["Files"] } });
    expect(warning).toHaveBeenCalledWith(t("packImport.browserDrop"));
    expect(read).not.toHaveBeenCalled();
  });
  it.each(["扫描", "构建", "复制", "导入"])("%s时浏览器拖包仅显示任务锁提示", (任务) => {
    mocks.tauri = false;
    const 导入 = vi.fn();
    useApp.setState({ importPack: 导入 as never, scanning: 任务 === "扫描", building: 任务 === "构建", importBusy: 任务 === "导入", applyTask: { ...useApp.getState().applyTask, status: 任务 === "复制" ? "running" : "idle" } });
    render(<PackDropHint />);
    fireEvent.drop(window, { dataTransfer: { files: [{ name: "包.zip", path: "伪造路径.zip" }], types: ["Files"] } });
    expect(warning).toHaveBeenCalledWith(t("packImport.locked"));
    expect(导入).not.toHaveBeenCalled();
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
