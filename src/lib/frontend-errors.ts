import { IN_TAURI, reportFrontendError, type FrontendErrorContext, type FrontendErrorKind, type FrontendErrorSource } from "./bridge";

function errorKind(error: unknown): FrontendErrorKind {
  try {
    if (error instanceof TypeError) return "type_error";
    if (error instanceof ReferenceError) return "reference_error";
    if (error instanceof RangeError) return "range_error";
    if (error instanceof SyntaxError) return "syntax_error";
    if (error instanceof Error) return "error";
  } catch {
    // 非标准抛出值也不能让诊断处理再次抛错。
  }
  return "unknown";
}

const MIN_INTERVAL_MS = 10_000;
const lastReport = new Map<string, number>();

/** 诊断只写本机，只发送固定类别；丢弃上报自身的错误，不触发再次上报。 */
export function captureFrontendError(source: FrontendErrorSource, error: unknown, context?: FrontendErrorContext): void {
  if (!IN_TAURI) return;
  const kind = errorKind(error);
  const key = `${source}:${kind}:${context ?? ""}`;
  const now = performance.now();
  const last = lastReport.get(key);
  if (last !== undefined && now - last < MIN_INTERVAL_MS) return;
  lastReport.set(key, now);
  void Promise.resolve().then(() => reportFrontendError(source, kind, context)).catch(() => {
    // 后端日志不可用时，不产生新的全局拒绝事件。
  });
}

export function listenForFrontendErrors(target: EventTarget, context: () => FrontendErrorContext): () => void {
  const onError = (event: Event) => {
    if (!(event instanceof ErrorEvent)) return;
    captureFrontendError("window_error", event.error, context());
  };
  const onRejection = (event: Event) => {
    captureFrontendError("unhandled_rejection", (event as PromiseRejectionEvent).reason, context());
  };
  target.addEventListener("error", onError);
  target.addEventListener("unhandledrejection", onRejection);
  return () => {
    target.removeEventListener("error", onError);
    target.removeEventListener("unhandledrejection", onRejection);
  };
}
