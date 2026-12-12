import { useApp } from "./app";
import { t } from "../i18n";

/**
 * 等待构建请求真正收尾。
 *
 * 这段逻辑直接读全局 store 的 `building` / `buildTask` / `launchRepair`，
 * 属于状态派生物，放在 `src/store/` 下；`src/lib/` 只保留不依赖 store
 * 的纯逻辑（见 `src/lib/*.test.ts` 里那些能在 node 环境直接跑的模块）。
 */
export function waitForBuildShutdown(timeoutMs = 60000, cancellation?: Promise<void>): Promise<void> {
  return new Promise((resolve, reject) => {
    let unsubscribe: (() => void) | undefined;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let settled = false;
    let cancellationSettled = !cancellation;
    const stoppingRepair = useApp.getState().launchRepair;
    const finish = (error?: string) => {
      if (settled) return;
      settled = true;
      unsubscribe?.();
      if (timer) clearTimeout(timer);
      if (error) reject(new Error(error));
      else resolve();
    };
    const check = () => {
      const state = useApp.getState();
      if (!state.building) {
        // 修复结束后恢复初始构建任务；那次启动失败不能误报成本次关窗停止失败。
        if (stoppingRepair?.busy) {
          finish(state.launchRepair?.runId === stoppingRepair.runId ? state.launchRepair.error ?? undefined : t("close.buildStopFailed"));
        } else {
          finish(state.buildTask.status === "failed" ? state.buildTask.error || t("close.buildStopFailed") : undefined);
        }
      } else if (cancellationSettled && state.buildTask.status === "running") {
        finish(t("close.buildStopFailed"));
      }
    };
    unsubscribe = useApp.subscribe(check);
    timer = setTimeout(() => finish(t("close.buildStopTimeout")), timeoutMs);
    if (cancellation) void cancellation.then(() => {
      cancellationSettled = true;
      check();
    }, (error: unknown) => finish(error instanceof Error ? error.message : String(error)));
    check();
  });
}
