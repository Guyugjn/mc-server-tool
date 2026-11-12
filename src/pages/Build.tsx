/**
 * 生成服务端页。

 * 流程：选客户端实例 → 分类模组 → 选 Java → 勾选复制目录
 * → 选输出位置 → 开始生成。

 * 每一步都把探测到的事实摆在用户面前，而不是让他盲填。

 * ── 为什么改成分步折叠 ──
 * 四段全部展开时页面很长，用户滚到最下面的「开始生成」时已经忘了
 * 上面选的是什么；构建结果又落在最底下，成功与否要往下翻才看得见。
 * 现在：已完成的步骤收成一行摘要，当前步骤完整展开，未开始的只留一句
 * 「为什么还不能做」；构建结果与失败摘要都提到页面顶部。
 */

import { Children, useEffect, useRef, useState } from "react";
import { BuildWorkspace } from "../components/BuildWorkspace";
import { Results } from "./Results";
import { ServerSettings } from "./settings/Server";
import { PackDropHint } from "../components/PackDropHint";
import {
  AlertTriangle,
  CheckCircle2,
  FileText,
  FolderOpen,
  Hammer,
  Info,
  ListFilter,
  Lock,
  Package,
  RotateCcw,
  Square,
  X,
  XCircle,
} from "lucide-react";
import { open } from "@tauri-apps/plugin-dialog";
import clsx from "clsx";
import {
  Badge,
  Button,
  Callout,
  Checkbox,
  Input,
  KV,
  Radio,
  Section,
  SwitchField,
  TaskBar,
} from "../components/ui";
import { 条件区块 } from "../components/motion";
import { useApp } from "../store/app";
import { IN_TAURI, listClientWorlds } from "../lib/bridge";
import { LaunchDiagnosisPanel } from "../components/LaunchDiagnosisPanel";
import { loaderLabel, type BuildResult } from "../lib/types";
import { t } from "../i18n";
import { formatSize } from "../lib/units";
import { JAVA_TABLE, requiredJavaFor } from "../lib/java";
import { modsDirOf, normalizeDirPath } from "../lib/paths";
import { checkPath, invalidatePathCheck, wasPathWarningAccepted } from "../lib/path-check";
import {
  FLOWS,
  canGenerate,
  isCompleteScanFor,
  currentStepIndex,
  stepStates,
  type FlowInput,
} from "../lib/flow";

/**
 * 本程序能自动装起来的服务端加载器。
 * Quilt 。unknown 在后端会被拒绝，前端也必须一致地阻断—— * 只靠后端拒绝的话，用户会先把整套流程走完，最后一步才被告知不行。 * 前端置灰是体验层，真正的拦截在后端（那边会返回可读错误） */
const SUPPORTED_LOADERS = new Set(["fabric", "forge", "neo-forge"]);

const CLIENT_DIRS = new Set([
  "assets", "libraries", "versions", "resourcepacks", "shaderpacks", "screenshots",
  "logs", "crash-reports", "pcl", "webcache", "saves",
]);
const isModsDir = (name: string) => name.toLowerCase() === "mods";

/** 已完成的步骤折叠成一行时的摘要样式。 */
function SummaryLine({ children }: { children: React.ReactNode }) {
  return (
    <p className="flex items-start gap-1.5 text-meta leading-relaxed text-muted-foreground">
      <span className="mt-px shrink-0 text-ink-faint" aria-hidden>
        └
      </span>
      <span className="min-w-0 flex-1">{children}</span>
    </p>
  );
}

/**
 * 各游戏版本对应的 Java 对照表。
 * 用户提的需求原话是「各版本推荐的 Java，和当前推荐的 Java」——
 * 这两件事分开表达：

 *   · **整张表**是静态事实（游戏版本决定 Java 主版本，与实例无关），
 *     让用户看到全貌，不必自己去查 wiki；
 *   · **当前那一行**高亮，并标出「你选的 Java 够不够」。

 * 表头写「推荐」而不是「必须」：高于要求是允许的，
 * 用 Java 21 跑 1.20.1 是最常见做法。写成「必须」会让用户
 * 以为选了更高的版本反而会出错。
 */
function JavaVersionTable({
  gameVersion,
  selectedMajor,
}: {
  gameVersion: string | null;
  selectedMajor: number | null;
}) {
  const required = gameVersion ? requiredJavaFor(gameVersion) : null;

  return (
    <div className="px-4 py-2.5">
      <p className="text-meta font-medium text-ink">{t("build.javaTable.title")}</p>
      <p className="mt-0.5 text-micro leading-relaxed text-ink-faint">
        {required === null
          ? t("build.javaTable.noInstance")
          : t("build.javaTable.desc")}
      </p>

      <table className="mt-2 w-full border-collapse text-meta">
        <thead>
          <tr className="text-left text-micro text-ink-faint">
            <th className="py-1 pr-2 font-medium">{t("build.javaTable.colGame")}</th>
            <th className="py-1 pr-2 font-medium">{t("build.javaTable.colJava")}</th>
            <th className="py-1 font-medium">{t("build.javaTable.colStatus")}</th>
          </tr>
        </thead>
        <tbody>
          {JAVA_TABLE.map((row) => {
            const isCurrent = required !== null && row.major === required;
            // 状态只在「当前行」上给：其余行与用户的 Java 选择无关，
            // 全部标出来会让整张表变成一片红绿
            const meets =
              selectedMajor === null ? null : selectedMajor >= row.major;
            const exact = selectedMajor === row.major;

            return (
              <tr
                key={row.range}
                className={clsx(
                  "border-t border-line/40",
                  isCurrent && "bg-brand/5",
                )}
              >
                <td className="py-1.5 pr-2">
                  <span className="flex items-center gap-1.5">
                    {row.range}
                    {isCurrent && (
                      <Badge tone="brand">{t("build.javaTable.current")}</Badge>
                    )}
                  </span>
                </td>
                <td className="py-1.5 pr-2 font-mono font-semibold">
                  Java {row.major}
                </td>
                <td className="py-1.5 text-micro">
                  {isCurrent && selectedMajor !== null ? (
                    <span
                      className={clsx(
                        meets ? "text-keep" : "text-unsure",
                      )}
                    >
                      {meets
                        ? exact
                          ? t("build.javaTable.meets")
                          : t("build.javaTable.above")
                        : t("build.javaTable.tooLow")}
                    </span>
                  ) : (
                    <span className="text-ink-faint">—</span>
                  )}
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>

      {required !== null && (
        <p className="mt-2 text-micro leading-relaxed text-ink-muted">
          <span className="font-medium text-ink">
            {t("build.javaRecommended", { major: required })}
          </span>
          {" · "}
          {t("build.javaRecommendedHint", { version: gameVersion ?? "" })}
        </p>
      )}
    </div>
  );
}

/** 步骤状态：已完成 / 当前 / 待开始。 */
type StepState = "done" | "current" | "pending";

/** 独立定义的阶段面板；非当前阶段隐藏但不卸载，避免切换或输入时丢草稿与焦点。 */
function StepShell({
  n,
  title,
  state,
  isOpen,
  summary,
  lockedReason,
  children,
}: {
  n: number;
  title: string;
  state: StepState;
  isOpen: boolean;
  onToggle: () => void;
  summary?: React.ReactNode;
  lockedReason?: string;
  /** 最后一步：步骤轴不再向下延伸。 */
  last?: boolean;
  /**
   * 是否可展开。
   *
   * `false` 时只画标题行：**内容始终可见**、不画折叠箭头、不响应点击——
   * 用于「这一步没有可折叠的内容，它就是一张事实清单」的场合（步骤 1）。
   * 不这么做的话，会留下一个点了没反应的空箭头，看起来像坏了。
   */
  expandable?: boolean;
  children: React.ReactNode;
}) {
  const stateLabel =
    state === "done"
      ? t("build.status.done")
      : state === "current"
        ? t("build.status.current")
        : t("build.status.locked");

  // `Children.toArray` 会剔掉 null / undefined / false
  // 所以「条件渲染出一个空步骤」时这里是 0，分隔线就不会画出来
  const hasChildren = Children.toArray(children).length > 0;

  return (
    <section
      id={`build-stage-${n}`}
      hidden={!isOpen}
      aria-label={title}
      className="build-workspace-stage"
    >
      <div className="flex items-start gap-2.5 px-4 py-3">
        <HeadInner
          title={title}
          state={state}
          stateLabel={stateLabel}
          summary={summary}
          lockedReason={lockedReason}
        />
      </div>
      {hasChildren && <div className="divide-y divide-hairline">{children}</div>}
    </section>
  );
}

/** 步骤卡标题行的左半部分（标题 + 状态徽章 + 摘要 / 锁定原因）。 */
function HeadInner({
  title,
  state,
  stateLabel,
  summary,
  lockedReason,
}: {
  title: string;
  state: StepState;
  stateLabel: string;
  summary?: React.ReactNode;
  lockedReason?: string;
}) {
  return (
    <div className="min-w-0 flex-1">
      <div className="flex flex-wrap items-center gap-1.5">
        <h2
          className={clsx(
            "text-title font-semibold",
            state === "pending" ? "text-ink-faint" : "text-ink",
          )}
        >
          {title}
        </h2>
        <Badge
          tone={state === "done" ? "keep" : state === "current" ? "brand" : "neutral"}
        >
          {stateLabel}
        </Badge>
      </div>

      {/* 折叠时显示摘要；展开时摘要仍然有价值（用户改完要看到结果），保。*/}
      {summary && <span className="mt-1 block">{summary}</span>}
      {state === "pending" && lockedReason && !summary && (
        <span className="mt-1 block text-micro leading-relaxed text-ink-faint">
          {lockedReason}
        </span>
      )}
    </div>
  );
}

export function Build() {
  const clientInstance = useApp((s) => s.clientInstance);
  const probeClient = useApp((s) => s.probeClient);
  const clientSwitched = useApp((s) => s.clientSwitched);
  const dismissClientSwitched = useApp((s) => s.dismissClientSwitched);
  const javaRuntimes = useApp((s) => s.javaRuntimes);
  const findJava = useApp((s) => s.findJava);
  const inspectJava = useApp((s) => s.inspectJava);
  const javaLoading = useApp((s) => s.javaLoading);
  const buildTask = useApp((s) => s.buildTask);
  const buildResult = useApp((s) => s.buildResult);
  const buildError = useApp((s) => s.buildError);
  const config = useApp((s) => s.config);
  const startBuild = useApp((s) => s.startBuild);
  const cancelBuild = useApp((s) => s.cancelBuild);
  const openPathSafe = useApp((s) => s.openPathSafe);

  // javaPath 放在 store 里：探测实例后要按游戏版本自动挑一个 Java
  // 两边各存一份会出现「自动挑了但界面没变」
  const javaPath = useApp((s) => s.javaPath);
  const setJavaPath = useApp((s) => s.setJavaPath);
  const javaPickSeq = useRef(0);
  const outputPickSeq = useRef(0);
  const iconPickSeq = useRef(0);
  const submittingBuild = useRef(false);
  const [checkingBuildPath, setCheckingBuildPath] = useState(false);

  /* ── 分类步骤所需的 store 状态 ──
     「生成服务端」这条线自己就带分类，所以本页要能读扫描结果、
     能触发扫描——否则用户必须切到「分类模组」扫一遍再切回来，
     那就又变回「两条线互相依赖」了。 */
  const selectedDir = useApp((s) => s.selectedDir);
  const setSelectedDir = useApp((s) => s.setSelectedDir);
  const scanning = useApp((s) => s.scanning);
  const result = useApp((s) => s.result);
  const runScan = useApp((s) => s.runScan);
  const scanTask = useApp((s) => s.scanTask);
  const cancelScan = useApp((s) => s.cancel);
  const building = useApp((s) => s.building);

  const [outDir, setOutDir] = useState<string | null>(null);
  // `null` 表示「用户还没动过」，与「用户明确取消全部勾选」必须区分开
  // 曾经用 `[]` 同时表示这两件事，导致用户取消掉最后一个勾选后
  // 立刻被回退成推荐项——看起来像点击无效，也永远生不成不带配置目录的服务端
  const [copyDirs, setCopyDirs] = useState<string[] | null>(null);
  const [worlds, setWorlds] = useState<{
    root: string;
    names: string[];
    selected: string | null;
    status: "loading" | "ready" | "error";
    error?: string;
  } | null>(null);
  const currentWorld = worlds?.root === clientInstance?.root ? worlds : null;
  const worldRef = useRef(currentWorld);
  worldRef.current = currentWorld;

  useEffect(() => {
    const root = clientInstance?.root;
    if (!root || !IN_TAURI) {
      setWorlds(null);
      return;
    }
    let cancelled = false;
    setWorlds({ root, names: [], selected: null, status: "loading" });
    void listClientWorlds(root).then(
      (names) => {
        if (!cancelled) setWorlds({ root, names, selected: null, status: "ready" });
      },
      (error: unknown) => {
        if (!cancelled) setWorlds({
          root, names: [], selected: null, status: "error",
          error: error instanceof Error ? error.message : String(error),
        });
      },
    );
    return () => { cancelled = true; };
  }, [clientInstance?.root]);
  // 初始值取设置页里的「服务端默认值」。那些开关一直存在，
  // 但之前从来没有被读回来过，等于设置页里那一整块是纯装饰
  const [zipAfter, setZipAfter] = useState<boolean | null>(null);
  const [zipOnly, setZipOnly] = useState(false);
  const [verifyLaunch, setVerifyLaunch] = useState<boolean | null>(null);
  // 开服检测：与启动验证并列的独立开关。它执行同一次启动，
  // 差别只在失败时交出一份能直接给 AI 的诊断
  const [checkLaunch, setCheckLaunch] = useState<boolean | null>(null);
  const [acceptEula, setAcceptEula] = useState(false);
  // 诊断页是否被用户收掉。每次新构建都要重置，否则第二次失败
  // 页面会「静默失败」——有诊断但不显示
  const [dismissedDiagnosis, setDismissedDiagnosis] = useState(false);
  // 服务端图标来源图片。为空表示不生成——刻意不内置默认图
  const [serverIcon, setServerIcon] = useState<string | null>(null);
  // 逃生舱：用户明确确认「就用这个低版本 Java 继续
  const [javaRiskAccepted, setJavaRiskAccepted] = useState(false);

  /**
   * 上一次构建实际用的**「启动验证」开关值**。
   * 判定结果区那句「没开启验证 / 验证失败」必须看构建时传了什么，
   * 不能看当前表单里的开关：用户构建完把开关关掉，结果区就会把
   * 「验证失败」说成「没有开启验证」——那不是事实，也掩盖了失败。
   *
   * 用 ref 而不是 state：它只在结果区渲染时被读一次，
   * 改它不需要触发重渲染。而用 state + effect 清空会撞上
   * 「startBuild 开头先把 buildResult 置空」这一步，刚记下的值立刻被抹掉。
   */
  const builtVerifyRef = useRef<boolean | null>(null);

  // 用户主动前进或回看时保持所选阶段，输入完成不会自动切走焦点。
  const [activeStep, setActiveStep] = useState<number | null>(null);
  const [pickingInstance, setPickingInstance] = useState(false);
  const previousRoot = useRef(clientInstance?.root);
  const mounted = useRef(true);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      javaPickSeq.current++;
      outputPickSeq.current++;
      iconPickSeq.current++;
      invalidatePathCheck("build-java");
      invalidatePathCheck("build-output");
      invalidatePathCheck("build-icon");
    };
  }, []);

  const resultRef = useRef<HTMLDivElement | null>(null);

  // 首次进入自动扫一。Java，用户不必手动点
  //
  // 放在 effect 里而不是渲染期直接调用：渲染期。setState 会让 React
  // 重渲染一次，StrictMode 下更会重复执行。而扫描要跑十几次
  // `java -version`，重复执行是实打实的卡顿
  //
  // `findJava(false)` 自带「扫过就不再扫」的判断，所以切来切去也只扫一次
  useEffect(() => {
    if (IN_TAURI) void findJava();
  }, [findJava]);

  // 换了实例就把页内与实例绑定的状态一起复位
  //
  // `copyDirs` 是页。state，store 管不到它——不复位的话会拿着旧实例的
  // 目录名去搭新实例，后端只会挑存在的那几个，用户会以为勾选丢了
  // `expanded` 同理：新实例的第一步应该重新展开
  //
  // 。触发点是「实例变了」而不是「点了选择目录」：选择入口现在只有
  // 顶栏那一条目录行，它直接。store 。`probeClient`，页内收不到点击事件
  // 挂在 `clientInstance.root` 上，无论从哪条路换的实例都会复位
  //
  // 逃生舱也一起复位：它是针对「这一。Java + 这一个游戏版本」的确认
  useEffect(() => {
    setJavaRiskAccepted(false);
    setCopyDirs(null);
    setAcceptedScan(null);
    if (previousRoot.current !== clientInstance?.root) {
      previousRoot.current = clientInstance?.root;
      javaPickSeq.current++;
      outputPickSeq.current++;
      iconPickSeq.current++;
      invalidatePathCheck("build-java");
      invalidatePathCheck("build-output");
      invalidatePathCheck("build-icon");
      setActiveStep(1);
    }
  }, [clientInstance?.root]);

  // 换了实例之后旧的构建结果已经清掉了（store 负责），
  // 这里同步清掉「上次用的验证开关」，否则结果区会拿新表单去解释旧结果
  useEffect(() => {
    if (!clientInstance) builtVerifyRef.current = null;
  }, [clientInstance]);

  // 构建成功后把结果滚进视野。结果区在页面顶部，但用户此时可能停
  // 页面底部点了「开始搭建」，不滚一下会以为没反应
  useEffect(() => {
    if (buildResult && resultRef.current) {
      resultRef.current.scrollIntoView({ behavior: "smooth", block: "start" });
    }
  }, [buildResult]);

  // 探测到实例后，按「用户明确选过的 → 设置页默认值 → 推荐项」逐级回落
  const knownDirs = clientInstance?.dirs.map((d) => d.name) ?? [];
  const requestedCopyDirs: string[] = (
    copyDirs ??
    (config?.server.copy_dirs?.length
      ? config.server.copy_dirs.filter((n) => knownDirs.includes(n))
      : null) ??
    clientInstance?.dirs.filter((d) => d.recommended).map((d) => d.name) ??
    []
  ).filter((name) => knownDirs.includes(name) && !isModsDir(name));
  const effectiveCopyDirs = requestedCopyDirs.filter((name) =>
    !(currentWorld?.selected != null && name.toLowerCase() === "saves"));

  const effectiveZipAfter = zipAfter ?? config?.server.zip_after ?? false;
  const effectiveVerifyLaunch =
    acceptEula && (verifyLaunch ?? config?.server.verify_launch ?? false);
  // 开服检测默认关闭：它会真的跑一次服务端，属于「慢操作」，
  // 不该在用户没明确要求时拖慢每一次搭建
  const effectiveCheckLaunch = checkLaunch ?? false;

  const effectiveOut = outDir ?? config?.paths.last_build_dir ?? "";
  const outputRef = useRef(effectiveOut);
  outputRef.current = effectiveOut;
  /** 输出目录是「沿用上次」还是用户这次填的，提示文案要区。*/
  const reusingOutDir = outDir === null && Boolean(config?.paths.last_build_dir);

  /* ── 逐步就绪判定 ── */

  const hasInstance = Boolean(clientInstance);
  const requiredJava = clientInstance?.required_java ?? null;
  const selectedRuntime = javaRuntimes.find((j) => j.path === javaPath) ?? null;
  const selectedMajor = selectedRuntime?.major ?? null;

  /**
   * 选中的 Java 是否满足游戏版本要求。
   *
   * 两种情况刻意**不判为不满足**。
   * - `required_java == null`：游戏版本没识别出来，没有依据可判；
   * - `selectedMajor == null`：这是手填的 java.exe，还没拿到版本号
   *   （`inspect_java` 失败时会出现）。宁可放行让后端在预检查阶段拒绝，
   *   也不要拦下一个可能本来就没问题的实例。
   */
  const java32Bit = selectedRuntime?.arch === "32";
  const javaMeetsRequirement = !java32Bit && (
    requiredJava === null ||
    selectedMajor === null ||
    selectedMajor >= requiredJava);

  /** 明确查到版本号、且低于要求 */
  const javaTooLow = Boolean(
    requiredJava !== null &&
      selectedMajor !== null &&
      selectedMajor < requiredJava,
  );

  const javaRisky = javaTooLow || java32Bit;

  const loaderSupported = clientInstance
    ? SUPPORTED_LOADERS.has(clientInstance.loader)
    : false;

  /** 每个阻断原因一条，按优先级排列；空数组表示不阻。*/
  const blockers: string[] = [];
  if (clientInstance && !loaderSupported) {
    blockers.push(
      clientInstance.loader === "quilt"
        ? t("build.loaderBlocked.quilt")
        : t("build.loaderBlocked.unknown"),
    );
  }
  // 逃生舱勾上后不再阻断，但 `accept_java_risk` 会随请求传给后端
  if (!javaMeetsRequirement && !javaRiskAccepted) {
    blockers.push(
      java32Bit ? t("build.java32Reason") : t("build.javaBlockReason", {
        version: clientInstance?.game_version ?? t("build.gameVersionUnknown"),
        required: requiredJava ?? 0,
        major: selectedMajor ?? 0,
      }),
    );
  }

  const [acceptedScan, setAcceptedScan] = useState<string | null>(null);
  const scanKey = result
    ? `${clientInstance?.root}:${result.directory}:${result.run_id}:${result.finished_at}:${result.summary.unresolved}`
    : null;
  const acceptUnresolved = !scanning && scanKey !== null && acceptedScan === scanKey;
  const instanceMods = clientInstance ? normalizeDirPath(modsDirOf(clientInstance.root)) : "";
  const selectedInstanceMods = Boolean(instanceMods && normalizeDirPath(selectedDir) === instanceMods);
  const hasClassification = selectedInstanceMods && isCompleteScanFor(result, instanceMods);
  const instanceResult = result && normalizeDirPath(result.directory) === instanceMods ? result : null;
  const showClassificationResults = Boolean(instanceMods && (
    scanning
      ? normalizeDirPath(selectedDir) === instanceMods
      : result && normalizeDirPath(result.directory) === instanceMods && result.profiles.length > 0
  ));

  // 同一目录重扫也需要重新确认，不能把上一轮对待确认项的同意沿用过来。
  useEffect(() => {
    setAcceptedScan(null);
  }, [scanning, selectedDir, clientInstance?.root, result]);

  const flowInput: FlowInput = {
    selectedDir,
    scanning,
    hasResult: hasClassification,
    unresolved: result?.summary.unresolved ?? 0,
    hasInstance,
    hasJava: Boolean(javaPath),
    hasOutDir: Boolean(effectiveOut.trim()),
    hasBuildResult: Boolean(buildResult),
    acceptUnresolved,
  };

  /*
   * 。*没有分类结果就不该允许生成。

   * 后端 `startBuild` 从 `live` 里挑 `both-sides` 的模组；没有扫描过
   * 时那个列表是空的，于是会产出一个**不含任何模组的空服务端**——
   * 用户拿到一个能启动但什么都没装的目录，界面上看不出任何异常。
   *
   * 所以这里把「扫过」加进 canBuild，并额外要求待确认项已处理
   * （处理干净或明确确认保留），见 `canGenerate`。
   */
  const canBuild =
    hasInstance &&
    Boolean(javaPath) &&
    Boolean(effectiveOut.trim()) &&
    hasClassification &&
    canGenerate(flowInput) &&
    !building &&
    !pickingInstance &&
    !javaLoading &&
    blockers.length === 0 &&
    buildTask.status !== "running" &&
    buildTask.status !== "cancelling" &&
    IN_TAURI;

  const buildIntentKey = JSON.stringify({
    source: clientInstance?.root, javaPath, selectedMajor, copyDirs: effectiveCopyDirs,
    worldName: currentWorld?.selected ?? null, outDir: effectiveOut,
    verifyLaunch: effectiveVerifyLaunch, checkLaunch: effectiveCheckLaunch,
    zipAfter: effectiveZipAfter, zipOnly, serverIcon, acceptEula, javaRiskAccepted,
    scanKey, selectedDir, acceptUnresolved, jvm: config?.server.jvm,
    properties: config?.server.properties,
  });
  const latestBuild = useRef({ key: buildIntentKey, canBuild });
  latestBuild.current = { key: buildIntentKey, canBuild };

  /* ── 步骤状。──
     全部交给 `flow.ts` 算，页内不再自己维护一套「第几步」的判断。     两套判断并存时必然出现「进度条。2/5、卡片说。3 步」这种矛盾。*/

  // 序号。FLOWS.build 的步骤一一对应
  //   1 实例 · 2 分类 · 3 Java · 4 选项 · 5 生成
  const states = stepStates("build", flowInput);
  const flowStep = currentStepIndex("build", flowInput) + 1;
  // 流程事实沿用纯函数；导航还必须在决策所在阶段完成风险确认。
  const reachableStep = !hasInstance
    ? 1
    : !canGenerate(flowInput)
      ? 2
      : !javaPath || javaLoading || (javaRisky && !javaRiskAccepted)
        ? 3
        : Math.min(flowStep, 5);
  const currentStep = Math.min(activeStep ?? reachableStep, reachableStep);

  useEffect(() => {
    if (activeStep !== null && activeStep > reachableStep) {
      setActiveStep(reachableStep);
    }
  }, [activeStep, reachableStep]);

  const isExpanded = (n: number) => n === currentStep;
  function toggleStep(n: number) {
    if (n >= 1 && n <= reachableStep) setActiveStep(n);
  }
  const stageTitles = [
    t("build.section.pick"),
    t("build.section.classify"),
    t("build.section.java"),
    t("build.section.options"),
    t("build.section.generate"),
  ];
  const stageSteps = FLOWS.build.steps.map((step, index) => ({
    id: step.id,
    title: stageTitles[index]!,
    state: (index + 1 > reachableStep
      ? "pending"
      : index + 1 < reachableStep
        ? "done"
        : states[index] === "done" && buildResult
          ? "done"
          : "current") as StepState,
  }));
  const stepClassify = stageSteps[1]!.state;
  const stepJava = stageSteps[2]!.state;
  const stepDirs = stageSteps[3]!.state;
  const stepGenerate = stageSteps[4]!.state;
  const navigationReason = !hasInstance
    ? t("build.workspace.awaitInstance")
    : !hasClassification
      ? t("build.classify.needScan")
      : !canGenerate(flowInput)
        ? t("build.classify.needReview")
        : !javaPath
          ? t("build.needJava")
          : javaLoading
            ? t("common.loading")
            : javaRisky && !javaRiskAccepted
              ? blockers[0] ?? t("build.needJava")
              : !effectiveOut.trim()
                ? t("build.needOutDir")
                : t("build.workspace.stepHint");

  /* ── 动作 ── */

  async function pickInstance() {
    if (!IN_TAURI || building || pickingInstance || scanning) return;
    setPickingInstance(true);
    try {
      const picked = await open({ directory: true, multiple: false });
      if (typeof picked === "string" && await checkPath(picked, "client", { scope: "build-client" })) {
        setActiveStep(1);
        await probeClient(picked, wasPathWarningAccepted("build-client", picked, "client"));
      }
    } catch (error) {
      useApp.getState().notify.error(t("error.loadFailed", {
        detail: error instanceof Error ? error.message : String(error),
      }));
    } finally {
      setPickingInstance(false);
    }
  }

  function reportActionError(error: unknown) {
    if (mounted.current) useApp.getState().notify.error(t("error.loadFailed", {
      detail: error instanceof Error ? error.message : String(error),
    }));
  }

  async function pickJava() {
    if (!IN_TAURI || building) return;
    const seq = ++javaPickSeq.current;
    try {
      const picked = await open({
        multiple: false,
        filters: [{ name: t("build.javaFilter"), extensions: ["exe"] }],
      });
      if (typeof picked !== "string" || seq !== javaPickSeq.current ||
          !await checkPath(picked, "java", { scope: "build-java" })) return;
      if (seq !== javaPickSeq.current || !await inspectJava(picked) || seq !== javaPickSeq.current) return;
      setJavaPath(picked);
      setJavaRiskAccepted(false);
    } catch (error) {
      if (seq === javaPickSeq.current) reportActionError(error);
    }
  }

  async function pickOut() {
    if (!IN_TAURI || building) return;
    const seq = ++outputPickSeq.current;
    const source = clientInstance?.root;
    try {
      const picked = await open({ directory: true, multiple: false });
      if (typeof picked === "string" && seq === outputPickSeq.current &&
          await checkPath(picked, "server-output", { scope: "build-output", sourcePath: source }) &&
          seq === outputPickSeq.current && useApp.getState().clientInstance?.root === source) {
        outputRef.current = picked;
        setOutDir(picked);
      }
    } catch (error) {
      if (seq === outputPickSeq.current) reportActionError(error);
    }
  }

  async function scanInstanceMods() {
    const current = useApp.getState();
    if (!IN_TAURI || !current.clientInstance || current.scanning || current.building || pickingInstance) return;
    setSelectedDir(modsDirOf(current.clientInstance.root));
    setActiveStep(2);
    try {
      await runScan();
    } catch (error) {
      reportActionError(error);
    }
  }

  async function pickIcon() {
    if (!IN_TAURI || building) return;
    const seq = ++iconPickSeq.current;
    try {
      const picked = await open({
        multiple: false,
        filters: [{ name: t("build.iconFilter"), extensions: ["png", "jpg", "jpeg"] }],
      });
      if (typeof picked === "string" && seq === iconPickSeq.current &&
          await checkPath(picked, "image", { scope: "build-icon" }) && seq === iconPickSeq.current) {
        setServerIcon(picked);
      }
    } catch (error) {
      if (seq === iconPickSeq.current) reportActionError(error);
    }
  }

  async function doBuild() {
    if (!clientInstance || !canBuild || submittingBuild.current || pickingInstance) return;
    submittingBuild.current = true;
    setCheckingBuildPath(true);
    const output = effectiveOut;
    const source = clientInstance.root;
    const selectedWorld = currentWorld?.selected ?? null;
    const intent = buildIntentKey;
    const scan = result;
    try {
      const accepted = await checkPath(output, "server-output", { scope: "build-output", sourcePath: source });
      const current = useApp.getState();
      if (!accepted || !mounted.current || !latestBuild.current.canBuild ||
          latestBuild.current.key !== intent || outputRef.current !== output ||
          current.clientInstance?.root !== source || current.result !== scan || current.scanning || current.building ||
          current.javaPath !== javaPath || (worldRef.current?.selected ?? null) !== selectedWorld) return;
      // 启动验证与开服检测都会真正启动服务端，结果应按本次请求解释。
      builtVerifyRef.current = effectiveVerifyLaunch || effectiveCheckLaunch;
      setDismissedDiagnosis(false);
      setCheckingBuildPath(false);
      await startBuild({
        clientRoot: source,
        worldName: selectedWorld,
        outDir: output,
        javaPath,
        copyDirs: effectiveCopyDirs,
        verifyLaunch: effectiveVerifyLaunch,
        checkLaunch: effectiveCheckLaunch,
        zipAfter: effectiveZipAfter,
        zipOnly,
        serverIcon,
        acceptEula,
        acceptJavaRisk: javaRisky && javaRiskAccepted,
        acceptUnresolved,
      });
    } catch (error) {
      reportActionError(error);
    } finally {
      submittingBuild.current = false;
      if (mounted.current) setCheckingBuildPath(false);
    }
  }

  /* ── 顶部状态区 ── */

  // 通过任务状态来判定「有没有东西要显示」，失败与进行中都要置顶
  // 原来失败原因落在长页面底部，用户看到的是「进度条消失、按钮又能点了」
  const taskVisible =
    buildTask.status !== "idle" && buildTask.status !== "success";

  const buildFailed = buildTask.status === "failed";

  return (
    <BuildWorkspace
      steps={stageSteps}
      activeStep={currentStep}
      reachableStep={reachableStep}
      onSelect={toggleStep}
      blockedReason={navigationReason}
      context={
        <>
          {clientInstance && (
            <div className="space-y-2">
              <p className="selectable break-all font-mono text-micro">{clientInstance.root}</p>
              <p>{loaderLabel(clientInstance.loader)} · {clientInstance.game_version ?? t("build.gameVersionUnknown")}</p>
            </div>
          )}
          <p>{t("build.workspace.sourceHint")}</p>
          <p>{t("build.packDropHint")}</p>
        </>
      }
    >
        <PackDropHint />
        {/* ════顶部：构建结。/ 任务状态（不再藏在页面底部。════*/}
        <div ref={resultRef} className="scroll-mt-4 space-y-3">
          {/* 诊断页排在结果卡**之前**：开服检测失败时它是用户最该先看的东西。              而且它自带一份完整日志，比结果卡里那行路径有用得多。*/}
          {buildResult?.diagnosis && !dismissedDiagnosis && (
            <LaunchDiagnosisPanel
              diagnosis={buildResult.diagnosis}
              onOpenLog={() => {
                if (buildResult.diagnosis?.log_path) {
                  void openPathSafe(buildResult.diagnosis.log_path);
                }
              }}
              onDismiss={() => setDismissedDiagnosis(true)}
            />
          )}

          {buildResult && (
            <DonePanel
              result={buildResult}
              verifyWasOn={builtVerifyRef.current ?? effectiveVerifyLaunch}
              onOpenDir={() => void openPathSafe(buildResult.out_dir)}
              onOpenLog={() => {
                if (buildResult.launch_log) void openPathSafe(buildResult.launch_log);
              }}
              onOpenZip={() => {
                if (buildResult.zip_path) void openPathSafe(buildResult.zip_path);
              }}
            />
          )}

          <条件区块 show={taskVisible}>
            <TaskBar
              task={buildTask}
              title={t("task.buildTitle")}
              onCancel={
                buildTask.status === "running" ? () => void cancelBuild() : undefined
              }
              onRetry={buildFailed && buildTask.retryable && canBuild ? doBuild : undefined}
              onViewLog={
                buildFailed && buildTask.logPath
                  ? () => void openPathSafe(buildTask.logPath!)
                  : undefined
              }
              onOpenDir={
                buildResult ? () => void openPathSafe(buildResult.out_dir) : undefined
              }
            />
          </条件区块>
        </div>

        {/* 当前。Java 阻断时，把原因也提到顶部一份：用户在页面底部点按钮。            未必会回头看第二步的展开。*/}
        {javaRisky && !javaRiskAccepted && (
          <Callout tone="warning" icon={<AlertTriangle size={12} />}>
            <p className="font-medium">
              {java32Bit ? t("build.java32Reason") : t("build.javaBlockReason", {
                version: clientInstance?.game_version ?? t("build.gameVersionUnknown"),
                required: requiredJava ?? 0,
                major: selectedMajor ?? 0,
              })}
            </p>
            <p className="mt-1 text-micro">
              {java32Bit ? t("build.java32Fix") : t("build.javaBlockFix", { required: requiredJava ?? 0 })}
            </p>
          </Callout>
        )}

        {/* 探针 / Java 扫描 / 手动校验的失败。
            **必须放在折叠步骤之外**：这三类失败都写进同一个 buildError，
            而步骤 1 在选过实例之后是折叠状态——把错误留在里面会出现
            「进度条消失、按钮又能点了，页面上没有任何错误文字」，
            也就是 memory.md 记过的「点了没反应」。
            条件刻意与「有没有选过实例」无关。
            任务已进入 failed 态时**不再渲染这一条**：上面的 TaskBar
            已经把同一句错误显示出来了，两处各画一遍会让用户以为
            出了两次错。这个 Callout 只负责「没有任务态可承载」的场景
            （预检查就失败、探测失败、手动 Java 校验失败）。 */}
        {buildError && buildTask.status !== "failed" && (
          <Callout tone="danger" icon={<AlertTriangle size={12} />}>
            {buildError}
          </Callout>
        )}

        {/* ════ 步骤 1：选择客户端实例 ════
            「选择目录」这个动作**全屏只留一个入口**——顶栏那条目录行
            （它同时承载路径显示与「浏览…」）。这里因此不再放按钮。
            同一个动作出现两次，用户会以为两个按钮行为不同。
            说明文字同理，只在顶栏副标题出现一次（同一个 i18n 键）。
            步骤卡在这一步只承担「进度状态 + 已探测到的事实」，
            没选实例时它就是一张纯状态行，没有可展开的内容。 */}
        <StepShell
          n={1}
          isOpen={isExpanded(1)}
          onToggle={() => toggleStep(1)}
          title={t("build.section.pick")}
          state={hasInstance ? "done" : "current"}
        >
          <div className="space-y-3 px-4 py-4">
            <p className="text-meta leading-relaxed text-ink-faint">{t("build.section.pickDesc")}</p>
            <div className="flex items-center gap-2">
              <div
                aria-label={t("build.workspace.directoryLabel")}
                title={clientInstance?.root ?? ""}
                className="build-workspace-directory flex h-9 min-w-0 flex-1 items-center gap-2 rounded-[var(--radius-control)] bg-faint px-2.5"
              >
                <FolderOpen size={14} className="shrink-0 text-ink-faint" aria-hidden />
                <span className="selectable min-w-0 flex-1 truncate font-mono text-meta text-ink-muted">
                  {clientInstance?.root ?? t("build.dirPlaceholder")}
                </span>
              </div>
              <Button
                variant="primary"
                icon={<FolderOpen size={14} />}
                loading={pickingInstance}
                disabled={!IN_TAURI || building || scanning || pickingInstance}
                disabledReason={!IN_TAURI ? t("error.browserPreview") : t("task.running")}
                onClick={() => void pickInstance()}
              >
                {t("build.workspace.browse")}
              </Button>
            </div>
          </div>
          {/* 错误统一在页面顶部显示，这里不再重复一份：
              同一。buildError 渲染两遍，用户会以为出了两次错。*/}
          {clientInstance && (
            <>
              {/*
                这一节只展示**探测到的事实**，不再放「选择目录」按钮——
                那个动作全屏只有一个入口（顶栏的目录行）。
                目录这一行保留：顶栏那条会把长路径截断，这里给完整路径。
              */}
              <div className="space-y-1.5 px-4 py-2.5">
                <KV
                  label={t("build.kv.dir")}
                  value={clientInstance.root}
                  mono
                  wrap
                />
                <KV
                  label={t("build.kv.loader")}
                  value={
                    <span className="flex flex-wrap items-center gap-1.5">
                      <Badge
                        tone={
                          clientInstance.loader === "unknown" ? "unsure" : "brand"
                        }
                      >
                        {loaderLabel(clientInstance.loader)}
                      </Badge>
                      {clientInstance.loader_version && (
                        <span className="font-mono text-micro text-ink-faint">
                          {clientInstance.loader_version}
                        </span>
                      )}
                    </span>
                  }
                />
                <KV
                  label={t("build.kv.gameVersion")}
                  value={clientInstance.game_version ?? t("build.gameVersionUnknown")}
                  mono
                />
                <KV
                  label={t("build.kv.modCount")}
                  value={t("build.kv.modCountValue", {
                    count: clientInstance.mods_count,
                  })}
                />
                {clientInstance.required_java && (
                  <KV
                    label={t("build.kv.requiredJava")}
                    value={
                      <span className="flex flex-wrap items-center gap-1.5">
                        <Badge tone="brand">
                          Java {clientInstance.required_java}
                        </Badge>
                        <span className="text-micro text-ink-faint">
                          {t("build.javaFromVersion")}
                        </span>
                      </span>
                    }
                  />
                )}
              </div>

              {/* 不支持的加载器：说明 + 明确告知只能复制 */}
              {clientInstance.loader === "unknown" && (
                <div className="px-4 py-2.5">
                  <Callout tone="warning">
                    <p>{t("build.loaderUnknown")}</p>
                    <p className="mt-1 font-medium">
                      {t("build.loaderBlocked.unknown")}
                    </p>
                  </Callout>
                </div>
              )}
              {clientInstance.loader === "quilt" && (
                <div className="px-4 py-2.5">
                  <Callout tone="warning">
                    <p>{t("build.loaderQuilt")}</p>
                    <p className="mt-1 font-medium">
                      {t("build.loaderBlocked.quilt")}
                    </p>
                  </Callout>
                </div>
              )}
            </>
          )}
        </StepShell>

        {/* ════实例切换提示（第 7.2 节） ════*/}
        {clientSwitched && clientInstance && (
          <Callout tone="info" icon={<Info size={12} />}>
            <div className="flex items-start gap-2">
              <div className="min-w-0 flex-1">
                <p className="font-medium">{t("build.switched.title")}</p>
                <p className="mt-0.5 text-micro leading-relaxed">
                  {t("build.switched.detail")}
                </p>
              </div>
              {/* 提示是一次性的：看过了就收起，否则换几次实例会堆一。*/}
              <button
                onClick={dismissClientSwitched}
                className="shrink-0 rounded p-0.5 text-ink-faint transition-colors hover:text-ink"
                aria-label={t("common.close")}
                title={t("common.close")}
              >
                <XCircle size={12} />
              </button>
            </div>
          </Callout>
        )}

        {/* ════ 步骤 2：分类模组 ════
            这一步是「生成服务端」这条线自己的环节，不是去别的页面看结果。
            用户原话：「生成服务器的时候也会分类 MOD」。 */}
        {hasInstance && (
          <StepShell
            n={2}
            isOpen={isExpanded(2)}
            onToggle={() => toggleStep(2)}
            title={t("build.section.classify")}
            state={stepClassify}
            summary={
              instanceResult && !scanning ? (
                <SummaryLine>
                  {instanceResult.cancelled
                    ? t("build.classify.incomplete")
                    : t("build.classify.done", { total: instanceResult.summary.total })}
                  {" · "}
                  {t("build.classify.summary", {
                    both: instanceResult.summary.both_sides,
                    client: instanceResult.summary.display_only,
                    unresolved: instanceResult.summary.unresolved,
                  })}
                </SummaryLine>
              ) : undefined
            }
          >
            <div className="flex items-start justify-between gap-3 px-4 py-2.5">
              <div className="min-w-0 flex-1">
                <p className="text-micro leading-relaxed text-muted-foreground">
                  {t("build.section.classifyDesc")}
                </p>
                <p className="mt-1 break-all font-mono text-micro text-ink-faint">
                  {t("build.classify.dirHint", { dir: modsDirOf(clientInstance!.root) })}
                </p>
              </div>
              <Button
                size="sm"
                variant={instanceResult ? "ghost" : "primary"}
                icon={<ListFilter size={12} />}
                loading={scanning && selectedInstanceMods}
                disabled={scanning || building || pickingInstance || !IN_TAURI}
                disabledReason={!IN_TAURI ? t("error.browserPreview") : t("task.running")}
                onClick={() => void scanInstanceMods()}
              >
                {instanceResult ? t("build.classify.rerun") : t("build.classify.run")}
              </Button>
            </div>

            {/* 失败与取消也保留任务反馈，并提供本页内的恢复入口。 */}
            {selectedInstanceMods && scanTask.status !== "idle" && scanTask.status !== "success" && (
              <div className="px-4 py-2.5">
                <TaskBar
                  task={scanTask}
                  title={t("task.scanTitle")}
                  onCancel={scanTask.status === "running" || scanTask.status === "cancelling" ? () => void cancelScan() : undefined}
                  onRetry={
                    scanTask.status === "failed" && scanTask.retryable && !scanning && !building && !pickingInstance && IN_TAURI
                      ? () => void scanInstanceMods()
                      : undefined
                  }
                />
              </div>
            )}

            {result && !scanning && !hasClassification && (
              <div className="px-4 py-2.5">
                <Callout tone="warning">
                  {result.cancelled
                    ? t("build.classify.incomplete")
                    : result.profiles.length === 0
                      ? t("build.classify.empty")
                      : t("build.classify.needScan")}
                </Callout>
              </div>
            )}

            {hasClassification && instanceResult && !scanning && instanceResult.summary.unresolved > 0 && (
              <div className="space-y-2 px-4 py-2.5">
                <p className="text-micro leading-relaxed text-ink-faint">
                  {t("build.classify.pendingNote", { count: instanceResult.summary.unresolved })}
                </p>
                <Checkbox
                  checked={acceptUnresolved}
                  onChange={(accepted) => setAcceptedScan(accepted ? scanKey : null)}
                  label={t("build.classify.acceptUnresolved", { count: instanceResult.summary.unresolved })}
                  hint={t("build.classify.acceptUnresolvedHint")}
                />
              </div>
            )}

            {currentStep === 2 && showClassificationResults && (
              <div className="build-classification-results flex min-h-0 flex-col">
                <Results embedded />
              </div>
            )}
          </StepShell>
        )}

        {/* ════步骤 3：选择 Java ════*/}
        {hasInstance && (
          <StepShell
            n={3}
            isOpen={isExpanded(3)}
            onToggle={() => toggleStep(3)}
            title={t("build.section.java")}
            state={stepJava}
            summary={
              javaPath ? (
                <SummaryLine>
                  {selectedRuntime
                    ? t("build.summary.java", {
                        major: selectedRuntime.major,
                        path: javaPath,
                      })
                    : javaPath}
                </SummaryLine>
              ) : undefined
            }
          >
            {/* 说明行：一句说。+ 重新扫描。两者同属一行，不各自占一。*/}
            <div className="flex items-start justify-between gap-3 px-4 py-2.5">
              <p className="text-micro leading-relaxed text-muted-foreground">
                {t("build.section.javaDesc")}
              </p>
              <Button
                size="sm"
                variant="ghost"
                icon={<RotateCcw size={12} />}
                loading={javaLoading}
                onClick={() => void findJava(true)}
              >
                {t("build.rescanJava")}
              </Button>
            </div>

            {javaRuntimes.length === 0 && !javaLoading && (
              <div className="px-4 py-2.5">
                <p className="text-meta text-muted-foreground">
                  {t("build.noJava")}
                </p>
                <p className="mt-0.5 text-micro leading-relaxed text-ink-faint">
                  {t("build.javaEmptyFix")}
                </p>
              </div>
            )}

            {/* 先摆要求，再列候选：用户需要知道「要几」才看得。                「哪个合适」。放在列表之前，视线顺序就是决策顺序。*/}
            <JavaVersionTable
              gameVersion={clientInstance?.game_version ?? null}
              selectedMajor={selectedMajor}
            />

            {/*
              ── Java 选项：卡片里的行，单选 ──
              单选就用 `Radio`，不手写「小圆点 + 整行点击」——
              手写版本要么自己造选中标记（图标尺寸会脱离 12/14/20 三档），
              要么漏掉键盘与屏幕阅读器的语义。`Radio` 内部是原生
              `<input type="radio">`，整行可点、可 Tab、可空格。
              原来每一项还套一层 `Card`，于是「模块卡 → 小卡 → 每项一张卡」三层框。
            */}
            {javaRuntimes.map((j) => {
              const exact = j.arch !== "32" && requiredJava !== null && j.major === requiredJava;
              const tooLow = requiredJava !== null && j.major < requiredJava;
              const above = j.arch !== "32" && requiredJava !== null && j.major > requiredJava;

              return (
                <div key={j.path} className="px-4 py-2.5">
                  <Radio
                    checked={javaPath === j.path}
                    onChange={() => {
                      // 低版本也允许点选：用户可能有意为之（本机只装了这一个）。
                      // 选中后立刻在下方显示阻断提示 + 逃生舱。
                      // 直接禁掉的话，只装了一个低版本 Java 的用户会完全卡住。
                      javaPickSeq.current++;
                      invalidatePathCheck("build-java");
                      setJavaPath(j.path);
                      setJavaRiskAccepted(false);
                    }}
                    label={
                      <span className="block min-w-0">
                        <span className="flex flex-wrap items-center gap-1.5">
                          <span className="font-mono text-meta font-semibold text-ink">
                            Java {j.major}
                          </span>
                          <span className="text-micro text-ink-faint">
                            {t("build.javaBits", {
                              vendor: j.vendor,
                              arch: j.arch,
                            })}
                          </span>
                          {/* 三态标注：适配 / 可用但不是最佳匹。/ 版本不满足要。*/}
                          {j.arch === "32" && <Badge tone="unsure">{t("build.java32Badge")}</Badge>}
                          {exact && (
                            <Badge tone="keep">{t("build.javaTooSatisfied")}</Badge>
                          )}
                          {above && (
                            <Badge tone="neutral">{t("build.javaUsable")}</Badge>
                          )}
                          {tooLow && (
                            <Badge tone="unsure">{t("build.javaTooLow")}</Badge>
                          )}
                        </span>
                        <span className="mt-0.5 block truncate font-mono text-micro text-ink-faint">
                          {j.path}
                        </span>
                      </span>
                    }
                  />
                </div>
              );
            })}

            <div className="flex items-center gap-2 px-4 py-2.5">
              <Button
                size="sm"
                variant="ghost"
                icon={<FolderOpen size={12} />}
                onClick={pickJava}
              >
                {t("build.pickJavaManually")}
              </Button>
              {javaPath && !javaRuntimes.some((j) => j.path === javaPath) && (
                <span className="truncate font-mono text-micro text-ink-faint">
                  {javaPath}
                </span>
              )}
            </div>

            {/* 选中低版本：阻断原因 + 逃生舱。两者各占一行，不再套小卡片 */}
            {javaRisky && (
              <>
                <div className="px-4 py-2.5">
                  <Callout tone="warning" icon={<AlertTriangle size={12} />}>
                    <p className="font-medium">
                      {java32Bit ? t("build.java32Reason") : t("build.javaBlockReason", {
                        version:
                          clientInstance?.game_version ??
                          t("build.gameVersionUnknown"),
                        required: requiredJava ?? 0,
                        major: selectedMajor ?? 0,
                      })}
                    </p>
                    <p className="mt-1 text-micro leading-relaxed">
                      {java32Bit ? t("build.java32Fix") : t("build.javaBlockFix", { required: requiredJava ?? 0 })}
                    </p>
                  </Callout>
                </div>

                <div className="px-4 py-2.5">
                  <Checkbox
                    checked={javaRiskAccepted}
                    onChange={setJavaRiskAccepted}
                    label={t("build.javaOverride.toggle")}
                    hint={t("build.javaOverride.hint")}
                  />
                </div>
              </>
            )}
          </StepShell>
        )}

        {/* ════步骤 4：复制目。════*/}
        {clientInstance && (
          <StepShell
            n={4}
            isOpen={isExpanded(4)}
            onToggle={() => toggleStep(4)}
            title={t("build.section.options")}
            state={stepDirs}
            summary={
              <SummaryLine>
                {t("build.summary.dirs", { count: effectiveCopyDirs.length })}
              </SummaryLine>
            }
            lockedReason={t("build.locked.needJava")}
          >
            {!javaPath ? (
              <div className="px-4 py-2.5">
                <Callout tone="info" icon={<Lock size={12} />}>
                  {t("build.locked.needJava")}
                </Callout>
              </div>
            ) : (
              <>
                <p className="px-4 py-2.5 text-micro leading-relaxed text-muted-foreground">
                  {t("build.section.dirsDesc")}
                </p>

                {/* 全。/ 全部不。+ 计数。全部不选是**明确的选择**。                    不能把它当成「还没动过」而回落到推荐项。*/}
                <div className="flex flex-wrap items-center gap-1.5 px-4 py-2.5">
                  <div className="button-group-surface flex flex-wrap items-center gap-1.5">
                  <Button
                    size="sm"
                    variant="ghost"
                    onClick={() => setCopyDirs(clientInstance.dirs.filter((d) => !isModsDir(d.name)).map((d) => d.name))}
                  >
                    {t("build.dirs.selectAll")}
                  </Button>
                  <Button
                    size="sm"
                    variant="ghost"
                    onClick={() => setCopyDirs([])}
                  >
                    {t("build.dirs.clearAll")}
                  </Button>
                  </div>
                  <span className="ml-auto font-mono text-micro text-ink-faint tabular-nums">
                    {t("build.dirs.selected", {
                      selected: effectiveCopyDirs.length,
                      total: clientInstance.dirs.filter((d) => !isModsDir(d.name)).length,
                    })}
                  </span>
                </div>

                <div className="grid gap-x-4 px-4 sm:grid-cols-2">
                {clientInstance.dirs.map((d) => (
                  <div key={d.name} className="min-w-0 py-2.5">
                    <Checkbox
                      checked={effectiveCopyDirs.includes(d.name)}
                      disabled={isModsDir(d.name) || (currentWorld?.selected != null && d.name.toLowerCase() === "saves")}
                      onChange={(v) =>
                        setCopyDirs(
                          v
                            ? [...requestedCopyDirs, d.name]
                            : requestedCopyDirs.filter((x) => x !== d.name),
                        )
                      }
                      label={
                        <span className="flex min-w-0 flex-wrap items-center gap-1.5">
                          <span className="break-all font-mono">{d.name}</span>
                          {isModsDir(d.name) ? (
                            <Badge>{t("build.dirs.modsHandled")}</Badge>
                          ) : CLIENT_DIRS.has(d.name.toLowerCase()) ? (
                            <Badge>{t("build.dirs.usuallyNotNeeded")}</Badge>
                          ) : d.recommended ? (
                            <Badge tone="brand">{t("build.recommended")}</Badge>
                          ) : null}
                        </span>
                      }
                      hint={t("build.dirStat", {
                        count: d.file_count,
                        size: formatSize(d.bytes),
                      })}
                    />
                  </div>
                ))}
                </div>

                {/* 合计：勾了几个、一共多。*/}
                <p className="px-4 py-2.5 font-mono text-micro text-ink-muted tabular-nums">
                  {t("build.dirs.total", {
                    count: clientInstance.dirs
                      .filter((d) => effectiveCopyDirs.includes(d.name))
                      .reduce((sum, d) => sum + d.file_count, 0),
                    size: formatSize(
                      clientInstance.dirs
                        .filter((d) => effectiveCopyDirs.includes(d.name))
                        .reduce((sum, d) => sum + d.bytes, 0),
                    ),
                  })}
                </p>

                <div className="px-4 py-2.5">
                  <Callout tone="info" icon={<Package size={12} />}>
                    {t("build.modsNotNeeded")}
                  </Callout>
                </div>
              </>
            )}

            <div className="space-y-2 px-4 py-2.5">
              <label htmlFor="build-world" className="block text-meta font-medium text-ink">
                {t("build.world.label")}
              </label>
              <select
                id="build-world"
                className="w-full rounded-[var(--radius-control)] border border-line bg-surface px-3 py-2 text-meta text-ink focus-visible:outline focus-visible:outline-2 focus-visible:outline-brand disabled:opacity-60"
                value={currentWorld?.selected === null || !currentWorld ? "" : String(currentWorld.names.indexOf(currentWorld.selected) + 1)}
                disabled={!currentWorld || currentWorld.status !== "ready" || building}
                aria-describedby="build-world-hint build-world-status"
                onChange={(event) => {
                  const index = Number(event.target.value) - 1;
                  const selected = event.target.value === "" ? null : currentWorld?.names[index] ?? null;
                  setWorlds((previous) => previous?.root === clientInstance.root
                    ? { ...previous, selected }
                    : previous);
                }}
              >
                <option value="">{t("build.world.none")}</option>
                {currentWorld?.names.map((name, index) => (
                  <option value={String(index + 1)} key={`${index}:${name}`}>{name}</option>
                ))}
              </select>
              <p id="build-world-status" role="status" className="text-micro text-ink-muted">
                {!currentWorld || currentWorld.status === "loading"
                  ? t("build.world.loading")
                  : currentWorld.status === "error"
                    ? t("build.world.error", { detail: currentWorld.error ?? "" })
                    : currentWorld.names.length === 0 ? t("build.world.empty") : null}
              </p>
              <p id="build-world-hint" className="text-micro leading-relaxed text-muted-foreground">
                {t("build.world.hint")}
              </p>
              {currentWorld?.selected != null && (
                <p className="text-micro text-ink-muted">{t("build.world.savesExcluded")}</p>
              )}
            </div>

            {/* 输出位置同属选项步骤，不能藏到尚未开始的生成步骤。 */}
            <div className="flex items-center gap-2 px-4 py-2.5">
              {/* 这里原来自己套了一层 `min-w-0 flex-1`，但 `Input` 的
                  包装盒现在默认就是 `flex-1 min-w-0`——两层 flex-1 会让
                  宽度算法多绕一层，也就没必要了。直接交给 Input。 */}
              <Input
                value={effectiveOut}
                aria-label={t("build.kv.outDir")}
                disabled={building}
                onChange={(e) => {
                  outputPickSeq.current++;
                  invalidatePathCheck("build-output");
                  outputRef.current = e.target.value;
                  setOutDir(e.target.value);
                  setActiveStep(4);
                }}
                placeholder={t("build.outPlaceholder")}
                className="font-mono text-micro"
              />
              <Button
                size="sm"
                variant="ghost"
                icon={<FolderOpen size={12} />}
                disabled={!IN_TAURI || building}
                disabledReason={!IN_TAURI ? t("error.browserPreview") : t("task.running")}
                onClick={() => void pickOut()}
              >
                {t("common.browse")}
              </Button>
            </div>

            <div className="px-4 py-2.5">
              <p className="text-micro leading-relaxed text-muted-foreground">
                {t("build.section.outDesc")}
              </p>
              {reusingOutDir && (
                <p className="mt-1 text-micro text-ink-faint">
                  {t("build.reusedOutDir")}
                </p>
              )}
            </div>

            {/* 三个开关按「风险逐渐增加」排列：zip 。EULA 。启动验证。                统一。`SwitchField`（左标签右开关），行间分隔线由外。                `divide-y` 给，所以这里三个都。`last` 不再自己画底线。                原来三处各写一。`flex items-start justify-between`。                行距、对齐、分割线各写各的，三行看起来高度不一致。*/}
            {/* 服务端图标：可选。不选就不生成——刻意不内置默认图，
                因为作者没选图标说明他不在乎，塞一张无关的默认图反而误导。*/}
            <div className="px-4 py-2.5">
              <div className="flex items-center gap-2">
                <div className="min-w-0 flex-1">
                  <p className="text-micro font-medium text-ink">
                    {t("build.serverIcon")}
                  </p>
                  <p className="mt-0.5 text-micro leading-relaxed text-muted-foreground">
                    {serverIcon
                      ? t("build.serverIconChosen", { file: serverIcon })
                      : t("build.serverIconHint")}
                  </p>
                </div>
                <div className={serverIcon ? "button-group-surface flex flex-wrap items-center gap-2" : "flex flex-wrap items-center gap-2"}>
                <Button
                  size="sm"
                  variant="ghost"
                  icon={<FolderOpen size={12} />}
                  onClick={() => void pickIcon()}
                >
                  {t("common.browse")}
                </Button>
                {serverIcon && (
                  <Button
                    size="sm"
                    variant="ghost"
                    icon={<X size={12} />}
                    disabled={building}
                    onClick={() => {
                      iconPickSeq.current++;
                      invalidatePathCheck("build-icon");
                      setServerIcon(null);
                    }}
                  >
                    {t("common.clear")}
                  </Button>
                )}
                </div>
              </div>
            </div>

            <div className="px-4">
              <SwitchField
                label={t("build.zipAfter")}
                hint={t("build.zipAfterHint")}
                checked={effectiveZipAfter || zipOnly}
                onChange={setZipAfter}
                disabled={zipOnly}
              />
              <SwitchField
                label={t("build.zipOnly")}
                hint={t("build.zipOnlyHint")}
                checked={zipOnly}
                onChange={setZipOnly}
                last
              />
            </div>

            <div className="px-4">
              <SwitchField
                label={t("build.acceptEula")}
                hint={t("build.acceptEulaHint")}
                checked={acceptEula}
                onChange={(v) => {
                  setAcceptEula(v);
                  // 撤销 EULA 同意时同时关掉启动验证与开服检测：
                  // 不写 eula=true 的情况下启动必然停在同意提示
  if (!v) {
                    setVerifyLaunch(false);
                    setCheckLaunch(false);
                  }
                }}
                last
              />
            </div>

            <div className="px-4">
              <SwitchField
                label={t("build.verifyLaunch")}
                hint={
                  acceptEula
                    ? t("build.verifyLaunchHint")
                    : t("build.verifyNeedEula")
                }
                checked={effectiveVerifyLaunch}
                onChange={setVerifyLaunch}
                disabled={!acceptEula}
                last
              />
            </div>

            {/* 开服检测：与启动验证共用同一次启动，区别在失败后交出的东西。                它不写配置、不改目录，所以和启动验证并列而不是二选一。*/}
            <div className="px-4">
              <SwitchField
                label={t("build.checkLaunch")}
                hint={
                  acceptEula
                    ? t("build.checkLaunchHint")
                    : t("build.verifyNeedEula")
                }
                checked={effectiveCheckLaunch}
                onChange={setCheckLaunch}
                disabled={!acceptEula}
                last
              />
            </div>

            <p className="px-4 py-2.5 text-micro leading-relaxed text-ink-faint">
              {t("build.optionOrderHint")}
            </p>
            <div className="px-4 py-2.5">
              <ServerSettings />
            </div>
          </StepShell>
        )}

        {/* ════执行。════            与步骤卡一样带左侧留白（`pl-9`），让「开始搭建」按钮与上面。            步骤轴对齐——它是这条路径的终点，不该突然缩回左边。            本身不套卡片：按钮本身就是最强的视觉元素，再包一层框反而弱化它。*/}
        {hasInstance && (
          <StepShell
            n={5}
            isOpen={isExpanded(5)}
            onToggle={() => toggleStep(5)}
            title={t("build.section.generate")}
            state={stepGenerate}
            last
            summary={effectiveOut ? <SummaryLine>{t("build.summary.out", { dir: effectiveOut })}</SummaryLine> : undefined}
          >
          <div className="space-y-2 px-4 py-2.5">
            <div className="flex flex-wrap items-center gap-2">
              {buildTask.status === "running" || buildTask.status === "cancelling" ? (
                <Button
                  variant="danger"
                  size="lg"
                  icon={<Square size={12} />}
                  // 取消中不允许再点：重复发取消指令没有意义，
                  // 而且会让用户以为「点了没反应」
                  disabled={buildTask.status === "cancelling"}
                  onClick={() => void cancelBuild()}
                >
                  {buildTask.status === "cancelling"
                    ? t("task.cancelling")
                    : t("build.stop")}
                </Button>
              ) : (
                <Button
                  variant="primary"
                  size="lg"
                  icon={<Hammer size={14} />}
                  disabled={!canBuild || checkingBuildPath}
                  loading={checkingBuildPath}
                  disabledReason={navigationReason}
                  onClick={() => void doBuild()}
                >
                  {t("build.start")}
                </Button>
              )}

              {/* 。「重试」只。*失败**时出现。                  原来条件。`buildResult &&`，而成功与失败都会留下 buildResult。                  于是刚构建成功，按钮旁边又冒出一个「重试」——用户在成功。                  看到建议他重来的按钮，只会怀疑「是不是没成功」                  失败态的重试本来就在 TaskBar 里有一份，这里只是顺手补一。                  大按钮，不改变语义。*/}
              {buildResult && buildTask.status === "failed" && (
                <Button
                  size="lg"
                  variant="secondary"
                  icon={<RotateCcw size={14} />}
                  disabled={!canBuild || checkingBuildPath}
                  loading={checkingBuildPath}
                  disabledReason={navigationReason}
                  onClick={() => void doBuild()}
                >
                  {t("task.retry")}
                </Button>
              )}

              {/* 不能构建时，按钮旁必须写清楚差什么、下一步做什。*/}
              {!canBuild &&
                buildTask.status !== "running" &&
                buildTask.status !== "cancelling" && (
                  <span className="text-micro leading-relaxed text-ink-faint">
                    {blockers.length > 0
                      ? blockers[0]
                      : scanning
                        ? t("task.running")
                        : !hasClassification
                          ? t("build.classify.needScan")
                          : !canGenerate(flowInput)
                            ? t("build.classify.needReview")
                            : !javaPath
                              ? t("build.needJava")
                              : !effectiveOut.trim()
                                ? t("build.needOutDir")
                                : ""}
                  </span>
                )}
            </div>

            {/* 阻断原因的完整版（含可执行路径）放在按钮下方。                上面的单行只是「差什么。*/}
            {blockers.length > 0 && (
              <div className="space-y-1.5">
                {blockers.map((b, i) => (
                  <Callout
                    key={i}
                    tone="warning"
                    icon={<AlertTriangle size={12} />}
                  >
                    {b}
                  </Callout>
                ))}
              </div>
            )}

            {/* 加载器不支持时明确说「按钮为什么灰」，
                而不是让用户对着一个灰按钮。*/}
            {!loaderSupported && clientInstance && (
              <p className="text-micro text-ink-faint">
                {t("build.loaderBlocked.action")}
              </p>
            )}

            {buildResult && (
              <p className="text-micro leading-relaxed text-ink-faint">
                {t("build.doneHint")}
              </p>
            )}
          </div>
          </StepShell>
        )}
    </BuildWorkspace>
  );

}

/* ───────────────────────── 构建完成 ───────────────────────── */

/**
 * 完成区。
 *
 * 放在页面顶部：原来它在长页面最底下，用户点完「开始生成」进度条消失，
 * 得往下滚才知道到底成没成。现在结果永远在视野最上方。
 */
function DonePanel({
  result,
  verifyWasOn,
  onOpenDir,
  onOpenLog,
  onOpenZip,
}: {
  result: BuildResult;
  /** 构建时是否开启了启动验证（不是表单当前值） */
  verifyWasOn: boolean;
  onOpenDir: () => void;
  onOpenLog: () => void;
  onOpenZip: () => void;
}) {
  // 四种状态要能分开，不能只有「已验证 / 未验证」两档：
  // 没开验证和开了但失败，用户的下一步动作完全不同
  const launchWasAttempted = verifyWasOn || result.launch_failed || Boolean(result.launch_log);
  const launchTone = result.launch_verified
    ? "keep"
    : launchWasAttempted
      ? "unsure"
      : "neutral";
  const launchLabel = result.launch_verified
    ? t("build.launchVerifiedYes")
    : launchWasAttempted
      ? t("build.launchVerifiedFailed")
      : t("build.launchVerifiedSkipped");

  return (
    /*
     * 一节只允许一张卡（记忆库 11.11 四）。
     * 原来用 `Section`（自带 card-module）里再套一层 `Card`——两层框。
     * 现在 `panel={false}`，卡片由这里自己画一次，内容是一串行。
     */
    <Section title={t("build.section.done")} panel={false}>
      {/*
        一张卡（`card-module`）承载全部行。成功态那层极淡绿底放在**内层**，
        不直接压 `bg-*` 到卡片上——那样会把卡片自己的表面色顶掉，
        玻璃模式下就只剩一层绿膜、没有卡片边界了。
      */}
      <div className="card-module">
        <div className="divide-y divide-hairline bg-keep/8">
          <div className="flex items-start gap-2 px-4 py-2.5">
            <CheckCircle2 size={20} className="mt-px shrink-0 text-keep" />
            <div className="min-w-0 flex-1">
              <p className="text-title font-semibold text-ink">
                {t("build.doneTitle")}
              </p>
              <p className="mt-0.5 text-micro leading-relaxed text-muted-foreground">
                {t("build.doneSubtitle")}
              </p>
            </div>
          </div>

          <div className="space-y-1.5 px-4 py-2.5">
            <KV label={t("build.kv.outDir")} value={result.out_dir} mono wrap />
            <KV
              label={t("build.kv.copiedMods")}
              value={t("build.copiedModsValue", {
                count: result.copied_mods,
              })}
            />
            <KV
              label={t("build.kv.copiedConfigs")}
              value={t("build.copiedConfigsValue", {
                count: result.copied_configs,
              })}
            />
            <KV
              label={t("build.kv.launchVerified")}
              value={<Badge tone={launchTone}>{launchLabel}</Badge>}
            />
            {result.launch_log && (
              <KV
                label={t("build.kv.launchLog")}
                value={result.launch_log}
                mono
                wrap
              />
            )}
            {result.zip_path && (
              <KV label={t("build.kv.zip")} value={result.zip_path} mono wrap />
            )}
          </div>

          {/* 验证失败要单独说一句：它不是「没验证」，而是「试了但没起来。*/}
          {!result.launch_verified && launchWasAttempted && result.launch_log && (
            <div className="px-4 py-2.5">
              <Callout tone="warning" icon={<AlertTriangle size={12} />}>
                <p>{t("build.launchVerifiedFailed")}</p>
                <p className="mt-1 font-mono text-micro break-all">
                  {result.launch_log}
                </p>
              </Callout>
            </div>
          )}

          {result.warnings.length > 0 && (
            <div className="space-y-1 px-4 py-2.5">
              {result.warnings.map((w, i) => (
                <p
                  key={i}
                  className="flex items-start gap-1.5 text-micro leading-relaxed text-unsure"
                >
                  <AlertTriangle size={12} className="mt-0.5 shrink-0" />
                  <span className="min-w-0">{w}</span>
                </p>
              ))}
            </div>
          )}

          <div className="px-4 py-2.5">
            <div className={result.launch_log || result.zip_path ? "button-group-surface flex w-fit max-w-full flex-wrap gap-1" : "flex w-fit max-w-full flex-wrap gap-1"}>
            <Button
              size="sm"
              icon={<FolderOpen size={12} />}
              onClick={onOpenDir}
            >
              {t("build.openDir")}
            </Button>
            {result.launch_log && (
              <Button
                size="sm"
                variant="ghost"
                icon={<FileText size={12} />}
                onClick={onOpenLog}
              >
                {t("build.openLaunchLog")}
              </Button>
            )}
            {result.zip_path && (
              <Button
                size="sm"
                variant="ghost"
                icon={<Package size={12} />}
                onClick={onOpenZip}
              >
                {t("build.openZip")}
              </Button>
            )}
            </div>
          </div>
        </div>
      </div>
    </Section>
  );
}
