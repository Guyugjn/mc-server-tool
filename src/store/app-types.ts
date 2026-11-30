// 全局 store 的状态形状；与 app.ts 的动作实现分离，便于独立审查与复用。

import type {
  AppInfo, BackgroundConfig, BuildResult, LaunchRepairView,
  ClientInstance, Config, Density, JavaRuntime, ModProfile, Notice, OutputPreview,
  OutputReport, ScanResult, ScanStage, StageEstimate, SelfCheckReport,
  SideRequirement, SourceView, Skin, TaskState, PaletteTokens,
  OverrideContext, PackImportFailure, PackImportResult,
} from "../lib/types";
import type { ClassifyLogEntry } from "../lib/bridge";
import type * as api from "../lib/bridge";

/** 三个主模块 */
export type Module = "classify" | "build" | "settings";

/** 分类模块内的二级标签 */
export type ClassifyTab = "flow" | "pick" | "scan" | "results";

/** 设置模块内的二级标签 */
export type SettingsTab =
  | "sources"
  | "scan"
  | "overrides"
  | "about"
  | "paths"
  | "appearance";

/** 结果表的分类筛选 */
export type SideFilter = "all" | SideRequirement;

export type RepairOperation = "preview" | "apply" | "undo";
export type RepairSession = {
  runId: number;
  view: LaunchRepairView | null;
  busy: RepairOperation | null;
  error: string | null;
};

export type ImportInstanceState =
  | { status: "idle" | "loading" }
  | { status: "loaded"; root: string }
  | { status: "failed"; error: string };
export type PackImportRun = {
  id: number;
  started: boolean;
  finished: boolean;
  stage: string;
  cancel: "idle" | "requested" | "waiting" | "accepted";
  cancelInFlight: boolean;
};

export interface AppState {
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
  clearingResult: boolean;
  stage: ScanStage | null;
  progressText: string;
  progressPercent: number | null;
  scanRead: number;
  scanPending: number | null;
  scanEta: StageEstimate | null;
  scanEventRunId: number;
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
   * 上次分类整理预览的目标目录。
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
  importBusy: boolean;
  importTask: TaskState & { reused?: number };
  importResult: PackImportResult | null;
  importError: PackImportFailure | null;
  importArchivePath: string | null;
  importInstance: ImportInstanceState;
  importCancelError: string | null;
  importPack: (archivePath: string) => Promise<void>;
  cancelPackImport: () => Promise<void>;
  retryImportedInstance: () => Promise<void>;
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
  buildFailureDir: string | null;
  launchRepair: RepairSession | null;
  runLaunchRepair: (operation: RepairOperation, runId: number, attemptId: string, planId?: string) => Promise<void>;
  dismissRepairPlan: () => void;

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
  paletteMode: "auto" | "custom";
  paletteSource: "default" | "image" | "custom";
  customPaletteHex: string | null;
  setPaletteMode: (mode: "auto" | "custom") => void;
  setCustomPalette: (hex: string) => Promise<boolean>;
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
  retryConfigSave: () => Promise<void>;
  recoverConfig: () => Promise<boolean>;

  runScan: (options?: { autoOutput?: boolean }) => Promise<void>;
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
    context?: OverrideContext,
  ) => Promise<void>;
  clearOverride: (modId: string, recordKey?: string) => Promise<void>;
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
  /** 扫描结束后核对日志范围，仅补取缺失区间。 */
  refreshClassifyLog: (runId?: number) => Promise<void>;
  exportClassifyLog: (mode?: api.ExportMode, runId?: number) => Promise<api.ExportResult>;

  probeClient: (root: string, allowUnrecognized?: boolean, imported?: PackImportResult) => Promise<void>;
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
    includeOptional?: boolean;
    dependencyPreflightToken?: string;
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
