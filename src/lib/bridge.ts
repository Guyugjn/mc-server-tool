/**
 * 与 Tauri 后端通信的唯一入口。
 *
 * 所有命令调用都收敛在这里，好处有三个：
 * 一是浏览器里跑 `vite dev` 时后端不存在，这里可以整体降级成提示，
 * 不用在每个组件里判断环境；二是命令名改动只需改这一处；
 * 三是参数形状与 Rust 侧的 `#[tauri::command]` 签名在这里形成单一对照表。
 */

import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type {
  AppInfo,
  UpdateCheck,
  BackgroundConfig,
  BackgroundFit,
  BuildProgressPayload,
  BuildRequest,
  BuildResult,
  LaunchRepairView,
  CacheInfo,
  CacheClearReport,
  ClientInstance,
  Config,
  ConfigView,
  JavaRuntime,
  ModProfile,
  OverrideEntry,
  ClientListStatus,
  PaletteTokens,
  ProgressPayload,
  RuleSetView,
  ScanResult,
  ScanRow,
  ScanSummary,
  SelfCheckReport,
  SideRequirement,
  UiConfig,
  OverrideContext,
  PackImportProgress,
  PackImportResult,
  DependencyPreflightReport,
  InstallNetworkCheck,
  Loader,
  CredentialStatus,
} from "./types";
import { t } from "../i18n";
import { formatSize } from "./units";

/** 是否运行在 Tauri 容器里。浏览器直接打开时为 false */
export const IN_TAURI =
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

/** 浏览器里跑的时候用来提示用户 */
export const NOT_IN_TAURI_HINT =
  t("error.browserPreview");

async function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  if (!IN_TAURI) {
    throw new Error(NOT_IN_TAURI_HINT);
  }
  return invoke<T>(cmd, args);
}

export type PathKind = "mods" | "client" | "output" | "server-output" | "image" | "java" | "drop";
export interface PathProbeResult {
  severity: "ok" | "warning" | "error";
  message: string;
  suggested_path: string | null;
  can_continue: boolean;
  entry_type?: "file" | "directory" | null;
}

export function probePath(path: string, kind: PathKind, sourcePath?: string | null): Promise<PathProbeResult> {
  return call<PathProbeResult>("probe_path", { path, kind, source_path: sourcePath ?? null });
}

/* ───────────────────────── 应用与配置 ───────────────────────── */

export function getAppInfo(): Promise<AppInfo> {
  return call<AppInfo>("app_info");
}

/** 仅由用户点击发起，匿名查询固定仓库的公开正式发布版本。 */
export function checkForUpdates(): Promise<UpdateCheck> {
  return call<UpdateCheck>("check_for_updates");
}

/**
 * 上报「前端已就绪」，附带从进程启动到前端挂载完成的毫秒数。
 *
 * 只用于启动链路的四段打点（进程启动 → Setup 进入 → Setup 退出 → 前端挂载完成）。
 * 后端把它记进日志，不做任何状态变更。
 *
 * ⚠ 后端签名是 `report_frontend_ready(ms_since_start: u64)`，**返回 `()` 不是 Result**——
 * 纯打点命令没有失败路径。调用方 `main.tsx` 外面包了 try/catch。
 */
export function reportFrontendReady(msSinceStart: number): Promise<void> {
  return call<void>("report_frontend_ready", { msSinceStart });
}

/** 用户已通过关闭保护后，请后端复核任务互斥并执行正式窗口销毁。 */
export function finishWindowClose(): Promise<void> {
  return call<void>("finish_window_close");
}

export type FrontendErrorSource = "window_error" | "unhandled_rejection" | "root_boundary" | "workspace_boundary";
export type FrontendErrorKind = "error" | "type_error" | "reference_error" | "range_error" | "syntax_error" | "unknown";
export type FrontendErrorContext = "startup" | "root" | "classification" | "generation" | "settings";

export function reportFrontendError(source: FrontendErrorSource, kind: FrontendErrorKind, context?: FrontendErrorContext): Promise<void> {
  return call<void>("report_frontend_error", context ? { source, kind, context } : { source, kind });
}

/**
 * 后台初始化的失败状态。
 *
 * 为什么需要它：`setup` 里那些「非首帧必须」的初始化（缓存目录预热、
 * 网络客户端）被挪进了异步任务，失败后没有人接住。只写日志的话，
 * 用户看到的是「功能莫名其妙不工作」——比如点扫描没反应，
 * 而日志只有开发者会看。
 *
 * 所以后端把失败原因存进 `AppState`，开这个查询口，前端就能给出
 * 明确提示 + 重试按钮，而不是让用户对着一个不工作的按钮发呆。
 */
export interface InitStatus {
  /** 是否有未处理的失败 */
  failed: boolean;
  /** 失败环节（中文） */
  stage: string | null;
  /** 具体原因 */
  detail: string | null;
  /** 发生时刻，ISO 8601 */
  at: string | null;
  /** 网络客户端当前是否可用 */
  http_ready: boolean;
  /** 仅显式准备中才需要继续查询。 */
  cache_pending?: boolean;
  cache_warning?: { stage: string; detail: string; at: string } | null;
}

/** 查询后台初始化是否失败 */
export function initStatus(): Promise<InitStatus> {
  return call<InitStatus>("init_status");
}

/**
 * 重试初始化。`true` 表示这次成功了。
 *
 * 重新尝试读取故障配置并初始化后台服务；成功后调用方须重新读取权威配置。
 */
export function retryInit(): Promise<boolean> {
  return call<boolean>("retry_init");
}

/**
 * 恢复出厂设置：清空设置、上次结果、学习名单与例外、背景图、缓存及窗口位置；保留运行日志。
 *
 * ⚠⚠ **不可撤销。** 调用前必须让用户二次确认。
 * ⚠ 不会删 `logs/`：日志是排查问题的唯一线索，且不含用户设置。
 * ⚠ 成功之后**必须重新加载配置并重启前端状态**，否则界面还是旧的。
 */
export function resetAllData(): Promise<void> {
  return call<void>("reset_all_data");
}

export function loadConfig(): Promise<ConfigView> {
  return call<ConfigView>("load_config");
}

export function saveConfig(config: Config): Promise<void> {
  return call<void>("save_config", { config });
}

/* ───────────────────────── 扫描 ───────────────────────── */

export interface ScanParams {
  directory: string;
  source_ids?: string[];
  recheck?: boolean;
  /**
   * 只重扫这些模组 ID。省略表示全量。
   *
   * 后端仍会自己按「上次结果 + 目录一致性」再滤一遍，前端只传目录和
   * 一个意图标记就够——不要把筛选规则复制到前端来。
   */
  only_unresolved?: boolean;
  auto_output?: boolean;
}

export function startScan(params: ScanParams): Promise<ScanResult> {
  return call<ScanResult>("start_scan", { params });
}

export function cancelScan(): Promise<boolean> {
  return call<boolean>("cancel_scan");
}

/** 读取上次扫描结果。没有则返回 null */
export function loadLastResult(): Promise<ScanResult | null> {
  return call<ScanResult | null>("load_last_result");
}

export function clearLastResult(): Promise<void> {
  return call<void>("clear_last_result");
}

/** 订阅扫描进度（阶段级） */
export async function onScanProgress(
  handler: (payload: ProgressPayload) => void,
): Promise<UnlistenFn> {
  if (!IN_TAURI) return () => {};
  return listen<ProgressPayload>("scan-progress", (e) => handler(e.payload));
}

/** 订阅一批实时档案；完整扫描结果仍以命令回执为准。 */
export async function onScanRows(
  handler: (payload: ScanRow[]) => void,
): Promise<UnlistenFn> {
  if (!IN_TAURI) return () => {};
  return listen<ScanRow[]>("scan-rows", (e) => handler(e.payload));
}

export function importPack(archivePath: string): Promise<PackImportResult> {
  return call<PackImportResult>("import_pack", { archive_path: archivePath });
}

export function cancelPackImport(): Promise<boolean> {
  return call<boolean>("cancel_pack_import");
}

export async function onPackImportProgress(handler: (payload: PackImportProgress) => void): Promise<UnlistenFn> {
  if (!IN_TAURI) return () => {};
  return listen<PackImportProgress>("pack-import-progress", (event) => handler(event.payload));
}

export function preflightDependencies(
  clientRoot: string,
  includeUnresolved: boolean,
  includeOptional = true,
  platform?: { loader: Loader; gameVersion: string; loaderVersion: string | null },
): Promise<DependencyPreflightReport> {
  return call<DependencyPreflightReport>("preflight_dependencies", { clientRoot, includeUnresolved, includeOptional, ...platform });
}

export function checkInstallNetwork(loader: Loader, gameVersion: string, loaderVersion: string | null): Promise<InstallNetworkCheck> {
  return call<InstallNetworkCheck>("check_install_network", { loader, gameVersion, loaderVersion });
}

export function getCurseForgeCredentialStatus(): Promise<CredentialStatus> {
  return call<CredentialStatus>("curseforge_credential_status");
}

export function setCurseForgeCredential(apiKey: string): Promise<CredentialStatus> {
  return call<CredentialStatus>("set_curseforge_credential", { api_key: apiKey });
}

export function setCurseForgeScanConsent(allowed: boolean): Promise<CredentialStatus> {
  return call<CredentialStatus>("set_curseforge_scan_consent", { allowed });
}

export function clearCurseForgeCredential(): Promise<CredentialStatus> {
  return call<CredentialStatus>("clear_curseforge_credential");
}

/* ───────────────────────── 手动改判 ───────────────────────── */

export interface OverrideUpdate {
  entry: OverrideEntry;
  result: ScanResult | null;
}

export function setOverride(
  modId: string,
  requirement: SideRequirement,
  note: string,
  context?: OverrideContext,
): Promise<OverrideUpdate> {
  return call<OverrideUpdate>("set_override", { modId, requirement, note,
    scope: context?.scope ?? "version-loader", modVersion: context?.mod_version ?? null,
    loader: context?.loader ?? null, fileSha256: context?.file_sha256 ?? null,
    profileId: context?.profile_id ?? null,
  });
}

export function clearOverride(modId: string, recordKey?: string): Promise<ScanResult | null> {
  return call<ScanResult | null>("clear_override", { modId, recordKey: recordKey ?? null });
}

export function clearAllOverrides(): Promise<ScanResult | null> {
  return call<ScanResult | null>("clear_all_overrides");
}

/* ───────────────────────── 数据目录探测 ───────────────────────── */

/** 目录里的一条。 */
export interface DirEntryInfo {
  name: string;
  isDir: boolean;
  /** 已统计字节数；不完整时为下界。 */
  size: number;
  sizeIncomplete: boolean;
}

/**
 * 数据目录环境探测结果。
 *
 * 用途有两个：首次启动的提示框，以及设置页里随时可查的「数据位置」。
 */
export interface DirReport {
  /** exe 所在目录 */
  exeDir: string;
  /** 数据目录（= exe 所在目录下的 data） */
  dataDir: string;
  /** data 目录里属于本软件的东西 */
  known: DirEntryInfo[];
  /** data 目录里用户自己放进去的东西 */
  unknown: DirEntryInfo[];
  /** exe 同层、但不是本软件创建的条目 */
  sibling: DirEntryInfo[];
  /** sibling 是否因为数量太多被截断 */
  siblingTruncated: boolean;
  /** data 目录在本次启动前是否已存在（false = 首次运行） */
  dataDirExisted: boolean;
  /** data 目录总占用字节 */
  totalBytes: number;
  totalBytesIncomplete: boolean;
  dataEntriesIncomplete: boolean;
}

export function probeDataDir(): Promise<DirReport> {
  return call<DirReport>("probe_data_dir");
}

/** 是否已经给用户提示过数据位置。false 才弹提示框。 */
export function dataLocationSeen(): Promise<boolean> {
  return call<boolean>("data_location_seen");
}

/** 记下「已经提示过」。写失败不算错误。 */
export function markDataLocationSeen(): Promise<void> {
  return call<void>("mark_data_location_seen");
}

/* ───────────────────────── 内置客户端名单 ───────────────────────── */

/** 读名单状态。只读，不改任何东西 */
export function clientListStatus(): Promise<ClientListStatus> {
  return call<ClientListStatus>("client_list_status");
}

/** 恢复内置名单：把学习记录与例外全清掉，回到出厂状态 */
export function resetClientList(): Promise<void> {
  return call<void>("reset_client_list");
}

export function openOutputRoot(): Promise<void> {
  return call<void>("open_output_root");
}

/* ───────────────────────── 报告导出 ───────────────────────── */

export interface ExportFormats {
  csv: boolean;
  json: boolean;
  summary: boolean;
  html: boolean;
  markdown: boolean;
}

export type ExportMode = "share" | "diagnostic";
export interface ExportResult {
  directory: string | null;
  files: string[];
  failures: {
    format: "csv" | "json" | "summary" | "html" | "markdown" | "text" | "jsonl";
    reason: string;
  }[];
}

export interface ExportParams {
  profiles: ModProfile[];
  summary: ScanSummary;
  formats: ExportFormats;
  /** 导出后的文件名前缀，空则用默认 */
  prefix?: string;
  mode?: ExportMode;
}

export function exportReport(params: ExportParams): Promise<ExportResult> {
  return call<ExportResult>("export_report", { params });
}

/* ───────────────────────── 分类过程日志 ───────────────────────── */

/** 日志级别 */
export type ClassifyLogLevel = "info" | "warn" | "error";

/** 日志分类，用于界面筛选 */
export type ClassifyLogCategory =
  | "scan"
  | "read"
  | "local"
  | "query"
  | "verdict"
  | "dependency"
  | "export";

/** 一条分类日志 */
export interface ClassifyLogEntry {
  run_id: number | null;
  seq: number;
  /** 相对扫描开始的毫秒数 */
  elapsed_ms: number;
  level: ClassifyLogLevel;
  category: ClassifyLogCategory;
  mod_id: string;
  file_name: string;
  source: string;
  message: string;
}

/** 日志快照 */
export interface ClassifyLogSnapshot {
  run_id: number | null;
  first_seq: number;
  next_seq: number;
  complete: boolean;
  entries: ClassifyLogEntry[];
  dropped: number;
  total: number;
}

export interface ClassifyLogRead {
  runId?: number | null;
  fromSeq?: number | null;
  toSeq?: number | null;
  metadataOnly?: boolean;
}

export function readClassifyLog(options: ClassifyLogRead = {}): Promise<ClassifyLogSnapshot> {
  return call<ClassifyLogSnapshot>("read_classify_log", { ...options });
}

export function exportClassifyLog(mode: ExportMode = "share", runId?: number): Promise<ExportResult> {
  return call<ExportResult>("export_classify_log", { mode, runId });
}

/** 订阅实时分类日志 */
export async function onClassifyLog(
  handler: (entry: ClassifyLogEntry) => void,
): Promise<UnlistenFn> {
  if (!IN_TAURI) return () => {};
  return listen<ClassifyLogEntry>("classify-log", (e) => handler(e.payload));
}

/* ───────────────────────── 外观：背景图 ───────────────────────── */

/** 原子恢复外观；写盘失败时后端不更改配置。 */
export function resetAppearanceConfig(): Promise<UiConfig> {
  return call<UiConfig>("reset_appearance_config");
}

/**
 * 选择并应用背景图。
 *
 * 后端会把原图**复制**到数据目录再返回副本路径，所以传进来的
 * 只是「从哪张图开始」，之后原图被移动或删除都不影响显示。
 * 传空字符串表示清除背景。
 */
export function setBackground(path: string): Promise<BackgroundConfig> {
  return call<BackgroundConfig>("set_background", { path });
}

/**
 * 只改显示参数，不碰文件。
 *
 * ⚠ `opacity` 与 `card_opacity` 是两个不同的旋钮：
 * 前者管**壁纸多醒目**，后者管**卡片多实**。合并成一个会让
 * 「想看清文字」与「想看壁纸」这两个相反诉求绑死。
 */
export function updateBackgroundOptions(opts: {
  enabled: boolean;
  fit: BackgroundFit;
  dim: number;
  blur: number;
  opacity: number;
  backdrop_blur: number;
  card_opacity: number;
}): Promise<BackgroundConfig> {
  return call<BackgroundConfig>("update_background_options", opts);
}

/**
 * 取当前生效背景图的地址。
 *
 * **只返回 URL，不返回图片字节。** 字节由 `bg://` 自定义协议直传，
 * 见 `src-tauri/src/background.rs` 文件头：走 IPC 传 base64 时，
 * 大图（7 MB 壁纸编码后接近 10 MB）会被注入脚本静默丢弃，
 * 表现成「选了图却不显示」，而小图一切正常。
 *
 * 返回 null 表示当前没有可用背景。
 */
export async function backgroundUrl(): Promise<string | null> {
  return call<string | null>("background_url");
}


/**
 * 从当前背景图推导自适应配色令牌。
 *
 * 返回 null 表示「这张图给不出自适应配色」：没设背景图、文件没了、
 * 图片解不开、或取不出有意义的色。**这不是错误，是正常回落路径**——
 * 前端什么都不注入，界面自动回到 `styles.css` 里的静态令牌。
 *
 * ⚠ 后端算完会缓存（键是「文件路径 + 长度 + 修改时间」），
 * 所以这里可以放心在每次 `backgroundUrl` 变化时都调一次，
 * 不会重复解码同一张图。
 */
export async function getAdaptivePalette(): Promise<PaletteTokens | null> {
  return call<PaletteTokens | null>("get_adaptive_palette");
}

/**
 * 标题栏文字该用黑还是白。
 *
 * 返回 `null` = 没法判断（没背景图 / 文件没了 / 解码失败），
 * 前端保持默认（跟随主题的界面主文字色）。
 *
 * ⚠⚠ **为什么这条在 Rust 侧算** ⚠⚠
 * 原实现是前端 `<img>` + canvas `getImageData` 读像素。但图片来自
 * `http://bg.localhost`，而页面来源是 `tauri.localhost`（生产）或
 * `localhost:5273`（开发）——**不同源 ⇒ canvas 被污染 ⇒ 抛 SecurityError**，
 * 异常被 catch 吞掉返回 null，于是**标题栏反色从来没生效过**且不报错。
 * Rust 读文件字节算，没有同源概念。
 */
export type TitlebarTone = "on-light" | "on-dark";

export async function getTitlebarTone(): Promise<TitlebarTone | null> {
  return call<TitlebarTone | null>("get_titlebar_tone");
}

/**
 * 全站文字的自适应着色结论。
 *
 * 后端按窗口切三块（侧栏 / 顶栏 / 内容区）分别取样壁纸，
 * 每块算「浅色字与深色字哪个对比度更高」，再汇总成一套全站文字色。
 * 分区域的意义：壁纸一半亮一半暗时，全图平均会把两侧差异抹平，
 * 总有一半失读。
 *
 * ⚠ 返回 `null` 是**正常情况**，不是错误：
 * 没开背景图、实色主题、图片解码失败都会返回 null，
 * 此时前端保持静态令牌不动，界面不会变差。
 *
 * ⚠ `worstContrast` 低于 4.5 表示这块壁纸处在「黑字白字都不够」的死区。
 * 那不是 bug，是物理限制；界面据此提示用户换壁纸或调高压暗。
 */
export interface AdaptiveText {
  ink: string;
  inkMuted: string;
  inkFaint: string;
  tone: TitlebarTone;
  worstContrast: number;
  meetsAa: boolean;
}

export async function getAdaptiveText(): Promise<AdaptiveText | null> {
  return call<AdaptiveText | null>("get_adaptive_text");
}

/** 诊断用：每块区域的合成色与两个方向的对比度。界面不展示。 */
export interface RegionReport {
  region: string;
  composite: string;
  onDarkContrast: number;
  onLightContrast: number;
  chosen: TitlebarTone;
}

export async function adaptiveTextDiagnostics(): Promise<RegionReport[]> {
  return call<RegionReport[]>("adaptive_text_diagnostics");
}

/**
 * 从用户指定的主色推导整套配色。
 *
 * 与 `getAdaptivePalette` 走**同一套**推导逻辑（Rust 侧共用
 * `tokens_from_accent`），所以手选的颜色同样保证白字 ≥ 4.5:1。
 *
 * `hex` 形态非法时返回 null，界面保持当前配色、不报错。
 */
export async function paletteFromAccent(
  hex: string,
): Promise<PaletteTokens | null> {
  return call<PaletteTokens | null>("palette_from_accent", { hex });}

/* ───────────────────────── 生成服务端 ───────────────────────── */

/** 探测客户端实例：识别加载器、版本、可复制目录 */
export function probeClientInstance(root: string, allowUnrecognized = false): Promise<ClientInstance> {
  return call<ClientInstance>("probe_client_instance", { root, allowUnrecognized });
}

/** 列出客户端实例中的可用存档。 */
export interface ClientWorldListing {
  names: string[];
  warnings: string[];
}

export function listClientWorlds(clientRoot: string): Promise<ClientWorldListing> {
  return call<ClientWorldListing>("list_client_worlds", { clientRoot });
}

/**
 * 扫描系统中可用的 Java。
 *
 * `force = true` 绕过后端的进程内缓存，用于用户主动点「重新扫描」。
 * 不加时走缓存——探测本身要跑十几次 `java -version`。
 */
export function findJavaRuntimes(force = false): Promise<JavaRuntime[]> {
  return call<JavaRuntime[]>("find_java_runtimes", { force });
}

/** 校验用户手动指定的 java.exe，成功返回解析结果 */
export function inspectJava(path: string): Promise<JavaRuntime> {
  return call<JavaRuntime>("inspect_java", { path });
}

/**
 * 按游戏版本自动挑一个最合适的 Java。
 *
 * 返回 null 表示本机没有够用的版本——这时应当提示用户去装，
 * 而不是替他选一个跑不起来的。
 */
export function pickJavaFor(gameVersion: string): Promise<JavaRuntime | null> {
  return call<JavaRuntime | null>("pick_java_for", { gameVersion });
}

export function startBuild(request: BuildRequest): Promise<BuildResult> {
  return call<BuildResult>("start_build", { request });
}

export function previewLaunchRepair(runId: number, attemptId: string): Promise<LaunchRepairView> {
  return call<LaunchRepairView>("preview_launch_repair", { runId, attemptId });
}

export function applyLaunchRepair(runId: number, attemptId: string, planId: string): Promise<LaunchRepairView> {
  return call<LaunchRepairView>("apply_launch_repair", { runId, attemptId, planId });
}

export function undoLaunchRepair(runId: number, attemptId: string, planId: string): Promise<LaunchRepairView> {
  return call<LaunchRepairView>("undo_launch_repair", { runId, attemptId, planId });
}

export function cancelBuild(): Promise<boolean> {
  return call<boolean>("cancel_build");
}

export async function onBuildProgress(
  handler: (payload: BuildProgressPayload) => void,
): Promise<UnlistenFn> {
  if (!IN_TAURI) return () => {};
  return listen<BuildProgressPayload>("build-progress", (e) =>
    handler(e.payload),
  );
}

/* ───────────────────────── 环境自检 ───────────────────────── */

export function runSelfCheck(): Promise<SelfCheckReport> {
  return call<SelfCheckReport>("run_self_check");
}

/* ───────────────────────── 判定规则（只读） ───────────────────────── */

/**
 * 取内置判定规则表。
 *
 * **界面不得硬编码这 10 条**：后端新增规则时这一页必须自动出现。
 * 返回的条件与结论已经是中文短语，前端只负责排版与着色。
 *
 * 后端同时提供 `default_rules` 与 `rule_set_view` 两个等价命令：
 * 前者是历史名字（早先返回原始 `RuleSet`，`when` 是带参枚举，前端渲染不了），
 * 后者是语义更清楚的新名字。**这里用新名字**，历史那个只为兼容旧调用保留。
 */
export function defaultRules(): Promise<RuleSetView> {
  return call<RuleSetView>("rule_set_view");
}

/* ───────────────────────── 缓存管理 ───────────────────────── */

/** 读缓存占用。只读，不触发任何网络请求 */
export function cacheInfo(): Promise<CacheInfo> {
  return call<CacheInfo>("cache_info");
}

/** 清空内存与磁盘查询缓存，分别返回条目和文件统计；扫描进行中会拒绝。 */
export function clearQueryCache(): Promise<CacheClearReport> {
  return call<CacheClearReport>("clear_query_cache");
}

/* ───────────────────────── 报告 ───────────────────────── */

/**
 * 生成一段可直接粘贴的 Markdown 摘要。
 *
 * 复用后端的 `report::build_markdown`，不在前端重写一份——两处格式
 * 必然漂移，而用户会同时看到导出的文件和复制到的文本。
 */
export function buildSummaryMarkdown(
  profiles: ModProfile[],
  summary: ScanSummary,
): Promise<string> {
  return call<string>("build_summary_markdown", { profiles, summary });
}

/* ───────────────────────── 系统集成 ───────────────────────── */

export function revealInExplorer(path: string): Promise<void> {
  return call<void>("reveal_in_explorer", { path });
}

/** 用系统默认方式打开一个目录或文件 */
export function openPath(path: string): Promise<void> {
  return call<void>("open_path", { path });
}

export function copyToClipboard(text: string): Promise<void> {
  return call<void>("copy_to_clipboard", { text });
}

/** 一次 IPC 取回窗口可见与最小化状态（视觉生命周期的兜底检查）。 */
export function windowVisualState(): Promise<[boolean, boolean]> {
  return call<[boolean, boolean]>("window_visual_state");
}

/* ───────────────────────── 进度文案 ───────────────────────── */

/** 把扫描进度事件转成一句人话 */
export function describeStage(p: ProgressPayload["stage"]): string {
  switch (p.kind) {
    case "preparing":
      return t("stage.preparingScan");
    case "enumerating":
      return t("stage.enumerating", { count: p.found });
    case "reading-metadata":
      return t("stage.reading", {
        done: p.done,
        total: p.total,
        current: p.current,
      });
    case "local-verdict":
      return t("stage.localVerdict", { done: p.done, total: p.total });
    case "querying-source":
      return t("stage.querying", {
        provider: p.provider_label,
        done: p.done,
        total: p.total,
      });
    case "online-progress":
      return t("stage.onlineProgress", { done: p.done, total: p.total });
    case "retrying":
      return t("stage.retrying", {
        attempt: p.attempt,
        max: p.max,
        current: p.current,
      });
    case "rechecking":
      return t("stage.rechecking", { done: p.done, total: p.total });
    case "finished":
      return t("stage.finished");
    case "finalizing":
      return t("stage.finalizing");
    case "copying-output":
      return t("stage.copyingOutput");
    default: {
      const unknown = p as { kind?: string };
      return String(unknown.kind ?? "");
    }
  }
}

/** 仅在事件携带实际总量时提供本阶段百分比，不推算整个生成任务。 */
export function describeBuildStage(
  p: BuildProgressPayload["stage"],
): { text: string; percent: number | null; progressLabel?: string } {
  const measured = (done: number, total: number) =>
    Number.isFinite(done) && Number.isFinite(total) && total > 0
      ? Math.floor(100 * (Math.max(0, Math.min(done, total)) / total)) : null;
  switch (p.kind) {
    case "precheck":
      return { text: t("bstage.precheck", { message: p.message }), percent: null };
    case "advisory":
      return { text: p.message, percent: null };
    case "resolve-loader":
      return { text: t("bstage.resolveLoader"), percent: null };
    case "download-installer":
      return {
        text: t("bstage.download", { size: formatSize(p.done) }),
        percent: measured(p.done, p.total),
        progressLabel: t("bstage.progress.download"),
      };
    case "install-server":
      return {
        text: t("bstage.install", { message: p.message }),
        percent: null,
      };
    case "copy-mods":
      return {
        text: t("bstage.copyMods", { done: p.done, total: p.total }),
        percent: measured(p.done, p.total),
        progressLabel: t("bstage.progress.mods"),
      };
    case "copy-configs":
      return {
        text: t("bstage.copyConfigs", {
          done: p.done,
          total: p.total,
          current: p.current,
        }),
        percent: measured(p.done, p.total),
        progressLabel: t("bstage.progress.configs"),
      };
    case "write-scripts":
      return { text: t("bstage.writeScripts"), percent: null };
    case "first-launch":
      return {
        text: t("bstage.firstLaunch", { message: p.message }),
        percent: null,
      };
    case "verify-launch":
      return {
        text: t("bstage.verifyLaunch", { message: p.message }),
        percent: null,
      };
    case "packaging":
      return { text: t("bstage.packaging", { message: p.message }), percent: null };
    case "done":
      return { text: t("build.guide.finishing"), percent: null };
    case "failed":
      return {
        text: t("bstage.failed", { stage: p.stage_label, error: p.error }),
        percent: null,
      };
    default: {
      // 后端将来新增阶段而前端还没跟上时，不能返回 undefined：
      // 调用处会解构 `const { text } = undefined` 直接抛 TypeError。
      // 宁可显示一个原始 kind，也不要让整个界面塌掉。
      const unknown = p as { kind?: string };
      return { text: String(unknown.kind ?? "未知阶段"), percent: null };
    }
  }
}

/* ───────────────────────── 错误归一化 ───────────────────────── */

/**
 * 把任意抛出的东西转成一句能显示给用户的话。
 *
 * 后端返回的是 `String`，`invoke` 拒绝时可能拿到字符串、`Error`、甚至是
 * 一个被 `serde` 序列化了一半的对象。直接 `String(e)` 会得到
 * `[object Object]`——用户看到这个等于没看到原因。
 *
 * 这也是「禁止空 catch」的配套：有了统一的格式化，调用点才能只写一行
 * 就同时拿到原因与下一步，而不是各自拼一套。
 */
export function formatUserError(e: unknown): string {
  if (typeof e === "string") return e;
  if (e instanceof Error) return e.message;

  if (e && typeof e === "object") {
    const obj = e as Record<string, unknown>;
    // 后端有些命令把错误包成 { message } 或 { error }
    for (const key of ["message", "error", "detail"] as const) {
      const v = obj[key];
      if (typeof v === "string" && v.trim()) return v;
    }
    try {
      return JSON.stringify(e);
    } catch {
      // 循环引用等极端情况，退回到 toString
    }
  }

  return String(e);
}
