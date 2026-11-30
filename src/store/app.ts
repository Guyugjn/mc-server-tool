/**
 * 全局状态。
 *
 * 用 zustand 而不是 Context：扫描过程中进度事件高频更新，
 * Context 会让整棵子树重渲染；zustand 的选择器订阅只更新用到的组件。
 *
 * 一个关键设计：扫描结果用**逐行合并**而不是整体替换。
 * 后端每判定完一个模组就推一条事件，这里把它插进列表对应位置，
 * 用户能看着结果一条条出现，而不是盯着空白等几分钟。
 */

import { create } from "zustand";
import type {
  BackgroundConfig,
  BuildProgressPayload,
  Config,
  Density,
  ModProfile,
  Notice,
  ScanResult,
  ScanStage,
  ScanSummary,
  SideRequirement,
  Skin,
  TaskState,
  Theme,
  PaletteTokens,
  UiConfig,
  PackImportFailure,
  PackImportResult,
  RequestedProfile,
} from "../lib/types";
import { idleTask } from "../lib/types";
import * as api from "../lib/bridge";
import { formatUserError } from "../lib/bridge";
import { modsDirOfInstanceRoot, normalizeDirPath } from "../lib/paths";
import { isLightSkin } from "../lib/skins";
import { ClassifyLogBuffer } from "./classify-log";
import { createScanRowBatch } from "../lib/scan-row-batch";
import { createScanProgressBatch } from "../lib/scan-progress-batch";
import { createScanProgress } from "../lib/scan-progress";
import { createStoreRuntime, resetStoreRuntime } from "./runtime";
export { filterProfiles, summaryStats } from "./selectors";
import type { AppState, PackImportRun, RepairSession } from "./app-types";
export type { ClassifyTab, Module, SettingsTab, SideFilter } from "./app-types";
import { overrideRecordKey } from "../lib/override-scope";
import { isCompleteScanFor } from "../lib/flow";
import { isAppClosing } from "../lib/task-admission";
import { t } from "../i18n";
import { isVisualPaused, subscribeVisualPaused } from "../lib/visual-lifecycle";
import { applyCompactLayout, applyUiScale, DEFAULT_UI_SCALE, normalizeUiScale } from "../lib/ui-scale";

const runtime = createStoreRuntime();

/** 测试夹具用：复位在途请求、序号与计时器，避免跨用例顺序污染。 */
export function resetStoreRuntimeForTests() {
  resetStoreRuntime(runtime);
}

/** 初始配置读取合并，避免 StrictMode 或重试入口并发恢复两份视图。 */

async function applyTrackedUiScale(percent: unknown): Promise<void> {
  const pending = applyUiScale(percent);
  runtime.scaleApplications.add(pending);
  try { await pending; } finally { runtime.scaleApplications.delete(pending); }
}

/** 选图和重置先完成，再处理期间提交的背景参数。 */
async function runBackgroundFileOperation(action: () => Promise<void>): Promise<void> {
  while (runtime.backgroundFileFlight) await runtime.backgroundFileFlight.catch(() => {});
  const flight = action();
  runtime.backgroundFileFlight = flight;
  try {
    await flight;
  } finally {
    if (runtime.backgroundFileFlight === flight) runtime.backgroundFileFlight = null;
  }
}

/** 通知同时最多显示几条。超出挤掉最旧的 */
const NOTICE_LIMIT = 3;

const CLASSIFY_LOG_BATCH_MS = 50;

/** 成功通知的自动消失时长。错误通知**不会**自动消失 */
const NOTICE_SUCCESS_MS = 3000;

/** 配置写盘的合并窗口与待写内容 */
const CONFIG_SAVE_DEBOUNCE_MS = 300;
/** 只重放失败批次改过的字段，其余字段沿用当前权威状态。 */
function replayConfigChanges(before: unknown, desired: unknown, current: unknown): unknown {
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

function retainFailedConfig(desired: Config, before: Config): void {
  if (!runtime.failedConfig) {
    runtime.failedConfig = { desired, before };
    return;
  }
  const previous = replayConfigChanges(runtime.failedConfig.before, runtime.failedConfig.desired, before);
  runtime.failedConfig = {
    desired: replayConfigChanges(before, desired, previous) as Config,
    before: runtime.failedConfig.before,
  };
}

/** 把一条错误记下来，供关闭拦截判断。成功落盘时清空 */
function markConfigSaveError(e: unknown): string {
  const detail = formatUserError(e);
  runtime.lastConfigSaveError = detail;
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
function scheduleConfigSave(next: Config, before: Config): Promise<void> {
  if (!runtime.pendingConfigBefore) runtime.pendingConfigBefore = before;
  runtime.pendingConfig = next;

  if (runtime.configSaveTimer !== null) {
    clearTimeout(runtime.configSaveTimer);
    runtime.configSaveTimer = null;
  }

  return new Promise<void>((resolve) => {
    // 同一个窗口里的所有调用方共享一次落盘，落盘后统一 resolve。
    // 用模块级数组而不是闭包链：多次调用会覆盖计时器，
    // 若把 resolve 挂在各自的闭包里，被覆盖的那些就永远不会 resolve。
    runtime.scheduledResolvers.push(resolve);

    runtime.configSaveTimer = setTimeout(() => {
      runtime.configSaveTimer = null;
      void flushConfigSave();
    }, CONFIG_SAVE_DEBOUNCE_MS);
  });
}

/** 当前合并窗口里等待通知的 resolve 回调 */

/** 唤醒所有等待中的调用方。无论成功失败都要唤醒——await 方需要知道「结束了」 */
function resolveScheduled(): void {
  const list = runtime.scheduledResolvers.slice();
  runtime.scheduledResolvers.length = 0;
  for (const r of list) r();
}

/** 把待写的配置真正落盘。页面卸载前、以及关闭窗口前都会调它。 */
async function flushConfigSave(): Promise<void> {
  if (runtime.scaleApplications.size) {
    await Promise.allSettled([...runtime.scaleApplications]);
    return flushConfigSave();
  }
  if (runtime.configSaveTimer !== null) {
    clearTimeout(runtime.configSaveTimer);
    runtime.configSaveTimer = null;
  }
  // 选图与背景参数也会写配置，整份配置保存必须等它们结束。
  if (runtime.backgroundFileFlight) {
    await runtime.backgroundFileFlight.catch(() => {});
    return flushConfigSave();
  }
  if (runtime.backgroundWaiting.size) {
    await Promise.all([...runtime.backgroundWaiting]);
    return flushConfigSave();
  }
  if (runtime.backgroundSaveFlight) {
    await runtime.backgroundSaveFlight;
    return flushConfigSave();
  }
  // 即使排队内容已被取走，写盘仍可能在途；不能把它当成已保存。
  if (runtime.configSaveFlight) {
    await runtime.configSaveFlight;
    return flushConfigSave();
  }
  // 没有排队的写入就什么都不做。
  // 这一步必须在取 rollback 之前判断：`pendingConfig` 与 `pendingConfigBefore`
  // 是同一次 scheduleConfigSave 里成对写入的，前者为空即代表没排队的写入，
  // 此时后者也必然为空，不能拿去回滚。
  const scheduled = runtime.pendingConfig;
  if (!scheduled) {
    runtime.pendingConfigBefore = null;
    // 没有排队写入也要唤醒等待方，否则 await patchConfig 的调用方会挂住
    resolveScheduled();
    return;
  }

  // 计时器还在跑就先取消：这里要**立刻**写，不能再等 300ms。
  // 关闭窗口时这就是最后一班车。
  // 少了这一句，用户在「拖完滑块立刻关窗」时，计时器还没到期就被
  // 窗口销毁打断了——正是 P0 那条「关闭窗口时异步保存可能丢配置」。
  if (runtime.configSaveTimer !== null) {
    clearTimeout(runtime.configSaveTimer);
    runtime.configSaveTimer = null;
  }

  const rollback = runtime.pendingConfigBefore;
  runtime.pendingConfig = null;
  runtime.pendingConfigBefore = null;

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
  const latest = useApp.getState().config;
  if (!latest) {
    resolveScheduled();
    return;
  }
  const toSave: Config = structuredClone(latest);
  toSave.ui = normalizeAppearance(toSave.ui);

  // 每批只唤醒自己的调用方，不能提前结束下一批的 await。
  const resolvers = runtime.scheduledResolvers.splice(0);
  runtime.configSaveFlight = Promise.resolve().then(async () => {
    try {
      await api.saveConfig(toSave);
      runtime.lastConfigSaveError = null;
      runtime.failedConfig = null;
      const enabled = new Map(toSave.sources?.map((source) => [source.id, source.enabled]));
      useApp.setState((state) => ({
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
        if (runtime.pendingConfigBefore) {
          runtime.pendingConfigBefore = replayConfigChanges(latest, rollback, runtime.pendingConfigBefore) as Config;
        }
      }
      useApp.setState((state) => ({
        config: rollback && !runtime.pendingConfig && state.config
          ? replayConfigChanges(latest, rollback, state.config) as Config
          : state.config,
        configError: detail,
      }));
    } finally {
      runtime.configSaveFlight = null;
      for (const resolve of resolvers) resolve();
    }
  });
  await runtime.configSaveFlight;
  // 关闭拦截等待的是整个队列清空，不只是当前这一批。
  if (runtime.pendingConfig) await flushConfigSave();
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
  return { hasPending: runtime.scaleApplications.size > 0 || runtime.pendingConfig !== null || runtime.configSaveFlight !== null || runtime.backgroundSaveFlight !== null || runtime.backgroundFileFlight !== null || runtime.backgroundWaiting.size > 0, error: runtime.lastConfigSaveError };
}

/** 清掉失败记录。用户明确选择「不保存直接关」时调 */
export function clearConfigSaveError(): void {
  runtime.lastConfigSaveError = null;
  runtime.failedConfig = null;
}

// 关闭窗口前把还没落到磁盘的配置冲一次。
//
// ⚠ 这里只是**兜底**，不是主路径。`beforeunload` 里调异步函数，窗口不会
// 等 Promise 完成——300ms 合并窗口内的修改仍可能丢。
// 真正的保障在 App.tsx 里：拦 Tauri 的 CloseRequested，await 完才放行。
// 保留这一句是因为浏览器预览模式（`npm run dev`）没有 Tauri 关闭事件。
if (typeof window !== "undefined") {
  window.addEventListener("beforeunload", () => {
    void flushConfigSave();
  });
}

/**
 * 推一条通知。
 *
 * 三条规则集中在这里，调用点不必各自判断：
 * 1. 超过上限就挤掉最旧的（用户刚看到的那几条保留）；
 * 2. 成功通知 3 秒自动消失，**错误不自动消失**；
 * 3. 同样的文案不重复堆叠——连续点十次「打开目录」失败，
 *    不该刷出十条一模一样的提示，那会把界面变成公告板。
 */
function pushNotice(
  set: (fn: (s: AppState) => Partial<AppState>) => void,
  input: Omit<Notice, "id">,
) {
  const id = ++runtime.noticeSeq;

  set((s) => {
    // 同文案同级别已经在显示：只保留新的那条（相当于「刷新」）
    const deduped = s.notices.filter((n) => n.message !== input.message);
    const next = [...deduped, { ...input, id }];

    /*
     * 裁剪时**优先保错误**。
     *
     * 原来是纯 FIFO：连点三次「打开目录」成功（三条成功通知各 3 秒消失），
     * 期间一条「打开失败」的错误会被挤出屏幕——而错误恰恰是唯一
     * 「不自动消失、需要用户反复看」的那一档。不自动消失≠不会被挤掉。
     *
     * 规则：超限时先从 success / warning 里淘汰最旧的；
     * 只有它们都没了（全是 error）才动最旧的 error。
     */
    let trimmed = next;
    while (trimmed.length > NOTICE_LIMIT) {
      const victim = trimmed.findIndex((n) => n.level !== "error");
      trimmed = trimmed.filter((_, i) => i !== (victim === -1 ? 0 : victim));
    }
    return { notices: trimmed };
  });

  if (input.level === "success") {
    setTimeout(() => {
      useApp.getState().dismissNotice(id);
    }, NOTICE_SUCCESS_MS);
  }
}

/**
 * 目录比较用的归一化。
 *
 * 只做两件与平台无关的事：统一分隔符方向、去掉尾部分隔符。
 * **刻意不做**大小写折叠——虽然 Windows 不区分大小写，但用户可能在
 * 大小写敏感的网络盘/挂载点上工作，折叠会把两个不同目录当成同一个，
 * 于是「换了目录却不清旧结果」，正是这个函数要防的问题。
 * 也不做 `..` 解析：那需要文件系统，前端没有。
 */
const normalizeDir = normalizeDirPath;

/** 把任务状态推进到「成功」并带上最终计数 */
function taskSuccess(done: number, total: number, stage: string): TaskState {  return {
    status: "success",
    stage,
    percent: 100,
    current: null,
    error: null,
    retryable: false,
    logPath: null,
    done,
    total,
  };
}

/** 把任务状态推进到「失败」。`retryable` 决定界面给不给重试按钮 */
function taskFailed(
  stage: string,
  error: string,
  opts: { retryable?: boolean; logPath?: string | null; done?: number; total?: number } = {},
): TaskState {
  return {
    status: "failed",
    stage,
    percent: null,
    current: null,
    error,
    retryable: opts.retryable ?? true,
    logPath: opts.logPath ?? null,
    done: opts.done ?? 0,
    total: opts.total ?? 0,
  };
}

/** 把任务状态推进到「已取消」，保留已处理数量用于告知「做到哪了」 */
function taskCancelled(done: number, total: number, stage: string): TaskState {
  return {
    status: "cancelled",
    stage,
    percent: null,
    current: null,
    error: null,
    retryable: true,
    logPath: null,
    done,
    total,
  };
}

/** 构造一个空汇总。局部重扫合并时作为找不到旧汇总时的兜底 */
function emptySummary(): ScanSummary {
  return {
    total: 0,
    both_sides: 0,
    display_only: 0,
    server_optional: 0,
    unresolved: 0,
    contested: 0,
    damaged: 0,
    elapsed_ms: 0,
  };
}

/** 应用主题到 DOM。单独抽出来，组件里不必重复这段 */function applyTheme(theme: Theme) {
  const root = document.documentElement;
  if (theme === "light") {
    root.classList.add("light");
  } else {
    root.classList.remove("light");
  }

  // 让**原生标题栏**跟着切换。
  //
  // 不做这一步的话，`tauri.conf.json` 里写死的 `theme: "Dark"` 会一直生效：
  // 用户切到浅色模式后，窗口内容是浅色的，而最顶部那条标题栏仍是黑的——
  // 浅色模式下唯一一块漏出来的深色，而且位置最显眼。
  //
  // 必须包在 try/catch 里：`npm run dev` 直接在浏览器打开时没有 Tauri 运行时，
  // 这个 API 不存在，不兜住会让整个界面白屏。
  // 用动态 import 而不是顶层 import，同样是为了浏览器预览环境不报错。
  void (async () => {
    try {
      const { getCurrentWindow } = await import("@tauri-apps/api/window");
      await getCurrentWindow().setTheme(theme === "light" ? "light" : "dark");
    } catch {
      // 浏览器预览、或该平台不支持设置标题栏主题——都不该影响界面本身
    }
  })();
}

/** 兼容字段只接受固定毛玻璃；不影响皮肤、缩放和壁纸显示参数。 */
function normalizeBackground(bg: BackgroundConfig): BackgroundConfig {
  return { ...bg, blur: 0.12, card_opacity: 0.62 };
}

function normalizeAppearance(ui: UiConfig): UiConfig {
  return { ...ui, material: "frosted", glass: true, lightweight: false, background: normalizeBackground(ui.background) };
}

function applyDensity(_density: Density) {
  const root = document.documentElement;
  root.classList.remove("density-comfortable", "density-compact");
  root.classList.add("density-compact");
}

/** 皮肤作用于整个窗口，材质始终固定为毛玻璃。 */
function applyAppearance(skin: Skin): void {
  const root = document.documentElement;
  root.dataset.skin = skin;
  root.dataset.material = "frosted";
  root.classList.add("panel-glass");
  delete root.dataset.lightweight;
  root.classList.remove("style-glass", "style-refined");
}

/**
 * 把自适应配色令牌注入为行内 CSS 变量。
 *
 * ── 为什么是「覆盖层」而不是「替换」 ──
 *
 * 这些变量是**行内样式**，优先级高于 `styles.css` 里任何选择器
 * （包括 `html.light` / `html.style-glass` 那些）。
 * 也就是说：注入了就覆盖，移除就自动回到静态默认值。
 *
 * 于是三条回落路径全都不需要额外代码：
 * 没设背景图 / 取色失败 / 用户关掉自适应 —— 只要不注入即可。
 *
 * ⚠ 传 `null` 时必须**逐个 removeProperty**，不能只清 `--color-brand` 之类：
 * 少清一个，那个令牌就会一直停在上一张图的颜色上，
 * 表现为「换了背景图，按钮变色了但边框还是旧颜色」。
 *
 * ⚠ 这里注入的是 `--color-*` 这类**语义令牌本身**，不是另造一套 `--adaptive-*`。
 * 后者会导致组件必须同时写两套变量，且改一处漏一处。
 */
function applyPalette(tokens: PaletteTokens | null) {
  const root = document.documentElement;

  /** 令牌 → CSS 变量名。字段与 Rust `PaletteTokens` 逐字对应 */
  const mapping: [keyof PaletteTokens, string][] = [
    ["brand", "--color-brand"],
    ["brandSolid", "--color-brand-solid"],
    ["brandHover", "--color-brand-hover"],
    ["brandDim", "--color-brand-dim"],
    ["canvas", "--color-canvas"],
    ["surface", "--color-surface"],
    ["surfaceRaised", "--color-surface-raised"],
    ["line", "--color-line"],
  ];

  for (const [key, cssVar] of mapping) {
    if (tokens) {
      root.style.setProperty(cssVar, tokens[key]);
    } else {
      root.style.removeProperty(cssVar);
    }
  }

  /*
   * ⚠⚠ 第十四轮：**不再注入任何表面色（tint）。** ⚠⚠
   *
   * 上一版在这里按壁纸取到的色相重算 `--surface-tint` / `--card-tint` /
   * `--chrome-tint`，让三层表面各差一档明度。那在「多层表面」的方案下
   * 是必要的，但现在表面收敛成**一个色**，且这个色是用户明确选定的
   * `rgb(52 54 57)`——它不该再被壁纸的色相拉走。
   *
   * 表面色不能同时由样式表与运行时分别计算：
   * 一半的色值在 CSS、一半在 JS 运行时注入，从源码完全看不出来，
   * 表现是「面板暖灰、卡片偏蓝紫，混在一起发脏」。
   * 现在表面色只由 `styles.css` 的 `--surface-rgb` 一处定义，
   * 这里只负责撤回历史遗留的行内值。
   *
   * ⚠ 保留 `removeProperty`：老版本的运行态可能还挂着这些行内变量，
   * 不清会让「统一表面」在升级后的一段时间内失效。
   */
  root.style.removeProperty("--surface-tint");
  root.style.removeProperty("--card-tint");
  root.style.removeProperty("--chrome-tint");

  if (tokens) {
    const soft = withAlpha(tokens.brand, "0.12");
    if (soft) root.style.setProperty("--color-brand-soft", soft);
  } else {
    root.style.removeProperty("--color-brand-soft");
  }
}

/**
 * 把 `#RRGGBB` 转成 `rgb(r g b / <alpha>)`。
 *
 * `alpha` 允许传表达式（例如 `calc(var(--app-card-opacity, 0.62) * 1.15)`），
 * 因为 `rgb()` 的 alpha 位置接受 `<alpha-value>`，`calc()` 是合法值。
 *
 * 返回 null 表示输入不是预期的十六进制形态——**不要静默兜底成黑色**，
 * 那会让「令牌值异常」看起来像「界面变黑」，排查方向完全跑偏。
 * 调用方拿到 null 时跳过这次设置，让 CSS 回落到静态令牌。
 */
function withAlpha(hex: string, alpha: string): string | null {
  const m = /^#([0-9a-fA-F]{6})$/.exec(hex.trim());
  const body = m?.[1];
  if (!body) return null;
  const r = parseInt(body.slice(0, 2), 16);
  const g = parseInt(body.slice(2, 4), 16);
  const b = parseInt(body.slice(4, 6), 16);
  return `rgb(${r} ${g} ${b} / ${alpha})`;
}

/**
 * 把自适应文字色写到根元素上。
 *
 * ── 为什么需要这一层 ──
 *
 * 静态令牌（`--color-ink*`）是按**实色面板**算的：文字压 `#343639`。
 * 背景图一透出，实际基底变成壁纸，那套值就不再成立。实测：
 * 页面标题 3.18:1、说明文字 3.47:1，都低于 AA 的 4.5。
 *
 * 而 `npm run check:contrast` 依然全绿——它测的底是 `#343639`，
 * **不是用户看到的底**。这是「背景修好了但还是看不清」的结构性原因。
 *
 * ── 做法 ──
 *
 * 后端按窗口切三块（侧栏 / 顶栏 / 内容区）分别取样壁纸，
 * 每块算「浅色字 vs 深色字」哪个对比度高，再汇总成一套。
 * 这里只负责写变量，`styles.css` 里 `--color-ink*` 引用它们。
 *
 * `null` 表示没有结论（没背景图 / 实色主题 / 解码失败）——
 * 清空覆盖，回落到静态令牌。**这不是错误**，不该弹提示。
 */
function applyAdaptiveText(t: api.AdaptiveText | null) {
  const root = document.documentElement;
  const props = ["--app-ink", "--app-ink-muted", "--app-ink-faint"] as const;

  if (!t) {
    for (const p of props) root.style.removeProperty(p);
    delete root.dataset.globalInk;
    root.classList.remove("adaptive-text", "ink-contrast-low");
    return;
  }

  // 三个值都必须是合法 `#RRGGBB`，否则跳过那一个让 CSS 回落。
  // ⚠ 不要在这里做「不合法就填黑色」的兜底：那会让「令牌异常」
  // 看起来像「界面文字变黑」，排查方向完全跑偏。
  const set = (prop: string, hex: string) => {
    if (/^#[0-9a-fA-F]{6}$/.test(hex)) {
      root.style.setProperty(prop, hex);
    } else {
      root.style.removeProperty(prop);
    }
  };

  set("--app-ink", t.ink);
  set("--app-ink-muted", t.inkMuted);
  set("--app-ink-faint", t.inkFaint);

  // `adaptive-text` 这个类供 CSS 判断「自适应已生效」，
  // 用于关掉那些只在静态令牌下才成立的硬编码色。
  root.classList.add("adaptive-text");
  root.dataset.globalInk = t.tone === "on-light" ? "black" : "white";
  // `ink-contrast-low` 让界面能提示「这张壁纸怎么调都吃力」。
  root.classList.toggle("ink-contrast-low", !t.meetsAa);
}

/**
 * 应用背景图到 DOM。
 *
 * 图片地址由后端给（走 `bg://` 协议），这里只负责写 CSS 变量，
 * 具体怎么铺、压暗多少、模糊多少由样式层决定。
 *
 * `url` 为 null 时清空——包括「关掉背景」和「文件没了」两种情况。
 *
 * ── 五个变量各管什么 ──
 *
 * | 变量 | 作用 |
 * |---|---|
 * | `--app-bg-image` | 图片地址 |
 * | `--app-bg-size` / `--app-bg-repeat` | 铺排方式 |
 * | `--app-bg-dim` | 图上压暗遮罩的浓度 |
 * | `--app-bg-opacity` | **图片自身**的不透明度 |
 * | `--app-bg-blur` | **图片自身**的高斯模糊半径 |
 *
 * 卡片不透明度与磨砂始终写入固定值，不随壁纸参数或旧配置变化。
 */
function applyBackground(
  url: string | null,
  bg: BackgroundConfig | undefined,
) {
  const root = document.documentElement;
  root.style.setProperty("--app-card-opacity", "0.62");
  root.style.setProperty("--user-blur", "2.40px");

  if (!url) {
    root.classList.remove("has-bg");
    root.style.removeProperty("--app-bg-image");
    return;
  }

  root.classList.add("has-bg");
  // 用 CSS.escape 不适用于 url()，这里用引号包住并转义内部的引号与反斜杠
  const safe = url.replace(/["\\]/g, "\\$&");
  root.style.setProperty("--app-bg-image", `url("${safe}")`);

  const fit = bg?.fit ?? "cover";
  const size =
    fit === "tile" ? "auto" : fit === "contain" ? "contain" : fit === "stretch" ? "100% 100%" : "cover";
  root.style.setProperty("--app-bg-size", size);
  root.style.setProperty("--app-bg-repeat", fit === "tile" ? "repeat" : "no-repeat");

  // 三个 0–1 的参数都在后端夹过一次，这里再兜一层：
  // 配置是可手改的文件，写进 2 或 -1 会让 CSS 变量变成非法值。
  const clamp01 = (v: number | undefined, fallback: number) =>
    typeof v === "number" && Number.isFinite(v)
      ? Math.min(1, Math.max(0, v))
      : fallback;

  root.style.setProperty("--app-bg-dim", String(clamp01(bg?.dim, 0.10)));

  // 图片自身不透明度。
  //
  // ⚠ 允许 0：等于「关掉背景」，是合法诉求（用户想看纯色界面）。
  // 卡片不透明度独立固定，不随图片隐藏而变化。
  const opacity = clamp01(bg?.opacity, 1);
  root.style.setProperty("--app-bg-opacity", String(opacity));

  // 背景图自身的高斯模糊。上限取 40px：
  // 再高在 4K 壁纸上会明显拖慢首帧，观感也不再提升。
  const backdropBlur = clamp01(bg?.backdrop_blur, 0);
  root.style.setProperty("--app-bg-blur", `${Math.round(backdropBlur * 40)}px`);
}

function cancelledPackBeforeStart(): PackImportFailure {
  return { message: t("packImport.cancelled"), retryable: true, cancelled: true,
    workspace: null, completed: 0, total: 0, reused: 0 };
}

async function loadImportedInstance(result: PackImportResult): Promise<void> {
  const state = useApp.getState();
  if (state.importResult !== result || state.importInstance.status !== "loading") return;
  try {
    await state.probeClient(result.instance_root, false, result);
  } catch (reason) {
    const current = useApp.getState();
    if (current.importResult === result && current.importInstance.status === "loading") {
      useApp.setState({ importBusy: false, importInstance: { status: "failed", error: formatUserError(reason) } });
    }
  } finally {
    const current = useApp.getState();
    if (current.importResult === result && current.importInstance.status === "loading") {
      useApp.setState({ importBusy: false, importInstance: { status: "failed", error: t("packImport.loadNotSelected") } });
    }
  }
}

/** 两种扫描共用订阅、轮次隔离、早到取消与收尾，结果发布由调用方决定。 */
function createScanSession(token: number, recheck: boolean, onRow?: (index: number, profile: ModProfile) => void, onDispose?: () => void) {
  let progress: ReturnType<typeof createScanProgress>;
  let run = 0;
  const previousRun = useApp.getState().scanEventRunId;
  const readRows = new Map<number, boolean>();
  let pending = 0;
  let closed = false;
  const listeners = new Set<() => void>();
  const current = () => !closed && token === runtime.scanToken;
  const accepts = (runId: number) => {
    if (runtime.scanStarting || !current() || runId <= previousRun || (run !== 0 && runId !== run)) return false;
    if (run === 0) {
      run = runId;
      useApp.setState({ scanEventRunId: runId });
    }
    return true;
  };
  const ready = () => {
    runtime.scanReady = true;
    if (useApp.getState().scanTask.status === "cancelling") void useApp.getState().dispatchScanCancel();
  };
  const progressBatch = createScanProgressBatch<{
    stage: ScanStage;
    next: NonNullable<ReturnType<ReturnType<typeof createScanProgress>["update"]>>;
    text: string;
  }>((item) => {
    if (item.stage.kind === "copying-output" && (useApp.getState().scanTask.status === "cancelling" || runtime.scanCancelSent)) {
      useApp.getState().warnTask(`scan-late-${token}`, "scan", t("task.warning.cancelTooLate"), "cancelFailed");
    }
    useApp.setState((s) => {
      const cancelling = s.scanTask.status === "cancelling" && item.stage.kind !== "copying-output";
      return {
        stage: item.next.description,
        progressText: item.text,
        progressPercent: item.next.percent,
        scanRead: item.next.read,
        scanEta: item.next.eta,
        scanTask: {
          ...s.scanTask,
          status: cancelling ? "cancelling" : "running",
          stage: cancelling ? t("task.cancelling") : item.text,
          percent: item.next.percent,
          done: item.next.done,
          total: item.next.total,
        },
      };
    });
  });
  const dispose = () => {
    if (closed) return;
    closed = true;
    onDispose?.();
    progressBatch.dispose();
    for (const unlisten of listeners) unlisten();
    listeners.clear();
    if (runtime.disposeScanEvents === dispose) runtime.disposeScanEvents = null;
  };
  const register = async (subscription: Promise<() => void>) => {
    const unlisten = await subscription;
    if (!current()) unlisten();
    else listeners.add(unlisten);
  };
  runtime.disposeScanEvents?.();
  runtime.disposeScanEvents = dispose;
  return {
    current,
    dispose,
    finish(runId: number) {
      dispose();
      useApp.setState((s) => ({ scanEventRunId: Math.max(s.scanEventRunId, runId) }));
      return progress;
    },
    close() {
      if (token === runtime.scanToken) runtime.scanStarting = false;
      dispose();
    },
    async subscribe() {
      // 后端从持久配置读取来源和扫描设置；刚调整后立即扫描时，先等待防抖写入完成。
      if (pendingSaveState().hasPending) {
        await flushConfigSave();
        if (!current()) return false;
        if (runtime.lastConfigSaveError) throw new Error(t("error.saveFailed", { detail: runtime.lastConfigSaveError }));
      }
      const mayGoOnline = useApp.getState().config?.sources?.some((source) => source.enabled && source.id !== "builtin-client-list") ?? true;
      progress = createScanProgress(mayGoOnline, recheck && mayGoOnline);
      await register(api.onScanProgress((p) => {
        if (!accepts(p.run_id)) return;
        if (p.stage.kind === "copying-output") runtime.scanReady = true;
        else ready();
        const next = progress.update(p.stage, performance.now());
        if (!next) return;
        progressBatch.push({ stage: p.stage, next, text: api.describeStage(next.description) });
      }));
      if (!current()) return false;
      await register(api.onScanRow((p) => {
        if (!accepts(p.run_id)) return;
        ready();
        if (Number.isSafeInteger(p.index) && p.index >= 0 && p.index < p.total) {
          const unresolved = p.profile.verdict.requirement === "unresolved";
          const previous = readRows.get(p.index);
          if (previous !== unresolved) {
            pending += Number(unresolved) - Number(previous === true);
            readRows.set(p.index, unresolved);
            if (useApp.getState().scanPending !== pending) useApp.setState({ scanPending: pending });
          }
        }
        onRow?.(p.index, p.profile);
      }));
      if (!current()) return false;
      if (useApp.getState().scanTask.status === "cancelling") {
        useApp.getState().warnTask(`scan-${token}`, "scan", t("task.warning.cancelled"), "cancelled");
        useApp.setState({ scanning: false, scanTask: taskCancelled(0, 0, t("task.warning.cancelled")) });
        return false;
      }
      runtime.scanStarting = false;
      return true;
    },
    fail(error: unknown) {
      if (token !== runtime.scanToken) return;
      const detail = formatUserError(error);
      useApp.getState().warnTask(`scan-${token}`, "scan", detail);
      useApp.setState((s) => ({
        scanning: false,
        scanError: detail,
        progressText: "",
        progressPercent: null,
        scanEta: null,
        scanTask: taskFailed(t("task.scanTitle"), detail, {
          retryable: true, done: s.scanRead, total: progress?.fileCount ?? 0,
        }),
      }));
    },
  };
}

export const useApp = create<AppState>((set, get) => ({
  appInfo: null,
  config: null,
  sources: [],
  loadingConfig: true,
  configError: null,

  notices: [],
  notify: {
    // 三个级别只在「是否自动消失」与配色上不同。
    // 错误不自动消失是刻意的：用户需要一个能反复看的原因，
    // 尤其是「打开文件夹失败」「复制失败」这种要照做的提示。
    success: (message, action) =>
      pushNotice(set, { level: "success", message, action }),
    warning: (message, action) =>
      pushNotice(set, { level: "warning", message, action }),
    error: (message, action) =>
      pushNotice(set, { level: "error", message, action }),
  },
  dismissNotice: (id) =>
    set((s) => ({ notices: s.notices.filter((n) => n.id !== id) })),

  taskWarnings: [],
  taskWarningSeen: [],
  taskWarningDetails: {},
  warnTask: (key, kind, detail, outcome = "failed") => set((s) => {
    const previous = s.taskWarningDetails[key];
    if (previous === detail) return {};
    const existing = s.taskWarnings.find((warning) => warning.key === key);
    const updated = existing
      ? s.taskWarnings.map((warning) => warning.key === key ? { ...warning, detail, outcome } : warning)
      : [...s.taskWarnings, { key, kind, detail, outcome }];
    return {
      taskWarningSeen: s.taskWarningSeen.includes(key) ? s.taskWarningSeen : [...s.taskWarningSeen, key],
      taskWarningDetails: { ...s.taskWarningDetails, [key]: detail },
      taskWarnings: updated,
    };
  }),
  acknowledgeTaskWarning: () => set((s) => ({ taskWarnings: s.taskWarnings.slice(1) })),
  scanTask: idleTask(),
  buildTask: idleTask(),
  applyTask: idleTask(),

  scanning: false,
  clearingResult: false,
  stage: null,
  progressText: "",
  progressPercent: null,
  scanRead: 0,
  scanPending: null,
  scanEta: null,
  scanEventRunId: 0,
  live: [],
  result: null,
  scanError: null,
  selectedDir: "",
  restored: false,
  baselineProfiles: [],

  outputPreview: null,
  outputReport: null,
  lastApplyTargets: null,

  classifyLog: [],
  classifyLogDropped: 0,
  classifyLogDroppedAtLeast: false,


  clientInstance: null,
  importBusy: false,
  importTask: idleTask(),
  importResult: null,
  importError: null,
  importArchivePath: null,
  importInstance: { status: "idle" },
  importCancelError: null,
  clientSwitched: false,
  javaRuntimes: [],
  javaScanned: false,
  javaLoading: false,
  javaPath: "",
  building: false,
  buildStageText: "",
  buildPercent: null,
  buildResult: null,
  buildError: null,
  buildFailureDir: null,
  launchRepair: null,

  selfCheck: null,

  backgroundUrl: null,
  palette: null,
  paletteMode: "auto",
  paletteSource: "default",
  customPaletteHex: null,
  adaptiveText: null,

  module: "classify",
  classifyTab: "flow",
  settingsTab: "sources",
  filter: "all",
  search: "",
  inspectingId: null,
  showWizard: false,

  async init() {
    if (runtime.initFlight) return runtime.initFlight;
    const before = get();
    const token = runtime.scanToken;
    const flight = (async () => {
      set({ loadingConfig: true, configError: null });
      try {
        const history = before.config === null
          ? api.loadLastResult().then((last) => ({ last, error: null }), (error: unknown) => ({ last: null, error: formatUserError(error) }))
          : null;
        const [info, view] = await Promise.all([api.getAppInfo(), api.loadConfig()]);
        // 重试期间的新配置修改优先，不用迟到的整份配置覆盖用户输入。
        if (get().config !== before.config) return;

        view.config.ui = normalizeAppearance(view.config.ui);
        applyTheme(view.config.ui.theme);
        applyDensity(view.config.ui.density);
        applyCompactLayout(view.config.ui.compact_layout ?? true);
        applyAppearance(view.config.ui.skin);
        try {
          await applyTrackedUiScale(view.config.ui.scale_percent);
        } catch (error) {
          get().notify.error(t("ap.scale.failed", { detail: formatUserError(error) }));
        }
        // 缩放等待期间的配置更改优先，不能被旧初始化快照覆盖。
        if (get().config !== before.config) return;

        const restoreDir = before.config === null && token === runtime.scanToken &&
          get().selectedDir === before.selectedDir && !get().scanning && !get().clearingResult;
        const selectedDir = restoreDir ? view.config.paths.last_mods_dir ?? "" : get().selectedDir;
        set({
          appInfo: info,
          config: view.config,
          sources: view.sources,
          selectedDir,
          showWizard: !view.config.ui.first_run_done,
          loadingConfig: false,
        });
        if (restoreDir && history) void history.then(({ last, error }) => {
          const current = get();
          if (token !== runtime.scanToken || current.selectedDir !== selectedDir || current.scanning ||
              current.clearingResult || current.config?.overrides !== view.config.overrides ||
              current.result !== before.result) return;
          if (error !== null) {
            current.notify.warning(t("history.loadFailed", { detail: error }));
            return;
          }
          if (!last) return;
          const profiles = last.profiles;
          set({
            result: { ...last, profiles, summary: recountAll(profiles, last.summary) },
            live: profiles,
            baselineProfiles: automaticBaselines(profiles),
            restored: true,
          });
          for (const warning of last.warnings ?? []) current.notify.warning(warning);
        });

        // 静态皮肤已应用，先释放可操作首屏；可选壁纸、取色与文字色不阻塞窗口显示。
        // 延后到本轮同步收尾之后启动，refreshBackground 仍使用 bgSeq 隔离旧请求。
        void Promise.resolve().then(() => get().refreshBackground()).catch((error: unknown) => {
          console.warn("[init] 准备可选背景失败：", error);
        });
      } catch (error) {
        set({ configError: error instanceof Error ? error.message : String(error) });
      } finally {
        // 配置或可选外观读取失败也必须释放首屏，供用户查看原因并重试。
        set({ loadingConfig: false });
      }
    })();
    runtime.initFlight = flight;
    try {
      await flight;
    } finally {
      if (runtime.initFlight === flight) runtime.initFlight = null;
    }
  },

  setModule: (module) => set({ module }),
  setClassifyTab: (classifyTab) => set({ classifyTab }),
  setSettingsTab: (settingsTab) => set({ settingsTab }),
  setFilter: (filter) => set({ filter }),
  setSearch: (search) => set({ search }),

  setSelectedDir: (selectedDir) => {
    if (get().scanning) {
      get().notify.warning(t("task.warning.scanBusy"));
      return;
    }
    const prev = get().selectedDir;

    /*
     * 同一路径不触发清空。
     *
     * 用户可能只是想再确认一次路径、或从拖放/浏览两条路选到同一个目录；
     * 每选一次就把结果清掉，等于「点一下就丢一次扫描成果」。
     * 归一化尾部分隔符再比：`D:\a\mods` 与 `D:\a\mods\` 是同一个目录。
     */
    if (normalizeDir(prev) === normalizeDir(selectedDir)) {
      set({ selectedDir });
      return;
    }

    /*
     * 换目录：把与**那一次扫描**绑定的状态一起清掉。
     *
     * 不清的后果是「新目录 + 旧结果」同时在场，而两者在界面上长得一样：
     * 统计卡、表格、完成提示、导出、落地预览全都还是上一个目录的。
     * 用户没有别的线索能分辨，只能靠记忆——这比「结果被清掉」更危险，
     * 因为他可能据此导出一份错的报告。
     *
     * ⚠⚠ **必须同时让在途的那一轮作废。** ⚠⚠
     *
     * 只清状态是不够的：`runScan` 里的 `isCurrent` 靠 `scanToken` 判断，
     * 不清 token 的话，旧目录那一轮仍在跑，进度事件继续往 `live` 里写，
     * `startScan` 返回时 `myToken === scanToken` 依然成立，于是
     * **旧目录的完整结果被写进新目录的界面**。用户看到顶栏是新路径、
     * 表格是旧数据，几分钟后点「开始分类」才发现扫的是新的。
     *
     * 顶栏的选目录按钮在扫描中是禁用的，但**拖放入口没有禁用**——
     * 这是唯一可达的路径，也是这条缺陷真实存在的原因。
     */
    runtime.scanToken += 1;
    runtime.disposeScanEvents?.();
    runtime.disposeScanEvents = null;

    set({
      selectedDir,
      ...(get().module === "classify" && (get().classifyTab === "results" || get().classifyTab === "pick")
        ? { classifyTab: "flow" as const }
        : {}),
      result: null,
      live: [],
      baselineProfiles: [],
      restored: false,
      inspectingId: null,
      outputPreview: null,
      outputReport: null,
      lastApplyTargets: null,
      scanError: null,
      // 在途的那一轮已经作废：界面不能继续显示「正在扫描」，
      // 否则它会永远停在那个状态（token 变了，没人再把它设回 false）
      scanning: false,
      // 任务条也复位：上一轮的失败/取消提示属于旧目录
      scanTask: idleTask(),
      progressText: "",
      progressPercent: null,
      scanRead: 0,
      scanPending: null,
      scanEta: null,
      stage: null,
    });
  },
  setJavaPath: (javaPath) => {
    runtime.javaSelectionSeq += 1;
    set({ javaPath });
  },
  inspect: (inspectingId) => set({ inspectingId }),
  dismissClientSwitched: () => set({ clientSwitched: false }),

  async dismissWizard() {
    set({ showWizard: false });
    await get().patchConfig((c) => {
      c.ui.first_run_done = true;
    });
  },

  /**
   * 只重算自适应文字色，不碰背景图与品牌色。
   *
   * 切主题、改压暗/卡片浓度之后都要走这条路：那几项都会改变壁纸的
   * **合成基底**，而 `--app-ink*` 是按合成基底解出来的。
   * 不重算的后果是「界面换了主题，字还是按旧主题算的颜色」——
   * 深色壁纸切浅色主题时就是白底白字。
   */
  async refreshAdaptiveTextOnly() {
    if (!api.IN_TAURI || isVisualPaused()) return;
    /*
     * ⚠ **必须自增 `bgSeq`，不能只读快照。**
     *
     * 这个函数与 `refreshBackground` 共用同一个序号，用来丢弃过期结果。
     * 如果这里只读不自增，那么「改背景参数（在途）→ 立刻切主题」时两边
     * 拿到的是**同一个序号**，两个 `get_adaptive_text` 都能通过
     * `seq === bgSeq` 的检查，谁后返回谁覆盖——终态文字色取决于网络顺序。
     * 快速连切两次主题同理：两次都不自增，两个结果都写。
     *
     * 自增之后，每次调用都是一轮新世代，在途的旧请求会被自己那句
     * `seq !== bgSeq` 挡掉。
     */
    const seq = ++runtime.bgSeq;
    if (!get().config?.ui.glass) {
      applyAdaptiveText(null);
      set({ adaptiveText: null });
      return;
    }
    try {
      if (isVisualPaused()) return;
      const ink = await api.getAdaptiveText();
      if (seq !== runtime.bgSeq || isVisualPaused()) return;
      applyAdaptiveText(ink);
      set({ adaptiveText: ink });
    } catch {
      // 取不到结论就回落静态令牌——这是正常路径，不是错误
      if (seq === runtime.bgSeq && !isVisualPaused()) {
        applyAdaptiveText(null);
        set({ adaptiveText: null });
      }
    }
  },

  async setDensity(_density) {
    const density: Density = "compact";
    runtime.appearanceEditSeq.density += 1;
    applyDensity(density);
    set((s) => ({
      config: s.config ? { ...s.config, ui: { ...s.config.ui, density } } : null,
    }));
    await get().patchConfig((c) => {
      c.ui.density = density;
    });
  },

  async setSkin(skin) {
    runtime.appearanceEditSeq.skin += 1;
    runtime.appearanceEditSeq.theme += 1;
    const cur = get().config;
    if (!cur) return;
    /*
     * 皮肤自带明暗归属，切皮肤时把主题一起拨过去。
     *
     * ⚠ 这里**必须**同步 `theme`，否则会得到一套自相矛盾的界面：
     * 选了浅色皮肤而 `theme` 还停在深色，
     * 标题栏明暗判定、弹层字色、背景压暗遮罩全按深色走——
     * 表现为「内容区是浅的，顶部那条和弹窗却是深的」。
     *
     * 顺序：先让 DOM 换肤（视觉立刻变），再落盘，最后按新主题重算
     * 壁纸文字。重算必须在落盘之后：`get_adaptive_text` 读的是
     * 后端那份配置，顺序反了会按旧主题解出字色。
     */
    const light = isLightSkin(skin);
    const nextTheme: Theme = light ? "light" : "dark";
    const seq = ++runtime.bgSeq;

    applyTheme(nextTheme);
    applyAppearance(skin);
    const automaticPalette = get().paletteMode === "auto";
    if (automaticPalette) {
      ++runtime.paletteSeq;
      applyPalette(null);
    }
    applyAdaptiveText(null);
    /*
     * ⚠⚠ 这里**不能**先 `set({ config })` 写乐观值。 ⚠⚠
     *
     * `patchConfig` 用 `const before = get().config` 记录「回滚前值」，
     * 并在写盘失败时回滚到它。若我们在调用它之前就把新皮肤写进 config，
     * 那么 `before` 拿到的**已经是新值**——失败回滚会「回滚到自己」，
     * 界面停在保存失败的那个皮肤上，而错误提示说保存失败。
     *
     * 正确做法：DOM 立刻改（视觉上立即生效），config 状态交给
     * `patchConfig` 内部那句 `set({ config: next })`——它是同步的，
     * 所以「立即生效」并不依赖我们提前写状态。
     */
    set(automaticPalette ? { palette: null, paletteSource: "default", adaptiveText: null } : { adaptiveText: null });

    await get().patchConfig((c) => {
      c.ui.skin = skin;
      c.ui.theme = nextTheme;
    });
    if (seq !== runtime.bgSeq || isVisualPaused()) return;

    // 保存失败可能回滚配置，DOM 必须跟随实际留下的值
    const kept = get().config?.ui;
    applyTheme(kept?.theme ?? nextTheme);
    applyAppearance(kept?.skin ?? skin);
    await get().refreshAdaptiveTextOnly();
  },

  async setCompactLayout(compact) {
    await get().setUiScale(DEFAULT_UI_SCALE, compact);
  },

  async setUiScale(percent, compactLayout) {
    if (!get().config) return;
    const version = ++runtime.appearanceEditSeq.scale;
    const next = normalizeUiScale(percent);
    // 原生拒绝或失败时不保存尚未生效的选择。
    try {
      await applyTrackedUiScale(next);
    } catch (error) {
      if (version === runtime.appearanceEditSeq.scale) {
        await applyTrackedUiScale(get().config?.ui.scale_percent).catch(() => {});
      }
      throw error;
    }
    if (version !== runtime.appearanceEditSeq.scale) return;
    if (compactLayout !== undefined) applyCompactLayout(compactLayout);
    await get().patchConfig((c) => {
      c.ui.scale_percent = next;
      if (compactLayout !== undefined) c.ui.compact_layout = compactLayout;
    });
    // 布局同步只读取最新配置；即使缩放请求过期，也要同步配置回滚后的排版。
    applyCompactLayout(get().config?.ui.compact_layout ?? true);
    // 写盘完成后只按当前保留配置同步原生比例，不使用此动作的旧请求值。
    // 即使请求已过期，也需覆盖旧保存失败后恢复出的比例。
    await applyTrackedUiScale(get().config?.ui.scale_percent);
  },

  /**
   * 恢复默认外观：主题 + 风格 + 背景 + 密度四项一起。
   *
   * 逐个改会让界面连续闪四次（每步都重渲染一遍主题/风格），
   * 所以这里一次性算好新配置、一次性应用、一次性落盘。
   */
  async resetAppearance() {
    if (runtime.configRecovering || runtime.configRecoveryBlocked) return;
    const versions = { ...runtime.appearanceEditSeq };
    const oldPaletteRequest = ++runtime.paletteSeq;
    let preservationSave: Promise<void> | undefined;
    await get().flushConfig();
    await runBackgroundFileOperation(async () => {
      const before = get().config?.ui;
      if (!before) return;
      // 先确认原生默认比例可应用，权限失败时不落盘未生效的默认缩放。
      await applyTrackedUiScale(DEFAULT_UI_SCALE);
      let saved;
      try {
        saved = normalizeAppearance(await api.resetAppearanceConfig());
      } catch (error) {
        await applyTrackedUiScale(get().config?.ui.scale_percent).catch(() => {});
        throw error;
      }
      const current = get().config;
      if (!current) return;
      // 在途期间用户可能更改了其他外观项；这些修改优先于较早的重置。
      const latest = current.ui;
      const ui = {
        ...latest,
        theme: runtime.appearanceEditSeq.theme === versions.theme && latest.theme === before.theme ? saved.theme : latest.theme,
        density: runtime.appearanceEditSeq.density === versions.density && latest.density === before.density ? saved.density : latest.density,
        skin: runtime.appearanceEditSeq.skin === versions.skin && latest.skin === before.skin ? saved.skin : latest.skin,
        material: "frosted" as const,
        glass: true,
        lightweight: false,
        scale_percent: runtime.appearanceEditSeq.scale === versions.scale && latest.scale_percent === before.scale_percent ? normalizeUiScale(saved.scale_percent) : normalizeUiScale(latest.scale_percent),
        compact_layout: runtime.appearanceEditSeq.scale === versions.scale && latest.compact_layout === before.compact_layout ? (saved.compact_layout ?? true) : (latest.compact_layout ?? true),
        background: saved.background,
      };
      if (runtime.failedConfig) runtime.failedConfig.desired = { ...runtime.failedConfig.desired, ui };
      ++runtime.bgSeq;
      applyTheme(ui.theme);
      applyDensity(ui.density);
      applyAppearance(ui.skin);
      applyCompactLayout(ui.compact_layout);
      applyBackground(null, undefined);
      const resetPalette = oldPaletteRequest === runtime.paletteSeq || get().paletteMode === "auto";
      if (resetPalette) {
        ++runtime.paletteSeq;
        applyPalette(null);
      }
      applyAdaptiveText(null);
      set({
        config: { ...current, ui },
        backgroundUrl: null,
        ...(resetPalette ? { palette: null, paletteMode: "auto", paletteSource: "default", customPaletteHex: null } as const : {}),
        adaptiveText: null,
      });
      await applyTrackedUiScale(ui.scale_percent);
      if (ui.theme !== saved.theme || ui.density !== saved.density || ui.skin !== saved.skin ||
          ui.material !== saved.material || ui.glass !== saved.glass || ui.lightweight !== (saved.lightweight ?? false) || ui.scale_percent !== normalizeUiScale(saved.scale_percent) || ui.compact_layout !== (saved.compact_layout ?? true)) {
        preservationSave = get().patchConfig(() => {});
      }
      get().notify.success(t("notice.configSaved"));
    });
    if (preservationSave) await preservationSave;
  },

  setPaletteMode(mode) {
    if (get().paletteMode === mode) return;
    ++runtime.paletteSeq;
    if (mode === "custom") {
      set({ paletteMode: mode });
      return;
    }
    applyPalette(null);
    set({ paletteMode: mode, palette: null, paletteSource: "default", customPaletteHex: null });
    void get().refreshBackground();
  },

  async setCustomPalette(hex) {
    if (get().paletteMode !== "custom") return false;
    const input = hex.trim();
    const seq = ++runtime.paletteSeq;
    const current = () => seq === runtime.paletteSeq && get().paletteMode === "custom";
    let tokens: PaletteTokens | null;
    try {
      tokens = await api.paletteFromAccent(input);
    } catch (error) {
      if (!current()) return false;
      throw error;
    }
    if (!current()) return false;
    if (!tokens) throw new Error(t("ap.palette.applyFailed"));
    applyPalette(tokens);
    set({ palette: tokens, paletteSource: "custom", customPaletteHex: input });
    return true;
  },

  async refreshBackground() {
    if (!api.IN_TAURI || isVisualPaused()) return;
    // 记住这次请求的序号：用户快速连点两下「选图」时，
    // 先发出去的那次可能后返回，把新的覆盖掉。
    const seq = ++runtime.bgSeq;
    try {
      const url = await api.backgroundUrl();
      if (seq !== runtime.bgSeq || isVisualPaused()) return;
      const bg = get().config?.ui.background;
      applyBackground(url, bg);
      set({ backgroundUrl: url });
    } catch {
      // 读背景失败不该打扰用户：回落到底色即可
      if (seq === runtime.bgSeq && !isVisualPaused()) {
        applyBackground(null, undefined);
        set({ backgroundUrl: null });
      }
    }

    /*
     * 自适应配色。
     *
     * ⚠ 放在 `refreshBackground` 里而不是另起一个 effect：
     * 「背景图变了吗」只有这里知道得最准（上面刚拿到新的 url）。
     * 另起一处判断背景状态，就会出现「换了图但配色没跟着换」。
     *
     * ⚠ 先清掉旧配色再取新的：取色要解码 + 聚类（约 100ms），
     * 期间如果旧配色还挂着，用户会看到「新背景 + 旧品牌色」的中间态，
     * 那比直接闪回默认色更别扭。
     */
    if (seq !== runtime.bgSeq || isVisualPaused()) return;
    if (get().paletteMode === "auto") {
      const request = ++runtime.paletteSeq;
      const current = () => request === runtime.paletteSeq && seq === runtime.bgSeq && get().paletteMode === "auto" && !isVisualPaused();
      applyPalette(null);
      set({ palette: null, paletteSource: "default" });
      try {
        const tokens = await api.getAdaptivePalette();
        if (current()) {
          applyPalette(tokens);
          set({ palette: tokens, paletteSource: tokens ? "image" : "default" });
        }
      } catch {
        // 自动取色失败时保留已应用的静态令牌。
      }
    }

    /*
     * 自适应文字色。
     *
     * ⚠ 必须放在「背景图已经确定」之后，且与配色**分开**两段 try：
     * 取色与算文字色是两条独立的链路，一条失败不该拖累另一条。
     *
     * ⚠ 依赖 `applyBackground` 刚刚写入的 `--app-bg-*` 变量吗？不依赖——
     * 后端算合成色时用的是**配置里的参数**，不是 DOM 上的变量。
     * 两条链路各自读同一份配置，所以顺序无关；放在这里只是因为它
     * 同样只在「背景变了」时需要重算。
     */
    try {
      if (seq !== runtime.bgSeq || isVisualPaused()) return;
      const ink = await api.getAdaptiveText();
      if (seq !== runtime.bgSeq || isVisualPaused()) return;
      applyAdaptiveText(ink);
      set({ adaptiveText: ink });
    } catch {
      // 浏览器预览 / 命令未注册 / 无背景图：回落到静态令牌，不打扰用户
      if (seq === runtime.bgSeq && !isVisualPaused()) {
        applyAdaptiveText(null);
        set({ adaptiveText: null });
      }
    }
  },

  async chooseBackground(path) {
    if (runtime.configRecovering || runtime.configRecoveryBlocked) return;
    await get().flushConfig();
    await runBackgroundFileOperation(async () => {
      const bg = normalizeBackground(await api.setBackground(path));
      set((s) => ({
        config: s.config ? { ...s.config, ui: { ...s.config.ui, background: bg } } : null,
      }));
      if (runtime.failedConfig) runtime.failedConfig.desired = {
        ...runtime.failedConfig.desired, ui: { ...runtime.failedConfig.desired.ui, background: bg },
      };
      await get().refreshBackground();
    });
  },

  async updateBackground(patch) {
    if (runtime.backgroundFileFlight) {
      const waiting = runtime.backgroundFileFlight.catch(() => {}).then(() => get().updateBackground(patch));
      runtime.backgroundWaiting.add(waiting);
      try {
        await waiting;
      } finally {
        runtime.backgroundWaiting.delete(waiting);
      }
      return;
    }
    const originalConfig = get().config;
    const cur = originalConfig?.ui.background;
    if (!cur || runtime.configRecovering || runtime.configRecoveryBlocked) return;
    if (!runtime.backgroundSaveFlight) runtime.backgroundSaved = normalizeBackground(cur);
    const retryBackground = runtime.failedConfig
      ? (replayConfigChanges(runtime.failedConfig.before, runtime.failedConfig.desired, originalConfig) as Config).ui.background
      : cur;
    const next = normalizeBackground({ ...retryBackground, ...patch });
    if (runtime.failedConfig) runtime.failedConfig.desired = { ...runtime.failedConfig.desired, ui: { ...runtime.failedConfig.desired.ui, background: next } };
    const seq = ++runtime.backgroundEditSeq;
    ++runtime.bgSeq;
    set((s) => ({
      config: s.config ? { ...s.config, ui: { ...s.config.ui, background: next } } : null,
    }));
    applyBackground(next.enabled ? get().backgroundUrl : null, next);

    const previous = runtime.backgroundSaveFlight;
    const flight = (async () => {
      if (previous) await previous;
      // 整份配置写入已经开始时，必须等它结束再发送背景参数。
      if (runtime.configSaveFlight) await runtime.configSaveFlight;
      try {
        const saved = normalizeBackground(await api.updateBackgroundOptions({
          enabled: next.enabled,
          fit: next.fit,
          dim: next.dim,
          blur: next.blur,
          opacity: next.opacity,
          backdrop_blur: next.backdrop_blur,
          card_opacity: next.card_opacity,
        }));
        runtime.backgroundSaved = saved;
        if (seq !== runtime.backgroundEditSeq) return;
        set((s) => ({
          config: s.config ? { ...s.config, ui: { ...s.config.ui, background: saved } } : null,
        }));
        if (patch.enabled !== undefined || (saved.enabled && !get().backgroundUrl)) {
          await get().refreshBackground();
        } else {
          applyBackground(saved.enabled ? get().backgroundUrl : null, saved);
          await get().refreshAdaptiveTextOnly();
        }
      } catch (error) {
        if (seq !== runtime.backgroundEditSeq) return;
        const saved = runtime.backgroundSaved;
        const desired = get().config;
        if (desired && originalConfig) retainFailedConfig(desired, {
          ...originalConfig, ui: { ...originalConfig.ui, background: saved ?? originalConfig.ui.background },
        });
        const detail = markConfigSaveError(error);
        set({ configError: detail });
        if (saved) {
          set((s) => ({
            config: s.config ? { ...s.config, ui: { ...s.config.ui, background: saved } } : null,
          }));
          applyBackground(saved.enabled ? get().backgroundUrl : null, saved);
        }
        get().notify.error(t("error.saveFailed", { detail: formatUserError(error) }));
        await get().refreshAdaptiveTextOnly();
      }
    })();
    runtime.backgroundSaveFlight = flight;
    try {
      await flight;
    } finally {
      if (runtime.backgroundSaveFlight === flight) {
        runtime.backgroundSaveFlight = null;
        runtime.backgroundSaved = null;
      }
    }
  },

  /**
   * 改一处配置并落盘。界面先响应，写盘失败再回滚。
   *
   * **写盘是整份覆盖的**，所以不能每次调用都立刻写。
   * 拖动压暗/磨砂滑块时，`<input type="range">` 每移动一格就触发一次，
   * 一次拖动就是几十次「读整份配置 → 序列化 → 覆盖写盘」；
   * 而且中途某次写失败会把界面回滚到 `before`，用户看到滑块自己弹回去。
   *
   * 所以这里对写盘做合并：300ms 内的连续修改只写最后一次。
   * 界面状态仍然每次立刻更新（用户要看到实时效果），只是磁盘少写几十次。
   *
   * ⚠ 合并窗口意味着「调用点 await 完」**不等于**「已经写盘」。
   * 文档 P0 那条「关闭窗口时异步保存可能丢配置」的另一半就在这里：
   * 曾经 `patchConfig` 返回一个立刻 resolve 的 Promise，调用方以为存好了。
   * 现在返回的 Promise 在**本次合并窗口真正落盘后**才 resolve —— 需要
   * 「改完就知道存好没有」的场景（关闭拦截、显式保存）await 它即可。
   * 拖动滑块那种高频路径没人 await，仍然享受合并。
   */
  async patchConfig(fn) {
    const current = get().config;
    if (!current || runtime.configRecovering || runtime.configRecoveryBlocked) return;
    const before = { ...current, ui: normalizeAppearance(current.ui) };

    const next = structuredClone(runtime.failedConfig
      ? replayConfigChanges(runtime.failedConfig.before, runtime.failedConfig.desired, before) as Config
      : before);
    fn(next);
    next.ui = normalizeAppearance(next.ui);
    runtime.failedConfig = null;
    set({ config: next });

    await scheduleConfigSave(next, before);
  },

  async flushConfig() {
    await flushConfigSave();
  },

  async retryConfigSave() {
    if (runtime.failedConfig && !runtime.pendingConfig && !runtime.configSaveFlight) {
      const scheduled = get().patchConfig(() => {});
      await flushConfigSave();
      await scheduled;
    } else {
      await flushConfigSave();
    }
    const ui = get().config?.ui;
    if (!ui) return;
    applyTheme(ui.theme);
    applyDensity(ui.density);
    applyAppearance(ui.skin);
    applyCompactLayout(ui.compact_layout ?? true);
    applyBackground(ui.background.enabled ? get().backgroundUrl : null, ui.background);
    await applyTrackedUiScale(ui.scale_percent);
  },

  async recoverConfig() {
    if (runtime.configRecovering) return false;
    runtime.configRecovering = true;
    try {
      // 先结束旧请求，再恢复；安全配置上的编辑不得覆盖重新读取的原配置。
      if (runtime.initFlight) await runtime.initFlight;
      await flushConfigSave();
      const initialized = await api.retryInit();
      // retry_init 的布尔值也包含网络初始化；配置可能已经恢复，不能继续重放旧安全快照。
      runtime.pendingConfig = null;
      runtime.pendingConfigBefore = null;
      runtime.failedConfig = null;
      runtime.configRecoveryBlocked = true;
      await get().init();
      if (get().configError) throw new Error(get().configError!);
      const status = await api.initStatus();
      if (status.failed && status.stage === "读取配置") {
        const detail = markConfigSaveError(status.detail ?? status.stage);
        set({ configError: detail });
        return false;
      }
      runtime.configRecoveryBlocked = false;
      clearConfigSaveError();
      return initialized;
    } finally {
      runtime.configRecovering = false;
    }
  },

  async toggleSource(id, enabled) {
    await get().patchConfig((c) => {
      const entry = c.sources.find((x) => x.id === id);
      if (entry) entry.enabled = enabled;
      else c.sources.push({ id, enabled, order: 99, concurrency: null });
    });
  },

  async setRecheck(enabled) {
    await get().patchConfig((c) => {
      c.recheck.enabled = enabled;
    });
  },

  /**
   * 本地扫描轮次 token。
   *
   * 文档 P1「扫描事件存在轮次隔离风险」的修法之一。
   *
   * 为什么光靠后端 `run_id` 不够：前端在调 `startScan` **之前**就要建监听，
   * 而 `run_id` 要等 `startScan` 返回才拿得到。这中间有一段时间窗
   * （枚举 jar + 首批元数据），上一轮的尾部事件可能在这时到达并被当成
   * 新一轮的数据。取消后立刻重扫正是这个场景。
   *
   * 本地 token 在**发起新一轮的瞬间**递增，监听器闭包捕获的是发起时的值；
   * 收到事件时若 token 已经变了，直接丢弃——这样连「还不知道 run_id」的
   * 那段时间也被覆盖住了。
   */
  async runScan({ autoOutput = false } = {}) {
    if (get().importBusy) { get().notify.warning(t("packImport.locked")); return; }
    const { selectedDir, config } = get();
    if (!selectedDir || !config || get().scanning || get().clearingResult) return;

    const myToken = ++runtime.scanToken;
    runtime.scanStarting = true;
    runtime.scanReady = false;
    runtime.scanCancelSent = false;

    // 日志先本地清空（同步），订阅与补拉放到后台。
    //
    // 不能 await 在扫描之前：日志是辅助功能，它的网络/事件订阅延迟
    // 不该推迟扫描启动，否则「点了开始要等一下才动」。
    // 补拉一次全量兜住「事件在订阅完成前就发出」的窗口。
    void get().resetClassifyLog().catch((error: unknown) => {
      if (myToken !== runtime.scanToken) return;
      get().notify.warning(t("error.withNextStep", { detail: formatUserError(error) }));
    });

    set({
      scanning: true,
      scanError: null,
      stage: null,
      progressText: t("classify.preparing"),
      progressPercent: null,
      scanRead: 0,
      scanPending: null,
      scanEta: null,
      live: [],
      result: null,
      baselineProfiles: [],
      restored: false,
      inspectingId: null,
      outputPreview: null,
      outputReport: null,
      scanTask: {
        status: "running",
        stage: t("classify.preparing"),
        percent: null,
        current: null,
        error: null,
        retryable: false,
        logPath: null,
        done: 0,
        total: 0,
      },
    });

    const rows = createScanRowBatch<ModProfile>((updates) => {
      if (myToken !== runtime.scanToken) return;
      set((s) => {
        const live = s.live.slice();
        for (const [index, profile] of updates) {
          // 人工判定优先；事件的新元数据仍更新，重复事件也不能反盖人工证据。
          const current = s.live[index];
          live[index] = current?.id === profile.id && current.overridden
            ? { ...profile, overridden: true, verdict: current.verdict }
            : profile;
        }
        return { live };
      });
    });
    const session = createScanSession(myToken, config.recheck.enabled, (index, profile) => rows.push(index, profile), () => rows.dispose());

    try {
      if (!await session.subscribe()) return;
      const result = await api.startScan({
        directory: selectedDir,
        recheck: config.recheck.enabled,
        ...(autoOutput ? { auto_output: true } : {}),
      });

      // token 已经变了说明用户在等待期间又发起了新一轮或清空了结果，
      // 这一轮的结果就不要再写进界面了（否则会把新一轮的数据覆盖掉）。
      if (myToken !== runtime.scanToken) return;

      // 用后端给的真实 run_id 校准，之后只认这一轮的事件
      const progress = session.finish(result.run_id);
      const summary = result.summary;
      const read = result.processed ?? summary.total;
      if (!result.cancelled && get().scanTask.status === "cancelling") get().warnTask(`scan-late-${myToken}`, "scan", t("task.warning.cancelTooLate"), "cancelFailed");
      if (result.cancelled) get().warnTask(`scan-${myToken}`, "scan", t("task.warning.cancelled"), "cancelled");
      set({
        result,
        live: result.profiles,
        // 扫描返回值可能已套用手动改判，只有真实自动裁决可作为还原基线。
        baselineProfiles: automaticBaselines(result.profiles),
        scanning: false,
        progressPercent: result.cancelled ? null : 100,
        scanRead: read,
        scanPending: summary.unresolved,
        scanEta: null,
        progressText: result.cancelled
          ? t("classify.stopped", { count: summary.total })
          : t("classify.done", { count: summary.total }),
        scanTask: result.cancelled
          ? taskCancelled(read, progress.fileCount ?? read, t("task.cancelled", { count: read }))
          : taskSuccess(
              summary.total,
              summary.total,
              t("classify.done", { count: summary.total }),
            ),
      });

      for (const warning of result.warnings ?? []) get().notify.warning(warning);

      await get().refreshClassifyLog(result.run_id).catch((e: unknown) => {
        if (myToken === runtime.scanToken) get().notify.warning(t("error.withNextStep", { detail: formatUserError(e) }));
      });
    } catch (e) {
      if (myToken !== runtime.scanToken) return;
      // 没有最终快照时保留已收到的行，包括不足一批的尾部。
      rows.flush();
      session.dispose();
      session.fail(e);
    } finally {
      session.close();
    }
  },

  /**
   * 只重扫上次结果里仍是「待确认」的那些。
   *
   * 交给后端自己按「上次结果 + 目录一致性」筛选（文档 20.6 已定口径：
   * 前端只传目录）。前端只做两件事：拿到新结果后合并进界面。
   */
  async recheckPending() {
    if (get().importBusy) { get().notify.warning(t("packImport.locked")); return; }
    const { selectedDir, config, result } = get();
    if (!selectedDir || !config || get().scanning || get().clearingResult) return;

    const pendingCount =
      result?.profiles.filter((p) => p.verdict.requirement === "unresolved").length ?? 0;
    if (pendingCount === 0) {
      get().notify.warning(t("results.recheckPendingEmpty"));
      return;
    }

    const myToken = ++runtime.scanToken;
    runtime.scanStarting = true;
    runtime.scanReady = false;
    runtime.scanCancelSent = false;
    void get().resetClassifyLog().catch((error: unknown) => {
      if (myToken !== runtime.scanToken) return;
      get().notify.warning(t("error.withNextStep", { detail: formatUserError(error) }));
    });

    set({
      scanning: true,
      scanError: null,
      stage: null,
      progressText: t("classify.preparing"),
      progressPercent: null,
      scanRead: 0,
      scanPending: null,
      scanEta: null,
      inspectingId: null,
      outputPreview: null,
      scanTask: {
        status: "running",
        stage: t("classify.preparing"),
        percent: null,
        current: null,
        error: null,
        retryable: false,
        logPath: null,
        done: 0,
        total: 0,
      },
    });

    // 局部重扫只观察进度；完成时由后端一次性返回重算后的完整结果。
    const session = createScanSession(myToken, false);
    try {
      if (!await session.subscribe()) return;
      const fresh = await api.startScan({
        directory: selectedDir,
        recheck: false,
        only_unresolved: true,
      });

      if (myToken !== runtime.scanToken) return;
      const progress = session.finish(fresh.run_id);
      const read = fresh.processed ?? (fresh.partial && !fresh.cancelled ? progress.read : fresh.profiles.length);
      if (!fresh.cancelled && get().scanTask.status === "cancelling") get().warnTask(`scan-late-${myToken}`, "scan", t("task.warning.cancelTooLate"), "cancelFailed");
      if (fresh.cancelled) get().warnTask(`scan-${myToken}`, "scan", t("task.warning.cancelled"), "cancelled");

      const progressText = fresh.cancelled
        ? t("classify.stopped", { count: read })
        : t("classify.done", { count: read });
      set(() => {
        if (fresh.cancelled) {
          return { scanning: false, progressPercent: null, progressText, scanRead: read, scanEta: null,
            scanTask: taskCancelled(read, progress.fileCount ?? read, progressText), outputPreview: null };
        }
        return { result: fresh, live: fresh.profiles, baselineProfiles: automaticBaselines(fresh.profiles),
          scanning: false, progressPercent: 100, progressText, scanRead: read, scanPending: fresh.summary.unresolved, scanEta: null,
          scanTask: taskSuccess(read, read, progressText), outputPreview: null, outputReport: null, lastApplyTargets: null };
      });

      for (const warning of fresh.warnings ?? []) get().notify.warning(warning);
      if (!fresh.cancelled) get().notify.success(progressText);
      await get().refreshClassifyLog(fresh.run_id).catch((e: unknown) => {
        if (myToken === runtime.scanToken) get().notify.warning(t("error.withNextStep", { detail: formatUserError(e) }));
      });
    } catch (e) {
      session.fail(e);
    } finally {
      session.close();
    }
  },

  async cancel() {
    if (!get().scanning || get().scanTask.status !== "running" || get().stage?.kind === "copying-output") return;
    runtime.scanCancelSent = false;
    // 先把状态切到「取消中」再发命令：按钮要立刻变成不可点的
    //「正在停止…」，否则用户会连点，而每一次点击都是一次 IPC。
    set((s) => ({
      progressText: t("classify.stopping"),
      scanTask:
        s.scanTask.status === "running"
          ? { ...s.scanTask, status: "cancelling", stage: t("task.cancelling") }
          : s.scanTask,
    }));

    if (!runtime.scanStarting && runtime.scanReady) await get().dispatchScanCancel();
  },

  async dispatchScanCancel() {
    if (runtime.scanCancelSent || !get().scanning || get().scanTask.status !== "cancelling") return;
    runtime.scanCancelSent = true;
    const token = runtime.scanToken;
    try {
      const accepted = await api.cancelScan();
      if (accepted === false && token === runtime.scanToken && get().scanning && get().stage?.kind === "finalizing") {
        set((s) => {
          if (s.scanTask.status !== "cancelling" || !s.stage) return s;
          const text = api.describeStage(s.stage);
          return { progressText: text, scanTask: { ...s.scanTask, status: "running", stage: text } };
        });
      }
    } catch (e) {
      if (token !== runtime.scanToken || !get().scanning || get().stage?.kind === "copying-output") return;
      runtime.scanCancelSent = false;
      get().warnTask(`scan-cancel-${++runtime.cancelWarningSequence}`, "scan", formatUserError(e), "cancelFailed");
      // 取消失败要告诉用户，但不能把界面卡在「取消中」——
      // 后端可能已经停了，也可能还在跑，让扫描自然结束最稳。
      get().notify.warning(t("error.withNextStep", { detail: formatUserError(e) }));
      if (token !== runtime.scanToken || !get().scanning) return;
      set((s) => {
        // `stage` 仍保留最近一次接受的扫描事件；取消文案只覆盖任务标题。
        const text = s.stage ? api.describeStage(s.stage) : t("classify.preparing");
        return {
          progressText: text,
          scanTask: s.scanTask.status === "cancelling"
            ? { ...s.scanTask, status: "running", stage: text }
            : s.scanTask,
        };
      });
    }
  },

  /**
   * 清空结果。
   *
   * 文档 P2「清空结果的失败没有反馈」：原来同步清界面、后端失败被忽略，
   * 用户看到清空了但重启后结果又回来。现在**先清后端，成功了再清界面**。
   */
  async clearResult() {
    if (get().clearingResult) return;
    if (get().scanning) { get().notify.warning(t("task.warning.scanBusy")); return; }
    const token = ++runtime.scanToken;
    set({ clearingResult: true });
    runtime.disposeScanEvents?.();
    runtime.disposeScanEvents = null;

    try {
      await api.clearLastResult();
      if (token === runtime.scanToken) {
        set({
          result: null,
          live: [],
          inspectingId: null,
          stage: null,
          progressText: "",
          progressPercent: null,
          scanRead: 0,
          scanPending: null,
          scanEta: null,
          scanError: null,
          restored: false,
          outputPreview: null,
          outputReport: null,
          baselineProfiles: [],
          lastApplyTargets: null,
          scanTask: idleTask(),
        });
      }
      get().notify.success(t("notice.resultCleared"));
    } catch (e) {
      const detail = formatUserError(e);
      get().notify.error(t("notice.resultClearFailed", { detail }));
    } finally {
      set({ clearingResult: false });
    }
  },

  async setOverride(modId, requirement, note, context) {
    const token = runtime.scanToken;
    const { entry, result } = await api.setOverride(modId, requirement, note, context);
    const key = overrideRecordKey(entry);
    get().invalidateOutputPreview();
    set((s) => ({
      config: s.config ? { ...s.config, overrides: [entry, ...s.config.overrides.filter((record) => overrideRecordKey(record) !== key)] } : null,
      ...acceptOverrideResult(s, result, token),
    }));
    if (token === runtime.scanToken) for (const warning of result?.warnings ?? []) get().notify.warning(warning);
    get().notify.success(t("notice.overrideSet", { side: sideLabel(requirement) }));
  },

  async clearOverride(modId, recordKey) {
    const token = runtime.scanToken;
    try {
      const result = await api.clearOverride(modId, recordKey);
      get().invalidateOutputPreview();
      set((s) => ({
        config: s.config ? { ...s.config, overrides: s.config.overrides.filter((entry) => entry.mod_id !== modId ||
          (recordKey !== undefined && overrideRecordKey(entry) !== recordKey)) } : null,
        ...acceptOverrideResult(s, result, token),
      }));
      if (token === runtime.scanToken) for (const warning of result?.warnings ?? []) get().notify.warning(warning);
      get().notify.success(t("notice.overrideCleared"));
    } catch (error) {
      get().notify.error(t("error.withNextStep", { detail: formatUserError(error) }));
    }
  },

  async clearAllOverrides() {
    const token = runtime.scanToken;
    try {
      const result = await api.clearAllOverrides();
      get().invalidateOutputPreview();
      set((s) => ({
        config: s.config ? { ...s.config, overrides: [] } : null,
        ...acceptOverrideResult(s, result, token),
      }));
      if (token === runtime.scanToken) for (const warning of result?.warnings ?? []) get().notify.warning(warning);
      get().notify.success(t("notice.overrideCleared"));
    } catch (error) {
      get().notify.error(t("error.withNextStep", { detail: formatUserError(error) }));
    }
  },

  invalidateOutputPreview() {
    runtime.outputPreviewSeq += 1;
    runtime.outputSnapshot = null;
    set({ outputPreview: null });
  },

  /** 清空旧代日志并按短批次发布；完成扫描后再补拉，避免读到后端重置前的旧快照。 */
  async resetClassifyLog() {
    const generation = ++runtime.classifyLogGeneration;
    runtime.unlistenClassifyLog?.();
    runtime.unlistenClassifyLog = null;
    if (runtime.classifyLogTimer !== null) clearTimeout(runtime.classifyLogTimer);
    runtime.classifyLogTimer = null;
    runtime.classifyLogRun = null;
    runtime.classifyLogBuffer = new ClassifyLogBuffer();
    set({ classifyLog: [], classifyLogDropped: 0, classifyLogDroppedAtLeast: false });
    const unlisten = await api.onClassifyLog((entry) => {
      if (generation !== runtime.classifyLogGeneration || entry.run_id === null || entry.run_id <= runtime.lastClassifyLogRun) return;
      if (runtime.classifyLogRun !== null && entry.run_id < runtime.classifyLogRun) return;
      if (runtime.classifyLogRun !== entry.run_id) {
        runtime.classifyLogRun = entry.run_id;
        runtime.classifyLogBuffer = new ClassifyLogBuffer();
      }
      if (!runtime.classifyLogBuffer.add(entry)) return;
      if (runtime.classifyLogTimer !== null) return;
      runtime.classifyLogTimer = setTimeout(() => {
        if (generation !== runtime.classifyLogGeneration) return;
        runtime.classifyLogTimer = null;
        set(runtime.classifyLogBuffer.snapshot());
      }, CLASSIFY_LOG_BATCH_MS);
    });
    if (generation !== runtime.classifyLogGeneration) {
      unlisten();
      return;
    }
    runtime.unlistenClassifyLog = unlisten;
  },

  async refreshClassifyLog(runId) {
    const generation = runtime.classifyLogGeneration;
    const current = () => generation === runtime.classifyLogGeneration;
    const meta = await api.readClassifyLog({ runId, metadataOnly: true });
    if (!current() || !meta.complete || meta.run_id === null || (runId !== undefined && meta.run_id !== runId)) return;
    const run = meta.run_id;
    if (runtime.classifyLogRun !== run) {
      if (runtime.classifyLogRun !== null && runtime.classifyLogRun > run) return;
      runtime.classifyLogRun = run;
      runtime.classifyLogBuffer = new ClassifyLogBuffer();
    }
    const matching = (snap: api.ClassifyLogSnapshot) => current() && runtime.classifyLogRun === run && snap.run_id === run;
    const gaps = runtime.classifyLogBuffer.missingRanges(meta.first_seq, meta.next_seq);
    let full = gaps === null;
    let dropped = meta.dropped;
    for (const [fromSeq, toSeq] of gaps ?? []) {
      const snap = await api.readClassifyLog({ runId: run, fromSeq, toSeq });
      if (!matching(snap)) return;
      if (!snap.complete) { full = true; break; }
      runtime.classifyLogBuffer.merge(snap.entries, snap.dropped);
      dropped = Math.max(dropped, snap.dropped);
    }
    if (full) {
      const snap = await api.readClassifyLog({ runId: run });
      if (!matching(snap) || !snap.complete) return;
      runtime.classifyLogBuffer.merge(snap.entries, snap.dropped);
      dropped = Math.max(dropped, snap.dropped);
    }
    if (!current() || runtime.classifyLogRun !== run) return;
    runtime.classifyLogBuffer.merge([], dropped);
    runtime.lastClassifyLogRun = Math.max(runtime.lastClassifyLogRun, run);
    if (runtime.classifyLogTimer !== null) clearTimeout(runtime.classifyLogTimer);
    runtime.classifyLogTimer = null;
    set(runtime.classifyLogBuffer.snapshot());
  },

  async exportClassifyLog(mode, runId) {
    return api.exportClassifyLog(mode, runId);
  },

  async previewOutput(overwrite) {
    get().invalidateOutputPreview();
    const { config, selectedDir, live, result, applyTask } = get();
    if (!config || applyTask.status === "running" || applyTask.status === "cancelling") return;

    const seq = runtime.outputPreviewSeq;
    const plan = { mods_dir: selectedDir, overwrite };
    // 预览与落地只需要身份、大小、摘要和分类结论；传投影而不是整份档案，
    // 避免 structuredClone + IPC 对几千条档案各复制一份。
    const profiles: RequestedProfile[] = (result?.profiles ?? live)
      .filter(Boolean)
      .map((profile) => ({
        id: profile.id,
        file_name: profile.file_name,
        file_size: profile.file_size,
        file_sha256: profile.file_sha256 ?? null,
        verdict: { requirement: profile.verdict.requirement },
      }));
    try {
      const preview = await api.previewOutput(plan, profiles);
      if (seq !== runtime.outputPreviewSeq) return;
      runtime.outputSnapshot = { plan, profiles };
      set({ outputPreview: preview, outputReport: null, lastApplyTargets: preview.targets });
    } catch (e) {
      if (seq !== runtime.outputPreviewSeq) return;
      /*
       * ⚠ 预览失败只发通知，**不写 `scanError`**。
       *
       * `scanError` 是全局红条（渲染在 `<main>` 顶部），语义是「扫描失败」。
       * 往里写落地预览的错误，会让这条红条跟着用户切到任何页面，
       * 一直挂到下次扫描。预览失败没有任务条可承载，所以走通知。
       */
      get().notify.error(
        t("task.applyTitle") + "：" + formatUserError(e),
      );
    }
  },

  async applyOutput(overwrite) {
    if (get().importBusy) { get().notify.warning(t("packImport.locked")); return false; }
    const { config, outputPreview } = get();
    const snapshot = runtime.outputSnapshot;
    if (!config || !outputPreview || !snapshot || snapshot.plan.overwrite !== overwrite) return false;

    // 上一轮正在跑就不许再发一次：重复点击会并发复制同一批文件，
    // 而 copy + rename 的临时文件名不带序号，两个任务会互相覆盖。
    if (get().applyTask.status === "running" || get().applyTask.status === "cancelling") {
      return false;
    }

    const plan = snapshot.plan;
    const profiles = snapshot.profiles;
    runtime.outputPreviewSeq += 1;
    runtime.outputSnapshot = null;

    set({
      outputPreview: null,
      applyTask: {
        status: "running",
        stage: t("task.applyTitle"),
        percent: null,
        current: null,
        error: null,
        retryable: false,
        logPath: null,
        done: 0,
        total: profiles.length,
      },
      outputReport: null,
    });

    try {
      const report = await api.applyOutput(plan, profiles);
      set({
        outputReport: report,
        applyTask: report.cancelled
          ? taskCancelled(report.copied.length, profiles.length, t("output.interrupted"))
          : report.failed.length > 0
            ? taskFailed(t("task.applyTitle"), t("output.failed", { count: report.failed.length }), {
                retryable: false,
                done: report.copied.length,
                total: profiles.length,
              })
            : taskSuccess(report.copied.length, profiles.length, t("output.copied", { count: report.copied.length })),
        outputPreview: null,
      });

      // 部分失败要主动说，不能只靠用户往下滚动看徽章
      if (report.failed.length > 0) {
        get().notify.warning(t("output.failed", { count: report.failed.length }));
      } else if (!report.cancelled) {
        get().notify.success(t("output.copied", { count: report.copied.length }));
      }

      /*
       * 返回值必须如实反映「有没有真的复制到东西」。
       *
       * 原来这里是 `Promise<void>`，调用方 `await` 之后无条件点亮
       * 「已复制」——整批失败时会出现「红色失败条 + 按钮写着已复制 0」，
       * 而代码注释里明明写着「失败时按钮不该假装成功」。
       * 空成功（0 个文件）也不算成功：用户没得到任何东西。
       */
      return !report.cancelled && report.failed.length === 0 && report.copied.length > 0;
    } catch (e) {
      const detail = formatUserError(e);
      /*
       * ⚠ **不写 `scanError`。**
       *
       * `scanError` 的语义是「扫描错误」，它渲染在 `<main>` 顶部，
       * 是一条**全局**红条。往里面写落地失败，会让这条红条跟着用户
       * 切到设置页、下载页、生成服务端页——一直挂着，直到下次扫描。
       *
       * 落地失败的信息已经由 `applyTask`（页面内任务条）承载，
       * 再叠一条全局红条只是重复，而且位置错了。
       */
      set((s) => ({
        applyTask: taskFailed(t("task.applyTitle"), detail, {
          retryable: true,
          done: s.applyTask.done,
          total: s.applyTask.total,
        }),
      }));
      return false;
    }
  },

  async cancelApply() {
    // 先切状态再发命令：取消要等后端走到下一个文件边界，
    // 立刻给用户「点了有反应」的反馈。按钮随即禁用，避免重复点。
    set((s) =>
      s.applyTask.status === "running"
        ? {
            applyTask: {
              ...s.applyTask,
              status: "cancelling",
              stage: t("task.cancelling"),
            },
          }
        : {},
    );

    try {
      await api.cancelApply();
    } catch (e) {
      // 命令失败（后端未注册 / IPC 拒绝）要把状态退回去，
      // 否则界面永远停在「取消中」，用户以为程序卡住了。
      //
      // ⚠ `stage` 也必须一起退回。只回 `status` 的话，状态栏会出现
      // 自相矛盾的一行：headline 说「正在进行」，subline 还留着
      // 「正在停止，等待当前请求结束」——三句话互相打脸。
      set((s) =>
        s.applyTask.status === "cancelling"
          ? {
              applyTask: {
                ...s.applyTask,
                status: "running",
                stage: t("task.applyTitle"),
              },
            }
          : {},
      );
      get().notify.warning(
        t("error.withNextStep", { detail: formatUserError(e) }),
      );
    }
  },

  async importPack(archivePath) {
    const current = get();
    if (!archivePath || current.importBusy || current.scanning || current.building
      || current.applyTask.status === "running" || current.applyTask.status === "cancelling") {
      current.notify.warning(t("packImport.locked"));
      return;
    }
    const previousRun = runtime.lastImportRun;
    const run: PackImportRun = {
      id: 0, started: false, finished: false, stage: t("packImport.phase.preparing"),
      cancel: "idle", cancelInFlight: false,
    };
    runtime.activePackImport = run;
    let unlisten: (() => void) | undefined;
    let result: PackImportResult;
    set({ importBusy: true, importArchivePath: archivePath, importResult: null, importError: null,
      importInstance: { status: "idle" }, importCancelError: null,
      importTask: { ...idleTask(), status: "running", stage: run.stage } });
    try {
      unlisten = await api.onPackImportProgress((progress) => {
        if (runtime.activePackImport !== run || !run.started || progress.run_id <= previousRun
          || (run.id !== 0 && progress.run_id !== run.id)) return;
        run.id = progress.run_id;
        runtime.lastImportRun = Math.max(runtime.lastImportRun, run.id);
        const labels = {
          preparing: t("packImport.phase.preparing"), extracting: t("packImport.phase.extracting"),
          resolving: t("packImport.phase.resolving"), downloading: t("packImport.phase.downloading"),
          verifying: t("packImport.phase.verifying"), finished: t("packImport.phase.finished"),
        };
        run.stage = labels[progress.phase];
        run.finished = progress.phase === "finished";
        set((state) => ({ importTask: { ...state.importTask,
          status: run.cancel === "idle" ? "running" : "cancelling",
          stage: run.cancel === "idle" ? run.stage : t("packImport.cancelling"),
          current: progress.current, done: progress.completed, total: progress.total, reused: progress.reused,
          percent: progress.total > 0 ? Math.min(99, Math.round(progress.completed / progress.total * 100)) : null,
        } }));
        if (run.cancel === "waiting" && !run.finished) void get().cancelPackImport();
      });
      if (run.cancel !== "idle") throw cancelledPackBeforeStart();
      run.started = true;
      result = await api.importPack(archivePath);
      if (runtime.activePackImport !== run) return;
      runtime.lastImportRun = Math.max(runtime.lastImportRun, result.run_id);
    } catch (error: unknown) {
      if (runtime.activePackImport !== run) return;
      const object = !run.started && run.cancel !== "idle" ? cancelledPackBeforeStart()
        : error !== null && typeof error === "object" ? error as Partial<PackImportFailure> : {};
      const failure: PackImportFailure = {
        message: typeof object.message === "string" ? object.message : formatUserError(error),
        retryable: object.retryable !== false, cancelled: object.cancelled === true,
        workspace: typeof object.workspace === "string" ? object.workspace : null,
        completed: typeof object.completed === "number" ? object.completed : get().importTask.done,
        total: typeof object.total === "number" ? object.total : get().importTask.total,
        reused: typeof object.reused === "number" ? object.reused : 0,
      };
      runtime.activePackImport = null;
      set({ importBusy: false, importError: failure, importCancelError: null,
        importTask: { ...get().importTask, status: failure.cancelled ? "cancelled" : "failed",
          stage: t(failure.cancelled ? "packImport.cancelled" : "packImport.failed"),
          error: failure.message, retryable: failure.retryable, done: failure.completed, total: failure.total } });
      get().notify.error(failure.message);
      return;
    } finally {
      if (runtime.activePackImport === run) runtime.activePackImport = null;
      unlisten?.();
    }
    if (run.cancel !== "idle") get().notify.warning(t("task.warning.cancelTooLate"));
    set({ importResult: result, importCancelError: null, importInstance: { status: "loading" },
      importTask: { ...taskSuccess(result.files, result.files, t("packImport.success")), reused: result.reused } });
    await loadImportedInstance(result);
  },

  async cancelPackImport() {
    const run = runtime.activePackImport;
    if (!run || run.cancelInFlight || run.cancel === "accepted" || run.finished) return;
    run.cancel = "requested";
    set((state) => ({ importCancelError: null,
      importTask: { ...state.importTask, status: "cancelling", stage: t("packImport.cancelling") } }));
    if (!run.started) return;

    run.cancelInFlight = true;
    const ready = run.id !== 0;
    let accepted = false;
    let error: string | null = null;
    try { accepted = await api.cancelPackImport(); }
    catch (reason) { error = formatUserError(reason); }
    if (runtime.activePackImport !== run) return;
    run.cancelInFlight = false;
    if (accepted && ready) {
      run.cancel = "accepted";
      return;
    }
    if (!ready && error === null) {
      // 首条本轮事件前，原生取消可能早于准入或标志复位；就绪后只补发一次。
      run.cancel = "waiting";
      if (run.id !== 0 && !run.finished) await get().cancelPackImport();
      return;
    }
    run.cancel = "idle";
    const detail = error === null ? t("packImport.cancelRejected") : t("packImport.cancelFailed", { detail: error });
    set((state) => ({ importCancelError: detail,
      importTask: { ...state.importTask, status: "running", stage: run.stage } }));
    get().notify.warning(detail);
  },

  async retryImportedInstance() {
    const current = get();
    if (!current.importResult || current.importInstance.status !== "failed" || current.importBusy || current.scanning || current.building
      || current.applyTask.status === "running" || current.applyTask.status === "cancelling") return;
    set({ importBusy: true, importInstance: { status: "loading" } });
    await loadImportedInstance(current.importResult);
  },

  async probeClient(root, allowUnrecognized = false, imported) {
    if (get().importBusy && (!imported || get().importResult !== imported || get().importInstance.status !== "loading")) {
      get().notify.warning(t("packImport.locked"));
      return;
    }
    /*
     * 请求序号：只认最后一次探测。
     *
     * ⚠ 用户可能连着选两次目录（先 A 后 B，或手快点了两下）。探测要读
     * 目录结构、可能还要读 jar 判断加载器，两次的响应顺序**不保证**。
     * 没有序号校验时，A 的结果晚到就会覆盖 B——界面上是 A 的加载器与
     * 版本，`last_client_root` 也被写成 A，用户以为选的是 B。
     *
     * 这与 `refreshBackground` / `refreshAdaptiveTextOnly` 用的 `bgSeq`
     * 是同一套手法。catch 分支也要校验：一次失败的旧探测不该把
     * 新选中的实例清成 null。
     */
    const seq = ++runtime.probeSeq;

    if (!imported) set({ buildError: null });
    try {
      const inst = await api.probeClientInstance(root, allowUnrecognized);
      if (seq !== runtime.probeSeq || (imported && get().importResult !== imported)) return;

      // ⚠ 切换客户端实例必须清掉与「旧实例」绑定的状态。
      //
      // 文档 P0「重新选择客户端实例后旧状态残留」：换了一个游戏版本
      // 或加载器之后，旧实例的 Java、复制目录、构建结果全部继续显示，
      // 用户会拿着「Java 17 + 旧目录勾选」去搭一个 1.21 的服。
      //
      // 重置范围要分清（文档 13.4 的分类）：
      // - 与实例绑定 → 必须重置：javaPath、buildResult、buildError
      // - 用户全局偏好 → 保留：zipAfter / verifyLaunch / acceptEula（在页面 state 里）
      // - 输出路径 → 保留但提示「沿用上次输出目录」
      //
      // `javaScanned` **不重置**：Java 是机器上装的东西，不随整合包变。
      // 重置它会让用户每换一次实例就多跑十几次 `java -version`。
      const changed = get().clientInstance?.root !== inst.root;
      const javaSeq = ++runtime.javaSelectionSeq;
      // 生成流程的分类对象就是当前实例的 mods，不要求用户重复选目录。
      // 同一路径复用已有结果；换实例时由目录切换统一清除旧分类。
      get().setSelectedDir(modsDirOfInstanceRoot(inst.root));
      set({
        clientInstance: inst,
        clientSwitched: changed,
        javaPath: "",
        launchRepair: null,
        buildResult: null,
        buildFailureDir: null,
        buildError: null,
        buildTask: idleTask(),
        ...(imported ? { importBusy: false, importInstance: { status: "loaded", root: inst.root } as const } : {}),
      });

      await get().patchConfig((c) => {
        c.paths.last_client_root = root;
      });
      if (seq !== runtime.probeSeq) return;

      // 探测出游戏版本后顺手挑一个合适的 Java。
      //
      // 用户不该自己去列表里判断「1.20.6 到底要 17 还是 21」——差一个小版本
      // 就崩，而崩了之后的报错是 Java 自己的 UnsupportedClassVersionError，
      // 跟「选错 Java」很难联系起来。
      //
      // 这里与之前不同：**无论有没有旧的 javaPath 都要重新挑**。
      // 上面已经把它清空了，而「保留用户手选的 Java」在切换实例时是错的——
      // 那个 Java 是给旧实例选的。
      if (inst.game_version) {
        try {
          const picked = await api.pickJavaFor(inst.game_version);
          // 自动挑 Java 比探测本身更慢，这里更要挡住过期结果：
          // 晚到的旧实例挑选结果会把新实例的 Java 覆盖掉
          if (seq === runtime.probeSeq && javaSeq === runtime.javaSelectionSeq && picked) {
            set({ javaPath: picked.path });
          }
        } catch (e) {
          if (seq !== runtime.probeSeq) return;
          // 自动挑选失败不该打断探测流程，用户仍可手动选。
          // 但要说一声，否则用户面对一个空的 Java 列表不知道为什么。
          get().notify.warning(
            t("error.withNextStep", { detail: formatUserError(e) }),
          );
        }
      }
    } catch (e) {
      // 过期探测的失败不能清掉新实例
      if (seq !== runtime.probeSeq || (imported && get().importResult !== imported)) return;
      const detail = formatUserError(e);
      if (imported) {
        if (get().importInstance.status === "loading") {
          set({ importBusy: false, importInstance: { status: "failed", error: detail } });
        } else {
          get().notify.warning(t("error.withNextStep", { detail }));
        }
      } else {
        set({ clientInstance: null, buildError: detail });
      }
    }
  },

  /**
   * 扫描本机 Java。
   *
   * `force = false` 时，如果已经扫过了就直接返回——
   * 用户每切一次页面都重扫一遍既慢又没必要（每次要跑十几次 java -version）。
   * 只有用户主动点「重新扫描」才传 true。
   */
  async findJava(force = false) {
    const cur = get();

    // 已扫过且非强制：什么都不做。用列表长度判断，不用 undefined，
    // 因为「扫过但一个都没找到」也是有效结果，不该反复重扫。
    if (!force && cur.javaScanned) return;

    // 正在扫：避免连点导致并发跑两次
    if (cur.javaLoading) return;

    set({ javaLoading: true, buildError: null });
    try {
      const list = await api.findJavaRuntimes(force);
      set({ javaRuntimes: list, javaScanned: true, javaLoading: false });
    } catch (e) {
      set({
        javaLoading: false,
        buildError: e instanceof Error ? e.message : String(e),
      });
    }
  },

  async inspectJava(path) {
    try {
      const rt = await api.inspectJava(path);
      /*
       * ⚠ 必须按 path 去重。
       *
       * 用户手动指定的 java.exe 可能已经在自动扫描出来的列表里。
       * 不去重的话列表会多出一条一模一样的，而 `Build.tsx` 用
       * `key={j.path}` 渲染、`checked={javaPath === j.path}` 判选中——
       * 结果是 React 报重复 key，**两个 radio 同时显示选中**。
       */
      set((s) => ({
        javaRuntimes: [rt, ...s.javaRuntimes.filter((j) => j.path !== rt.path)],
        buildFailureDir: null,
        buildError: null,
      }));
      return true;
    } catch (e) {
      set({ buildError: e instanceof Error ? e.message : String(e) });
      return false;
    }
  },

  async startBuild(params) {
    const { config, clientInstance, live, result: classificationResult, selectedDir, scanning, building } = get();
    if (isAppClosing() || building || get().importBusy || !config || !clientInstance) return;
    const modsDir = modsDirOfInstanceRoot(clientInstance.root);
    if (scanning || get().clearingResult || normalizeDir(params.clientRoot) !== normalizeDir(clientInstance.root)
      || normalizeDir(selectedDir) !== normalizeDir(modsDir)
      || !isCompleteScanFor(classificationResult, modsDir)) {
      get().notify.warning(t("build.classify.needScan"));
      return;
    }
    if ([...live, ...classificationResult!.profiles].some((p) => p && p.verdict.requirement === "unresolved") && !params.acceptUnresolved) {
      get().notify.warning(t("build.classify.needReview"));
      return;
    }

    const warningRun = ++runtime.buildWarningRun;
    runtime.buildStarting = true;
    runtime.buildReady = false;
    runtime.buildCancelSent = false;
    // 确认只改变复制选择，不修改待确认标签及其证据。
    const serverMods = live
      .filter((p) => p && (p.verdict.requirement === "both-sides"
        || ((params.includeOptional ?? true) && p.verdict.requirement === "server-optional")
        || (params.acceptUnresolved && p.verdict.requirement === "unresolved")))
      .map((p) => p.file_name);

    set({
      building: true,
      buildFailureDir: null,
      buildError: null,
      launchRepair: null,
      buildResult: null,
      buildStageText: t("build.preparing"),
      buildPercent: 0,
      buildTask: {
        status: "running",
        stage: t("build.preparing"),
        percent: 0,
        current: null,
        error: null,
        retryable: false,
        logPath: null,
        done: 0,
        total: serverMods.length,
      },
    });

    // 与 runScan 同样的两个约束：监听器必须在 try 内创建（否则失败时
    // 前面的监听退不掉），事件必须按 run_id 过滤（否则上一轮构建的
    // 尾部事件会污染新一轮的进度文案）。
    let myRun = 0;
    const previousRun = runtime.lastBuildRun;
    let active = true;
    let terminalCancelled = false;
    let unlisten: (() => void) | undefined;

    try {
      unlisten = await api.onBuildProgress((p: BuildProgressPayload) => {
        if (!active || runtime.buildStarting || p.run_id <= previousRun || (myRun !== 0 && p.run_id !== myRun)) return;
        myRun = p.run_id;
        runtime.buildReady = true;
        if (get().buildTask.status === "cancelling") void get().dispatchBuildCancel();
        runtime.lastBuildRun = Math.max(runtime.lastBuildRun, p.run_id);
        if (p.stage.kind === "failed") {
          terminalCancelled = p.stage.cancelled === true;
          get().warnTask(`build-${warningRun}`, "build", p.stage.error, terminalCancelled ? "cancelled" : "failed");
        } else if (p.stage.kind === "advisory") {
          get().notify.warning(p.stage.message);
        }
        const { text, percent } = api.describeBuildStage(p.stage);
        set((s) => ({
          buildStageText: text,
          buildPercent: percent ?? undefined,
          buildTask: {
            ...s.buildTask,
            // 取消中不被进度事件推回运行中，理由同 runScan
            status: s.buildTask.status === "cancelling" ? "cancelling" : "running",
            stage: text,
            percent,
            // 失败阶段本身就带着可展示的原因，直接落到任务状态里，
            // 不用等命令返回——Forge 安装失败时命令可能还要几十秒才返回
            ...(p.stage.kind === "failed"
              ? {
                  status: p.stage.cancelled === true ? "cancelled" as const : "failed" as const,
                  error: p.stage.error,
                  retryable: p.stage.retryable,
                  stage: p.stage.stage_label,
                }
              : {}),
          },
        }));
      });

      if (get().buildTask.status === "cancelling") {
        runtime.buildStarting = false;
        active = false;
        get().warnTask(`build-${warningRun}`, "build", t("task.warning.cancelled"), "cancelled");
        set({ building: false, buildTask: taskCancelled(0, serverMods.length, t("task.warning.cancelled")) });
        return;
      }
      runtime.buildStarting = false;
      const result = await api.startBuild({
        client_root: params.clientRoot,
        world_name: params.worldName ?? null,
        loader: clientInstance.loader,
        loader_version: clientInstance.loader_version,
        game_version: clientInstance.game_version,
        java_path: params.javaPath,
        copy_dirs: params.copyDirs,
        copy_dirs_resolved: true,
        // 由后端把目录名转成等价规格；空选择保持为空。
        copy_specs: [],
        jvm: config.server.jvm,
        properties: config.server.properties,
        verify_launch: params.verifyLaunch,
        check_launch: params.checkLaunch,
        zip_after: params.zipAfter,
        zip_only: params.zipOnly ?? false,
        server_icon: params.serverIcon,
        accept_eula: params.acceptEula,
        accept_java_risk: params.acceptJavaRisk,
        include_optional: params.includeOptional ?? true,
        include_unresolved: params.acceptUnresolved ?? false,
        classification_run_id: classificationResult!.run_id,
        classification_finished_at: classificationResult!.finished_at,
        server_mods: serverMods,
        server_mods_resolved: true,
        dependency_preflight_token: params.dependencyPreflightToken,
      });
      myRun = result.run_id;
      runtime.lastBuildRun = Math.max(runtime.lastBuildRun, result.run_id);
      active = false;
      if (get().buildTask.status === "cancelling") get().warnTask(`build-late-${warningRun}`, "build", t("task.warning.cancelTooLate"), "cancelFailed");

      // 文件已生成不代表开服验证成功；保留诊断结果并要求确认失败。
      const launchFailure = result.launch_failed
        ? [result.diagnosis?.summary ?? t("build.launchVerifiedFailed"), result.launch_log].filter(Boolean).join("\n")
        : null;
      if (launchFailure) get().warnTask(`build-${warningRun}`, "build", launchFailure, "failed");
      set({
        buildResult: result,
        building: false,
        buildPercent: 100,
        buildStageText: launchFailure ? t("build.launchVerifiedFailed") : t("build.done"),
        buildTask: launchFailure
          ? taskFailed(t("build.launchVerifiedFailed"), launchFailure, {
              retryable: true,
              done: result.copied_mods,
              total: result.copied_mods,
              logPath: result.launch_log,
            })
          : taskSuccess(
              result.copied_mods,
              result.copied_mods,
              t("build.done"),
            ),
      });

    } catch (e) {
      active = false;
      const error = e && typeof e === "object" ? e as Record<string, unknown> : {};
      const detail = typeof error.message === "string" ? error.message : formatUserError(e);
      const outDir = typeof error.out_dir === "string" ? error.out_dir : null;
      const installLog = typeof error.install_log === "string" ? error.install_log : null;
      get().warnTask(`build-${warningRun}`, "build", detail, terminalCancelled ? "cancelled" : "failed");
      set((s) => ({
        building: false,
        buildError: detail,
        buildFailureDir: outDir,
        // 失败摘要留在任务状态里，页面顶部能直接看到；
        // buildError 保留给「预检查就失败」这类没有阶段事件的场景。
        buildTask:
          terminalCancelled
            ? { ...taskCancelled(s.buildTask.done, s.buildTask.total, t("task.warning.cancelled")), logPath: installLog }
            : s.buildTask.status === "failed"
            ? { ...s.buildTask, logPath: installLog }
            : taskFailed(t("task.buildTitle"), detail, {
                retryable: true,
                logPath: installLog,
                done: s.buildTask.done,
                total: s.buildTask.total,
              }),
      }));
    } finally {
      if (warningRun === runtime.buildWarningRun) {
        runtime.buildStarting = false;
        runtime.buildReady = true;
        runtime.buildCancelSent = false;
      }
      unlisten?.();
    }
  },

  dismissRepairPlan() {
    const session = get().launchRepair;
    if (session?.view && !session.busy) set({ launchRepair: { ...session, view: { ...session.view, action: null } } });
  },

  async runLaunchRepair(operation, runId, attemptId, planId) {
    const before = get();
    const result = before.buildResult;
    const previous = before.launchRepair?.runId === runId ? before.launchRepair : null;
    const view = previous?.view ?? null;
    if (isAppClosing() || !api.IN_TAURI || before.building || before.importBusy || before.scanning ||
        ["running", "cancelling"].includes(before.applyTask.status) || previous?.busy ||
        !result?.repair_available || result.run_id !== runId ||
        (view?.attempt_id ?? result.launch_attempts?.at(-1)?.attempt_id) !== attemptId) return;
    if (operation === "apply" && (!planId || view?.action?.plan_id !== planId || view.stop_reason || view.round > view.max_rounds)) return;
    if (operation === "undo" && (previous?.error || !planId || view?.undo_plan_id !== planId)) return;
    const busyText = t(operation === "preview" ? "repair.previewing" : operation === "undo" ? "repair.undoing" : "repair.running");
    const session: RepairSession = { runId, view: view && { ...view, action: null }, busy: operation, error: null };
    // 复验复用构建停止/关窗守卫；预览与撤销没有 Java 子进程，等待命令落定即可。
    const seq = ++runtime.buildWarningRun;
    runtime.buildReady = operation === "apply";
    runtime.buildCancelSent = false;
    set({ launchRepair: session, building: true, buildStageText: busyText, buildPercent: null,
      buildTask: { ...idleTask(), status: "running", stage: busyText } });
    let nextSession: RepairSession = { ...session, busy: null };
    try {
      const reply = operation === "preview" ? await api.previewLaunchRepair(runId, attemptId)
        : operation === "apply" ? await api.applyLaunchRepair(runId, attemptId, planId!)
        : await api.undoLaunchRepair(runId, attemptId, planId!);
      if (reply.run_id !== runId || !reply.attempt_id) throw new Error(t("repair.invalid"));
      // 只有用户刚刚预览过的方案可确认，应用回执不能授权下一轮。
      nextSession = { runId, view: operation === "preview" ? reply : { ...reply, action: null }, busy: null, error: null };
    } catch (error) {
      const detail = formatUserError(error);
      nextSession.error = t("repair.refreshError", { reason: detail });
    } finally {
      if (runtime.buildWarningRun === seq) {
        runtime.buildReady = true;
        runtime.buildCancelSent = false;
        const sameBuild = get().buildResult === result;
        set({ building: false, ...(sameBuild ? { launchRepair: nextSession, buildTask: before.buildTask,
          buildStageText: before.buildStageText, buildPercent: before.buildPercent } : { launchRepair: null }) });
      }
    }
  },

  async cancelBuild() {
    const task = get().buildTask;
    if (!get().building || task.status !== "running") return;
    runtime.buildCancelSent = false;
    // 立刻切到「取消中」，按钮随即不可点（文档 P2 明确要求）
    set((s) => ({
      buildStageText: t("classify.stopping"),
      buildTask:
        s.buildTask.status === "running"
          ? { ...s.buildTask, status: "cancelling", stage: t("task.cancelling") }
          : s.buildTask,
    }));

    if (!runtime.buildStarting && runtime.buildReady) await get().dispatchBuildCancel();
  },

  async dispatchBuildCancel() {
    if (runtime.buildCancelSent || !get().building || get().buildTask.status !== "cancelling") return;
    runtime.buildCancelSent = true;
    const run = runtime.buildWarningRun;
    try {
      const accepted = await api.cancelBuild();
      if (!accepted && run === runtime.buildWarningRun && get().launchRepair?.busy === "apply") {
        throw new Error(t("repair.cancelFailed"));
      }
    } catch (e) {
      if (run !== runtime.buildWarningRun || !get().building) return;
      if (run === runtime.buildWarningRun) runtime.buildCancelSent = false;
      get().warnTask(`build-cancel-${++runtime.cancelWarningSequence}`, "build", formatUserError(e), "cancelFailed");
      set((s) => run === runtime.buildWarningRun && s.building && s.buildTask.status === "cancelling"
        ? { buildStageText: t("task.buildTitle"), buildTask: { ...s.buildTask, status: "running", stage: t("task.buildTitle") } }
        : {});
      get().notify.warning(
        t("error.withNextStep", { detail: formatUserError(e) }),
      );
    }
  },

  /**
   * 用系统默认方式打开一个路径。
   *
   * 文档 P1「用户操作失败被静默吞掉」的收口点：调用点不再写
   * `void openPath(x).catch(() => {})`，而是走这里，失败必有原因。
   *
   * 返回是否成功。调用方要据此决定界面状态（比如按钮变「已打开」）——
   * 「函数返回了」不等于「成功了」，那正是「点了一下什么也没发生、
   * 程序还说成功了」的来源。
   */
  async openPathSafe(path, successMessage) {
    try {
      await api.openPath(path);
      if (successMessage) get().notify.success(successMessage);
      return true;
    } catch (e) {
      get().notify.error(
        t("notice.openFailed", { detail: formatUserError(e) }),
      );
      return false;
    }
  },

  /** 在资源管理器里定位一个文件。返回是否成功 */
  async revealPath(path) {
    try {
      await api.revealInExplorer(path);
      get().notify.success(t("notice.revealed"));
      return true;
    } catch (e) {
      get().notify.error(
        t("notice.revealFailed", { detail: formatUserError(e) }),
      );
      return false;
    }
  },

  /**
   * 复制文件名。
   *
   * 高频动作，成功也要给反馈——文档 P2 明确写了「复制文件名成功：无任何提示，
   * 用户会怀疑没复制上」。
   *
   * 返回是否成功：调用方要用它决定按钮要不要变「已复制」。
   * 如果只返回 `void`，失败时会出现「红色错误通知 + 按钮显示已复制」
   * 的矛盾画面——按钮在撒谎。
   */
  async copyFileName(name) {
    try {
      await api.copyToClipboard(name);
      get().notify.success(t("notice.copiedFileName"));
      return true;
    } catch (e) {
      get().notify.error(
        t("notice.copyFailed", { detail: formatUserError(e) }),
      );
      return false;
    }
  },

  /** 复制任意文本。返回是否成功 */
  async copyText(text) {
    try {
      await api.copyToClipboard(text);
      // ⚠ 文案要区分：`copyFileName` 复制的是一个文件名，
      // 这里复制的可能是整段日志或摘要。复用「已复制文件名」会让
      // 用户以为只复制到了名字。
      get().notify.success(t("notice.copiedText"));
      return true;
    } catch (e) {
      get().notify.error(
        t("notice.copyFailed", { detail: formatUserError(e) }),
      );
      return false;
    }
  },

  /**
   * 复制一段可直接粘贴的 Markdown 摘要。
   *
   * 格式由后端 `report::build_markdown` 生成，前端不重写——
   * 两处格式必然漂移，而用户会同时看到导出的文件与复制到的文本。
   *
   * 返回是否成功。没有可复制的数据时返回 false 且**不弹通知**：
   * 那不是失败，只是还没扫描过。
   */
  async copySummary() {
    const { result, live } = get();
    const profiles = result?.profiles ?? live.filter(Boolean);
    if (profiles.length === 0) return false;

    try {
      const summary = result?.summary ?? recountAll(profiles, emptySummary());
      const md = await api.buildSummaryMarkdown(profiles, summary);
      await api.copyToClipboard(md);
      get().notify.success(t("notice.summaryCopied"));
      return true;
    } catch (e) {
      get().notify.error(
        t("notice.copyFailed", { detail: formatUserError(e) }),
      );
      return false;
    }
  },

  async runSelfCheck() {
    try {
      const report = await api.runSelfCheck();
      set({ selfCheck: report });
    } catch (e) {
      const detail = formatUserError(e);
      set({ configError: detail });
      get().notify.error(t("error.loadFailed", { detail }));
    }
  },
}));

// 扫描目录或分类快照变化时，旧预览失效。
useApp.subscribe((state, previous) => {
  if (
    state.selectedDir !== previous.selectedDir ||
    state.live !== previous.live ||
    state.result !== previous.result ||
    state.scanning !== previous.scanning
  ) {
    state.invalidateOutputPreview();
  }
});

/** 把一侧需求转成显示名。通知文案要用，不给参数就退化成原值 */
function sideLabel(req: SideRequirement): string {
  switch (req) {
    case "both-sides":
      return t("side.both");
    case "server-optional":
      return t("side.optional");
    case "display-only":
      return t("side.client");
    case "unresolved":
      return t("side.unresolved");
    default:
      return String(req);
  }
}

/** 人工标记与人工依据任一存在，都不能冒充自动裁决。 */
function hasManualVerdict(profile: ModProfile): boolean {
  return profile.overridden || [
    ...profile.verdict.supporting,
    ...profile.verdict.dissenting,
    ...profile.verdict.inconclusive,
  ].some((evidence) => evidence.provider === "manual");
}

function acceptOverrideResult(state: AppState, result: ScanResult | null, token: number): Partial<AppState> {
  if (!result || !state.result || runtime.scanToken !== token || state.scanning || state.result.run_id !== result.run_id ||
    normalizeDir(state.result.directory) !== normalizeDir(result.directory)) return {};
  const { output_directory, output_report, output_error } = state.result;
  return {
    result: output_directory || output_report || output_error
      ? { ...result, output_directory, output_report, output_error }
      : result,
    live: result.profiles,
    baselineProfiles: automaticBaselines(result.profiles),
  };
}

function automaticBaselines(profiles: ModProfile[]): ModProfile[] {
  return profiles.filter((profile) => !hasManualVerdict(profile));
}

/**
 * 重新统计汇总。
 *
 * 改判、恢复结果之后都要调一次，否则指标卡的数会和列表对不上。
 */
function recountAll(profiles: ModProfile[], base: ScanSummary): ScanSummary {
  const s: ScanSummary = {
    ...base,
    total: profiles.length,
    both_sides: 0,
    display_only: 0,
    server_optional: 0,
    unresolved: 0,
    contested: 0,
    damaged: 0,
  };

  for (const p of profiles) {
    if (!p.readable) s.damaged += 1;
    if (p.verdict.dissenting.length > 0) s.contested += 1;
    switch (p.verdict.requirement) {
      case "both-sides":
        s.both_sides += 1;
        break;
      case "server-optional":
        s.server_optional = (s.server_optional ?? 0) + 1;
        break;
      case "display-only":
        s.display_only += 1;
        break;
      case "unresolved":
        s.unresolved += 1;
        break;
    }
  }

  return s;
}

// 视觉暂停不改扫描、下载、生成和日志订阅；只隔离已经发出的视觉请求。
subscribeVisualPaused(() => {
  if (isVisualPaused()) {
    ++runtime.bgSeq;
    return;
  }
  // 隐藏期间保存失败可能回滚配置；恢复时先按最终配置同步外观，再恢复采样。
  const ui = useApp.getState().config?.ui;
  if (!ui) return;
  applyTheme(ui.theme);
  applyDensity(ui.density);
  applyCompactLayout(ui.compact_layout ?? true);
  applyAppearance(ui.skin);
});
