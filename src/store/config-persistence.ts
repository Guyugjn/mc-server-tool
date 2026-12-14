import type { Config } from "../lib/types";
import * as api from "../lib/bridge";
import { formatUserError } from "../lib/bridge";
import { normalizeAppearance } from "./appearance-effects";
import { appStore, runtime } from "./store-session";

/** 配置写盘的合并窗口与待写内容 */
const CONFIG_SAVE_DEBOUNCE_MS = 300;
/** 只重放失败批次改过的字段，其余字段沿用当前权威状态。 */
export function replayConfigChanges(before: unknown, desired: unknown, current: unknown): unknown {
  if (JSON.stringify(before) === JSON.stringify(desired)) return current;
  if (!before || !desired || Array.isArray(before) || Array.isArray(desired) ||
      typeof before !== "object" || typeof desired !== "object") return structuredClone(desired);
  const result = { ...(current as Record<string, unknown>) };
  for (const key of new Set([...Object.keys(before), ...Object.keys(desired)])) {
    if (key === "overrides") continue;
    const value = replayConfigChanges(
      (before as Record<string, unknown>)[key], (desired as Record<string, unknown>)[key], result[key],
    );
    if (value === undefined) delete result[key];
    else result[key] = value;
  }
  return result;
}

export function retainFailedConfig(desired: Config, before: Config): void {
  if (!runtime.config.failedConfig) {
    runtime.config.failedConfig = { desired, before };
    return;
  }
  const previous = replayConfigChanges(runtime.config.failedConfig.before, runtime.config.failedConfig.desired, before);
  runtime.config.failedConfig = {
    desired: replayConfigChanges(before, desired, previous) as Config,
    before: runtime.config.failedConfig.before,
  };
}

/** 把一条错误记下来，供关闭拦截判断。成功落盘时清空 */
export function markConfigSaveError(e: unknown): string {
  const detail = formatUserError(e);
  runtime.config.lastConfigSaveError = detail;
  return detail;
}

/**
 * 合并连续的配置写盘，失败时回滚到最早的那份快照。
 *
 * 回滚用的是 `before`（本次合并窗口开始前的状态），不是最后一次调用前的状态：
 * 窗口里可能连改了好几项，只回滚最后一步会让界面停在「改了一半」的样子。
 *
 * 返回的 Promise 在**本窗口真正落盘之后**才 resolve（无论成功失败）。
 * 高频调用点（拖滑块）不 await 它，行为与原来一致；需要确定性的调用点
 * （关闭拦截、显式保存）await 它即可。
 */
export function scheduleConfigSave(next: Config, before: Config): Promise<void> {
  if (!runtime.config.pendingConfigBefore) runtime.config.pendingConfigBefore = before;
  runtime.config.pendingConfig = next;

  if (runtime.config.configSaveTimer !== null) {
    clearTimeout(runtime.config.configSaveTimer);
    runtime.config.configSaveTimer = null;
  }

  return new Promise<void>((resolve) => {
    // 同一个窗口里的所有调用方共享一次落盘，落盘后统一 resolve。
    // 用模块级数组而不是闭包链：多次调用会覆盖计时器，
    // 若把 resolve 挂在各自的闭包里，被覆盖的那些就永远不会 resolve。
    runtime.config.scheduledResolvers.push(resolve);

    runtime.config.configSaveTimer = setTimeout(() => {
      runtime.config.configSaveTimer = null;
      void flushConfigSave();
    }, CONFIG_SAVE_DEBOUNCE_MS);
  });
}

/** 当前合并窗口里等待通知的 resolve 回调 */

/** 唤醒所有等待中的调用方。无论成功失败都要唤醒——await 方需要知道「结束了」 */
function resolveScheduled(): void {
  const list = runtime.config.scheduledResolvers.slice();
  runtime.config.scheduledResolvers.length = 0;
  for (const r of list) r();
}

/** 把待写的配置真正落盘。页面卸载前、以及关闭窗口前都会调它。 */
export async function flushConfigSave(): Promise<void> {
  if (runtime.config.pendingWrites.size) {
    await Promise.allSettled([...runtime.config.pendingWrites]);
    return flushConfigSave();
  }
  if (runtime.config.configSaveTimer !== null) {
    clearTimeout(runtime.config.configSaveTimer);
    runtime.config.configSaveTimer = null;
  }
  // 即使排队内容已被取走，写盘仍可能在途；不能把它当成已保存。
  if (runtime.config.configSaveFlight) {
    await runtime.config.configSaveFlight.catch(() => {});
    return flushConfigSave();
  }
  // 没有排队的写入就什么都不做。
  // 这一步必须在取 rollback 之前判断：`pendingConfig` 与 `pendingConfigBefore`
  // 是同一次 scheduleConfigSave 里成对写入的，前者为空即代表没排队的写入，
  // 此时后者也必然为空，不能拿去回滚。
  const scheduled = runtime.config.pendingConfig;
  if (!scheduled) {
    runtime.config.pendingConfigBefore = null;
    // 没有排队写入也要唤醒等待方，否则 await patchConfig 的调用方会挂住
    resolveScheduled();
    return;
  }

  // 计时器还在跑就先取消：这里要**立刻**写，不能再等 300ms。
  // 关闭窗口时这就是最后一班车。
  // 少了这一句，用户在「拖完滑块立刻关窗」时，计时器还没到期就被
  // 窗口销毁打断了——正是 P0 那条「关闭窗口时异步保存可能丢配置」。
  if (runtime.config.configSaveTimer !== null) {
    clearTimeout(runtime.config.configSaveTimer);
    runtime.config.configSaveTimer = null;
  }

  const rollback = runtime.config.pendingConfigBefore;
  runtime.config.pendingConfig = null;
  runtime.config.pendingConfigBefore = null;

  // ⚠ 落盘时用的是**内存里的最新配置**，不是 `pendingConfig` 那份快照。
  //
  // 为什么不能用快照：`pendingConfig` 是 `patchConfig` 被调用那一刻的副本。
  // 而改判走的不是这条路径——`setOverride` / `clearOverride` 会直接改
  // `config.overrides` 并立即写后端。于是有这条时序：
  //
  //   T+0    拖滑块 → patchConfig → pendingConfig = 快照（不含新改判）
  //   T+50   setOverride → 后端已落盘新改判，前端 config.overrides 也更新
  //   T+300  定时器到期 → 若用快照落盘，就把后端刚写的改判整份覆盖回旧表
  //
  // 结果：刚做的改判被静默抹掉；对称地，已删除的改判会复活。
  //
  // 取最新值不会破坏回滚语义：`rollback` 仍然是合并窗口**开始前**的状态，
  // 写盘失败时回滚到的就是那一刻——窗口内连改多项也只回滚一次。
  //
  // `config` 在配置还没加载完时是 null（见 state 定义 `config: Config | null`）。
  // 那时不能拿 null 去覆盖写盘，否则会把后端的配置写成空——
  // 这种情况直接放弃本次落盘：既然配置尚未载入，就不存在「用户刚改的内容」
  // 需要抢救，等 init 完成后新的改动会重新排队。
  // 到这里为止还没取走等待方：任何异常都必须自己唤醒它们，否则
  // `await patchConfig(...)` 的调用方会一直等一个永远不会来的通知。
  let latest: Config;
  let toSave: Config;
  try {
    const current = appStore().get().config;
    if (!current) {
      resolveScheduled();
      return;
    }
    latest = current;
    toSave = structuredClone(current);
    toSave.ui = normalizeAppearance(toSave.ui);
  } catch (error) {
    const detail = markConfigSaveError(error);
    appStore().set({ configError: detail });
    resolveScheduled();
    return;
  }

  // 每批只唤醒自己的调用方，不能提前结束下一批的 await。
  const resolvers = runtime.config.scheduledResolvers.splice(0);
  runtime.config.configSaveFlight = Promise.resolve().then(async () => {
    try {
      await api.saveConfig(toSave);
      runtime.config.lastConfigSaveError = null;
      runtime.config.failedConfig = null;
      const enabled = new Map(toSave.sources?.map((source) => [source.id, source.enabled]));
      appStore().set((state) => ({
        configError: null,
        sources: state.sources.map((source) => {
          const saved = enabled.get(source.id) ?? false;
          return source.enabled === saved ? source : { ...source, enabled: saved };
        }),
      }));
    } catch (e) {
      const detail = markConfigSaveError(e);
      if (rollback) {
        retainFailedConfig(toSave, rollback);
        // 下一批仍携带未确认的修改；若它也失败，应退回最后成功的配置。
        if (runtime.config.pendingConfigBefore) {
          runtime.config.pendingConfigBefore = replayConfigChanges(latest, rollback, runtime.config.pendingConfigBefore) as Config;
        }
      }
      appStore().set((state) => ({
        config: rollback && !runtime.config.pendingConfig && state.config
          ? replayConfigChanges(latest, rollback, state.config) as Config
          : state.config,
        configError: detail,
      }));
    } finally {
      runtime.config.configSaveFlight = null;
      for (const resolve of resolvers) resolve();
    }
  });
  await runtime.config.configSaveFlight;
  // 关闭拦截等待的是整个队列清空，不只是当前这一批。
  if (runtime.config.pendingConfig) await flushConfigSave();
}

/**
 * 读出「关闭窗口前是否必须拦住」。
 *
 * 关闭拦截要与「有没有排队的写入」「上次落盘是否失败」两件事联动：
 * - 有排队写入：必须先冲一次再关，否则丢配置；
 * - 上次落盘失败：要问用户是重试还是硬关，而不是默默关掉。
 *
 * 导出成函数而不是让 App 直接读模块变量，是为了让「判断依据」只有一处。
 */
export function pendingSaveState(): { hasPending: boolean; error: string | null } {
  return { hasPending: runtime.config.pendingWrites.size > 0 || runtime.config.pendingConfig !== null || runtime.config.configSaveFlight !== null, error: runtime.config.lastConfigSaveError };
}

/** 清掉失败记录。用户明确选择「不保存直接关」时调 */
export function clearConfigSaveError(): void {
  runtime.config.lastConfigSaveError = null;
  runtime.config.failedConfig = null;
}
