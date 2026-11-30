/** 生成服务端：实例、分类、Java、生成选项与执行。 */

import { useEffect, useReducer, useRef, useState } from "react";
import { BuildWorkspace } from "../components/BuildWorkspace";
import { LauncherScene } from "../components/LauncherScene";
import { Results } from "./Results";
import { ServerSettings } from "./settings/Server";
import "./workbench-pages.css";
import { PackDropHint } from "../components/PackDropHint";
import { PackImportPanel } from "../components/PackImportPanel";
import { DependencyPreflightPanel } from "../components/DependencyPreflightPanel";
import {
  AlertTriangle,
  CheckCircle2,
  FileText,
  FolderOpen,
  Info,
  Lock,
  Package,
  RotateCcw,
  Server,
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
  Radio,

  SwitchField,
  TaskBar,
} from "../components/ui";
import { ScanPlay } from "../components/ScanPlay";
import { ScanProgress } from "../components/ScanProgress";
import { 条件区块 } from "../components/motion";
import { useApp } from "../store/app";
import { IN_TAURI, listClientWorlds, preflightDependencies } from "../lib/bridge";
import { LaunchDiagnosisPanel } from "../components/LaunchDiagnosisPanel";
import { LaunchAttemptsPanel } from "../components/LaunchAttemptsPanel";
import { LaunchRepairPanel } from "../components/LaunchRepairPanel";
import { loaderLabel, type BuildResult, type DependencyPreflightReport } from "../lib/types";
import { t } from "../i18n";
import { formatSize } from "../lib/units";
import { JAVA_TABLE, requiredJavaFor } from "../lib/java";
import { modsDirOfInstanceRoot, normalizeDirPath } from "../lib/paths";
import { checkPath, invalidatePathCheck, wasPathWarningAccepted } from "../lib/path-check";
import {
  FLOWS,
  canGenerate,
  isCompleteScanFor,
  stepStates,
  type FlowInput,
} from "../lib/flow";

const CLIENT_DIRS = new Set([
  "assets", "resourcepacks", "shaderpacks", "screenshots",
  "logs", "crash-reports", "pcl", "webcache", "saves",
]);
const isModsDir = (name: string) => name.toLowerCase() === "mods";

function SummaryLine({ children }: { children: React.ReactNode }) {
  return <p className="build-stage-summary">{children}</p>;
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

/** 非当前阶段隐藏但不卸载，保留表单草稿。 */
function StepShell({ n, title, state, isOpen, summary, lockedReason, children }: {
  n: number;
  title: string;
  state: StepState;
  isOpen: boolean;
  summary?: React.ReactNode;
  lockedReason?: string;
  children: React.ReactNode;
}) {
  const stateLabel = state === "done" ? t("build.status.done")
    : state === "current" ? t("build.status.current") : t("build.status.locked");
  const headingId = `build-stage-${n}-heading`;
  return (
    <section id={`build-stage-${n}`} hidden={!isOpen} aria-labelledby={headingId} className="build-workspace-stage">
      <header className="build-stage-heading build-phase-heading">
        <div className="build-phase-heading-main">
          <h2 id={headingId} className="font-semibold text-ink">{title}</h2>
          {summary ?? (state === "pending" && lockedReason && <SummaryLine>{lockedReason}</SummaryLine>)}
        </div>
        <span className="build-phase-state" data-state={state}>
          {state === "done" ? <CheckCircle2 size={14} aria-hidden /> :
            state === "pending" ? <Lock size={14} aria-hidden /> : null}
          {stateLabel}
        </span>
      </header>
      <div className="build-stage-content">{children}</div>
    </section>
  );
}

function BuildScanTask({ onRetry }: { onRetry?: () => void }) {
  const task = useApp((s) => s.scanTask);
  const copying = useApp((s) => s.stage?.kind === "copying-output");
  const cancelScan = useApp((s) => s.cancel);
  if (task.status === "idle") return null;
  return (
    <div className="px-4 py-2.5">
      <TaskBar
        task={task}
        title={t("task.scanTitle")}
        progressContent={<ScanProgress className="mt-1.5" />}
        onCancel={!copying && (task.status === "running" || task.status === "cancelling") ? () => void cancelScan() : undefined}
        onRetry={onRetry}
      />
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
  const repairBusy = useApp((s) => Boolean(s.launchRepair?.busy));
  const hasRepairHistory = useApp((s) => s.launchRepair?.runId === s.buildResult?.run_id && Boolean(s.launchRepair?.view?.history.length));
  const buildError = useApp((s) => s.buildError);
  const failureDir = useApp((s) => s.buildFailureDir);
  const config = useApp((s) => s.config);
  const startBuild = useApp((s) => s.startBuild);
  const cancelBuild = useApp((s) => s.cancelBuild);
  const openPathSafe = useApp((s) => s.openPathSafe);

  // javaPath 放在 store 里：探测实例后要按游戏版本自动挑一个 Java
  // 两边各存一份会出现「自动挑了但界面没变」
  const javaPath = useApp((s) => s.javaPath);
  const setJavaPath = useApp((s) => s.setJavaPath);
  const javaPickSeq = useRef(0);
  const iconPickSeq = useRef(0);
  const submittingBuild = useRef(false);
  const [checkingDependencies, setCheckingDependencies] = useState(false);

  /* ── 分类步骤所需的 store 状态 ──
     「生成服务端」这条线自己就带分类，所以本页要能读扫描结果、
     能触发扫描——否则用户必须切到「分类模组」扫一遍再切回来，
     那就又变回「两条线互相依赖」了。 */
  const selectedDir = useApp((s) => s.selectedDir);
  const setSelectedDir = useApp((s) => s.setSelectedDir);
  const scanning = useApp((s) => s.scanning);
  const clearingResult = useApp((s) => s.clearingResult);
  const result = useApp((s) => s.result);
  const runScan = useApp((s) => s.runScan);
  const building = useApp((s) => s.building);
  const importBusy = useApp((s) => s.importBusy);
  const applying = useApp((s) => s.applyTask.status === "running" || s.applyTask.status === "cancelling");
  const [preflight, setPreflight] = useState<{
    intent: string;
    scan: typeof result;
    overrides: unknown;
    report: DependencyPreflightReport;
  } | null>(null);
  const [dependencyConfirmed, setDependencyConfirmed] = useState(false);
  const preflightEpoch = useRef(0);

  // `null` 表示「用户还没动过」，与「用户明确取消全部勾选」必须区分开
  // 曾经用 `[]` 同时表示这两件事，导致用户取消掉最后一个勾选后
  // 立刻被回退成推荐项——看起来像点击无效，也永远生不成不带配置目录的服务端
  const [copyDirs, setCopyDirs] = useState<string[] | null>(null);
  const [worlds, setWorlds] = useState<{
    root: string;
    names: string[];
    selected: string | null;
    status: "loading" | "ready" | "error";
    warnings?: string[];
    error?: string;
  } | null>(null);
  const [worldRefresh, retryWorldListing] = useReducer((attempt: number) => attempt + 1, 0);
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
    setWorlds((previous) => ({ root, names: [], selected: previous?.root === root ? previous.selected : null, status: "loading" }));
    void listClientWorlds(root).then(
      ({ names, warnings }) => {
        if (!cancelled) setWorlds((previous) => ({
          root, names, warnings, status: "ready",
          selected: previous?.root === root && previous.selected !== null && names.includes(previous.selected) ? previous.selected : null,
        }));
      },
      (error: unknown) => {
        if (!cancelled) setWorlds({
          root, names: [], selected: null, status: "error",
          error: error instanceof Error ? error.message : String(error),
        });
      },
    );
    return () => { cancelled = true; };
  }, [clientInstance?.root, worldRefresh]);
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
      iconPickSeq.current++;
      invalidatePathCheck("build-java");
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
    setExcludedOptionalScan(null);
    if (previousRoot.current !== clientInstance?.root) {
      previousRoot.current = clientInstance?.root;
      javaPickSeq.current++;
      iconPickSeq.current++;
      invalidatePathCheck("build-java");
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
    if ((buildResult || failureDir) && resultRef.current) {
      resultRef.current.scrollIntoView({ behavior: "smooth", block: "start" });
    }
  }, [buildResult, failureDir]);

  // 探测到实例后，按「用户明确选过的 → 设置页默认值 → 推荐项」逐级回落
  const selectableDirs = clientInstance?.dirs.filter((d) => !d.loader_managed && !isModsDir(d.name)) ?? [];
  const knownDirs = selectableDirs.map((d) => d.name);
  const requestedCopyDirs: string[] = (
    copyDirs ??
    (config?.server.copy_dirs?.length
      ? config.server.copy_dirs.filter((n) => knownDirs.includes(n))
      : null) ??
    selectableDirs.filter((d) => d.recommended).map((d) => d.name)
  ).filter((name) => knownDirs.includes(name));
  const effectiveCopyDirs = requestedCopyDirs.filter((name) =>
    !(currentWorld?.selected != null && name.toLowerCase() === "saves"));

  const effectiveZipAfter = zipAfter ?? config?.server.zip_after ?? false;
  const effectiveVerifyLaunch =
    acceptEula && (verifyLaunch ?? config?.server.verify_launch ?? false);
  // 开服检测默认关闭：它会真的跑一次服务端，属于「慢操作」，
  // 不该在用户没明确要求时拖慢每一次搭建
  const effectiveCheckLaunch = checkLaunch ?? false;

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

  const installationCapability = clientInstance?.loader_capabilities.auto_install;
  const loaderSupported = installationCapability === "supported";

  /** 每个阻断原因一条，按优先级排列；空数组表示不阻。*/
  const blockers: string[] = [];
  if (clientInstance && !loaderSupported) {
    blockers.push(
      installationCapability === "unsupported-quilt"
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

  const [excludedOptionalScan, setExcludedOptionalScan] = useState<string | null>(null);
  const [acceptedScan, setAcceptedScan] = useState<string | null>(null);
  const scanKey = result
    ? `${clientInstance?.root}:${result.directory}:${result.run_id}:${result.finished_at}:${result.summary.unresolved}`
    : null;
  const includeOptional = !scanKey || excludedOptionalScan !== scanKey;
  const acceptUnresolved = !scanning && scanKey !== null && acceptedScan === scanKey;
  const instanceMods = clientInstance ? normalizeDirPath(modsDirOfInstanceRoot(clientInstance.root)) : "";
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
    setExcludedOptionalScan(null);
  }, [scanning, selectedDir, clientInstance?.root, result]);

  const flowInput: FlowInput = {
    selectedDir,
    scanning,
    hasResult: hasClassification,
    unresolved: result?.summary.unresolved ?? 0,
    hasInstance,
    hasJava: Boolean(javaPath),
    optionsReviewed: activeStep === 5,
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
    hasClassification &&
    canGenerate(flowInput) &&
    !building &&
    !importBusy &&
    !applying &&
    !pickingInstance &&
    !javaLoading &&
    blockers.length === 0 &&
    buildTask.status !== "running" &&
    buildTask.status !== "cancelling" &&
    IN_TAURI;

  const buildIntentKey = JSON.stringify({
    source: clientInstance?.root, javaPath, selectedMajor, copyDirs: effectiveCopyDirs,
    worldName: currentWorld?.selected ?? null,
    verifyLaunch: effectiveVerifyLaunch, checkLaunch: effectiveCheckLaunch,
    zipAfter: effectiveZipAfter, zipOnly, serverIcon, acceptEula, javaRiskAccepted,
    scanKey, selectedDir, acceptUnresolved, includeOptional, overrides: config?.overrides, jvm: config?.server.jvm,
    properties: config?.server.properties,
  });
  const latestBuild = useRef({ key: buildIntentKey, canBuild });
  latestBuild.current = { key: buildIntentKey, canBuild };
  const currentPreflight = preflight?.intent === buildIntentKey && preflight.scan === result &&
    preflight.overrides === config?.overrides ? preflight : null;
  const requiredOptionalFiles = currentPreflight?.report.required_optional_files ?? [];
  useEffect(() => {
    preflightEpoch.current++;
    setPreflight(null);
    setDependencyConfirmed(false);
  }, [buildIntentKey, result, config?.overrides, scanning, importBusy]);

  /* ── 步骤状。──
     全部交给 `flow.ts` 算，页内不再自己维护一套「第几步」的判断。     两套判断并存时必然出现「进度条。2/5、卡片说。3 步」这种矛盾。*/

  // 序号。FLOWS.build 的步骤一一对应
  //   1 实例 · 2 分类 · 3 Java · 4 选项 · 5 生成
  const states = stepStates("build", flowInput);
  // 流程事实沿用纯函数；导航还必须在决策所在阶段完成风险确认。
  const reachableStep = !hasInstance
    ? 1
    : !canGenerate(flowInput)
      ? 2
      : !javaPath || javaLoading || (javaRisky && !javaRiskAccepted)
        ? 3
        : 5;
  const currentStep = Math.min(activeStep ?? Math.min(reachableStep, 4), reachableStep);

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
      : index + 1 < currentStep || (index < 3 && states[index] === "done")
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
               : t("build.workspace.stepHint");

  /* ── 动作 ── */

  async function pickInstance() {
    if (!IN_TAURI || building || importBusy || applying || pickingInstance || scanning) return;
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

  async function scanInstanceMods() {
    const current = useApp.getState();
    if (!IN_TAURI || !current.clientInstance?.loader_capabilities.can_classify || current.scanning || current.clearingResult || current.building || current.importBusy ||
        current.applyTask.status === "running" || current.applyTask.status === "cancelling" || pickingInstance) return;
    setSelectedDir(modsDirOfInstanceRoot(current.clientInstance.root));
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
    setCheckingDependencies(true);
    const source = clientInstance.root;
    const selectedWorld = currentWorld?.selected ?? null;
    const intent = buildIntentKey;
    const scan = result;
    const overrides = config?.overrides;
    const epoch = preflightEpoch.current;
    const isCurrentIntent = () => {
      const current = useApp.getState();
      return mounted.current && preflightEpoch.current === epoch && latestBuild.current.canBuild && latestBuild.current.key === intent &&
        current.clientInstance?.root === source && current.result === scan &&
        current.config?.overrides === overrides && !current.scanning && !current.building && !current.importBusy &&
        current.applyTask.status !== "running" && current.applyTask.status !== "cancelling" &&
        current.javaPath === javaPath && (worldRef.current?.selected ?? null) === selectedWorld;
    };
    try {
      let dependencyToken: string | undefined;
      const previous = currentPreflight;
      if (previous && previous.report.findings.length > 0) {
        if (!dependencyConfirmed) return;
        dependencyToken = previous.report.token;
      } else {
        const report = await preflightDependencies(source, acceptUnresolved, includeOptional);
        if (!isCurrentIntent()) return;
        setPreflight({ intent, scan, overrides, report });
        setDependencyConfirmed(false);
        if (report.findings.length > 0) return;
        dependencyToken = report.token;
      }
      if (!isCurrentIntent()) return;
      // 启动验证与开服检测都会真正启动服务端，结果应按本次请求解释。
      builtVerifyRef.current = effectiveVerifyLaunch || effectiveCheckLaunch;
      setDismissedDiagnosis(false);
      setCheckingDependencies(false);
      await startBuild({
        clientRoot: source,
        worldName: selectedWorld,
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
        includeOptional,
        dependencyPreflightToken: dependencyToken,
      });
    } catch (error) {
      if (isCurrentIntent()) reportActionError(error);
    } finally {
      submittingBuild.current = false;
      if (mounted.current) setCheckingDependencies(false);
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
          <p>{t("packImport.description")}</p>
        </>
      }
    >
        <PackDropHint />
        <PackImportPanel />
        {requiredOptionalFiles.length > 0 && (
          <details className="build-inline-details text-meta">
            <summary>{t("dependency.optionalRetained", { count: requiredOptionalFiles.length })}</summary>
            <ul className="mt-2 space-y-1 break-all font-mono text-micro text-ink-muted">
              {requiredOptionalFiles.map((name) => <li key={name}>{name}</li>)}
            </ul>
          </details>
        )}
        {currentPreflight && currentPreflight.report.findings.length > 0 && (
          <DependencyPreflightPanel
            report={currentPreflight.report}
            confirmed={dependencyConfirmed}
            disabled={!canBuild}
            checking={checkingDependencies}
            onConfirmChange={setDependencyConfirmed}
            onContinue={() => void doBuild()}
          />
        )}
        {/* ════顶部：构建结。/ 任务状态（不再藏在页面底部。════*/}
        <div ref={resultRef} className="build-status-stack scroll-mt-4">
          {buildResult?.launch_failed && <LaunchRepairPanel result={buildResult} />}
          {hasRepairHistory && <p className="text-meta text-ink-muted">{t("repair.initialResult")}</p>}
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
            <LaunchAttemptsPanel
              attempts={buildResult.launch_attempts ?? []}
              onOpenPath={(path) => { void openPathSafe(path); }}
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
              onOpenInstallLog={() => {
                if (buildResult.install_log) void openPathSafe(buildResult.install_log);
              }}
              onOpenZip={() => {
                if (buildResult.zip_path) void openPathSafe(buildResult.zip_path);
              }}
            />
          )}

          <条件区块 show={taskVisible && !repairBusy && !hasRepairHistory}>
            <TaskBar
              task={buildTask}
              title={t("task.buildTitle")}
              onCancel={
                buildTask.status === "running" ? () => void cancelBuild() : undefined
              }
              onRetry={buildFailed && buildTask.retryable && canBuild ? doBuild : undefined}
            />
            {failureDir && !buildResult && (
              <div className="build-phase-actions">
                <Button size="sm" variant="ghost" icon={<FolderOpen size={12} aria-hidden />} onClick={() => void openPathSafe(failureDir)}>
                  {t("build.openBatch")}
                </Button>
                {buildTask.logPath && (
                  <Button size="sm" variant="ghost" icon={<FileText size={12} aria-hidden />} onClick={() => void openPathSafe(buildTask.logPath!)}>
                    {t("build.openInstallLog")}
                  </Button>
                )}
              </div>
            )}
          </条件区块>
        </div>

        {/* 当前。Java 阻断时，把原因也提到顶部一份：用户在页面底部点按钮。            未必会回头看第二步的展开。*/}
        {javaRisky && !javaRiskAccepted && (
          <Callout tone="warning" icon={<AlertTriangle size={12} aria-hidden />}>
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
            导致失败原因对用户不可见。
            条件刻意与「有没有选过实例」无关。
            任务已进入 failed 态时**不再渲染这一条**：上面的 TaskBar
            已经把同一句错误显示出来了，两处各画一遍会让用户以为
            出了两次错。这个 Callout 只负责「没有任务态可承载」的场景
            （预检查就失败、探测失败、手动 Java 校验失败）。 */}
        {buildError && buildTask.status !== "failed" && (
          <Callout tone="danger" icon={<AlertTriangle size={12} aria-hidden />}>
            {buildError}
          </Callout>
        )}

        {/* 实例入口与探测事实共用一个选择区，浏览动作仅保留一个入口。 */}
        <StepShell
          n={1}
          isOpen={isExpanded(1)}
          title={t("build.section.pick")}
          state={hasInstance ? "done" : "current"}
        >
          <div className="build-instance-selector" data-selected={hasInstance ? "true" : undefined}>
            <div className="build-instance-art" aria-hidden="true">
              <LauncherScene />
            </div>
            <div className="build-instance-copy">
              <p className="build-instance-name">
                {clientInstance
                  ? clientInstance.root.replace(/\\/g, "/").split("/").filter(Boolean).at(-1) ?? clientInstance.root
                  : t("build.dirPlaceholder")}
              </p>
              <p className="build-instance-description">{t("build.section.pickDesc")}</p>
              {clientInstance && (
                <div
                  aria-label={t("build.workspace.directoryLabel")}
                  title={clientInstance.root}
                  className="build-workspace-directory"
                >
                  <FolderOpen size={14} aria-hidden="true" />
                  <span className="selectable font-mono">{clientInstance.root}</span>
                </div>
              )}
              <Button
                variant="primary"
                icon={<FolderOpen size={14} aria-hidden />}
                loading={pickingInstance}
                disabled={!IN_TAURI || building || scanning || importBusy || applying || pickingInstance}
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
              <dl className="build-instance-facts">
                <div>
                  <dt>{t("build.kv.loader")}</dt>
                  <dd>
                    {loaderLabel(clientInstance.loader)}
                    {clientInstance.loader_version && <span className="font-mono"> {clientInstance.loader_version}</span>}
                  </dd>
                </div>
                <div>
                  <dt>{t("build.kv.gameVersion")}</dt>
                  <dd className="font-mono">{clientInstance.game_version ?? t("build.gameVersionUnknown")}</dd>
                </div>
                <div>
                  <dt>{t("build.kv.modCount")}</dt>
                  <dd>{t("build.kv.modCountValue", { count: clientInstance.mods_count })}</dd>
                </div>
                {clientInstance.required_java && (
                  <div>
                    <dt>{t("build.kv.requiredJava")}</dt>
                    <dd><span className="font-mono">Java {clientInstance.required_java}</span></dd>
                    <dd className="build-instance-fact-hint">{t("build.javaFromVersion")}</dd>
                  </div>
                )}
              </dl>

              {clientInstance.warnings.map((warning) => (
                <div key={warning} className="px-4 py-2.5">
                  <Callout tone="warning">{warning}</Callout>
                </div>
              ))}

              {/* 不支持的加载器：说明 + 明确告知只能复制 */}
              {installationCapability === "unknown-loader" && (
                <div className="px-4 py-2.5">
                  <Callout tone="warning">
                    <p>{t("build.loaderUnknown")}</p>
                    <p className="mt-1 font-medium">
                      {t("build.loaderBlocked.unknown")}
                    </p>
                  </Callout>
                </div>
              )}
              {installationCapability === "unsupported-quilt" && (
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
          <Callout tone="info" icon={<Info size={12} aria-hidden />}>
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
                className="shrink-0 rounded-[var(--radius-control)] p-0.5 text-ink-faint transition-colors hover:text-ink"
                aria-label={t("common.close")}
                title={t("common.close")}
              >
                <XCircle size={12} aria-hidden />
              </button>
            </div>
          </Callout>
        )}

        {/* ════ 步骤 2：分类模组 ════
            这一步是「生成服务端」这条线自己的环节，不是去别的页面看结果。
            生成阶段使用当前实例的完整分类结果。 */}
        {hasInstance && (
          <StepShell
            n={2}
            isOpen={isExpanded(2)}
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
                    optional: instanceResult.summary.server_optional ?? 0,
                    unresolved: instanceResult.summary.unresolved,
                  })}
                </SummaryLine>
              ) : undefined
            }
          >
            <div className="build-phase-row build-phase-block">
              <div className="min-w-0 flex-1">
                <p className="text-micro leading-relaxed text-ink-muted">
                  {t("build.section.classifyDesc")}
                </p>
                <p className="mt-1 break-all font-mono text-micro text-ink-faint">
                  {t("build.classify.dirHint", { dir: modsDirOfInstanceRoot(clientInstance!.root) })}
                </p>
              </div>
              <Button
                size="sm"
                variant={instanceResult ? "ghost" : "primary"}
                icon={<ScanPlay size={12} aria-hidden />}
                loading={scanning && selectedInstanceMods}
                disabled={scanning || clearingResult || building || importBusy || applying || pickingInstance || !IN_TAURI}
                disabledReason={!IN_TAURI ? t("error.browserPreview") : t("task.running")}
                onClick={() => void scanInstanceMods()}
              >
                {instanceResult ? t("build.classify.rerun") : t("build.classify.run")}
              </Button>
            </div>

            {selectedInstanceMods && (
              <BuildScanTask onRetry={!scanning && !clearingResult && !building && !pickingInstance && IN_TAURI ? () => void scanInstanceMods() : undefined} />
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

            {hasClassification && !scanning && (instanceResult?.summary.server_optional ?? 0) > 0 && (
              <div className="px-4 py-2.5">
                <Checkbox checked={includeOptional} onChange={(keep) => setExcludedOptionalScan(keep ? null : scanKey)}
                  disabled={building} label={t("build.classify.includeOptional", { count: instanceResult?.summary.server_optional ?? 0 })}
                  hint={t("build.classify.optionalHint")} />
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
            <div className="build-phase-row build-phase-block">
              <p className="text-micro leading-relaxed text-ink-muted">
                {t("build.section.javaDesc")}
              </p>
              <Button
                size="sm"
                variant="ghost"
                icon={<RotateCcw size={12} aria-hidden />}
                loading={javaLoading}
                onClick={() => void findJava(true)}
              >
                {t("build.rescanJava")}
              </Button>
            </div>

            {javaRuntimes.length === 0 && !javaLoading && (
              <div className="px-4 py-2.5">
                <p className="text-meta text-ink-muted">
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
                        <span className="mt-0.5 block wrap-anywhere font-mono text-micro text-ink-muted">
                          {j.path}
                        </span>
                      </span>
                    }
                  />
                </div>
              );
            })}

            <div className="build-phase-row build-phase-block">
              <Button
                size="sm"
                variant="ghost"
                icon={<FolderOpen size={12} aria-hidden />}
                onClick={pickJava}
              >
                {t("build.pickJavaManually")}
              </Button>
              {javaPath && !javaRuntimes.some((j) => j.path === javaPath) && (
                <span className="min-w-0 wrap-anywhere font-mono text-micro text-ink-muted">
                  {javaPath}
                </span>
              )}
            </div>

            {/* 选中低版本：阻断原因 + 逃生舱。两者各占一行，不再套小卡片 */}
            {javaRisky && (
              <>
                <div className="px-4 py-2.5">
                  <Callout tone="warning" icon={<AlertTriangle size={12} aria-hidden />}>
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
                <Callout tone="info" icon={<Lock size={12} aria-hidden />}>
                  {t("build.locked.needJava")}
                </Callout>
              </div>
            ) : (
              <div className="build-option-group build-phase-block">
                <p className="text-meta leading-relaxed text-ink-muted">
                  {t("build.section.dirsDesc")}
                </p>

                {/* 全。/ 全部不。+ 计数。全部不选是**明确的选择**。                    不能把它当成「还没动过」而回落到推荐项。*/}
                <div className="build-phase-row">
                  <div className="build-phase-actions">
                    <Button
                      size="sm"
                      variant="ghost"
                      onClick={() => setCopyDirs(knownDirs)}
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
                  <span className="font-mono text-meta text-ink-muted tabular-nums">
                    {t("build.dirs.selected", {
                      selected: effectiveCopyDirs.length,
                      total: selectableDirs.length,
                    })}
                  </span>
                </div>

                <div className="build-directory-grid">
                  {clientInstance.dirs.map((d) => (
                    <div key={d.name} className="min-w-0 py-2">
                      <Checkbox
                        checked={effectiveCopyDirs.includes(d.name)}
                        disabled={d.loader_managed || isModsDir(d.name) || (currentWorld?.selected != null && d.name.toLowerCase() === "saves")}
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
                        hint={d.loader_managed ? t("build.copyDirs.loaderManaged") : t("build.dirStat", {
                          count: d.file_count,
                          size: formatSize(d.bytes),
                        })}
                      />
                    </div>
                  ))}
                </div>

                {/* 合计：勾了几个、一共多。*/}
                <p className="font-mono text-meta text-ink-muted tabular-nums">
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

                <div>
                  <Callout tone="info" icon={<Package size={12} aria-hidden />}>
                    {t("build.modsNotNeeded")}
                  </Callout>
                </div>
              </div>
            )}

            <div className="build-phase-row build-phase-block">
              <div className="build-phase-copy">
                <label htmlFor="build-world" className="block text-body font-medium text-ink">
                  {t("build.world.label")}
                </label>
                <p id="build-world-hint" className="build-stage-summary">{t("build.world.hint")}</p>
                <p id="build-world-status" role="status" className="build-stage-summary">
                  {!currentWorld || currentWorld.status === "loading"
                    ? t("build.world.loading")
                    : currentWorld.status === "error"
                      ? t("build.world.error", { detail: currentWorld.error ?? "" })
                      : currentWorld.warnings?.length
                        ? t("build.world.partial", { count: currentWorld.warnings.length })
                        : currentWorld.names.length === 0 ? t("build.world.empty") : null}
                </p>
                {!!currentWorld?.warnings?.length && (
                  <ul className="build-stage-summary">
                    {currentWorld.warnings.map((warning, index) => <li key={index}>{warning}</li>)}
                  </ul>
                )}
                {(currentWorld?.status === "error" || !!currentWorld?.warnings?.length) && (
                  <Button size="sm" variant="ghost" disabled={building} onClick={retryWorldListing}>{t("build.world.retry")}</Button>
                )}
                {currentWorld?.selected != null && (
                  <p className="build-stage-summary">{t("build.world.savesExcluded")}</p>
                )}
              </div>
              <select
                id="build-world"
                className="build-select rounded-[var(--radius-control)] border border-line bg-surface px-3 py-2 text-meta text-ink focus-visible:outline focus-visible:outline-2 focus-visible:outline-brand disabled:opacity-60"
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
            </div>

            {/* 服务端图标：可选。不选就不生成——刻意不内置默认图，
                因为作者没选图标说明他不在乎，塞一张无关的默认图反而误导。*/}
            <div className="build-phase-block build-phase-row">
              <div className="build-phase-copy">
                <p className="text-body font-medium text-ink">
                    {t("build.serverIcon")}
                </p>
                <p className="build-stage-summary">
                  {serverIcon
                    ? t("build.serverIconChosen", { file: serverIcon })
                    : t("build.serverIconHint")}
                </p>
              </div>
              <div className="build-phase-actions">
                <Button
                  size="sm"
                  variant="ghost"
                  icon={<FolderOpen size={12} aria-hidden />}
                  onClick={() => void pickIcon()}
                >
                  {t("common.browse")}
                </Button>
                {serverIcon && (
                  <Button
                    size="sm"
                    variant="ghost"
                    icon={<X size={12} aria-hidden />}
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

            <div className="build-phase-block build-switch-list">
              <SwitchField
                label={t("build.zipAfter")}
                hint={t("build.zipAfterHint")}
                checked={effectiveZipAfter || zipOnly}
                onChange={setZipAfter}
                disabled={zipOnly}
                last
              />
              <SwitchField
                label={t("build.zipOnly")}
                hint={t("build.zipOnlyHint")}
                checked={zipOnly}
                onChange={setZipOnly}
                last
              />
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
              <p className="build-stage-summary">
                {t("build.optionOrderHint")}
              </p>
            </div>
            <div className="build-phase-block">
              <ServerSettings />
            </div>
            <div className="build-phase-actions build-phase-block">
              <Button variant="primary" onClick={() => toggleStep(5)}>{t("build.nextGenerate")}</Button>
            </div>
          </StepShell>
        )}

        {/* ════执行。════            与步骤卡一样带左侧留白（`pl-9`），让「开始搭建」按钮与上面。            步骤轴对齐——它是这条路径的终点，不该突然缩回左边。            本身不套卡片：按钮本身就是最强的视觉元素，再包一层框反而弱化它。*/}
        {hasInstance && (
          <StepShell
            n={5}
            isOpen={isExpanded(5)}
            title={t("build.section.generate")}
            state={stepGenerate}
            summary={<SummaryLine>{t("build.section.outDesc")}</SummaryLine>}
          >
          <div className="space-y-2 px-4 py-2.5">
            <div className="flex flex-wrap items-center gap-2">
              {!repairBusy && (buildTask.status === "running" || buildTask.status === "cancelling") ? (
                <Button
                  variant="danger"
                  size="lg"
                  icon={<Square size={12} aria-hidden />}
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
                  icon={<Server size={14} aria-hidden />}
                  disabled={!canBuild || checkingDependencies}
                  loading={checkingDependencies}
                  disabledReason={navigationReason}
                  onClick={() => void doBuild()}
                >
                  {t("build.start")}
                </Button>
              )}

              {/* 。「重试」只。*失败**时出现。                  原来条件。`buildResult &&`，而成功与失败都会留下 buildResult。                  于是刚构建成功，按钮旁边又冒出一个「重试」——用户在成功。                  看到建议他重来的按钮，只会怀疑「是不是没成功」                  失败态的重试本来就在 TaskBar 里有一份，这里只是顺手补一。                  大按钮，不改变语义。*/}
              {buildResult && buildTask.status === "failed" && !hasRepairHistory && (
                <Button
                  size="lg"
                  variant="secondary"
                  icon={<RotateCcw size={14} aria-hidden />}
                  disabled={!canBuild || checkingDependencies}
                  loading={checkingDependencies}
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
                    icon={<AlertTriangle size={12} aria-hidden />}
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
  onOpenInstallLog,
  onOpenZip,
}: {
  result: BuildResult;
  /** 构建时是否开启了启动验证（不是表单当前值） */
  verifyWasOn: boolean;
  onOpenDir: () => void;
  onOpenLog: () => void;
  onOpenInstallLog: () => void;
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
    <section className="build-finish" aria-label={t("build.section.done")}>
      <header className="build-phase-heading">
        <div className="build-finish-heading build-phase-heading-main">
          <CheckCircle2 size={18} className="shrink-0 text-keep" aria-hidden />
          <div className="min-w-0">
            <h2 className="text-title font-semibold text-ink">{t("build.doneTitle")}</h2>
            <p className="build-stage-summary">{t("build.doneSubtitle")}</p>
          </div>
        </div>
        <div className="flex flex-wrap items-center gap-2 text-meta text-ink-muted">
          {t("build.kv.launchVerified")}
          <Badge tone={launchTone}>{launchLabel}</Badge>
        </div>
      </header>

      <dl className="build-result-facts">
        <ResultFact label={t("build.kv.outDir")} value={result.out_dir} mono wide />
        <ResultFact label={t("build.kv.copiedMods")} value={t("build.copiedModsValue", { count: result.copied_mods })} />
        <ResultFact label={t("build.kv.copiedConfigs")} value={t("build.copiedConfigsValue", { count: result.copied_configs })} />
        {result.included_unresolved != null && (
          <ResultFact label={t("build.kv.pendingPolicy")} value={result.included_unresolved === 0
            ? t("build.pendingNone") : t("build.pendingIncluded", { count: result.included_unresolved })} />
        )}
        {result.launch_log && <ResultFact label={t("build.kv.launchLog")} value={result.launch_log} mono wide />}
        {result.zip_path && <ResultFact label={t("build.kv.zip")} value={result.zip_path} mono wide />}
      </dl>

      {/* 验证失败要单独说一句：它不是「没验证」，而是「试了但没起来。*/}
      {!result.launch_verified && launchWasAttempted && result.launch_log && (
        <div className="build-phase-block">
          <Callout tone="warning" icon={<AlertTriangle size={12} aria-hidden />}>
            <p>{t("build.launchVerifiedFailed")}</p>
            <p className="mt-1 font-mono text-micro break-all">
              {result.launch_log}
            </p>
          </Callout>
        </div>
      )}

      {result.warnings.length > 0 && (
        <div className="build-phase-block space-y-1">
          {result.warnings.map((w, i) => (
            <p
              key={i}
              className="flex items-start gap-1.5 text-micro leading-relaxed text-unsure"
            >
              <AlertTriangle size={12} className="mt-0.5 shrink-0" aria-hidden />
              <span className="min-w-0">{w}</span>
            </p>
          ))}
        </div>
      )}

      <div className="build-phase-actions build-phase-block">
        <Button
          size="sm"
          icon={<FolderOpen size={12} aria-hidden />}
          onClick={onOpenDir}
        >
          {t("build.openDir")}
        </Button>
        {result.install_log && (
          <Button size="sm" variant="ghost" icon={<FileText size={12} aria-hidden />} onClick={onOpenInstallLog}>
            {t("build.openInstallLog")}
          </Button>
        )}
        {result.launch_log && (
          <Button
            size="sm"
            variant="ghost"
            icon={<FileText size={12} aria-hidden />}
            onClick={onOpenLog}
          >
            {t("build.openLaunchLog")}
          </Button>
        )}
        {result.zip_path && (
          <Button
            size="sm"
            variant="ghost"
            icon={<Package size={12} aria-hidden />}
            onClick={onOpenZip}
          >
            {t("build.openZip")}
          </Button>
        )}
      </div>
    </section>
  );
}

function ResultFact({ label, value, mono, wide }: { label: string; value: string; mono?: boolean; wide?: boolean }) {
  return (
    <div className={wide ? "build-result-fact-wide" : undefined}>
      <dt>{label}</dt>
      <dd className={clsx("selectable", mono && "font-mono")}>{value}</dd>
    </div>
  );
}
