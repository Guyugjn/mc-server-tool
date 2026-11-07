import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { DataLocationNotice } from "./DataLocationNotice";
import * as api from "../lib/bridge";
import { readFileSync } from "node:fs";

vi.mock("../lib/bridge", () => ({
  IN_TAURI: true,
  dataLocationSeen: vi.fn(),
  probeDataDir: vi.fn(),
  markDataLocationSeen: vi.fn(),
}));
vi.mock("../store/app", () => ({
  useApp: (selector: (state: { openPathSafe: () => void }) => unknown) => selector({ openPathSafe: vi.fn() }),
}));

beforeEach(() => {
  vi.clearAllMocks();
  vi.mocked(api.markDataLocationSeen).mockResolvedValue(undefined);
  vi.mocked(api.probeDataDir).mockResolvedValue({
    exeDir: "D:/启动验收", dataDir: "D:/启动验收/data", known: [], unknown: [], sibling: [],
    siblingTruncated: false, dataDirExisted: false, totalBytes: 0,
  });
});
afterEach(cleanup);

describe("首次启动说明顺序", () => {
  it("已提示过时直接通知后续引导继续", async () => {
    vi.mocked(api.dataLocationSeen).mockResolvedValue(true);
    const 继续 = vi.fn();
    render(<DataLocationNotice onSettled={继续} />);
    await waitFor(() => expect(继续).toHaveBeenCalledTimes(1));
    expect(api.probeDataDir).not.toHaveBeenCalled();
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("首次说明关闭并退出后才通知后续引导", async () => {
    vi.mocked(api.dataLocationSeen).mockResolvedValue(false);
    const 继续 = vi.fn();
    render(<DataLocationNotice onSettled={继续} />);
    await screen.findByRole("dialog", { name: "数据存储位置" });
    expect(继续).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "知道了" }));
    await waitFor(() => expect(继续).toHaveBeenCalledTimes(1));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(api.markDataLocationSeen).toHaveBeenCalledTimes(1);
  });

  it("说明检查失败不阻塞后续引导", async () => {
    vi.mocked(api.dataLocationSeen).mockRejectedValueOnce(new Error("读取失败"));
    const 继续 = vi.fn();
    render(<DataLocationNotice onSettled={继续} />);
    await waitFor(() => expect(继续).toHaveBeenCalledTimes(1));
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("应用在说明检查和退出完成前不挂载新手引导", () => {
    const 源码 = readFileSync("src/App.tsx", "utf8");
    expect(源码).toContain('showWizard && !loadingConfig && noticeSettled && <Wizard />');
    expect(源码).toContain('<DataLocationNotice onSettled={finishDataNotice} />');
  });
});
