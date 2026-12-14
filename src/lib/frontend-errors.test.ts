import { afterEach, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

afterEach(() => {
  vi.unstubAllGlobals();
  vi.clearAllMocks();
  vi.resetModules();
});

it("只向后端记录固定来源、类别和场景；捕获上报失败并在短时间内去重", async () => {
  vi.stubGlobal("__TAURI_INTERNALS__", {});
  const { invoke } = await import("@tauri-apps/api/core");
  vi.mocked(invoke).mockRejectedValue(new Error("诊断 IPC 不可用"));
  const { listenForFrontendErrors } = await import("./frontend-errors");
  // 独立事件目标避免 Vitest 将人为派发的 error 误认成测试自身崩溃。
  const target = new EventTarget();
  const stop = listenForFrontendErrors(target, () => "generation");
  const source = new TypeError("这里是本机调试内容，不随诊断发送");
  try {
    for (let count = 0; count < 15; count++) {
      target.dispatchEvent(new ErrorEvent("error", { error: source, message: source.message, filename: "本地文件" }));
    }
    const rejection = new Event("unhandledrejection");
    Object.defineProperty(rejection, "reason", { value: new RangeError("原始失败细节") });
    target.dispatchEvent(rejection);
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledTimes(2));
    expect(invoke).toHaveBeenNthCalledWith(1, "report_frontend_error", { source: "window_error", kind: "type_error", context: "generation" });
    expect(invoke).toHaveBeenNthCalledWith(2, "report_frontend_error", { source: "unhandled_rejection", kind: "range_error", context: "generation" });
  } finally {
    stop();
  }
  target.dispatchEvent(new ErrorEvent("error", { error: new ReferenceError("未订阅") }));
  await Promise.resolve();
  expect(invoke).toHaveBeenCalledTimes(2);
});

it("没有桌面 IPC 时不调用诊断通道，也不读取非错误对象的消息", async () => {
  const { invoke } = await import("@tauri-apps/api/core");
  const { captureFrontendError } = await import("./frontend-errors");
  const get = vi.fn();
  const error = Object.defineProperty({}, "message", { get });
  captureFrontendError("root_boundary", error, "startup");
  await Promise.resolve();
  expect(get).not.toHaveBeenCalled();
  expect(invoke).not.toHaveBeenCalled();
});
