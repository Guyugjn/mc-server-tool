import { afterEach, expect, it, vi } from "vitest";
import { waitForBuildShutdown } from "./build-shutdown";
import { useApp } from "../store/app";

const 原状态 = useApp.getState();
afterEach(() => { vi.useRealTimers(); useApp.setState(原状态, true); });

it("取消IPC未返回也计入收尾等待预算，超时不释放构建状态", async () => {
  vi.useFakeTimers();
  useApp.setState({ building: true, buildTask: { ...原状态.buildTask, status: "cancelling" } });
  const result = waitForBuildShutdown(50, new Promise<void>(() => {}));
  const rejected = expect(result).rejects.toThrow("窗口已保留");
  await vi.advanceTimersByTimeAsync(51);
  await rejected;
  expect(useApp.getState().building).toBe(true);
});

it("终态事件先到时仍等待构建请求收尾", async () => {
  useApp.setState({ building: true, buildTask: { ...原状态.buildTask, status: "cancelled" } });
  const done = vi.fn();
  const result = waitForBuildShutdown(1000).then(done);
  await Promise.resolve();
  expect(done).not.toHaveBeenCalled();
  useApp.setState({ building: false });
  await result;
  expect(done).toHaveBeenCalledTimes(1);
});
