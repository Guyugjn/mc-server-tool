/**
 * 与后端共享的类型定义。
 *
 * 这些类型必须和 Rust 侧保持一致。手写而不是自动生成，是因为类型量不大，
 * 而自动生成会引入构建期依赖；一旦后端字段改名，类型检查会在这里报错，
 * 不会静默错位。
 *
 * 命名约定：Rust 侧一律 snake_case，serde 不做 rename_all，
 * 所以 JSON 字段与这里的字段名逐字对应。
 */

import { t } from "../i18n";

/* ───────────────────────── 基础枚举 ───────────────────────── */

/** 模组加载器 */
/**
 * 模组加载器。
 *
 * ⚠ `"neo-forge"` 是**带连字符**的，不是 `"neoforge"`。
 * 后端 `Loader` 枚举标了 `#[serde(rename_all = "kebab-case")]`，
 * `NeoForge` 序列化出来就是 `"neo-forge"`。写成 `"neoforge"` 的话，
 * `LOADER_LABEL["neo-forge"]` 会是 `undefined`，调用 `.()` 直接抛
 * `TypeError: LOADER_LABEL[profile.loader] is not a function`，
 * 整个界面白屏——而且只有在扫描到 NeoForge 模组时才触发。
 */
export type Loader = "fabric" | "quilt" | "forge" | "neo-forge" | "unknown";

/** 服务端必要性。区分「服务端可选」与「证据不足」 */
export type SideRequirement = "both-sides" | "display-only" | "server-optional" | "unresolved";

/** 证据可信度 */
export type Confidence = "hint" | "probable" | "curated" | "verified" | "certain";

/** 界面主题 */
export type Theme = "dark" | "light";

/** 信息密度 */
export type Density = "comfortable" | "compact";

/** 分类结果落地方式 */

/* ───────────────────────── 判定模型 ───────────────────────── */

/** 一条证据 */
export interface Evidence {
  provider: string;
  /** 旧档案可缺省；仅有结构化状态时才显示来源失败一类的原因。 */
  kind?: "data" | "not-found" | "network-error" | "rate-limited" | "captcha" | "local-error";
  provider_label: string;
  supports: SideRequirement | null;
  confidence: Confidence;
  scope?: "archive";
  rationale: string;
  reference?: string;
  elapsed_ms: number;
}

/** 裁决结果 */
export interface Verdict {
  requirement: SideRequirement;
  supporting: Evidence[];
  dissenting: Evidence[];
  inconclusive: Evidence[];
}

/** 一个模组的完整档案 */
export interface ModProfile {
  id: string;
  file_name: string;
  file_path: string;
  file_size: number;
  loader: Loader;
  metadata_origin: string | null;
  /**
   * 是否真的读到了可解析的描述符。
   *
   * 与 `metadata_origin` 不可互相替代：`origin` 是「从哪个文件读的」，
   * 这个布尔是「到底读到没有」。用它区分「读不到」与「读到了但没声明」——
   * 两者的其他字段会回退成同一组默认值，只看那些字段无法区分。
   */
  descriptor_read: boolean;
  /** 读元数据时遇到的问题（解压超限、条目损坏、降级为文件名推断等） */
  warnings: string[];
  mod_id: string;
  display_name: string;
  description: string;
  version: string;
  declared_environment: string | null;
  entrypoints: string[];
  dependency_sides: string[];
  /** 元数据声明的依赖模组 ID，旧快照可缺省。依赖救援据此判断缺了什么。 */
  depends_on?: string[];
  /** jar 内 META-INF/jars/ 下的嵌套模组数量，只计数不展开 */
  nested_jars: number;
  readable: boolean;
  read_error: string | null;
  verdict: Verdict;
  /** 是否被手动改判覆盖过 */
  overridden: boolean;
  /** 完整内容摘要，用于精确文件作用域；旧快照可缺省。 */
  file_sha256?: string | null;
  dependency_details?: unknown[];
  bundled_mods?: { mod_id: string; version: string }[];
  /**
   * 本模组对外提供的别名。
   *
   * Fabric 生态里 `fabric-api` 声明 `provides: ["fabric"]`，别的模组写
   * `depends: {"fabric": "*"}`。救援匹配看的是 `mod_id ∪ provides`，
   * 只看 mod_id 会把 Fabric API 剔出服务端：包能装、起不来。
   * 旧快照可缺省。
   */
  provides?: string[];
}

/** 扫描汇总 */
export interface ScanSummary {
  total: number;
  both_sides: number;
  display_only: number;
  /** 旧扫描结果未记录时视为 0。 */
  server_optional?: number;
  unresolved: number;
  contested: number;
  damaged: number;
  elapsed_ms: number;
}

/* ───────────────────────── 长任务状态 ───────────────────────── */

/**
 * 长任务状态。
 *
 * 扫描、构建、落地三种任务共用同一套状态机，界面才能用同一个组件展示。
 * `cancelling` 是**独立的一档**而不是 `running` 的附属标记：
 * 用户点下停止到后端真正停下之间可能还有几秒，这段时间既不是"在跑"
 * 也不是"已停"，混进任何一边都会让用户误判（以为点了没反应，或以为已经停了）。
 */
export type TaskStatus =
  | "idle"
  | "running"
  | "cancelling"
  | "success"
  | "cancelled"
  | "failed";

/**
 * 一个长任务的完整状态。
 *
 * 每个字段都对应界面上的一个可见元素，缺一项就会退化成
 * 「点了没反应 / 不知道失败了没 / 不知道能不能重试」。
 */
export type StageEstimate =
  | { state: "sampling"; expiresAt: number }
  | { state: "estimated"; remainingMs: number; expiresAt: number };

export interface TaskState {
  status: TaskStatus;
  /** 当前阶段的人话描述 */
  stage: string;
  /** 0–100。null 表示当前阶段无法估算（例如等外部进程） */
  percent: number | null;
  /** 正在处理的对象（文件名、站点名） */
  current: string | null;
  /** 失败原因。只在 status 为 failed 时有意义 */
  error: string | null;
  /** 失败后能否重试。false 时界面不该给重试按钮 */
  retryable: boolean;
  /** 排查日志路径，失败时是唯一有用的入口 */
  logPath: string | null;
  /** 已处理数量，取消与失败时用来告知「做到哪了」 */
  done: number;
  total: number;
}

/** 一个空任务。用工厂函数而不是共享常量，避免多处修改同一对象 */
export function idleTask(): TaskState {
  return {
    status: "idle",
    stage: "",
    percent: null,
    current: null,
    error: null,
    retryable: false,
    logPath: null,
    done: 0,
    total: 0,
  };
}

/* ───────────────────────── 扫描进度 ───────────────────────── */

/** 扫描阶段 */
export type ScanStage =
  | { kind: "preparing" }
  | { kind: "enumerating"; found: number }
  | { kind: "reading-metadata"; done: number; total: number; current: string }
  | { kind: "local-verdict"; done: number; total: number }
  | {
      kind: "querying-source";
      provider_label: string;
      done: number;
      total: number;
    }
  | { kind: "online-progress"; done: number; total: number }
  | { kind: "retrying"; attempt: number; max: number; current: string }
  | { kind: "rechecking"; done: number; total: number }
  | { kind: "finished"; total: number }
  | { kind: "finalizing"; total: number }
  | { kind: "copying-output" };

/** 进度事件 */
export interface ProgressPayload {
  run_id: number;
  stage: ScanStage;
}

/**
 * 单条结果就绪事件。
 *
 * 扫描过程中每判定完一个模组就推一条，让结果表能逐行填充，
 * 用户不必等全部跑完才看到东西。
 */
export interface ScanRowEvent {
  run_id: number;
  index: number;
  total: number;
  profile: ModProfile;
}

/** 扫描结果 */
export interface ScanResult {
  run_id: number;
  profiles: ModProfile[];
  summary: ScanSummary;
  cancelled: boolean;
  /** 本次结果产生的时刻，ISO 8601，用于恢复时显示 */
  finished_at: string;
  /** 扫描的目录 */
  directory: string;
  /** 本次实际是否只扫描子集；历史结果可缺省。 */
  partial?: boolean;
  /** 本次实际读取的文件数；局部重扫不计入从旧快照保留的档案。 */
  processed?: number;
  /** 扫描已完成但结果保存等后续步骤失败；旧结果文件可缺省此字段。 */
  warnings?: string[];
  output_directory?: string;
  output_report?: OutputReport;
  output_error?: string;
}

/* ───────────────────────── 缓存 ───────────────────────── */

/**
 * 联网查询缓存的状态。
 *
 * 缓存之前完全不可见也不可操作：用户想清一次只能自己去数据目录删文件夹。
 * 这些字段都直接对应界面上的一个可见项。
 */
export interface CacheClearReport {
  memory_entries: number;
  disk_files: number;
  disk_bytes: number;
  disk_entries: number;
}

export interface CacheInfo {
  /** 缓存目录绝对路径 */
  dir: string;
  /** 磁盘占用字节数 */
  bytes: number;
  /** 磁盘上的已知缓存文件数 */
  entries: number;
  /** 当前进程内存中的缓存条目数。 */
  memory_entries?: number;
  /**
   * 内存缓存不可用的原因（HTTP 客户端没建起来时给出）。
   *
   * 存在这个字段时**不能**把 `memory_entries` 当成 0 展示：那不是「缓存空了」，
   * 而是「读不到」。旧后端没有该字段，缺省表示内存缓存正常。
   */
  memory_error?: string | null;
  /** 当前 TTL，秒 */
  ttl_secs: number;
}

/* ───────────────────────── 配置 ───────────────────────── */

import type { Skin } from "./skins";
export type { Skin } from "./skins";

/** 旧配置材质标识；运行与保存统一为毛玻璃。 */
export type Material = "frosted" | "liquid";

/** 背景图的铺排方式 */
export type BackgroundFit = "cover" | "contain" | "tile" | "stretch";

/** 自定义壁纸；卡片材质参数仅保留旧配置兼容。 */
export interface BackgroundConfig {
  /** 是否启用。关掉时文件仍保留，方便再打开 */
  enabled: boolean;
  /** 数据目录里副本的绝对路径。null 表示还没选过 */
  file: string | null;
  fit: BackgroundFit;
  /** 0–1，背景图上的主题色遮罩。默认 0.10 */
  dim: number;
  /** 旧配置兼容字段，固定为 0.12。 */
  blur: number;
  /** 0–1，图片自身的不透明度。默认 1；0 是合法值（等于关掉背景） */
  opacity: number;
  /** 0–1，背景图自身的高斯模糊。默认 0（不模糊） */
  backdrop_blur: number;
  /** 旧配置兼容字段，固定为 0.62。 */
  card_opacity: number;
}

/**
 * 从背景图推导出的自适应配色令牌。
 *
 * 由后端 `get_adaptive_palette` 计算，前端把每个字段写进
 * `document.documentElement.style` 的 CSS 变量。
 *
 * ⚠ **这些是「覆盖层」，不是替换。** `styles.css` 里那套静态令牌
 * 始终在、始终是兜底：只要把注入的行内变量移除，界面立刻回到默认配色。
 * 于是「没有背景图 / 取色失败」的回落路径不需要任何额外代码。
 *
 * ⚠ 字段名与 Rust 侧 `PaletteTokens` 的 `#[serde(rename_all = "camelCase")]`
 * 逐字对应。两边不一致不会报错，只会让某个令牌**静默不生效**
 * 因此修改字段名时必须同步两端契约。
 */
export interface PaletteTokens {
  /** 品牌色：图标、边框、选中态、焦点环 */
  brand: string;
  /** 实心主按钮底色。后端保证白字 ≥ 4.5:1 */
  brandSolid: string;
  /** 主按钮悬停底色，同样保证白字 ≥ 4.5:1 */
  brandHover: string;
  /** 品牌渐变深端（Logo 用） */
  brandDim: string;
  /** 页面画布色 */
  canvas: string;
  /** 内容区表面色 */
  surface: string;
  /** 卡片表面色 */
  surfaceRaised: string;
  /** 分隔线（带 alpha） */
  line: string;
}

/** 界面偏好 */
export interface UiConfig {
  theme: Theme;
  density: Density;
  /** 整体界面缩放百分比，默认 100，范围 75–125；旧配置可缺省。 */
  scale_percent?: number;
  /** 紧凑排版默认开启，独立于整页缩放。 */
  compact_layout?: boolean;
  /** 皮肤：一整套语义配色。 */
  skin: Skin;
  /** 旧配置兼容字段，固定为 frosted。 */
  material: Material;
  /** 旧配置兼容字段，固定为 true。 */
  glass: boolean;
  /** 旧配置兼容字段，固定为 false。 */
  lightweight: boolean;
  background: BackgroundConfig;
  /** 首次引导是否已完成 */
  first_run_done: boolean;
  /**
   * 是否允许把文件夹拖进窗口来选目录。
   *
   * 默认开启。关掉之后拖放**不会有任何反应**——这是有意的，
   * 用户明确关了它，每次拖都弹一条「已禁用」反而是骚扰。
   */
  allow_drag_drop: boolean;
}

/** 路径记忆与输出位置 */
export interface PathConfig {
  /** 上次扫描的 mods 目录 */
  last_mods_dir: string | null;
  /** 上次选择的客户端实例目录 */
  last_client_root: string | null;
}

/** 扫描行为 */
export interface ScanConfig {
  /** 并发上限。实测服务器有总吞吐限制，默认 4 */
  concurrency: number;
  /** 单个模组查询失败后的重试次数 */
  retries: number;
}

/** 报告导出格式开关 */
export interface OutputConfig {
  write_csv: boolean;
  write_json: boolean;
  write_summary: boolean;
  write_html: boolean;
  write_markdown: boolean;
}

/** 数据源配置 */
export interface SourceConfig {
  id: string;
  enabled: boolean;
  order: number;
  concurrency: number | null;
}

/** 复筛策略 */
export interface RecheckConfig {
  enabled: boolean;
  extra_sources: string[];
}

/** 本地判定规则 */
export interface Rule {
  id: string;
  description: string;
  when: unknown;
  verdict: SideRequirement;
  enabled: boolean;
}

export interface RuleSet {
  rules: Rule[];
  client_entrypoint_hints: string[];
}

/**
 * 判定规则在界面上的展示行。
 *
 * 由后端 `default_rules` 命令直接产出。**前端不得硬编码这 10 条**：
 * 后端新增一条规则时，界面必须自动出现，否则用户看到的是过时的规则表。
 *
 * `condition` 与 `verdict` 是后端渲染好的中文短语——规则条件是一个
 * 带参枚举（FlagSet / DependencySide / EnvironmentEquals / ...），
 * 在前端解析它等于把后端的判定语义复制一份，必然漂移。
 */
export interface RuleRow {
  /** 顺序即优先级，第一条命中即生效 */
  order: number;
  id: string;
  description: string;
  /** 触发条件的人话描述 */
  condition: string;
  /** 结论（模组的显示名，如「仅客户端」） */
  verdict: string;
  /** 结论对应的语义值，用于着色 */
  requirement: SideRequirement;
}

/** 判定规则页需要的全部数据 */
export interface RuleSetView {
  rows: RuleRow[];
  /** 用于识别「仅客户端入口」的词表 */
  client_entrypoint_hints: string[];
}

export type OverrideScope = "file" | "version-loader" | "all";

export interface OverrideContext {
  scope: OverrideScope;
  mod_version?: string | null;
  loader?: Loader | null;
  file_sha256?: string | null;
  profile_id?: string;
}

/** 一条手动改判记录 */
export interface OverrideEntry {
  /** 模组 ID，如 jei。空字符串表示该 jar 没有可用的模组 ID */
  mod_id: string;
  requirement: SideRequirement;
  /** 备注，可空 */
  note: string;
  /** 记录时刻，ISO 8601 */
  created_at: string;
  /** 最近一次被扫描命中的时刻，ISO 8601。从未命中时为 null */
  last_used_at: string | null;
  /** 旧记录未含作用域时按全部版本解释。 */
  scope?: OverrideScope;
  mod_version?: string | null;
  loader?: Loader | null;
  file_sha256?: string | null;
}

/* ───────────────────────── 通知 ───────────────────────── */

/**
 * 应用内通知。
 *
 * 三级：成功短暂显示、警告说明部分完成、错误必须手动关闭。
 * 错误不自动消失——用户需要一个能反复看的失败原因，
 * 尤其是「打开文件夹失败」「复制失败」这类需要照做的提示。
 */
export interface Notice {
  id: number;
  level: "success" | "warning" | "error";
  message: string;
  /** 可选行动按钮，例如「打开目录」「重试」 */
  action?: { label: string; run: () => void };
}

/** JVM 参数 */
export interface JvmConfig {
  xms: string;
  xmx: string;
  /** 是否附加 G1GC 调优预设 */
  use_preset: boolean;
  /** 用户追加的参数，一行一个 */
  extra_args: string[];
}

/** server.properties 常见项默认值 */
export interface ServerPropertiesDefaults {
  port: number;
  max_players: number;
  view_distance: number;
  simulation_distance: number;
  online_mode: boolean;
  motd: string;
}

/** 生成服务端配置 */
export interface ServerBuildConfig {
  /** 优先镜像下载有官方摘要的服务端资源，失败回官方；缺省开启。 */
  installer_mirror?: boolean;
  jvm: JvmConfig;
  properties: ServerPropertiesDefaults;
  /** 默认勾选复制哪些目录 */
  copy_dirs: string[];
  /**
   * 完整复制规格（新）。非空时优先于 `copy_dirs`，为空时后端回退到 `copy_dirs`。
   *
   * ⚠ 按本类型重建 `server` 配置时必须原样带上这个字段：丢掉它不是「没变化」，
   * 而是复制集合静默回落到 `copy_dirs`，界面看不出任何差异。
   */
  copy_specs: CopySpec[];
  /** 是否做两次启动验证。默认关闭 */
  verify_launch: boolean;
  /** 生成完后是否打包 zip */
  zip_after: boolean;
}

/** 应用的全部配置 */
export interface Config {
  scan_mode?: "fast" | "full";
  version: number;
  sources: SourceConfig[];
  recheck: RecheckConfig;
  output: OutputConfig;
  rules: RuleSet;
  worker_limit: number;
  cache_ttl_secs: number;

  ui: UiConfig;
  paths: PathConfig;
  scan: ScanConfig;
  server: ServerBuildConfig;
  overrides: OverrideEntry[];
  /** 兼容旧配置；实际开关以 sources 中的本地名单来源为准。 */
  client_list: ClientListConfig;
}

/** 内置客户端名单的配置 */
export interface ClientListConfig {
  enabled: boolean;
}

/** 数据源展示信息 */
export interface SourceView {
  id: string;
  label: string;
  enabled: boolean;
  order: number;
  note: string;
  default_enabled: boolean;
  local: boolean;
  /** 具备有效证据时可达到的最高裁决档位。 */
  verdict_priority: "hint" | "curated" | "verified";
  proxy_may_be_needed: boolean;
  may_require_verification: boolean;
  concurrency: number;
}

export interface ConfigView {
  config: Config;
  sources: SourceView[];
}

export interface AppInfo {
  name: string;
  version: string;
  platform: string;
  /** 数据目录，用于「打开配置文件夹」 */
  data_dir: string;
  /** 日志不可写时的可见说明，正常运行时为空。 */
  logging_warning?: string | null;
}

export interface UpdateCheck {
  current_version: string;
  latest_version: string;
  has_update: boolean;
}

/* ───────────────────────── 分类落地 ───────────────────────── */

/** 分类复制仅提交来源和覆盖授权，目标由后端决定。 */
export interface OutputRequest {
  mods_dir: string;
  overwrite: boolean;
}

/** 预览/落地只传核对所需的档案投影，避免整份 ModProfile 经 IPC 重传。 */
export interface RequestedProfile {
  id: string;
  file_name: string;
  file_size: number;
  file_sha256: string | null;
  verdict: { requirement: SideRequirement };
}

/** 单个待复制项 */
export interface CopyItem {
  file_name: string;
  file_size: number;
  from: string;
  to: string;
  requirement: SideRequirement;
}

/** 落地预览 */
export interface OutputPreview {
  items: CopyItem[];
  total_bytes: number;
  /** 目标已存在同名文件的数量 */
  conflicts: number;
  /** 目标目录路径，供界面展示 */
  targets: { root: string; server: string; client: string; optional: string; pending: string };
}

/** 落地结果 */
export interface OutputReport {
  copied: CopyItem[];
  skipped: CopyItem[];
  failed: { file_name: string; reason: string }[];
  total_bytes: number;
  cancelled: boolean;
}

/* ───────────────────────── 生成服务端 ───────────────────────── */

/** 一个可用的 Java 运行时 */
export interface JavaRuntime {
  path: string;
  /** 完整版本号，如 21.0.5+11-LTS */
  version: string;
  /** 主版本号，21 */
  major: number;
  /** 64 / 32 */
  arch: string;
  vendor: string;
  /** 发现途径：registry / launcher / path / scan / manual */
  source: string;
}

/** 客户端实例里可复制的目录 */
export interface CopyableDir {
  name: string;
  path: string;
  file_count: number;
  bytes: number;
  /** 是否默认勾选 */
  recommended: boolean;
  loader_managed: boolean;
}

/** 客户端实例探测结果 */
export interface ClientInstance {
  root: string;
  loader: Loader;
  loader_version: string | null;
  game_version: string | null;
  /** mods 目录里的 jar 数量 */
  mods_count: number;
  /** 需要 Java 主版本 */
  required_java: number | null;
  dirs: CopyableDir[];
  loader_capabilities: {
    recognized: boolean;
    can_classify: boolean;
    auto_install: "supported" | "unsupported-quilt" | "unknown-loader";
  };
  warnings: string[];
}

/** 构建阶段 */
export type BuildStage =
  | { kind: "precheck"; message: string }
  | { kind: "advisory"; message: string }
  | { kind: "resolve-loader"; loader: Loader }
  | { kind: "download-installer"; url: string; done: number; total: number }
  | { kind: "install-server"; message: string }
  | { kind: "copy-mods"; done: number; total: number }
  | { kind: "copy-configs"; done: number; total: number; current: string }
  | { kind: "write-scripts"; message: string }
  | { kind: "first-launch"; message: string }
  | { kind: "verify-launch"; message: string }
  | { kind: "packaging"; message: string }
  | { kind: "done"; out_dir: string; zip: string | null }
  | { kind: "failed"; stage_label: string; error: string; retryable: boolean; cancelled: boolean };

/** 构建进度事件 */
export interface BuildProgressPayload {
  run_id: number;
  stage: BuildStage;
}

/** 构建请求 */
export interface BuildRequest {
  client_root: string;
  /** 选择复制的客户端存档名称；不选择时为 null。 */
  world_name: string | null;
  loader: Loader;
  loader_version: string | null;
  game_version: string | null;
  java_path: string;
  /** 勾选要复制的目录名（旧字段，仍可用） */
  copy_dirs: string[];
  /** 已明确选择复制目录；为真时空数组表示不复制目录。 */
  copy_dirs_resolved?: boolean;
  /** 复制规格（新）。为空表示沿用 copy_dirs 的等价规格 */
  copy_specs: CopySpec[];
  jvm: JvmConfig;
  properties: ServerPropertiesDefaults;
  verify_launch: boolean;
  /** 开服检测：真的跑一次服务端，失败时把日志与诊断交出来 */
  check_launch: boolean;
  zip_after: boolean;
  /** 只输出压缩包，不保留生成目录。 */
  zip_only: boolean;
  /** 服务端图标来源图片路径；为空表示不生成（刻意不内置默认图） */
  server_icon: string | null;
  /** 是否同意 Minecraft EULA。只有勾了才写 eula=true，并允许启动验证 */
  accept_eula: boolean;
  /**
   * 用户明确确认「就用这个低版本 Java 继续」。
   *
   * 后端在 Java 主版本低于游戏版本要求时默认拒绝构建；这个字段是逃生舱。
   * 存在的理由：用户可能本机只装了这一个 Java，或有意用更高/更低版本。
   * 一律硬拦会让他卡死在这一步，而放宽成纯警告又会回到
   * 「生成了一个开不起来的服务端」的老问题。
   */
  accept_java_risk: boolean;
  /** 明确确认保留待确认项；后端仍校验完整扫描标识。 */
  include_unresolved?: boolean;
  include_optional?: boolean;
  classification_run_id?: number;
  classification_finished_at?: string;
  /** 本次选择的初始名单；后端按完整扫描和依赖决定最终复制项。 */
  server_mods: string[];
  /** 已根据完整分类确定名单；此时空数组明确表示不复制任何模组。 */
  server_mods_resolved: boolean;
  dependency_preflight_token?: string;
}

export interface MixinCandidate {
  file_name: string;
  config_path: string;
  match_kind: string;
  matched: string;
  rationale: string;
}

export interface LaunchAttempt {
  attempt_id: string;
  phase: "configuration" | "verification";
  duration_ms: number;
  exit_code: number | null;
  termination_reason: "ready" | "configuration-generated" | "exited-before-ready" | "abnormal-exit" | "timed-out" | "forced-stop" | "cancelled" | "infrastructure-error";
  log_truncated: boolean;
  observation_path: string;
  reached_done: boolean;
  eula_generated: boolean;
  properties_generated: boolean;
  forced_stop: boolean;
  log_path: string;
  failure: string | null;
}

/** 开服检测失败的结构化诊断 */
export interface LaunchDiagnosis {
  /** 故障类别标识，用于选图标与配色 */
  kind: string;
  /** 故障类别的中文标题 */
  title: string;
  /** 一句话说清发生了什么 */
  summary: string;
  /** 下一步该怎么做 */
  advice: string;
  /** 从日志里抽出的关键行 */
  highlights: string[];
  /** 日志里点名到的模组 */
  mods: string[];
  /** 日志全文 */
  log_text: string;
  /** 日志文件在磁盘上的路径 */
  log_path: string;
  mixin_candidates?: MixinCandidate[];
  warnings?: string[];
}

/** 内置客户端名单的展示状态 */
export interface ClientListStatus {
  /** 用户是否在设置里启用了它 */
  enabled: boolean;
  /** 有效条目数 */
  active: number;
  /** 被标为反向例外的条目数 */
  excepted: number;
  /** 名单文件路径 */
  path: string;
  source: "custom" | "builtin";
  warning: string | null;
}

/** 一条复制规格：把「复制哪些目录」升级成「按规格装配」 */
export interface CopySpec {
  /** 源：相对于客户端实例根目录的子路径。空串表示实例根目录 */
  source: string;
  /** 落点：相对于服务端目录。留空表示与 source 相同 */
  destination: string;
  /** 包含模式（子串匹配，空表示全收） */
  include: string[];
  /** 排除模式（子串匹配）。优先级高于 include */
  exclude: string[];
  /** 是否递归，默认 true */
  recursive: boolean;
}

/** 构建结果 */
export interface BuildResult {
  run_id: number;
  out_dir: string;
  zip_path: string | null;
  install_log?: string | null;
  copied_mods: number;
  /** 初始生成时按本轮确认带入的待确认文件数，旧回执可能缺失。 */
  included_unresolved?: number;
  copied_configs: number;
  warnings: string[];
  /** 是否真的启动验证过并等到就绪标志 */
  launch_verified: boolean;
  /** 启动验证日志路径，失败时是唯一有用的排查入口 */
  launch_log: string | null;
  /** 开服检测：真的跑了一次服务端并失败了 */
  launch_failed: boolean;
  /** 失败诊断，只有 launch_failed 为 true 时才有值 */
  diagnosis: LaunchDiagnosis | null;
  launch_attempts?: LaunchAttempt[];
  /** 仅本次保留输出目录且后端已绑定修复会话时为真。 */
  repair_available?: boolean;
}

export interface LaunchRepairChange {
  kind: "move-aside" | "restore" | "script-aside";
  file_name: string;
  sha256: string;
  reason: string;
  from: string;
  to: string;
}

/** 路径、证据、动作仅用于展示；确认和撤销只回传不透明标识。 */
export interface LaunchRepairView {
  run_id: number;
  attempt_id: string;
  round: number;
  max_rounds: number;
  action: (LaunchRepairChange & { plan_id: string }) | null;
  stop_reason: string | null;
  undo_plan_id: string | null;
  history: Array<LaunchRepairChange & { round: number; attempt_id: string; undone: boolean }>;
  attempts: LaunchAttempt[];
  log_path: string | null;
}

export interface DependencyPreflightFinding {
  kind: string;
  severity: "error" | "warning" | "unknown";
  mod_id: string;
  file_name: string;
  dependency_id: string;
  required_version: string | null;
  actual_version: string | null;
  message: string;
}

export interface DependencyPreflightReport {
  required_optional_files?: string[];
  token: string;
  checked_mods: number;
  findings: DependencyPreflightFinding[];
}

export interface PackImportProgress {
  run_id: number;
  phase: "preparing" | "extracting" | "resolving" | "downloading" | "verifying" | "finished";
  current: string | null;
  completed: number;
  total: number;
  reused: number;
  workspace: string | null;
}

export interface PackImportFailure {
  message: string;
  retryable: boolean;
  cancelled: boolean;
  workspace: string | null;
  completed: number;
  total: number;
  reused: number;
}

export interface PackImportResult {
  run_id: number;
  workspace: string;
  instance_root: string;
  format: "mrpack" | "curseforge";
  name: string;
  game_version: string;
  loader: Loader;
  loader_version: string;
  files: number;
  reused: number;
  warnings: string[];
}

export interface CredentialStatus { configured: boolean; scan_allowed: boolean }

/* ───────────────────────── 环境自检 ───────────────────────── */

export interface SelfCheckItem {
  id: string;
  label: string;
  ok: boolean;
  detail: string;
  /** 不通过时的建议 */
  advice: string | null;
}

export interface SelfCheckReport {
  items: SelfCheckItem[];
  all_ok: boolean;
}

/* ───────────────────────── 展示用元数据 ───────────────────────── */

/**
 * 分类的展示配置。
 *
 * `label` 与 `advice` 做成函数而不是字符串：它们要经过 `t()` 取文案，
 * 而 `t()` 必须在运行时调用（将来切语言时才拿得到当前语言包的值）。
 * 写成属性会让语言在模块加载时就被固化，换语言不生效。
 *
 * `tone` 与 `dot` 是纯样式，与语言无关，保持字符串。
 */
export const SIDE_META: Record<
  SideRequirement,
  { label: () => string; advice: () => string; tone: string; dot: string; badge: "keep" | "drop" | "neutral" | "unsure" }
> = {
  "both-sides": {
    label: () => t("side.both"),
    advice: () => t("side.bothAdvice"),
    badge: "keep",
    tone: "text-keep",
    dot: "bg-keep",
  },
  "display-only": {
    label: () => t("side.client"),
    advice: () => t("side.clientAdvice"),
    badge: "drop",
    tone: "text-drop",
    dot: "bg-drop",
  },
  "server-optional": {
    label: () => t("side.optional"),
    advice: () => t("side.optionalAdvice"),
    badge: "neutral",
    tone: "text-ink-muted",
    dot: "bg-ink-faint",
  },
  unresolved: {
    badge: "unsure",
    label: () => t("side.unresolved"),
    advice: () => t("side.unresolvedAdvice"),
    tone: "text-unsure",
    dot: "bg-unsure",
  },
};

export const CONFIDENCE_META: Record<
  Confidence,
  { label: () => string; tone: string }
> = {
  certain: { label: () => t("conf.certain"), tone: "text-keep" },
  verified: { label: () => t("conf.verified"), tone: "text-keep" },
  curated: { label: () => t("conf.curated"), tone: "text-unsure" },
  probable: { label: () => t("conf.probable"), tone: "text-unsure" },
  hint: { label: () => t("conf.hint"), tone: "text-ink-faint" },
};

/**
 * 加载器显示名。
 *
 * 键必须与后端 `Loader` 的序列化值逐字一致（kebab-case）。
 * 取不到时回退到「未知」，而不是让 `undefined()` 把整个界面打白——
 * 后端将来加了新的加载器而这里忘了补，至少还能看到结果。
 */
export const LOADER_LABEL: Record<Loader, () => string> = {
  fabric: () => "Fabric",
  quilt: () => "Quilt",
  forge: () => "Forge",
  "neo-forge": () => "NeoForge",
  unknown: () => t("loader.unknown"),
};

/** 安全取加载器名称：未知值不抛错。 */
export function loaderLabel(loader: string): string {
  const fn = LOADER_LABEL[loader as Loader];
  return typeof fn === "function" ? fn() : t("loader.unknown");
}

/** 是否需要在界面上标红提示人工介入 */
export function needsAttention(p: ModProfile): boolean {
  return (
    !p.readable ||
    p.verdict.requirement === "unresolved" ||
    p.verdict.dissenting.length > 0 ||
    (p.verdict.inconclusive?.some((e) => e.provider === "dependency-rescue") ?? false)
  );
}

/** 取主要依据 */
export function primaryEvidence(p: ModProfile): Evidence | null {
  const sorted = [...p.verdict.supporting].sort(
    (a, b) => confidenceRank(b.confidence) - confidenceRank(a.confidence),
  );
  return sorted[0] ?? null;
}

const CONFIDENCE_RANK: Record<Confidence, number> = {
  hint: 0, probable: 1, curated: 2, verified: 3, certain: 4,
};

function confidenceRank(c: Confidence): number {
  return CONFIDENCE_RANK[c] ?? 0;
}
