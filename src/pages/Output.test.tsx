import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { Output } from "./Output";
import { useApp } from "../store/app";

vi.mock("../lib/bridge", async (original) => ({ ...(await original<typeof import("../lib/bridge")>()), IN_TAURI: true }));

const profile = { id: "测试模组", verdict: { requirement: "both-sides" } };
beforeEach(() => {
  useApp.setState({
    config: { paths: { output_mode: "subdir", server_out_dir: null, client_out_dir: null, pending_out_dir: null } } as never,
    result: { profiles: [profile] } as never, live: [profile] as never, scanning: false,
    outputPreview: null, outputReport: null, lastApplyTargets: null,
    applyTask: { status: "idle" } as never,
    previewOutput: vi.fn(async () => {}), applyOutput: vi.fn(async () => true),
    invalidateOutputPreview: vi.fn(), patchConfig: vi.fn() as never,
  });
});
afterEach(cleanup);

it("预览使用独立在途状态，阻止重复预览及参数变更", async () => {
  let resolve!: () => void;
  const preview = vi.fn(() => new Promise<void>((done) => { resolve = done; }));
  useApp.setState({ previewOutput: preview });
  render(<Output />);
  const button = screen.getByRole("button", { name: "预览" }) as HTMLButtonElement;
  fireEvent.click(button);
  fireEvent.click(button);
  expect(preview).toHaveBeenCalledTimes(1);
  expect(button.disabled).toBe(true);
  expect((screen.getAllByRole("radio")[0] as HTMLInputElement).disabled).toBe(true);
  expect(screen.getByRole("switch").getAttribute("disabled")).not.toBeNull();
  await act(async () => { resolve(); });
  expect(button.disabled).toBe(false);
});

it("预览意外拒绝时有错误反馈并恢复操作", async () => {
  const error = vi.fn();
  useApp.setState({ previewOutput: vi.fn(async () => { throw new Error("预览不可用"); }), notify: { error } as never });
  render(<Output />);
  const button = screen.getByRole("button", { name: "预览" }) as HTMLButtonElement;
  await act(async () => { fireEvent.click(button); });
  expect(error).toHaveBeenCalledWith(expect.stringContaining("预览不可用"));
  expect(button.disabled).toBe(false);
});

it("扫描期间不预览或复制可能过时的分类结果", () => {
  useApp.setState({ scanning: true });
  render(<Output />);
  const preview = screen.getByRole("button", { name: /^预览/ }) as HTMLButtonElement;
  const apply = screen.getByRole("button", { name: /^开始复制/ }) as HTMLButtonElement;
  expect(preview.disabled).toBe(true);
  expect(apply.disabled).toBe(true);
  fireEvent.click(preview);
  fireEvent.click(apply);
  expect(useApp.getState().previewOutput).not.toHaveBeenCalled();
  expect(useApp.getState().applyOutput).not.toHaveBeenCalled();
});

it("复制时锁定去向和覆盖设置，但保留停止入口", () => {
  useApp.setState({ applyTask: { status: "running", percent: null, done: 0, total: 1 } as never });
  render(<Output />);
  for (const radio of screen.getAllByRole("radio")) expect((radio as HTMLInputElement).disabled).toBe(true);
  expect(screen.getByRole("switch").getAttribute("disabled")).not.toBeNull();
  expect((screen.getByRole("button", { name: "停止" }) as HTMLButtonElement).disabled).toBe(false);
});
