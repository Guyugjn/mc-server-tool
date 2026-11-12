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
  AppInfo,
  BackgroundConfig,
  BuildProgressPayload,
  BuildResult,
  ClientInstance,
  Config,
  Density,
  JavaRuntime,
  ModProfile,
  Notice,
  OutputPreview,
  OutputReport,
  ScanResult,
  ScanStage,
  ScanSummary,
  SelfCheckReport,
  SideRequirement,
  SourceView,
  Skin,
  Material,
  TaskState,
  Theme,
  PaletteTokens,
} from "../lib/types";
import { idleTask } from "../lib/types";
import type { ClassifyLogEntry } from "../lib/bridge";
import * as api from "../lib/bridge";
import { formatUserError } from "../lib/bridge";
import { modsDirOf, normalizeDirPath } from "../lib/paths";
import { ClassifyLogBuffer } from "./classify-log";
import { createScanRowBatch } from "../lib/scan-row-batch";
import { isCompleteScanFor } from "../lib/flow";
import { t } from "../i18n";
import { isVisualPaused, subscribeVisualPaused } from "../lib/visual-lifecycle";
import { applyCompactLayout, applyUiScale, DEFAULT_UI_SCALE, normalizeUiScale } from "../lib/ui-scale";

/** 初始配置读取合并，避免 StrictMode 或重试入口并发恢复两份视图。 */
let initFlight: Promise<void> | null = null;
/** 背景图请求序号，用于丢弃过期的读取结果 */
let bgSeq = 0;
/** 背景参数请求串行化，避免旧结果覆盖新修改。 */
let backgroundSaveFlight: Promise<void> | null = null;
let backgroundEditSeq = 0;
const appearanceEditSeq = { theme: 0, density: 0, skin: 0, material: 0, glass: 0, lightweight: 0, scale: 0 };
const scaleApplications = new Set<Promise<void>>();

async function applyTrackedUiScale(percent: unknown): Promise<void> {
  const pending = applyUiScale(percent);
  scaleApplications.add(pending);
  try { await pending; } finally { scaleApplications.delete(pending); }
}
let backgroundSaved: BackgroundConfig | null = null;
let backgroundFileFlight: Promise<void> | null = null;
const backgroundWaiting = new Set<Promise<void>>();

/** 选图和重置先完成，再处理期间提交的背景参数。 */
async function runBackgroundFileOperation(action: () => Promise<void>): Promise<void> {
  while (backgroundFileFlight) await backgroundFileFlight.catch(() => {});
  const flight = action();
  backgroundFileFlight = flight;
  try {
    await flight;
  } finally {
    if (backgroundFileFlight === flight) backgroundFileFlight = null;
  }
}

/**
 * 每套皮肤属于明色还是暗色。
 *
 * ⚠ 必须与 Rust 侧 `Skin::is_light()` **逐项一致**（有测试守着）。
 * 两处都要有：前端切皮肤时立刻拨主题（不能等一次往返），
 * 后端算标题栏明暗与采样遮罩时也要问同一件事。
 *
 * 用常量表而不是 `skin.endsWith(...)` 之类的推断：皮肤标识是
 * 用户可见的持久化值，将来加皮肤时这里漏一项就会静默错一行，
 * 而显式表会让「加了皮肤但忘了归类」变成编译错误。
 */
const SKIN_IS_LIGHT: Record<Skin, boolean> = {
  graphite: false,
  harbor: false,
  moss: false,
  clay: false,
  carbon: false,
  paper: true,
  frost: true,
  blush: true,
  cream: true,
  lavender: true,
};

/**
 * 客户端实例探测的请求序号。
 *
 * 与 `bgSeq` 同一套用途：探测要读目录、可能还要读 jar 判断加载器，
 * 用户连点两次目录时两次响应顺序不保证，晚到的旧结果会覆盖新选的实例。
 * 只认最后一次。
 */
let probeSeq = 0;
/** 手选 Java 的版本号，防止较慢的自动推荐覆盖用户刚做的选择。 */
let javaSelectionSeq = 0;

/**
 * 通知序号。
 *
 * 用单调递增的整数而不是 `Date.now()`：同一毫秒内连续发两条通知时，
 * 时间戳会相同，React 的 key 就重复了，其中一条会渲染异常。
 */
let noticeSeq = 0;

/** 通知同时最多显示几条。超出挤掉最旧的 */
const NOTICE_LIMIT = 3;

/**
 * 本地扫描轮次 token。
 *
 * 见 `runScan` 里 `isCurrent` 的注释：它覆盖「已发起新一轮、但还不知道
 * 后端 run_id」的那段窗口期，光靠 `run_id` 过滤不住。
 */
let scanToken = 0;
/** 换轮时立即释放旧队列和订阅；迟到的订阅仍由各轮 finally 回收。 */
let disposeScanEvents: (() => void) | null = null;
let buildWarningRun = 0;
let lastBuildRun = 0;
let scanStarting = false;
let buildStarting = false;
let cancelWarningSequence = 0;
let scanReady = true;
let buildReady = true;
let scanCancelSent = false;
let buildCancelSent = false;

/** 后端返回的明确取消语句必须位于开头，避免把错误详情中的普通“取消”误判为成功停止。 */
function isBuildCancellation(detail: string): boolean {
  return /^(?:(?:打包失败：)?打包已取消|(?:操作|构建|存档预检查|复制存档|安装)已取消|已取消(?:启动验证|加载器安装|安装器摘要校验|获取官方文件摘要))(?=$|[。；，：])/u.test(detail.trim());
}

let outputPreviewSeq = 0;
type OutputSnapshot = { plan: api.OutputPlan; profiles: ModProfile[] };
let outputSnapshot: OutputSnapshot | null = null;

/** 分类日志的实时订阅句柄。重新订阅前必须先解绑旧的，否则会重复追加。 */
let unlistenClassifyLog: (() => void) | null = null;
let classifyLogGeneration = 0;
let classifyLogBuffer = new ClassifyLogBuffer();
let classifyLogTimer: ReturnType<typeof setTimeout> | null = null;
const CLASSIFY_LOG_BATCH_MS = 50;

/** 成功通知的自动消失时长。错误通知**不会**自动消失 */
const NOTICE_SUCCESS_MS = 3000;

/** 配置写盘的合并窗口与待写内容 */
const CONFIG_SAVE_DEBOUNCE_MS = 300;
let pendingConfig: Config | null = null;
let pendingConfigBefore: Config | null = null;
let configSaveTimer: ReturnType<typeof setTimeout> | null = null;
/** 正在执行的写盘；关闭窗口必须等它完成，后续整份配置也不能越过它。 */
let configSaveFlight: Promise<void> | null = null;
/**
 * 最近一次落盘失败的详情。关闭窗口时要用它决定「是否放行」。
 *
 * 为 null 表示没有未解决的失败。前端在关闭拦截里读它：
 * 有值就问用户「还要关吗」，没值就直接关。
 */
let lastConfigSaveError: string | null = null;

/** 把一条错误记下来，供关闭拦截判断。成功落盘时清空 */
function markConfigSaveError(e: unknown): string {
  const detail = formatUserError(e);
  lastConfigSaveError = detail;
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
  if (!pendingConfigBefore) pendingConfigBefore = before;
  pendingConfig = next;

  if (configSaveTimer !== null) {
    clearTimeout(configSaveTimer);
    configSaveTimer = null;
  }

  return new Promise<void>((resolve) => {
    // 同一个窗口里的所有调用方共享一次落盘，落盘后统一 resolve。
    // 用模块级数组而不是闭包链：多次调用会覆盖计时器，
    // 若把 resolve 挂在各自的闭包里，被覆盖的那些就永远不会 resolve。
    scheduledResolvers.push(resolve);

    configSaveTimer = setTimeout(() => {
      configSaveTimer = null;
      void flushConfigSave();
    }, CONFIG_SAVE_DEBOUNCE_MS);
  });
}

/** 当前合并窗口里等待通知的 resolve 回调 */
const scheduledResolvers: (() => void)[] = [];

/** 唤醒所有等待中的调用方。无论成功失败都要唤醒——await 方需要知道「结束了」 */
function resolveScheduled(): void {
  const list = scheduledResolvers.slice();
  scheduledResolvers.length = 0;
  for (const r of list) r();
}

/** 把待写的配置真正落盘。页面卸载前、以及关闭窗口前都会调它。 */
async function flushConfigSave(): Promise<void> {
  if (scaleApplications.size) {
    await Promise.allSettled([...scaleApplications]);
    return flushConfigSave();
  }
  if (configSaveTimer !== null) {
    clearTimeout(configSaveTimer);
    configSaveTimer = null;
  }
  // 选图与背景参数也会写配置，整份配置保存必须等它们结束。
  if (backgroundFileFlight) {
    await backgroundFileFlight.catch(() => {});
    return flushConfigSave();
  }
  if (backgroundWaiting.size) {
    await Promise.all([...backgroundWaiting]);
    return flushConfigSave();
  }
  if (backgroundSaveFlight) {
    await backgroundSaveFlight;
    return flushConfigSave();
  }
  // 即使排队内容已被取走，写盘仍可能在途；不能把它当成已保存。
  if (configSaveFlight) {
    await configSaveFlight;
    return flushConfigSave();
  }
  // 没有排队的写入就什么都不做。
  // 这一步必须在取 rollback 之前判断：`pendingConfig` 与 `pendingConfigBefore`
  // 是同一次 scheduleConfigSave 里成对写入的，前者为空即代表没排队的写入，
  // 此时后者也必然为空，不能拿去回滚。
  const scheduled = pendingConfig;
  if (!scheduled) {
    pendingConfigBefore = null;
    // 没有排队写入也要唤醒等待方，否则 await patchConfig 的调用方会挂住
    resolveScheduled();
    return;
  }

  // 计时器还在跑就先取消：这里要**立刻**写，不能再等 300ms。
  // 关闭窗口时这就是最后一班车。
  // 少了这一句，用户在「拖完滑块立刻关窗」时，计时器还没到期就被
  // 窗口销毁打断了——正是 P0 那条「关闭窗口时异步保存可能丢配置」。
  if (configSaveTimer !== null) {
    clearTimeout(configSaveTimer);
    configSaveTimer = null;
  }

  const rollback = pendingConfigBefore;
  pendingConfig = null;
  pendingConfigBefore = null;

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
  // 这正是 memory.md 5.5 记录的历史 bug 换了入口。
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

  // 每批只唤醒自己的调用方，不能提前结束下一批的 await。
  const resolvers = scheduledResolvers.splice(0);
  configSaveFlight = Promise.resolve().then(async () => {
    try {
      await api.saveConfig(toSave);
      lastConfigSaveError = null;
      useApp.setState({ configError: null });
    } catch (e) {
      const detail = markConfigSaveError(e);
      useApp.setState({
        // 后续操作已产生新配置时，旧请求失败不能覆盖新操作。
        ...(rollback && useApp.getState().config === latest ? { config: rollback } : {}),
        configError: detail,
      });
    } finally {
      configSaveFlight = null;
      for (const resolve of resolvers) resolve();
    }
  });
  await configSaveFlight;
  // 关闭拦截等待的是整个队列清空，不只是当前这一批。
  if (pendingConfig) await flushConfigSave();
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
  return { hasPending: scaleApplications.size > 0 || pendingConfig !== null || configSaveFlight !== null || backgroundSaveFlight !== null || backgroundFileFlight !== null || backgroundWaiting.size > 0, error: lastConfigSaveError };
}

/** 清掉失败记录。用户明确选择「不保存直接关」时调 */
export function clearConfigSaveError(): void {
  lastConfigSaveError = null;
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

/** 三个主模块 */
export type Module = "classify" | "build" | "settings";

/** 分类模块内的二级标签 */
export type ClassifyTab = "results" | "logs" | "output" | "about";

/** 设置模块内的二级标签 */
export type SettingsTab =
  | "sources"
  | "scan"
  | "overrides"
  | "about"
  | "paths"
  | "appearance";

/** 结果表的三类筛选 */
export type SideFilter = "all" | "both-sides" | "display-only" | "unresolved";

interface AppState {
  /* ── 基础信息 ── */
  appInfo: AppInfo | null;
  config: Config | null;
  sources: SourceView[];
  loadingConfig: boolean;
  configError: string | null;

  /* ── 通知 ── */
  notices: Notice[];
  notify: {
    success: (message: string, action?: Notice["action"]) => void;
    warning: (message: string, action?: Notice["action"]) => void;
    error: (message: string, action?: Notice["action"]) => void;
  };
  dismissNotice: (id: number) => void;

  taskWarnings: { key: string; kind: "scan" | "build"; detail: string; outcome: "failed" | "cancelled" | "cancelFailed" }[];
  taskWarningSeen: string[];
  taskWarningDetails: Record<string, string>;
  warnTask: (key: string, kind: "scan" | "build", detail: string, outcome?: "failed" | "cancelled" | "cancelFailed") => void;
  acknowledgeTaskWarning: () => void;

  /* ── 统一的长任务状态（扫描 / 构建 / 复制） ── */
  scanTask: TaskState;
  buildTask: TaskState;
  applyTask: TaskState;

  /* ── 扫描 ── */
  scanning: boolean;
  stage: ScanStage | null;
  progressText: string;
  progressPercent: number | null;
  /** 逐条填充中的实时列表 */
  live: ModProfile[];
  result: ScanResult | null;
  scanError: string | null;
  selectedDir: string;
  /** 结果是否来自上次会话（用于提示「这是上次的结果」） */
  restored: boolean;
  /**
   * 未经改判覆盖的原始判定快照。
   *
   * 撤销改判时要靠它把自动结论还回去。不能拿 `result.profiles` 当基线，
   * 因为那份里已经有一条被换成手工结论了。
   * 只保存扫描或快照中未含人工裁决的档案；被覆盖且没有旧自动值的项不入基线。
   * 局部重扫更新对应档案，全量回退仅沿用同目录、同文件属性的已知自动结论。
   */
  baselineProfiles: ModProfile[];

  /* ── 分类落地 ── */
  outputPreview: OutputPreview | null;
  outputReport: OutputReport | null;
  /**
   * 上一次落地**实际写入的**三个目标目录。
   *
   * ⚠ 不能从 `outputPreview` 里取：复制成功时预览会被清空（预览是
   * 「将要发生什么」的快照，做完就作废），而报告里只有文件清单、没有目录。
   * 结果就是「复制成功了，打开目录按钮却全是灰的」——用户刚做完最想做的
   * 那件事，恰好做不了。
   *
   * 在预览算出来那一刻留一份，复制结束后仍可打开目标目录。
   */
  lastApplyTargets: OutputPreview["targets"] | null;

  /* ── 生成服务端 ── */
  clientInstance: ClientInstance | null;
  /**
   * 刚刚切换过客户端实例。
   *
   * 只用来驱动一句提示，让用户知道「旧状态已经被清掉了」。
   * 自动重置是静默的，如果没有这句话，用户会觉得
   * 「我刚才选的 Java 怎么突然没了」。
   */
  clientSwitched: boolean;
  javaRuntimes: JavaRuntime[];
  building: boolean;
  buildStageText: string;
  buildPercent: number | null;
  buildResult: BuildResult | null;
  buildError: string | null;

  /* ── 自检 ── */
  selfCheck: SelfCheckReport | null;

  /* ── 界面 ── */
  module: Module;
  classifyTab: ClassifyTab;
  settingsTab: SettingsTab;
  filter: SideFilter;
  search: string;
  /** 当前在详情面板里展开的模组 ID */
  inspectingId: string | null;
  /** 首次引导是否显示 */
  showWizard: boolean;

  /* ── 动作 ── */
  init: () => Promise<void>;
  setModule: (m: Module) => void;
  setClassifyTab: (t: ClassifyTab) => void;
  setSettingsTab: (t: SettingsTab) => void;
  setFilter: (f: SideFilter) => void;
  setSearch: (s: string) => void;
  /**
   * 换一个要扫描的目录。
   *
   * ⚠ **不是纯 set**。旧实现只改 `selectedDir`，结果列表与统计卡
   * 仍然属于上一个目录：用户选完 B 目录，顶栏副标题还写着
   * 「分类完成 128 个」，表格里全是 A 的条目，点开始分类前他无法分辨
   * 「这是 B 的结果」还是「这是 A 的残留」。
   *
   * 所以换目录时把与**那一次扫描**绑定的东西一起清掉；
   * 同一目录重复选（点两次「浏览」选同一个文件夹）不触发清空，
   * 否则用户只是想重新确认路径就把结果弄丢了。
   */
  setSelectedDir: (d: string) => void;
  inspect: (id: string | null) => void;
  dismissWizard: () => Promise<void>;
  dismissClientSwitched: () => void;

  setDensity: (d: Density) => Promise<void>;
  /** 换皮肤：同时把主题同步成该皮肤的明暗归属。 */
  setSkin: (s: Skin) => Promise<void>;
  /** 换玻璃材质（毛玻璃 / 液态玻璃），不影响玻璃开关。 */
  setMaterial: (m: Material) => Promise<void>;
  /** 开关玻璃。关掉后界面为不透明纯色，材质保留。 */
  setGlass: (on: boolean) => Promise<void>;
  setLightweight: (on: boolean) => Promise<void>;
  setUiScale: (percent: number, compactLayout?: boolean) => Promise<void>;
  setCompactLayout: (compact: boolean) => Promise<void>;
  resetAppearance: () => Promise<void>;

  /** 背景图当前解析出的 data URL。null 表示没有可用背景 */
  backgroundUrl: string | null;
  /**
   * 当前生效的自适应配色。null 表示用的是 `styles.css` 的静态令牌。
   *
   * 只读展示用（比如外观页显示「当前主色」）。**真正的注入不走这个字段**，
   * 而是 `applyPalette` 直接写行内变量——让「界面长什么样」依赖
   * React 状态会有一次渲染延迟，换背景图时会闪一下。
   */
  palette: PaletteTokens | null;
  /**
   * 当前生效的自适应文字色。null 表示用的是 `styles.css` 的静态令牌。
   *
   * 与 `palette` 同理，**真正的注入不走这个字段**，而是 `applyAdaptiveText`
   * 直接写行内变量 `--app-ink*`。这里存一份是为了让外观页能显示
   * 「当前按壁纸解出的对比度是多少」，以及让「是否达标」有据可查。
   */
  adaptiveText: api.AdaptiveText | null;
  refreshBackground: () => Promise<void>;
  /**
   * 只重算自适应文字色，不碰背景图与品牌色。
   *
   * 切主题、改压暗/卡片浓度之后都要走这条路：那几项都会改变壁纸的
   * **合成基底**，而 `--app-ink*` 是按合成基底解出来的。
   */
  refreshAdaptiveTextOnly: () => Promise<void>;
  /** 从磁盘选一张图并设为背景；传空字符串清除 */
  chooseBackground: (path: string) => Promise<void>;
  updateBackground: (patch: Partial<BackgroundConfig>) => Promise<void>;

  toggleSource: (id: string, enabled: boolean) => Promise<void>;
  setRecheck: (enabled: boolean) => Promise<void>;
  /** 改一处配置并落盘，返回的 Promise 在写盘完成后才 resolve */
  patchConfig: (fn: (c: Config) => void) => Promise<void>;
  /** 立刻把排队中的配置写盘。关闭窗口前与「保存」按钮用 */
  flushConfig: () => Promise<void>;

  runScan: () => Promise<void>;
  /** 只重扫上次结果里仍是「待确认」的那些 */
  recheckPending: () => Promise<void>;
  cancel: () => Promise<void>;
  dispatchScanCancel: () => Promise<void>;
  dispatchBuildCancel: () => Promise<void>;
  clearResult: () => Promise<void>;

  setOverride: (
    modId: string,
    requirement: SideRequirement,
    note: string,
  ) => Promise<void>;
  clearOverride: (modId: string) => Promise<void>;
  clearAllOverrides: () => Promise<void>;

  previewOutput: (overwrite: boolean) => Promise<void>;
  invalidateOutputPreview: () => void;
  /** 返回是否真的复制成功：调用方据此决定要不要点亮「已复制」 */
  applyOutput: (overwrite: boolean) => Promise<boolean>;
  cancelApply: () => Promise<void>;

  /**
   * 分类过程日志。
   *
   * 只保留最近若干条：它是排查现场，不是审计记录。界面按需筛选，
   * 不在这里做过滤——过滤属于视图，属于状态只会让两份列表不同步。
   */
  classifyLog: ClassifyLogEntry[];
  /** 因超出上限被丢弃的条数 */
  classifyLogDropped: number;
  /** 区间计数预算耗尽时仅提供已知下界，等待后端快照校准。 */
  classifyLogDroppedAtLeast: boolean;
  /** 开始记录分类日志（新一轮扫描前调用） */
  resetClassifyLog: () => Promise<void>;
  /** 补拉一次全量日志，用于扫描结束后校准 */
  refreshClassifyLog: () => Promise<void>;
  /** 导出分类日志到目录，返回写出的文件路径 */
  exportClassifyLog: (directory: string) => Promise<string[]>;

  probeClient: (root: string, allowUnrecognized?: boolean) => Promise<void>;
  findJava: (force?: boolean) => Promise<void>;
  /** 是否已经扫描过 Java。用于避免每次进页面都重扫 */
  javaScanned: boolean;
  /** Java 扫描进行中 */
  javaLoading: boolean;
  /**
   * 当前选中的 java.exe 路径。
   *
   * 放在 store 而不是 Build 页的局部 state：探测客户端实例之后要
   * 按游戏版本自动挑一个 Java（`pickJavaFor`），而探测逻辑在 store 里。
   * 两边各存一份会出现「自动挑了但界面没变」。
   */
  javaPath: string;
  setJavaPath: (path: string) => void;
  inspectJava: (path: string) => Promise<boolean>;
  startBuild: (params: {
    clientRoot: string;
    worldName?: string | null;
    outDir: string;
    javaPath: string;
    copyDirs: string[];
    verifyLaunch: boolean;
    /** 开服检测：真的跑一次服务端，失败时把日志与诊断交出来 */
    checkLaunch: boolean;
    zipAfter: boolean;
    zipOnly?: boolean;
    /** 服务端图标来源图片路径；为空表示不生成 */
    serverIcon: string | null;
    acceptEula: boolean;
    /** 用户明确确认「就用这个低版本 Java 继续」 */
    acceptJavaRisk: boolean;
    /** 本次生成明确确认保留待确认项，不复用其它批次的确认。 */
    acceptUnresolved?: boolean;
  }) => Promise<void>;
  cancelBuild: () => Promise<void>;

  /* ── 系统集成：统一带成功/失败反馈。返回值表示「是否真的成功」 ── */
  openPathSafe: (path: string, successMessage?: string) => Promise<boolean>;
  revealPath: (path: string) => Promise<boolean>;
  copyFileName: (name: string) => Promise<boolean>;
  copyText: (text: string) => Promise<boolean>;
  copySummary: () => Promise<boolean>;

  runSelfCheck: () => Promise<void>;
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
  const id = ++noticeSeq;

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
    unresolved: 0,
    contested: 0,
    damaged: 0,
    elapsed_ms: 0,
  };
}

/** 从扫描阶段里取出「已处理数」。取不到就返回 0，不要编一个数字 */
function stageDone(stage: ScanStage): number {
  switch (stage.kind) {
    case "reading-metadata":
      return stage.done;
    case "local-verdict":
      return stage.done;
    case "querying-source":
      return stage.done;
    case "rechecking":
      return stage.done;
    case "finished":
      return stage.total;
    default:
      return 0;
  }
}

/** 从扫描阶段里取出「总数」。取不到就返回 0 */
function stageTotal(stage: ScanStage): number {
  switch (stage.kind) {
    case "enumerating":
      return stage.found;
    case "reading-metadata":
      return stage.total;
    case "local-verdict":
      return stage.total;
    case "querying-source":
      return stage.total;
    case "rechecking":
      return stage.total;
    case "finished":
      return stage.total;
    default:
      return 0;
  }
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

function applyLightweight(on: boolean) {
  if (on) document.documentElement.dataset.lightweight = "true";
  else delete document.documentElement.dataset.lightweight;
}

function applyDensity(_density: Density) {
  const root = document.documentElement;
  root.classList.remove("density-comfortable", "density-compact");
  root.classList.add("density-compact");
}

/**
 * 把外观三件事写到根元素上。
 *
 * ── 三个属性各管什么，别混 ──
 *
 * | 属性 | 取值 | 谁在用 |
 * |---|---|---|
 * | `data-skin` | abyss / aurora / … | CSS 里那一整套语义配色（画布、表面、文字、强调色、边框） |
 * | `data-material` | frosted / liquid | 模糊强度、边缘高光、折射 |
 * | `panel-glass` 类 | 有 = 开玻璃 | 壁纸透不透、要不要背景模糊、要不要采样壁纸文字 |
 *
 * ⚠ `data-material` 与「开不开玻璃」是**两件事**。关掉玻璃时材质属性
 * 仍然写着用户挑的那档——它只是暂时不生效，重新打开就回来。
 * 旧版把这两件事塞进一个四档枚举里，于是用户关掉玻璃就丢掉了材质。
 *
 * ⚠ `data-skin` 必须写在 `<html>` 上，不能用 `.app-shell` 之类的容器：
 * 皮肤令牌要作用到整棵子树（标题栏、弹层、下拉、原生颜色），
 * 挂在中间某层会让 fixed 定位的弹层拿不到自己的配色。
 */
function applyAppearance(
  skin: Skin,
  material: Material,
  glass: boolean,
): void {
  const root = document.documentElement;
  root.dataset.skin = skin;
  root.dataset.material = material;
  // 玻璃开关：`panel-glass` 存在即启用。CSS 里所有「透出壁纸」的分支
  // 都挂在这个类上（见 styles.css 的 `html.panel-glass` 段）。
  root.classList.toggle("panel-glass", glass);
  // 清掉历史遗留的类，避免旧选择器继续命中。
  // `style-glass` / `style-refined` 是更早那套「风格」体系的残渣，
  // `surface-*` 是本轮之前四档材质的残渣。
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
   * 三次踩过的同一个坑（memory.md 11.11 二 / 11.9 坑二）：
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
 * 把一个自定义主色应用为整套配色。
 *
 * 推导在**后端**完成（与自动取色共用同一个 `tokens_from_accent`），
 * 前端只负责写入 CSS 变量。这样「自动」与「手动」的对比度保证
 * 天然一致——不会出现「自动的安全、手动的会瞎」。
 *
 * 传空字符串或非法色值时清空覆盖，回到当前默认（自动取色或静态令牌）。
 */
export function applyCustomPalette(hex: string) {
  void (async () => {
    if (!hex.trim()) {
      applyPalette(null);
      return;
    }
    try {
      const tokens = await api.paletteFromAccent(hex);
      // 形态非法时后端返回 null：保持现状，不清空也不报错
      if (tokens) applyPalette(tokens);
    } catch {
      // 浏览器预览、或命令未注册：静默保持现状
    }
  })();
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
 * ⚠ `--user-blur`（面板磨砂）不在这里写：它是「表面」的参数，
 * 归 `updateBackground` 的另一个分支管。两者混用会出现
 * 「调背景模糊，卡片跟着糊」——第一版踩过，别合并。
 *
 * ⚠ 这里写的变量**只影响背景图本身**，不影响内容区的可读性。
 * 内容区是实色的，背景只从窗口四周留白（`--window-inset`）与
 * 独立的 `.bg-mask` 层里透出来——那两层由 CSS 固定值控制，不接用户参数。
 */
function applyBackground(
  url: string | null,
  bg: BackgroundConfig | undefined,
) {
  const root = document.documentElement;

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
  // 与 `--app-card-opacity` 不同，那个有 0.12 的下限——卡片全透明会让
  // 表格文字直接压在壁纸上，看起来像界面坏了。
  const opacity = clamp01(bg?.opacity, 1);
  root.style.setProperty("--app-bg-opacity", String(opacity));

  // 背景图自身的高斯模糊。上限取 40px：
  // 再高在 4K 壁纸上会明显拖慢首帧，观感也不再提升。
  const backdropBlur = clamp01(bg?.backdrop_blur, 0);
  root.style.setProperty("--app-bg-blur", `${Math.round(backdropBlur * 40)}px`);

  // 卡片底色的不透明度。这是「背景能不能从卡片里透出来」的唯一旋钮。
  //
  // ⚠ 下限 0.12：与 Rust 侧 `effective_card_opacity` 保持一致。
  // 卡片完全透明时，表格文字会直接压在壁纸上——用户调到这里只会看到
  // 「界面坏了」，而不是「更通透」。0.12 仍然极透，但还能给文字一层最薄的底。
  const cardOpacity = Math.max(0.12, clamp01(bg?.card_opacity, 0.62));
  root.style.setProperty("--app-card-opacity", String(cardOpacity));

  // 玻璃模糊由用户连续控制；0 为清晰，最大 20px。
  const blur = clamp01(bg?.blur, 0.12);
  root.style.setProperty("--user-blur", `${(blur * 20).toFixed(2)}px`);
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
  stage: null,
  progressText: "",
  progressPercent: null,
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

  selfCheck: null,

  backgroundUrl: null,
  palette: null,
  adaptiveText: null,

  module: "classify",
  classifyTab: "results",
  settingsTab: "sources",
  filter: "all",
  search: "",
  inspectingId: null,
  showWizard: false,

  async init() {
    if (initFlight) return initFlight;
    const before = get();
    const token = scanToken;
    const flight = (async () => {
      set({ loadingConfig: true, configError: null });
      try {
        const [info, view, last] = await Promise.all([
          api.getAppInfo(),
          api.loadConfig(),
          api.loadLastResult().catch((error: unknown) => {
            console.warn("[init] 恢复上次结果失败：", error);
            return null;
          }),
        ]);
        // 重试期间的新配置修改优先，不用迟到的整份配置覆盖用户输入。
        if (get().config !== before.config) return;

        applyTheme(view.config.ui.theme);
        applyDensity(view.config.ui.density);
        applyLightweight(view.config.ui.lightweight ?? false);
        applyCompactLayout(view.config.ui.compact_layout ?? true);
        applyAppearance(view.config.ui.skin, view.config.ui.material, view.config.ui.glass);
        try {
          await applyTrackedUiScale(view.config.ui.scale_percent);
        } catch (error) {
          get().notify.error(t("ap.scale.failed", { detail: formatUserError(error) }));
        }
        // 缩放等待期间的配置更改优先，不能被旧初始化快照覆盖。
        if (get().config !== before.config) return;

        // 只在首次初始化恢复磁盘结果；重试不能覆盖已经开始的新扫描与改判。
        const restore = before.config === null && token === scanToken &&
          get().selectedDir === before.selectedDir && !get().scanning;
        const baseline = restore && last ? automaticBaselines(last.profiles) : [];
        const activeOverrides = new Set(view.config.overrides.map((entry) => entry.mod_id));
        const removedOverrides = restore && last
          ? last.profiles.filter((profile) => profile.mod_id && hasManualVerdict(profile) && !activeOverrides.has(profile.mod_id)).map((profile) => profile.mod_id)
          : [];
        const restoredSnapshot = restore && last
          ? restoreAutoVerdicts(last.profiles, baseline, removedOverrides)
          : [];
        const patched = restore && last ? applyOverrides(restoredSnapshot, view.config.overrides) : [];
        set({
          appInfo: info,
          config: view.config,
          sources: view.sources,
          ...(restore ? {
            selectedDir: view.config.paths.last_mods_dir ?? "",
            result: last ? { ...last, profiles: patched, summary: recountAll(patched, last.summary) } : null,
            live: patched,
            // 人工裁决不构成自动基线；历史快照中未被覆盖的档案才可用于还原。
            baselineProfiles: baseline,
            restored: last !== null,
          } : {}),
          showWizard: !view.config.ui.first_run_done,
        });
        const unavailable = restore && last ? unavailableAutoCount(last.profiles, baseline, removedOverrides) : 0;
        if (unavailable > 0) {
          get().notify.warning(t("notice.overrideAutoUnavailable", { count: unavailable }));
        }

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
    initFlight = flight;
    try {
      await flight;
    } finally {
      if (initFlight === flight) initFlight = null;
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
    scanToken += 1;
    disposeScanEvents?.();
    disposeScanEvents = null;

    set({
      selectedDir,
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
      stage: null,
    });
  },
  setJavaPath: (javaPath) => {
    javaSelectionSeq += 1;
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
    const seq = ++bgSeq;
    if (!get().config?.ui.glass) {
      applyAdaptiveText(null);
      set({ adaptiveText: null });
      return;
    }
    try {
      if (isVisualPaused()) return;
      const ink = await api.getAdaptiveText();
      if (seq !== bgSeq || isVisualPaused()) return;
      applyAdaptiveText(ink);
      set({ adaptiveText: ink });
    } catch {
      // 取不到结论就回落静态令牌——这是正常路径，不是错误
      if (seq === bgSeq && !isVisualPaused()) {
        applyAdaptiveText(null);
        set({ adaptiveText: null });
      }
    }
  },

  async setDensity(_density) {
    const density: Density = "compact";
    appearanceEditSeq.density += 1;
    applyDensity(density);
    set((s) => ({
      config: s.config ? { ...s.config, ui: { ...s.config.ui, density } } : null,
    }));
    await get().patchConfig((c) => {
      c.ui.density = density;
    });
  },

  async setSkin(skin) {
    appearanceEditSeq.skin += 1;
    appearanceEditSeq.theme += 1;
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
    const light = SKIN_IS_LIGHT[skin];
    const nextTheme: Theme = light ? "light" : "dark";
    const seq = ++bgSeq;

    applyTheme(nextTheme);
    applyAppearance(skin, cur.ui.material, cur.ui.glass);
    // 旧采样属于上一套底色，先撤回，避免浅色皮肤的深色字留在屏幕上
    applyPalette(null);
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
    set({ palette: null, adaptiveText: null });

    await get().patchConfig((c) => {
      c.ui.skin = skin;
      c.ui.theme = nextTheme;
    });
    if (seq !== bgSeq || isVisualPaused()) return;

    // 保存失败可能回滚配置，DOM 必须跟随实际留下的值
    const kept = get().config?.ui;
    applyTheme(kept?.theme ?? nextTheme);
    applyAppearance(
      kept?.skin ?? skin,
      kept?.material ?? cur.ui.material,
      kept?.glass ?? cur.ui.glass,
    );
    await get().refreshAdaptiveTextOnly();
  },

  async setMaterial(material) {
    appearanceEditSeq.material += 1;
    const cur = get().config;
    if (!cur) return;
    // 材质只影响模糊与高光，不改字色，所以不必重算采样。
    applyAppearance(cur.ui.skin, material, cur.ui.glass);
    // 同样不提前写 config：见 setSkin 里那段说明
    await get().patchConfig((c) => {
      c.ui.material = material;
    });
    // 保存失败可能回滚，DOM 跟随实际留下的值
    const kept = get().config?.ui;
    if (kept) applyAppearance(kept.skin, kept.material, kept.glass);
  },

  async setCompactLayout(compact) {
    await get().setUiScale(DEFAULT_UI_SCALE, compact);
  },

  async setUiScale(percent, compactLayout) {
    if (!get().config) return;
    const version = ++appearanceEditSeq.scale;
    const next = normalizeUiScale(percent);
    // 原生拒绝或失败时不保存尚未生效的选择。
    try {
      await applyTrackedUiScale(next);
    } catch (error) {
      if (version === appearanceEditSeq.scale) {
        await applyTrackedUiScale(get().config?.ui.scale_percent).catch(() => {});
      }
      throw error;
    }
    if (version !== appearanceEditSeq.scale) return;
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

  async setLightweight(on) {
    appearanceEditSeq.lightweight += 1;
    if (!get().config) return;
    applyLightweight(on);
    await get().patchConfig((c) => { c.ui.lightweight = on; });
    applyLightweight(get().config?.ui.lightweight ?? false);
  },

  async setGlass(on) {
    appearanceEditSeq.glass += 1;
    const cur = get().config;
    if (!cur) return;
    // 玻璃开关会改变「壁纸透不透」，所以旧文字采样立即作废。
    const seq = ++bgSeq;
    applyAppearance(cur.ui.skin, cur.ui.material, on);
    applyAdaptiveText(null);
    // 同样不提前写 config：见 setSkin 里那段说明
    set({ adaptiveText: null });
    await get().patchConfig((c) => {
      c.ui.glass = on;
    });
    if (seq !== bgSeq || isVisualPaused()) return;
    const kept = get().config?.ui;
    if (kept) applyAppearance(kept.skin, kept.material, kept.glass);
    await get().refreshAdaptiveTextOnly();
  },

  /**
   * 恢复默认外观：主题 + 风格 + 背景 + 密度四项一起。
   *
   * 逐个改会让界面连续闪四次（每步都重渲染一遍主题/风格），
   * 所以这里一次性算好新配置、一次性应用、一次性落盘。
   */
  async resetAppearance() {
    const versions = { ...appearanceEditSeq };
    let preservationSave: Promise<void> | undefined;
    await get().flushConfig();
    await runBackgroundFileOperation(async () => {
      const before = get().config?.ui;
      if (!before) return;
      // 先确认原生默认比例可应用，权限失败时不落盘未生效的默认缩放。
      await applyTrackedUiScale(DEFAULT_UI_SCALE);
      let saved;
      try {
        saved = await api.resetAppearanceConfig();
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
        theme: appearanceEditSeq.theme === versions.theme && latest.theme === before.theme ? saved.theme : latest.theme,
        density: appearanceEditSeq.density === versions.density && latest.density === before.density ? saved.density : latest.density,
        skin: appearanceEditSeq.skin === versions.skin && latest.skin === before.skin ? saved.skin : latest.skin,
        material: appearanceEditSeq.material === versions.material && latest.material === before.material ? saved.material : latest.material,
        glass: appearanceEditSeq.glass === versions.glass && latest.glass === before.glass ? saved.glass : latest.glass,
        lightweight: appearanceEditSeq.lightweight === versions.lightweight && latest.lightweight === before.lightweight ? (saved.lightweight ?? false) : latest.lightweight,
        scale_percent: appearanceEditSeq.scale === versions.scale && latest.scale_percent === before.scale_percent ? normalizeUiScale(saved.scale_percent) : normalizeUiScale(latest.scale_percent),
        compact_layout: appearanceEditSeq.scale === versions.scale && latest.compact_layout === before.compact_layout ? (saved.compact_layout ?? true) : (latest.compact_layout ?? true),
        background: saved.background,
      };
      ++bgSeq;
      applyTheme(ui.theme);
      applyDensity(ui.density);
      applyLightweight(ui.lightweight ?? false);
      applyAppearance(ui.skin, ui.material, ui.glass);
      applyCompactLayout(ui.compact_layout);
      applyBackground(null, undefined);
      applyPalette(null);
      applyAdaptiveText(null);
      set({
        config: { ...current, ui },
        backgroundUrl: null,
        palette: null,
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

  async refreshBackground() {
    if (!api.IN_TAURI || isVisualPaused()) return;
    // 记住这次请求的序号：用户快速连点两下「选图」时，
    // 先发出去的那次可能后返回，把新的覆盖掉。
    const seq = ++bgSeq;
    try {
      const url = await api.backgroundUrl();
      if (seq !== bgSeq || isVisualPaused()) return;
      const bg = get().config?.ui.background;
      applyBackground(url, bg);
      set({ backgroundUrl: url });
    } catch {
      // 读背景失败不该打扰用户：回落到底色即可
      if (seq === bgSeq && !isVisualPaused()) {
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
    if (seq !== bgSeq || isVisualPaused()) return;
    applyPalette(null);
    try {
      const tokens = await api.getAdaptivePalette();
      // 期间用户又换了图，这次结果作废
      if (seq !== bgSeq || isVisualPaused()) return;
      applyPalette(tokens);
      set({ palette: tokens });
    } catch {
      // 取色失败是正常回落路径：静态令牌已经在生效，什么都不用做
      if (seq === bgSeq && !isVisualPaused()) set({ palette: null });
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
      if (seq !== bgSeq || isVisualPaused()) return;
      const ink = await api.getAdaptiveText();
      if (seq !== bgSeq || isVisualPaused()) return;
      applyAdaptiveText(ink);
      set({ adaptiveText: ink });
    } catch {
      // 浏览器预览 / 命令未注册 / 无背景图：回落到静态令牌，不打扰用户
      if (seq === bgSeq && !isVisualPaused()) {
        applyAdaptiveText(null);
        set({ adaptiveText: null });
      }
    }
  },

  async chooseBackground(path) {
    await get().flushConfig();
    await runBackgroundFileOperation(async () => {
      const bg = await api.setBackground(path);
      set((s) => ({
        config: s.config ? { ...s.config, ui: { ...s.config.ui, background: bg } } : null,
      }));
      await get().refreshBackground();
    });
  },

  async updateBackground(patch) {
    if (backgroundFileFlight) {
      const waiting = backgroundFileFlight.catch(() => {}).then(() => get().updateBackground(patch));
      backgroundWaiting.add(waiting);
      try {
        await waiting;
      } finally {
        backgroundWaiting.delete(waiting);
      }
      return;
    }
    const cur = get().config?.ui.background;
    if (!cur) return;
    if (!backgroundSaveFlight) backgroundSaved = { ...cur };
    const next = { ...cur, ...patch };
    const seq = ++backgroundEditSeq;
    ++bgSeq;
    set((s) => ({
      config: s.config ? { ...s.config, ui: { ...s.config.ui, background: next } } : null,
    }));
    applyBackground(next.enabled ? get().backgroundUrl : null, next);

    const previous = backgroundSaveFlight;
    const flight = (async () => {
      if (previous) await previous;
      // 整份配置写入已经开始时，必须等它结束再发送背景参数。
      if (configSaveFlight) await configSaveFlight;
      try {
        const saved = await api.updateBackgroundOptions({
          enabled: next.enabled,
          fit: next.fit,
          dim: next.dim,
          blur: next.blur,
          opacity: next.opacity,
          backdrop_blur: next.backdrop_blur,
          card_opacity: next.card_opacity,
        });
        backgroundSaved = saved;
        if (seq !== backgroundEditSeq) return;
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
        if (seq !== backgroundEditSeq) return;
        const saved = backgroundSaved;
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
    backgroundSaveFlight = flight;
    try {
      await flight;
    } finally {
      if (backgroundSaveFlight === flight) {
        backgroundSaveFlight = null;
        backgroundSaved = null;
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
    const before = get().config;
    if (!before) return;

    const next: Config = structuredClone(before);
    fn(next);
    set({ config: next });

    await scheduleConfigSave(next, before);
  },

  async flushConfig() {
    await flushConfigSave();
  },

  async toggleSource(id, enabled) {
    set((s) => ({
      sources: s.sources.map((x) => (x.id === id ? { ...x, enabled } : x)),
    }));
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
  async runScan() {
    const { selectedDir, config } = get();
    if (!selectedDir || !config || get().scanning) return;

    const myToken = ++scanToken;
    scanStarting = true;
    scanReady = false;
    scanCancelSent = false;

    // 日志先本地清空（同步），订阅与补拉放到后台。
    //
    // 不能 await 在扫描之前：日志是辅助功能，它的网络/事件订阅延迟
    // 不该推迟扫描启动，否则「点了开始要等一下才动」。
    // 补拉一次全量兜住「事件在订阅完成前就发出」的窗口。
    void get().resetClassifyLog().catch((error: unknown) => {
      if (myToken !== scanToken) return;
      get().notify.warning(t("error.withNextStep", { detail: formatUserError(error) }));
    });

    set({
      scanning: true,
      scanError: null,
      stage: null,
      progressText: t("classify.preparing"),
      progressPercent: 0,
      live: [],
      result: null,
      baselineProfiles: [],
      restored: false,
      inspectingId: null,
      outputPreview: null,
      outputReport: null,
      classifyTab: "results",
      scanTask: {
        status: "running",
        stage: t("classify.preparing"),
        percent: 0,
        current: null,
        error: null,
        retryable: false,
        logPath: null,
        done: 0,
        total: 0,
      },
    });

    // 订阅进度与逐行事件。
    //
    // 两个监听器都要在 `finally` 里退订，且**必须在 try 之内创建**：
    // 曾经它们写在 try 外面，第二个 `listen` 一旦抛错（WebView 未就绪、
    // 窗口正在销毁），第一个监听器就永远退不掉了，多次扫描会叠加多层。
    //
    // 每个事件都带 `run_id`，这里用它丢弃过期事件；再叠一层本地 token，
    // 覆盖「还没拿到 run_id」的那段窗口期。
    let myRun = 0;
    let unlistenProgress: (() => void) | undefined;
    let unlistenRow: (() => void) | undefined;

    let eventsClosed = false;
    const rows = createScanRowBatch<ModProfile>((updates) => {
      if (eventsClosed || myToken !== scanToken) return;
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
    const disposeEvents = () => {
      eventsClosed = true;
      rows.dispose();
      unlistenProgress?.();
      unlistenRow?.();
      unlistenProgress = undefined;
      unlistenRow = undefined;
      if (disposeScanEvents === disposeEvents) disposeScanEvents = null;
    };
    disposeScanEvents?.();
    disposeScanEvents = disposeEvents;

    /** 事件是否属于本轮。结束后即使补拉日志尚未返回也不再接收事件。 */
    const isCurrent = (runId: number) =>
      !eventsClosed && myToken === scanToken && (myRun === 0 || runId === myRun);

    try {
      unlistenProgress = await api.onScanProgress((p) => {
        if (scanStarting || !isCurrent(p.run_id)) return;
        scanReady = true;
        if (get().scanTask.status === "cancelling") void get().dispatchScanCancel();
        set((s) => ({
          stage: p.stage,
          progressText: api.describeStage(p.stage),
          progressPercent: api.stagePercent(p.stage) ?? undefined,
          scanTask: {
            ...s.scanTask,
            // 已经是「取消中」就别被进度事件推回「运行中」——
            // 否则用户点了停止，状态条会闪回「正在扫描」，看起来像取消没生效
            status: s.scanTask.status === "cancelling" ? "cancelling" : "running",
            stage: api.describeStage(p.stage),
            percent: api.stagePercent(p.stage),
            done: stageDone(p.stage),
            total: stageTotal(p.stage),
          },
        }));
      });

      if (myToken !== scanToken || eventsClosed) return;
      unlistenRow = await api.onScanRow((p) => {
        if (scanStarting || !isCurrent(p.run_id)) return;
        scanReady = true;
        if (get().scanTask.status === "cancelling") void get().dispatchScanCancel();
        // 行更新可能乱序或重复；按下标合并，进度仍由独立阶段事件提供。
        rows.push(p.index, p.profile);
      });

      if (myToken !== scanToken || eventsClosed) return;
      if (get().scanTask.status === "cancelling") {
        scanStarting = false;
        get().warnTask(`scan-${myToken}`, "scan", t("task.warning.cancelled"), "cancelled");
        set({ scanning: false, scanTask: taskCancelled(0, 0, t("task.warning.cancelled")) });
        return;
      }
      scanStarting = false;
      const result = await api.startScan({
        directory: selectedDir,
        recheck: config.recheck.enabled,
      });

      // token 已经变了说明用户在等待期间又发起了新一轮或清空了结果，
      // 这一轮的结果就不要再写进界面了（否则会把新一轮的数据覆盖掉）。
      if (myToken !== scanToken) return;

      // 用后端给的真实 run_id 校准，之后只认这一轮的事件
      myRun = result.run_id;
      // 返回值是完整权威快照，不让尚未发布或迟到的事件覆盖它。
      disposeEvents();

      const summary = result.summary;
      if (!result.cancelled && get().scanTask.status === "cancelling") get().warnTask(`scan-late-${myToken}`, "scan", t("task.warning.cancelTooLate"), "cancelFailed");
      if (result.cancelled) get().warnTask(`scan-${myToken}`, "scan", t("task.warning.cancelled"), "cancelled");
      set({
        result,
        live: result.profiles,
        // 扫描返回值可能已套用手动改判，只有真实自动裁决可作为还原基线。
        baselineProfiles: automaticBaselines(result.profiles),
        scanning: false,
        progressPercent: 100,
        progressText: result.cancelled
          ? t("classify.stopped", { count: summary.total })
          : t("classify.done", { count: summary.total }),
        scanTask: result.cancelled
          ? taskCancelled(summary.total, summary.total, t("task.cancelled", { count: summary.total }))
          : taskSuccess(
              summary.total,
              summary.total,
              t("classify.done", { count: summary.total }),
            ),
      });

      for (const warning of result.warnings ?? []) get().notify.warning(warning);

      // 事件可能丢包（窗口切走、推送失败）。结束前补拉一次全量，
      // 让用户导出到的内容与内存里的一致。
      await get().refreshClassifyLog().catch((e: unknown) => {
        get().notify.warning(t("error.withNextStep", { detail: formatUserError(e) }));
      });
    } catch (e) {
      if (myToken !== scanToken) return;
      // 没有最终快照时保留已收到的行，包括不足一批的尾部。
      rows.flush();
      disposeEvents();

      const detail = formatUserError(e);
      get().warnTask(`scan-${myToken}`, "scan", detail);
      set((s) => ({
        scanning: false,
        scanError: detail,
        progressText: "",
        progressPercent: null,
        scanTask: taskFailed(t("task.scanTitle"), detail, {
          retryable: true,
          done: s.scanTask.done,
          total: s.scanTask.total,
        }),
      }));
    } finally {
      if (myToken === scanToken) scanStarting = false;
      disposeEvents();
    }
  },

  /**
   * 只重扫上次结果里仍是「待确认」的那些。
   *
   * 交给后端自己按「上次结果 + 目录一致性」筛选（文档 20.6 已定口径：
   * 前端只传目录）。前端只做两件事：拿到新结果后合并进界面。
   */
  async recheckPending() {
    const { selectedDir, config, result } = get();
    if (!selectedDir || !config || get().scanning) return;

    const pendingCount =
      result?.profiles.filter((p) => p.verdict.requirement === "unresolved").length ?? 0;
    if (pendingCount === 0) {
      get().notify.warning(t("results.recheckPendingEmpty"));
      return;
    }

    const myToken = ++scanToken;
    scanStarting = true;
    scanReady = false;
    scanCancelSent = false;
    void get().resetClassifyLog().catch((error: unknown) => {
      if (myToken !== scanToken) return;
      get().notify.warning(t("error.withNextStep", { detail: formatUserError(error) }));
    });

    set({
      scanning: true,
      scanError: null,
      progressText: t("classify.preparing"),
      progressPercent: 0,
      inspectingId: null,
      outputPreview: null,
      scanTask: {
        status: "running",
        stage: t("classify.preparing"),
        percent: 0,
        current: null,
        error: null,
        retryable: false,
        logPath: null,
        done: 0,
        total: pendingCount,
      },
    });

    let unlistenProgress: (() => void) | undefined;
    let unlistenRow: (() => void) | undefined;
    let myRun = 0;
    let eventsClosed = false;
    const disposeEvents = () => {
      eventsClosed = true;
      unlistenProgress?.();
      unlistenRow?.();
      unlistenProgress = undefined;
      unlistenRow = undefined;
      if (disposeScanEvents === disposeEvents) disposeScanEvents = null;
    };
    disposeScanEvents?.();
    disposeScanEvents = disposeEvents;
    const isCurrent = (runId: number) =>
      !eventsClosed && myToken === scanToken && (myRun === 0 || runId === myRun);

    try {
      unlistenProgress = await api.onScanProgress((p) => {
        if (scanStarting || !isCurrent(p.run_id)) return;
        scanReady = true;
        if (get().scanTask.status === "cancelling") void get().dispatchScanCancel();
        set((s) => ({
          stage: p.stage,
          progressText: api.describeStage(p.stage),
          progressPercent: api.stagePercent(p.stage) ?? undefined,
          scanTask: {
            ...s.scanTask,
            status: s.scanTask.status === "cancelling" ? "cancelling" : "running",
            stage: api.describeStage(p.stage),
            percent: api.stagePercent(p.stage),
            done: stageDone(p.stage),
            total: stageTotal(p.stage),
          },
        }));
      });

      // 局部重扫结果完成后再合并；行事件可能乱序或重复，不用于计数。
      if (myToken !== scanToken || eventsClosed) return;
      unlistenRow = await api.onScanRow((p) => {
        if (scanStarting || !isCurrent(p.run_id)) return;
        scanReady = true;
        if (get().scanTask.status === "cancelling") void get().dispatchScanCancel();
      });

      if (myToken !== scanToken || eventsClosed) return;
      if (get().scanTask.status === "cancelling") {
        scanStarting = false;
        get().warnTask(`scan-${myToken}`, "scan", t("task.warning.cancelled"), "cancelled");
        set({ scanning: false, scanTask: taskCancelled(0, pendingCount, t("task.warning.cancelled")) });
        return;
      }
      scanStarting = false;
      const fresh = await api.startScan({
        directory: selectedDir,
        recheck: false,
        only_unresolved: true,
      });

      if (myToken !== scanToken) return;
      myRun = fresh.run_id;
      disposeEvents();
      if (!fresh.cancelled && get().scanTask.status === "cancelling") get().warnTask(`scan-late-${myToken}`, "scan", t("task.warning.cancelTooLate"), "cancelFailed");
      if (fresh.cancelled) get().warnTask(`scan-${myToken}`, "scan", t("task.warning.cancelled"), "cancelled");

      // 合并：把新结论按 id 覆盖回原列表，保留不在本批里的条目。
      // 直接替换会把「已确定的 116 条」弄丢，界面上只剩 12 条。
      set((s) => {
        const fullScan = fresh.partial === false;
        const byId = new Map(fresh.profiles.map((p) => [p.id, p]));
        const merged = fullScan ? fresh.profiles : s.live.map((p) => byId.get(p.id) ?? p);
        // 取消没有保存新结果，不能抹掉之前尚未成功保存的警告。
        const warnings = fresh.cancelled
          ? [...new Set([...(s.result?.warnings ?? []), ...(fresh.warnings ?? [])])]
          : fresh.warnings ?? [];
        const mergedResult = fullScan
          ? { ...fresh, warnings }
          : s.result
            ? {
                ...s.result,
                // 仅成功局部重扫会更新后端完整快照；取消时仍沿用此前已保存的标识。
                run_id: fresh.cancelled ? s.result.run_id : fresh.run_id,
                finished_at: fresh.cancelled ? s.result.finished_at : fresh.finished_at,
                warnings,
                profiles: s.result.profiles.map((p) => byId.get(p.id) ?? p),
              }
            : null;
        const profilesForSummary = mergedResult?.profiles ?? merged;
        const progressText = fresh.cancelled
          ? t("classify.stopped", { count: fresh.profiles.length })
          : t("classify.done", { count: profilesForSummary.length });

        return {
          live: merged,
          baselineProfiles: updateAutomaticBaselines(
            fresh.profiles,
            s.baselineProfiles,
            normalizeDir(s.result?.directory ?? "") === normalizeDir(fresh.directory),
            fullScan,
          ),
          result: mergedResult
            ? {
                ...mergedResult,
                summary: fullScan ? fresh.summary : recountAll(profilesForSummary, s.result?.summary ?? emptySummary()),
              }
            : null,
          scanning: false,
          progressPercent: 100,
          progressText,
          scanTask: fresh.cancelled
            ? taskCancelled(fresh.profiles.length, pendingCount, progressText)
            : taskSuccess(fresh.profiles.length, fresh.profiles.length, progressText),
          outputPreview: null,
        };
      });

      for (const warning of fresh.warnings ?? []) get().notify.warning(warning);
      if (!fresh.cancelled) get().notify.success(t("classify.done", { count: fresh.profiles.length }));
      await get().refreshClassifyLog().catch((e: unknown) => {
        get().notify.warning(t("error.withNextStep", { detail: formatUserError(e) }));
      });
    } catch (e) {
      if (myToken !== scanToken) return;
      const detail = formatUserError(e);
      get().warnTask(`scan-${myToken}`, "scan", detail);
      set((s) => ({
        scanning: false,
        scanError: detail,
        progressText: "",
        progressPercent: null,
        scanTask: taskFailed(t("task.scanTitle"), detail, {
          retryable: true,
          done: s.scanTask.done,
          total: s.scanTask.total,
        }),
      }));
    } finally {
      if (myToken === scanToken) scanStarting = false;
      disposeEvents();
    }
  },

  async cancel() {
    if (!get().scanning || get().scanTask.status !== "running") return;
    scanCancelSent = false;
    // 先把状态切到「取消中」再发命令：按钮要立刻变成不可点的
    //「正在停止…」，否则用户会连点，而每一次点击都是一次 IPC。
    set((s) => ({
      progressText: t("classify.stopping"),
      scanTask:
        s.scanTask.status === "running"
          ? { ...s.scanTask, status: "cancelling", stage: t("task.cancelling") }
          : s.scanTask,
    }));

    if (!scanStarting && scanReady) await get().dispatchScanCancel();
  },

  async dispatchScanCancel() {
    if (scanCancelSent || !get().scanning || get().scanTask.status !== "cancelling") return;
    scanCancelSent = true;
    const token = scanToken;
    try {
      await api.cancelScan();
    } catch (e) {
      if (token === scanToken) scanCancelSent = false;
      get().warnTask(`scan-cancel-${++cancelWarningSequence}`, "scan", formatUserError(e), "cancelFailed");
      // 取消失败要告诉用户，但不能把界面卡在「取消中」——
      // 后端可能已经停了，也可能还在跑，让扫描自然结束最稳。
      get().notify.warning(t("error.withNextStep", { detail: formatUserError(e) }));
      if (token !== scanToken || !get().scanning) return;
      set((s) => ({
        // ⚠ 回滚时**不能**用 `progressText` 当 stage：函数开头已经把它
        // 改成「正在停止」了，拿它回滚会让状态条出现「正在扫描 N/M」
        // 与「正在停止」两句话打架。这里给一个与进度无关的固定值。
        // （`cancelApply` 里同一条已修过，这是它的兄弟分支。）
        progressText: "",
        scanTask:
          s.scanTask.status === "cancelling"
            ? { ...s.scanTask, status: "running", stage: t("task.scanTitle") }
            : s.scanTask,
      }));
    }
  },

  /**
   * 清空结果。
   *
   * 文档 P2「清空结果的失败没有反馈」：原来同步清界面、后端失败被忽略，
   * 用户看到清空了但重启后结果又回来。现在**先清后端，成功了再清界面**。
   */
  async clearResult() {
    if (get().scanning) { get().notify.warning(t("task.warning.scanBusy")); return; }
    // 让还在跑的这一轮作废：清空之后到达的进度/行事件都不该再写进界面
    scanToken += 1;
    disposeScanEvents?.();
    disposeScanEvents = null;

    try {
      await api.clearLastResult();
    } catch (e) {
      const detail = formatUserError(e);
      get().notify.error(t("notice.resultClearFailed", { detail }));
      // 后端没清掉，界面也保持原样——否则会出现「界面空了但文件还在」
      return;
    }

    set({
      result: null,
      live: [],
      inspectingId: null,
      stage: null,
      progressText: "",
      progressPercent: null,
      scanError: null,
      restored: false,
      outputPreview: null,
      outputReport: null,
      /*
       * ⚠ 下面这三项原来漏了，各有实际后果：
       *
       * - `baselineProfiles`：留着上一批的对象，之后对某条模组
       *   「撤销改判」时会把结论还原成上一批的基线；
       * - `lastApplyTargets`：「打开服务端目录」按钮仍然可点，
       *   指向已经不属于当前结果的目录；
       * - `scanning`：上面 `scanToken += 1` 之后，在途那一轮的
       *   `startScan` 会直接 return，**再没有人把它设回 false**——
       *   界面就永久停在「正在扫描」。
       */
      baselineProfiles: [],
      lastApplyTargets: null,
      scanning: false,
      scanTask: idleTask(),
    });
    get().notify.success(t("notice.resultCleared"));
  },

  async setOverride(modId, requirement, note) {
    const entry = await api.setOverride(modId, requirement, note);

    // 后端返回落盘后的真实记录。同时写回 config.overrides——
    // 不这么做的话，设置页看不到这条新改判，而且下一次 patchConfig
    // 会把旧的 overrides 整份存回去，等于把刚做的改判抹掉。
    set((s) => ({
      config: s.config
        ? {
            ...s.config,
            overrides: [
              entry,
              ...s.config.overrides.filter((o) => o.mod_id !== entry.mod_id),
            ],
          }
        : null,
    }));

    // 立刻更新本地列表，不必等重扫
    //
    // 备注也要带进证据链：原来固定写「你在结果表里指定了这个分类」，
    // 用户明明填了备注却看不到，导出里也只有一句空话。
    const rationale = note.trim()
      ? `${t("detail.manualRationaleList")}：${note.trim()}`
      : t("detail.manualRationaleList");

    const patch = (p: ModProfile): ModProfile =>
      p.mod_id === modId
        ? {
            ...p,
            overridden: true,
            verdict: {
              requirement,
              supporting: [
                {
                  provider: "manual",
                  provider_label: t("detail.manualProvider"),
                  supports: requirement,
                  confidence: "certain",
                  rationale,
                  elapsed_ms: 0,
                },
              ],
              dissenting: [],
              inconclusive: [],
            },
          }
        : p;

    set((s) => ({
      live: s.live.map(patch),
      // 改判会改变落地分类，旧的预览就作废了。
      // 不清掉的话，用户可能对着「这是改判之前的分配」点「应用」，
      // 而复制的依据是他刚改过的那份列表——预览与实际结果不一致。
      outputPreview: null,
      result: s.result
        ? {
            ...s.result,
            profiles: s.result.profiles.map(patch),
            summary: recountAll(s.result.profiles.map(patch), s.result.summary),
          }
        : null,
    }));

    get().notify.success(
      t("notice.overrideSet", { side: sideLabel(requirement) }),
    );
  },

  async clearOverride(modId) {
    try {
      await api.clearOverride(modId);
    } catch (e) {
      get().notify.error(
        t("error.withNextStep", { detail: formatUserError(e) }),
      );
      return;
    }

    // 与 setOverride 对称：配置里的记录也必须同步删掉，
    // 否则下一次保存配置会让已删除的改判复活。
    //
    // 更要紧的是**把自动结论还回去**。曾经这里只把 overridden 翻成 false，
    // 结论和「手动判定」那条证据原封不动留着：界面上「已改判」标记消失了，
    // 但分类还是用户当时点的那个，依据还写着「手动判定」。
    // 用户以为恢复了自动判定，其实没有；重启后从快照读到原始自动结论，
    // 又会变成另一个值——同一条模组在两次运行里显示两个结论。
    //
    // 还原的**基线必须是 `baselineProfiles`**（未经改判覆盖的那份）。
    // 传 `result.profiles` 是不行的：那份里这一条已经被换成手工结论，
    // 基线缺失或仍被人工覆盖时必须转待确认，并明确提示重新扫描。
    let unavailable = 0;
    set((s) => {
      const base = s.baselineProfiles;
      unavailable = unavailableAutoCount([...s.live, ...(s.result?.profiles ?? [])], base, [modId]);
      const restoredLive = restoreAutoVerdicts(s.live, base, [modId]);
      const restoredProfiles = s.result
        ? restoreAutoVerdicts(s.result.profiles, base, [modId])
        : null;

      return {
        config: s.config
          ? {
              ...s.config,
              overrides: s.config.overrides.filter((o) => o.mod_id !== modId),
            }
          : null,
        live: restoredLive,
        // 撤销改判同样会改变落地分类，旧预览作废（理由见 setOverride）
        outputPreview: null,
        result:
          s.result && restoredProfiles
            ? {
                ...s.result,
                profiles: restoredProfiles,
                summary: recountAll(restoredProfiles, s.result.summary),
              }
            : s.result,
      };
    });

    if (unavailable > 0) get().notify.warning(t("notice.overrideAutoUnavailable", { count: unavailable }));
    else get().notify.success(t("notice.overrideCleared"));
  },

  async clearAllOverrides() {
    try {
      await api.clearAllOverrides();
    } catch (e) {
      get().notify.error(
        t("error.withNextStep", { detail: formatUserError(e) }),
      );
      return;
    }

    let unavailable = 0;
    set((s) => {
      // 配置记录与当前人工档案共同决定清除范围；历史快照可能仍有已删除记录的痕迹。
      const profiles = [...s.live, ...(s.result?.profiles ?? [])];
      const ids = [...new Set([
        ...(s.config?.overrides ?? []).map((o) => o.mod_id),
        ...profiles.filter(hasManualVerdict).map((p) => p.mod_id),
      ])];
      const base = s.baselineProfiles;
      unavailable = unavailableAutoCount(profiles, base, ids);

      const restoredLive = restoreAutoVerdicts(s.live, base, ids);
      const restoredProfiles = s.result
        ? restoreAutoVerdicts(s.result.profiles, base, ids)
        : null;

      return {
        config: s.config ? { ...s.config, overrides: [] } : null,
        live: restoredLive,
        // 清空全部改判同样会让旧预览失效
        outputPreview: null,
        result:
          s.result && restoredProfiles
            ? {
                ...s.result,
                profiles: restoredProfiles,
                summary: recountAll(restoredProfiles, s.result.summary),
              }
            : s.result,
      };
    });

    if (unavailable > 0) get().notify.warning(t("notice.overrideAutoUnavailable", { count: unavailable }));
    else get().notify.success(t("notice.overrideCleared"));
  },

  invalidateOutputPreview() {
    outputPreviewSeq += 1;
    outputSnapshot = null;
    set({ outputPreview: null });
  },

  /** 清空旧代日志并按短批次发布；完成扫描后再补拉，避免读到后端重置前的旧快照。 */
  async resetClassifyLog() {
    const generation = ++classifyLogGeneration;
    unlistenClassifyLog?.();
    unlistenClassifyLog = null;
    if (classifyLogTimer !== null) clearTimeout(classifyLogTimer);
    classifyLogTimer = null;
    classifyLogBuffer = new ClassifyLogBuffer();
    set({ classifyLog: [], classifyLogDropped: 0, classifyLogDroppedAtLeast: false });
    const unlisten = await api.onClassifyLog((entry) => {
      if (generation !== classifyLogGeneration || !classifyLogBuffer.add(entry)) return;
      if (classifyLogTimer !== null) return;
      classifyLogTimer = setTimeout(() => {
        if (generation !== classifyLogGeneration) return;
        classifyLogTimer = null;
        set(classifyLogBuffer.snapshot());
      }, CLASSIFY_LOG_BATCH_MS);
    });
    if (generation !== classifyLogGeneration) {
      unlisten();
      return;
    }
    unlistenClassifyLog = unlisten;
  },

  async refreshClassifyLog() {
    const generation = classifyLogGeneration;
    try {
      const snap = await api.readClassifyLog();
      if (generation !== classifyLogGeneration) return;
      // 合并而不是替换：快照在途时到达的事件、较新快照都不能被旧快照抹掉。
      classifyLogBuffer.merge(snap.entries, snap.dropped);
      if (classifyLogTimer !== null) clearTimeout(classifyLogTimer);
      classifyLogTimer = null;
      set(classifyLogBuffer.snapshot());
    } catch {
      // 日志是辅助功能：读不到不该打断扫描，也不该弹错误
    }
  },

  async exportClassifyLog(directory) {
    return api.exportClassifyLog(directory);
  },

  async previewOutput(overwrite) {
    get().invalidateOutputPreview();
    const { config, selectedDir, live, result, applyTask } = get();
    if (!config || applyTask.status === "running" || applyTask.status === "cancelling") return;

    const seq = outputPreviewSeq;
    const plan = buildPlan(config, selectedDir, overwrite, true);
    const profiles = structuredClone((result?.profiles ?? live).filter(Boolean));
    try {
      const preview = await api.previewOutput(plan, profiles);
      if (seq !== outputPreviewSeq) return;
      outputSnapshot = { plan, profiles };
      set({ outputPreview: preview, outputReport: null, lastApplyTargets: preview.targets });
    } catch (e) {
      if (seq !== outputPreviewSeq) return;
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
    const { config, outputPreview } = get();
    const snapshot = outputSnapshot;
    if (!config || !outputPreview || !snapshot || snapshot.plan.overwrite !== overwrite) return false;

    // 上一轮正在跑就不许再发一次：重复点击会并发复制同一批文件，
    // 而 copy + rename 的临时文件名不带序号，两个任务会互相覆盖。
    if (get().applyTask.status === "running" || get().applyTask.status === "cancelling") {
      return false;
    }

    const plan = { ...snapshot.plan, dry_run: false };
    const profiles = snapshot.profiles;
    outputPreviewSeq += 1;
    outputSnapshot = null;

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
      set((s) => ({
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
        /*
         * ⚠ **把后端刚写进配置的三个目录同步回前端。**
         *
         * 后端 `apply_output` 成功后会 `mutate_config` 把 `output_mode`
         * 与三个 `*_out_dir` 落盘。而前端 `config` 里那份还是旧值，
         * `patchConfig` 又是「克隆内存 config → 改一处 → 整份覆盖写」，
         * 于是用户落地成功之后随便改一项设置（切主题、关数据源），
         * 三个目录就被内存里那份旧的 `null` 整份盖回去。
         *
         * 表现：明明确认过落在别处，重开软件后路径页三行全空，
         * 下次落地静默改回推导出来的默认目录。
         *
         * 这与 `setOverride` 已经修过的「不同步就把后端刚写的抹掉」
         * 是同一个模式——那条修了，这条之前漏了。
         */
        config: s.config &&
          s.config.paths.output_mode === config.paths.output_mode &&
          s.config.paths.server_out_dir === config.paths.server_out_dir &&
          s.config.paths.client_out_dir === config.paths.client_out_dir &&
          s.config.paths.pending_out_dir === config.paths.pending_out_dir
          ? {
              ...s.config,
              paths: {
                ...s.config.paths,
                output_mode: plan.mode,
                server_out_dir: plan.server_dir,
                client_out_dir: plan.client_dir,
                pending_out_dir: plan.pending_dir,
              },
            }
          : s.config,
      }));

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

  async probeClient(root, allowUnrecognized = false) {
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
    const seq = ++probeSeq;

    set({ buildError: null });
    try {
      const inst = await api.probeClientInstance(root, allowUnrecognized);
      if (seq !== probeSeq) return;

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
      const javaSeq = ++javaSelectionSeq;
      // 生成流程的分类对象就是当前实例的 mods，不要求用户重复选目录。
      // 同一路径复用已有结果；换实例时由目录切换统一清除旧分类。
      get().setSelectedDir(modsDirOf(inst.root));
      set({
        clientInstance: inst,
        clientSwitched: changed,
        javaPath: "",
        buildResult: null,
        buildError: null,
        buildTask: idleTask(),
      });

      await get().patchConfig((c) => {
        c.paths.last_client_root = root;
      });
      if (seq !== probeSeq) return;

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
          if (seq === probeSeq && javaSeq === javaSelectionSeq && picked) {
            set({ javaPath: picked.path });
          }
        } catch (e) {
          if (seq !== probeSeq) return;
          // 自动挑选失败不该打断探测流程，用户仍可手动选。
          // 但要说一声，否则用户面对一个空的 Java 列表不知道为什么。
          get().notify.warning(
            t("error.withNextStep", { detail: formatUserError(e) }),
          );
        }
      }
    } catch (e) {
      // 过期探测的失败不能清掉新实例
      if (seq !== probeSeq) return;
      const detail = formatUserError(e);
      set({
        clientInstance: null,
        buildError: detail,
      });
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
    if (building || !config || !clientInstance) return;
    const modsDir = modsDirOf(clientInstance.root);
    if (scanning || normalizeDir(params.clientRoot) !== normalizeDir(clientInstance.root)
      || normalizeDir(selectedDir) !== normalizeDir(modsDir)
      || !isCompleteScanFor(classificationResult, modsDir)) {
      get().notify.warning(t("build.classify.needScan"));
      return;
    }
    if ([...live, ...classificationResult!.profiles].some((p) => p && p.verdict.requirement === "unresolved") && !params.acceptUnresolved) {
      get().notify.warning(t("build.classify.needReview"));
      return;
    }

    const warningRun = ++buildWarningRun;
    buildStarting = true;
    buildReady = false;
    buildCancelSent = false;
    // 确认只改变复制选择，不修改待确认标签及其证据。
    const serverMods = live
      .filter((p) => p && (p.verdict.requirement === "both-sides"
        || (params.acceptUnresolved && p.verdict.requirement === "unresolved")))
      .map((p) => p.file_name);

    set({
      building: true,
      buildError: null,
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
    const previousRun = lastBuildRun;
    let active = true;
    let unlisten: (() => void) | undefined;

    try {
      unlisten = await api.onBuildProgress((p: BuildProgressPayload) => {
        if (!active || buildStarting || p.run_id <= previousRun || (myRun !== 0 && p.run_id !== myRun)) return;
        myRun = p.run_id;
        buildReady = true;
        if (get().buildTask.status === "cancelling") void get().dispatchBuildCancel();
        lastBuildRun = Math.max(lastBuildRun, p.run_id);
        if (p.stage.kind === "failed") get().warnTask(`build-${warningRun}`, "build", p.stage.error, isBuildCancellation(p.stage.error) ? "cancelled" : "failed");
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
                  status: isBuildCancellation(p.stage.error) ? "cancelled" as const : "failed" as const,
                  error: p.stage.error,
                  retryable: p.stage.retryable,
                  stage: p.stage.stage_label,
                }
              : {}),
          },
        }));
      });

      if (get().buildTask.status === "cancelling") {
        buildStarting = false;
        active = false;
        get().warnTask(`build-${warningRun}`, "build", t("task.warning.cancelled"), "cancelled");
        set({ building: false, buildTask: taskCancelled(0, serverMods.length, t("task.warning.cancelled")) });
        return;
      }
      buildStarting = false;
      const result = await api.startBuild({
        client_root: params.clientRoot,
        world_name: params.worldName ?? null,
        out_dir: params.outDir,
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
        include_unresolved: params.acceptUnresolved ?? false,
        classification_run_id: classificationResult!.run_id,
        classification_finished_at: classificationResult!.finished_at,
        server_mods: serverMods,
        server_mods_resolved: true,
      });
      myRun = result.run_id;
      lastBuildRun = Math.max(lastBuildRun, result.run_id);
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

      await get().patchConfig((c) => {
        c.paths.last_build_dir = params.outDir;
      }).catch((e: unknown) => {
        get().notify.warning(t("error.withNextStep", { detail: formatUserError(e) }));
      });
    } catch (e) {
      active = false;
      const detail = formatUserError(e);
      get().warnTask(`build-${warningRun}`, "build", detail, isBuildCancellation(detail) ? "cancelled" : "failed");
      set((s) => ({
        building: false,
        buildError: detail,
        // 失败摘要留在任务状态里，页面顶部能直接看到；
        // buildError 保留给「预检查就失败」这类没有阶段事件的场景。
        buildTask:
          isBuildCancellation(detail)
            ? taskCancelled(s.buildTask.done, s.buildTask.total, t("task.warning.cancelled"))
            : s.buildTask.status === "failed"
            ? s.buildTask
            : taskFailed(t("task.buildTitle"), detail, {
                retryable: true,
                done: s.buildTask.done,
                total: s.buildTask.total,
              }),
      }));
    } finally {
      if (warningRun === buildWarningRun) {
        buildStarting = false;
        buildReady = true;
        buildCancelSent = false;
      }
      unlisten?.();
    }
  },

  async cancelBuild() {
    const task = get().buildTask;
    if (!get().building || task.status !== "running") return;
    buildCancelSent = false;
    // 立刻切到「取消中」，按钮随即不可点（文档 P2 明确要求）
    set((s) => ({
      buildStageText: t("classify.stopping"),
      buildTask:
        s.buildTask.status === "running"
          ? { ...s.buildTask, status: "cancelling", stage: t("task.cancelling") }
          : s.buildTask,
    }));

    if (!buildStarting && buildReady) await get().dispatchBuildCancel();
  },

  async dispatchBuildCancel() {
    if (buildCancelSent || !get().building || get().buildTask.status !== "cancelling") return;
    buildCancelSent = true;
    const run = buildWarningRun;
    try {
      await api.cancelBuild();
    } catch (e) {
      if (run === buildWarningRun) buildCancelSent = false;
      get().warnTask(`build-cancel-${++cancelWarningSequence}`, "build", formatUserError(e), "cancelFailed");
      set((s) => run === buildWarningRun && s.building && s.buildTask.status === "cancelling"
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

// 预览依赖目录、分类和目标路径；任一变化都使已完成及在途预览失效。
useApp.subscribe((state, previous) => {
  const paths = state.config?.paths;
  const oldPaths = previous.config?.paths;
  if (
    state.selectedDir !== previous.selectedDir ||
    state.live !== previous.live ||
    state.result !== previous.result ||
    state.scanning !== previous.scanning ||
    paths?.output_mode !== oldPaths?.output_mode ||
    paths?.server_out_dir !== oldPaths?.server_out_dir ||
    paths?.client_out_dir !== oldPaths?.client_out_dir ||
    paths?.pending_out_dir !== oldPaths?.pending_out_dir
  ) {
    state.invalidateOutputPreview();
  }
});

/** 把一侧需求转成显示名。通知文案要用，不给参数就退化成原值 */
function sideLabel(req: SideRequirement): string {
  switch (req) {
    case "both-sides":
      return t("side.both");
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

function automaticBaselines(profiles: ModProfile[]): ModProfile[] {
  return profiles.filter((profile) => !hasManualVerdict(profile));
}

/** 路径标识不是内容指纹；至少确认同一文件位置、体积、版本及加载器。 */
function sameProfileSnapshot(left: ModProfile, right: ModProfile): boolean {
  return left.id === right.id && left.mod_id === right.mod_id &&
    normalizeDir(left.file_path) === normalizeDir(right.file_path) &&
    left.file_size === right.file_size && left.version === right.version && left.loader === right.loader;
}

/** 新自动结果优先；仅同目录的同一档案可沿用此前已知的自动结论。 */
function updateAutomaticBaselines(
  fresh: ModProfile[], previous: ModProfile[], sameDirectory: boolean, replace: boolean,
): ModProfile[] {
  const old = new Map((sameDirectory ? automaticBaselines(previous) : []).map((profile) => [profile.id, profile]));
  const next = replace ? new Map<string, ModProfile>() : new Map(old);
  for (const profile of fresh) {
    if (!hasManualVerdict(profile)) {
      next.set(profile.id, profile);
      continue;
    }
    const automatic = old.get(profile.id);
    if (automatic && sameProfileSnapshot(profile, automatic)) next.set(profile.id, automatic);
    else next.delete(profile.id);
  }
  return [...next.values()];
}

function unavailableAutoCount(list: ModProfile[], baseline: ModProfile[], modIds: string[]): number {
  const byId = new Map(automaticBaselines(baseline).map((profile) => [profile.id, profile]));
  const wanted = new Set(modIds);
  return new Set(list.filter((profile) => {
    if (!wanted.has(profile.mod_id) || !hasManualVerdict(profile)) return false;
    const automatic = byId.get(profile.id);
    return !automatic || !sameProfileSnapshot(profile, automatic);
  }).map((profile) => profile.id)).size;
}

/**
 * 把指定模组的结论还原成「扫描时的自动判定」。
 *
 * 撤销改判时必须走这里，而不是只把 `overridden` 翻回 false——
 * 后者会留下「标记没了、结论还是手工那个、依据还写着『手动判定』」
 * 的错乱状态，而且与重启后从快照读到的值不一致。
 *
 * 自动判定从哪里来：`baseline` 是**未经改判污染**的那份列表。
 * 扫描与恢复时均排除已被人工覆盖的档案，避免把手工结果冒充自动基线。
 * 找不到可信且匹配的基线时转成待确认，给出重新扫描的依据与警告，
 * 不保留失效的手工裁决，也不凭空编造自动分类。
 */
function restoreAutoVerdicts(
  list: ModProfile[],
  baseline: ModProfile[],
  modIds: string[],
): ModProfile[] {
  if (modIds.length === 0) return list;

  const byId = new Map(baseline.map((p) => [p.id, p]));
  const wanted = new Set(modIds);

  return list.map((p) => {
    if (!p.mod_id || !wanted.has(p.mod_id) || !hasManualVerdict(p)) return p;

    const auto = byId.get(p.id);
    if (!auto || hasManualVerdict(auto) || !sameProfileSnapshot(p, auto)) {
      return {
        ...p,
        overridden: false,
        verdict: {
          requirement: "unresolved",
          supporting: [],
          dissenting: [],
          inconclusive: [{
            provider: "auto-unavailable",
            provider_label: t("side.unresolved"),
            supports: null,
            confidence: "hint",
            rationale: t("detail.autoVerdictUnavailable"),
            elapsed_ms: 0,
          }],
        },
      };
    }

    return { ...p, overridden: false, verdict: auto.verdict };
  });
}

/**
 * 把覆写表套用到一组档案上。
 *
 * 恢复上次结果时用。规则与后端扫描时一致：命中覆写的模组，
 * 结论换成用户的，自动证据全部清掉（保留会造成
 * 「结论是人的、依据是程序找的」这种混淆），并打上 overridden 标记。
 */
function applyOverrides(
  profiles: ModProfile[],
  overrides: Config["overrides"],
): ModProfile[] {
  if (!overrides || overrides.length === 0) return profiles;

  const map = new Map(overrides.map((o) => [o.mod_id, o.requirement]));

  return profiles.map((p) => {
    if (!p.mod_id) return p;
    const req = map.get(p.mod_id);
    if (!req) return p;

    return {
      ...p,
      overridden: true,
      verdict: {
        requirement: req,
        supporting: [
          {
            provider: "manual",
            provider_label: t("detail.manualProvider"),
            supports: req,
            confidence: "certain",
            rationale: t("detail.manualRationale"),
            elapsed_ms: 0,
          },
        ],
        dissenting: [],
        inconclusive: [],
      },
    };
  });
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

/** 从配置与扫描目录推导落地计划 */
function buildPlan(
  config: Config,
  modsDir: string,
  overwrite: boolean,
  dryRun: boolean,
) {
  const base =
    config.paths.output_mode === "subdir"
      ? modsDir
      : modsDir.replace(/[\\/][^\\/]+[\\/]?$/, "") || modsDir;

  const join = (dir: string | null, name: string) => {
    if (dir && dir.trim()) return dir;
    const sep = base.includes("\\") ? "\\" : "/";
    return `${base.replace(/[\\/]$/, "")}${sep}${name}`;
  };

  return {
    mods_dir: modsDir,
    mode: config.paths.output_mode,
    server_dir: join(config.paths.server_out_dir, "服务端"),
    client_dir: join(config.paths.client_out_dir, "客户端"),
    pending_dir: join(config.paths.pending_out_dir, "待确认"),
    overwrite,
    dry_run: dryRun,
  };
}

/** 按当前筛选条件过滤结果 */
export function filterProfiles(
  profiles: ModProfile[],
  filter: SideFilter,
  search: string,
): ModProfile[] {
  const q = search.trim().toLowerCase();

  return profiles.filter((p) => {
    if (!p) return false;
    if (filter !== "all" && p.verdict.requirement !== filter) return false;
    if (!q) return true;
    return searchHaystack(p).includes(q);
  });
}

/**
 * 一条档案的可搜索文本。
 *
 * ⚠ 必须缓存。原来这里在 `filterProfiles` 里现场 `join(" ").toLowerCase()`：
 * 几百个模组、每个都拼一份含全部支撑依据的长字符串，而用户每敲一个键就会
 * 重跑一遍整个过滤 —— 也就是每敲一个字就重新拼几百份字符串、再逐条做子串查找。
 * 结果是输入框在千级列表下明显卡顿，而卡顿发生在最需要即时反馈的地方。
 *
 * 缓存键是档案对象本身：扫描与改判都会产出新对象（store 里从不原地改），
 * 所以「对象换了」恰好等价于「内容可能变了」，不需要额外的失效逻辑。
 * 用 `WeakMap` 是为了让旧档案被回收——用户重新扫描时，上一轮那几百个对象
 * 不该因为被缓存引用而一直留着。
 */
const haystackCache = new WeakMap<ModProfile, string>();

function searchHaystack(p: ModProfile): string {
  const cached = haystackCache.get(p);
  if (cached !== undefined) return cached;

  // 搜索覆盖文件名、显示名、模组 ID、描述与判定依据，用户想查什么都能命中
  const built = [
    p.file_name,
    p.display_name,
    p.mod_id,
    p.description,
    ...p.verdict.supporting.map((e) => e.rationale),
  ]
    .join(" ")
    .toLowerCase();

  haystackCache.set(p, built);
  return built;
}

/** 从汇总里取用于指标卡的数据 */
export function summaryStats(summary: ScanSummary | null) {
  if (!summary) return null;
  return {
    total: summary.total,
    bothSides: summary.both_sides,
    displayOnly: summary.display_only,
    unresolved: summary.unresolved,
    contested: summary.contested,
    damaged: summary.damaged,
    seconds: (summary.elapsed_ms / 1000).toFixed(1),
  };
}

// 视觉暂停不改扫描、下载、生成和日志订阅；只隔离已经发出的视觉请求。
subscribeVisualPaused(() => {
  if (isVisualPaused()) {
    ++bgSeq;
    return;
  }
  // 隐藏期间保存失败可能回滚配置；恢复时先按最终配置同步外观，再恢复采样。
  const ui = useApp.getState().config?.ui;
  if (!ui) return;
  applyTheme(ui.theme);
  applyDensity(ui.density);
  applyLightweight(ui.lightweight ?? false);
  applyCompactLayout(ui.compact_layout ?? true);
  applyAppearance(ui.skin, ui.material, ui.glass);
});
