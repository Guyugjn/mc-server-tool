/** 生成服务端：实例、分类、Java、生成选项与执行。 */

import { useContext, useEffect, useId, useMemo, useReducer, useRef, useState } from "react";
import { BuildWorkspace } from "../components/BuildWorkspace";
import { WorkspaceActiveContext } from "../components/WorkspaceHost";
import { WorkspaceEntry } from "../components/WorkspaceEntry";
import { Results } from "./Results";
import { ServerSettings } from "./settings/Server";
import "./workbench-pages.css";
import { PackDropHint } from "../components/PackDropHint";
import { PackImportPanel } from "../components/PackImportPanel";
import { DependencyPreflightPanel } from "../components/DependencyPreflightPanel";
import {
  AlertTriangle,
  CheckCircle2,
  ChevronDown,
  FileText,
  FolderOpen,
  Info,
  Lock,
  Package,
  RotateCcw,
  Server,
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
import { checkInstallNetwork, formatUserError, IN_TAURI, listClientWorlds, preflightDependencies } from "../lib/bridge";
import { LaunchDiagnosisPanel } from "../components/LaunchDiagnosisPanel";
import { LaunchAttemptsPanel } from "../components/LaunchAttemptsPanel";
import { LaunchRepairPanel } from "../components/LaunchRepairPanel";
import type { BuildResult, CopySpec, DependencyPreflightReport, LaunchDiagnosis, Loader } from "../lib/types";
import { loaderLabel } from "../lib/ui-meta";
import { isModsDir, resolveBuildCopyPlan } from "../lib/build-copy-plan";
import { buildEnvironmentBlockers, buildJavaAssessment, canStartBuild } from "../lib/build-gates";
import { t } from "../i18n";
import { formatSize } from "../lib/units";
import { JAVA_TABLE, requiredJavaFor } from "../lib/java";
import { modsDirOfInstanceRoot, normalizeDirPath } from "../lib/paths";
import { checkPath, invalidatePathCheck, wasPathWarningAccepted } from "../lib/path-check";
import {
  FLOWS,
  canGenerate,
  isCompleteScanFor,
  type FlowInput,
} from "../lib/flow";

const CLIENT_DIRS = new Set([
  "assets", "resourcepacks", "shaderpacks", "screenshots",
  "logs", "crash-reports", "pcl", "webcache", "saves",
]);

function SummaryLine({ children }: { children: React.ReactNode }) {
  return <p className="build-stage-summary">{children}</p>;
}

function BuildOptionGroup({ title, children }: { title: string; children: React.ReactNode }) {
  const id = useId();
  return (
    <div role="group" aria-labelledby={id} className="build-option-group">
      <h3 id={id} className="build-group-title">{title}</h3>
      {children}
    </div>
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
  required,
  selectedMajor,
}: {
  required: number | null;
  selectedMajor: number | null;
}) {
  return (
    <details className="build-inline-details text-meta">
      <summary className="font-medium text-ink">{t("build.javaTable.title")}</summary>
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

    </details>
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
  const intro = n === 1 && state === "current";
  return (
    <section id={`build-stage-${n}`} hidden={!isOpen} aria-labelledby={headingId} className="build-workspace-stage" data-intro={intro || undefined}>
      <header className="build-stage-heading build-phase-heading">
        <div className="build-phase-heading-main">
          <h2 id={headingId} tabIndex={-1} className={intro ? "workspace-entry-title" : "font-semibold text-ink"}>{title}</h2>
          {summary ?? (state === "pending" && lockedReason && <SummaryLine>{lockedReason}</SummaryLine>)}
        </div>
        {!intro && <span className="build-phase-state" data-state={state}>
          {state === "done" ? <CheckCircle2 size={14} aria-hidden /> :
            state === "pending" ? <Lock size={14} aria-hidden /> : null}
          {stateLabel}
        </span>}
      </header>
      <div className={clsx("build-stage-content", n > 1 && "build-stage-workflow")}>{children}</div>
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

function BuildRunTask({ failureDir, onRetry }: { failureDir: string | null; onRetry?: () => void }) {
  const workspaceActive = useContext(WorkspaceActiveContext);
  const task = useApp((s) => s.buildTask);
  const launchAttempt = useApp((s) => s.buildFailureAttempt);
  const cancelBuild = useApp((s) => s.cancelBuild);
  const openPathSafe = useApp((s) => s.openPathSafe);
  const active = task.status === "running" || task.status === "cancelling";
  if (!workspaceActive) return null;
  return <>
    <TaskBar task={task} title={t("task.buildTitle")} stageAsTitle
      onCancel={active ? () => void cancelBuild() : undefined} onRetry={onRetry} />
    {(failureDir || task.logPath) && (
      <div className="build-phase-actions">
        {failureDir && <Button size="sm" variant="ghost" icon={<FolderOpen size={12} aria-hidden />} onClick={() => void openPathSafe(failureDir)}>
          {t("build.openBatch")}
        </Button>}
        {task.logPath && (
          <Button size="sm" variant="ghost" icon={<FileText size={12} aria-hidden />} onClick={() => void openPathSafe(task.logPath!)}>
            {t("build.openInstallLog")}
          </Button>
        )}
      </div>
    )}
    {launchAttempt && <LaunchAttemptsPanel attempts={[launchAttempt]} onOpenPath={(path) => void openPathSafe(path)} />}
  </>;
}

function InstallNetworkCheck({ loader, gameVersion, loaderVersion, disabled }: {
  loader: Loader;
  gameVersion: string;
  loaderVersion: string | null;
  disabled: boolean;
}) {
  const [status, setStatus] = useState<{ kind: "ok" | "error"; text: string } | null>(null);
  const [checking, setChecking] = useState(false);
  const active = useRef(false);
  const inProgress = useRef(false);
  const hintId = useId();
  useEffect(() => {
    active.current = true;
    return () => { active.current = false; };
  }, []);

  async function check() {
    if (disabled || inProgress.current) return;
    inProgress.current = true;
    setChecking(true);
    setStatus(null);
    try {
      const result = await checkInstallNetwork(loader, gameVersion, loaderVersion);
      if (active.current) setStatus({ kind: "ok", text: t("build.installCheck.ok", { version: result.loader_version, url: result.artifact_url }) });
    } catch (error) {
      if (active.current) setStatus({ kind: "error", text: t("build.installCheck.error", {
        detail: formatUserError(error),
      }) });
    } finally {
      inProgress.current = false;
      if (active.current) setChecking(false);
    }
  }

  return (
    <div className="build-install-check">
      <div className="build-phase-row">
        <p id={hintId} className="build-stage-summary">{t("build.installCheck.hint")}</p>
        <Button size="sm" variant="secondary" aria-describedby={hintId} disabled={disabled || checking} loading={checking} onClick={() => void check()}>
          {checking ? t("build.installCheck.checking") : t("build.installCheck.action")}
        </Button>
      </div>
      <div role="status" aria-live="polite" aria-atomic="true">
        {status && <p className={clsx("build-stage-summary selectable", status.kind === "error" ? "text-danger" : "text-keep")}>{status.text}</p>}
      </div>
    </div>
  );
}

export function Build() {
  const workspaceActive = useContext(WorkspaceActiveContext);
  const clientInstance = useApp((s) => s.clientInstance);
  const probeClient = useApp((s) => s.probeClient);
  const clientSwitched = useApp((s) => s.clientSwitched);
  const dismissClientSwitched = useApp((s) => s.dismissClientSwitched);
  const javaRuntimes = useApp((s) => s.javaRuntimes);
  const findJava = useApp((s) => s.findJava);
  const inspectJava = useApp((s) => s.inspectJava);
  const javaLoading = useApp((s) => s.javaLoading);
  const buildStatus = useApp((s) => s.buildTask.status);
  const buildRetryable = useApp((s) => s.buildTask.retryable);
  const buildResult = useApp((s) => s.buildResult);
  const repairBusy = useApp((s) => Boolean(s.launchRepair?.busy));
  const hasRepairHistory = useApp((s) => s.launchRepair?.runId === s.buildResult?.run_id && Boolean(s.launchRepair?.view?.history.length));
  const buildError = useApp((s) => s.buildError);
  const failureDir = useApp((s) => s.buildFailureDir);
  const server = useApp((s) => s.config?.server);
  const savedOverrides = useApp((s) => s.config?.overrides);
  const startBuild = useApp((s) => s.startBuild);
  const openPathSafe = useApp((s) => s.openPathSafe);

  // javaPath 放在 store 里：探测实例后要按游戏版本自动挑一个 Java
  // 两边各存一份会出现「自动挑了但界面没变」
  const javaPath = useApp((s) => s.javaPath);
  const setJavaPath = useApp((s) => s.setJavaPath);
  const javaPickSeq = useRef(0);
  const iconPickSeq = useRef(0);
  const submittingBuild = useRef(false);
  const [checkingDependencies, setCheckingDependencies] = useState(false);
  const [preflightError, setPreflightError] = useState<{ intent: string; detail: string } | null>(null);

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
  const retryableScan = useApp((s) => s.scanTask.status === "failed" && s.scanTask.retryable);
  const building = useApp((s) => s.building);
  const importBusy = useApp((s) => s.importBusy);
  const importFailed = useApp((s) => s.importError !== null || s.importInstance.status === "failed");
  const [preflight, setPreflight] = useState<{
    intent: string;
    scan: typeof result;
    overrides: unknown;
    report: DependencyPreflightReport;
  } | null>(null);
  const [dependencyConfirmed, setDependencyConfirmed] = useState(false);
  const preflightEpoch = useRef(0);
  const preflightHeading = useRef<HTMLHeadingElement>(null);

  // `null` 表示「用户还没动过」，与「用户明确取消全部勾选」必须区分开
  // 曾经用 `[]` 同时表示这两件事，导致用户取消掉最后一个勾选后
  // 立刻被回退成推荐项——看起来像点击无效，也永远生不成不带配置目录的服务端
  const [copySelection, setCopySelection] = useState<
    { mode: "dirs" | "specs"; values: string[] } | { mode: "none" } | null
  >(null);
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
  // 服务端图标来源图片。为空表示不生成——刻意不内置默认图
  const [serverIcon, setServerIcon] = useState<string | null>(null);
  // 逃生舱：用户明确确认「就用这个低版本 Java 继续
  const [javaRiskAccepted, setJavaRiskAccepted] = useState(false);

  // 用户主动前进或回看时保持所选阶段，输入完成不会自动切走焦点。
  const [activeStep, setActiveStep] = useState<number | null>(null);
  const [pickingInstance, setPickingInstance] = useState(false);
  const instanceHintId = useId();
  const [importExpanded, setImportExpanded] = useState(() => Boolean(useApp.getState().importArchivePath));
  useEffect(() => { if (importBusy || importFailed) setImportExpanded(true); }, [importBusy, importFailed]);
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
  const resultHeading = useRef<HTMLHeadingElement>(null);
  const lastBuildFeedback = useRef({ building: false, result: null as BuildResult | null, status: "idle", failureDir: null as string | null });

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

  // 无论通过目录选择还是整合包导入切换实例，都复位与旧实例绑定的选项和风险确认。
  useEffect(() => {
    setJavaRiskAccepted(false);
    setCopySelection(null);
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

  useEffect(() => {
    const previous = lastBuildFeedback.current;
    lastBuildFeedback.current = { building, result: buildResult, status: buildStatus, failureDir };
    if (!workspaceActive || repairBusy) return;
    const newResult = buildResult && buildResult.run_id !== previous.result?.run_id;
    const newFailure = !buildResult && ((failureDir && failureDir !== previous.failureDir) ||
      (buildStatus !== previous.status && (buildStatus === "failed" || buildStatus === "cancelled")));
    if (!newResult && !newFailure && !(building && !previous.building && !buildResult)) return;
    const view = resultRef.current;
    if (!view) return;
    const active = view.ownerDocument.activeElement;
    const focusIsFree = active === view.ownerDocument.body || !active?.isConnected;
    if (!focusIsFree && !view.contains(active)) return;
    view.scrollIntoView({ block: "start" });
    if (newResult && focusIsFree) resultHeading.current?.focus({ preventScroll: true });
  }, [workspaceActive, building, buildResult, failureDir, buildStatus, repairBusy]);

  // 探测到实例后，按「用户明确选过的 → 设置页默认值 → 推荐项」逐级回落
  const configuredSpecs = server?.copy_specs;
  const configuredDirs = server?.copy_dirs;
  const instanceDirs = clientInstance?.dirs;
  const selectedWorldName = currentWorld?.selected ?? null;
  const copiesWorld = selectedWorldName !== null;
  const copySpecKeys = useMemo(() => copySelection?.mode === "none" ? [] : copySelection?.mode === "specs" ? copySelection.values : null, [copySelection]);
  const copyPlan = useMemo(() => resolveBuildCopyPlan(instanceDirs ?? [], configuredDirs, configuredSpecs,
    copySelection?.mode === "none" ? [] : copySelection?.mode === "dirs" ? copySelection.values : null,
    copySpecKeys, copiesWorld), [instanceDirs, configuredDirs, configuredSpecs, copySelection, copySpecKeys, copiesWorld]);
  const { selectableDirs, knownDirs, requestedDirs: requestedCopyDirs, copyDirs: effectiveCopyDirs, copySpecs: effectiveCopySpecs } = copyPlan;
  const effectiveCopyCount = copyPlan.advanced ? effectiveCopySpecs.length : effectiveCopyDirs.length;

  const effectiveZipAfter = zipAfter ?? server?.zip_after ?? false;
  const effectiveVerifyLaunch =
    acceptEula && (verifyLaunch ?? server?.verify_launch ?? false);
  // 开服检测默认关闭：它会真的跑一次服务端，属于「慢操作」，
  // 不该在用户没明确要求时拖慢每一次搭建
  const effectiveCheckLaunch = acceptEula && (checkLaunch ?? false);

  /* ── 逐步就绪判定 ── */

  const hasInstance = Boolean(clientInstance);
  const requiredJava = clientInstance?.required_java ?? null;
  const javaRecommendation = requiredJava ?? (clientInstance?.game_version ? requiredJavaFor(clientInstance.game_version) : null);
  const selectedRuntime = javaRuntimes.find((j) => j.path === javaPath) ?? null;
  const selectedMajor = selectedRuntime?.major ?? null;

  const { java32Bit, javaRisky } = buildJavaAssessment(requiredJava, selectedRuntime);

  const installationCapability = clientInstance?.loader_capabilities.auto_install;
  const loaderSupported = installationCapability === "supported";
  const loader = clientInstance?.loader;
  const gameVersion = clientInstance?.game_version?.trim() || null;
  const loaderVersion = clientInstance?.loader_version?.trim() || null;
  const installerMirror = server?.installer_mirror ?? true;

  /** 每个阻断原因一条，按优先级排列；空数组表示不阻。*/
  const blockers = buildEnvironmentBlockers(clientInstance, selectedRuntime, javaRiskAccepted).map((reason) => {
    switch (reason) {
      case "quilt": return t("build.loaderBlocked.quilt");
      case "unknownLoader": return t("build.loaderBlocked.unknown");
      case "java32": return t("build.java32Reason");
      case "javaVersion": return t("build.javaBlockReason", {
        version: clientInstance?.game_version ?? t("build.gameVersionUnknown"),
        required: requiredJava ?? 0,
        major: selectedMajor ?? 0,
      });
    }
  });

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
  const canBuild = canStartBuild({ flow: flowInput, building, importBusy, pickingInstance, javaLoading,
    environmentBlocked: blockers.length > 0, status: buildStatus, desktop: IN_TAURI });

  const sourceRoot = clientInstance?.root;
  const jvm = server?.jvm;
  const properties = server?.properties;
  const buildIntent = useMemo(() => {
    const platform = loader && gameVersion ? { loader, gameVersion, loaderVersion } : undefined;
    const request = sourceRoot && loader ? {
      clientRoot: sourceRoot, javaPath, worldName: selectedWorldName,
      copyDirs: effectiveCopyDirs, copySpecs: effectiveCopySpecs,
      verifyLaunch: effectiveVerifyLaunch, checkLaunch: effectiveCheckLaunch,
      zipAfter: effectiveZipAfter, zipOnly, serverIcon, acceptEula,
      acceptJavaRisk: javaRisky && javaRiskAccepted, acceptUnresolved, includeOptional,
    } satisfies Parameters<typeof startBuild>[0] : null;
    const input = { platform, request, loader, loaderVersion, selectedMajor, javaRiskAccepted,
      scanKey, selectedDir, overrides: savedOverrides, jvm, properties, installerMirror };
    return { ...input, key: JSON.stringify(input) };
  }, [sourceRoot, loader, gameVersion, loaderVersion, javaPath, selectedMajor,
    effectiveCopyDirs, effectiveCopySpecs, selectedWorldName, effectiveVerifyLaunch, effectiveCheckLaunch,
    effectiveZipAfter, zipOnly, serverIcon, acceptEula, javaRisky, javaRiskAccepted, scanKey, selectedDir,
    acceptUnresolved, includeOptional, savedOverrides, jvm, properties, installerMirror]);
  const buildIntentKey = buildIntent.key;
  const latestBuild = useRef({ key: buildIntentKey, canBuild });
  latestBuild.current = { key: buildIntentKey, canBuild };
  const currentPreflight = preflight?.intent === buildIntentKey && preflight.scan === result &&
    preflight.overrides === savedOverrides ? preflight : null;
  const needsDependencyConfirmation = Boolean(currentPreflight?.report.findings.length);
  const requiredOptionalFiles = currentPreflight?.report.required_optional_files ?? [];
  useEffect(() => {
    preflightEpoch.current++;
    setPreflight(null);
    setDependencyConfirmed(false);
    setPreflightError(null);
  }, [buildIntentKey, result, savedOverrides, scanning, importBusy]);

  const classificationReady = canGenerate(flowInput);
  const javaReady = Boolean(javaPath) && !javaLoading && (!javaRisky || javaRiskAccepted);
  const reachableStep = !hasInstance
    ? 1
    : !classificationReady
      ? 2
      : !javaReady
        ? 3
        : 5;
  const currentStep = Math.min(activeStep ?? Math.min(reachableStep, 4), reachableStep);
  const [reviewedIntent, setReviewedIntent] = useState<string | null>(null);

  useEffect(() => {
    if (workspaceActive && currentStep === 5 && currentPreflight?.report.findings.length) {
      preflightHeading.current?.focus();
    }
  }, [workspaceActive, currentStep, currentPreflight]);

  useEffect(() => {
    if (activeStep !== null && activeStep > reachableStep) {
      setActiveStep(reachableStep);
    }
  }, [activeStep, reachableStep]);

  const isExpanded = (n: number) => n === currentStep;
  function toggleStep(n: number) {
    if (n < 1 || n > reachableStep) return;
    if (n === 5) setReviewedIntent(buildIntentKey);
    setActiveStep(n);
  }
  const stageTitles = [
    t("build.section.pick"),
    t("build.section.classify"),
    t("build.section.java"),
    t("build.section.options"),
    t("build.section.generate"),
  ];
  const completed: Record<string, boolean> = {
    instance: hasInstance,
    classify: hasInstance && classificationReady,
    java: hasInstance && classificationReady && javaReady,
    options: reachableStep === 5 && (reviewedIntent === buildIntentKey || Boolean(buildResult)),
    generate: reachableStep === 5 && Boolean(buildResult) && !buildResult?.launch_failed,
  };
  const nextIncomplete = FLOWS.build.steps.findIndex((step) => !completed[step.id]);
  const stageSteps = FLOWS.build.steps.map((step, index) => ({
    id: step.id,
    title: stageTitles[index]!,
    state: (completed[step.id] ? "done" : index === nextIncomplete ? "current" : "pending") as StepState,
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
               : blockers[0] ?? (!IN_TAURI ? t("error.browserPreview")
                 : importBusy || building || pickingInstance ? t("task.running")
                   : t("build.workspace.stepHint"));

  const footerHint = currentStep === 1 ? t("build.guide.instance")
    : currentStep === 2 ? (scanning ? t("task.running") : t("build.guide.scan"))
      : currentStep === 3 ? t("build.guide.java")
        : currentStep === 4 ? t("build.guide.options") : undefined;

  /* ── 动作 ── */

  async function pickInstance() {
    if (!IN_TAURI || building || importBusy || pickingInstance || scanning) return;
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
    if (!IN_TAURI || !current.clientInstance || current.scanning || current.clearingResult || current.building || current.importBusy || pickingInstance) return;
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
    const { key: intent, request, platform } = buildIntent;
    if (!request || !canBuild || submittingBuild.current || pickingInstance) return;
    submittingBuild.current = true;
    setCheckingDependencies(true);
    setPreflightError(null);
    const scan = result;
    const overrides = savedOverrides;
    const instance = clientInstance;
    const epoch = preflightEpoch.current;
    const isCurrentIntent = () => {
      const current = useApp.getState();
      return mounted.current && preflightEpoch.current === epoch && latestBuild.current.canBuild && latestBuild.current.key === intent &&
        current.clientInstance === instance && current.selectedDir === buildIntent.selectedDir &&
        current.result === scan &&
        current.config?.overrides === overrides && current.config?.server === server &&
        !current.scanning && !current.building && !current.importBusy && !current.javaLoading &&
        current.javaPath === request.javaPath;
    };
    try {
      let dependencyToken: string | undefined;
      const previous = currentPreflight;
      if (previous && previous.report.findings.length > 0) {
        if (!dependencyConfirmed) return;
        dependencyToken = previous.report.token;
      } else {
        const report = await preflightDependencies(request.clientRoot, request.acceptUnresolved, request.includeOptional, platform).catch((error: unknown) => {
          if (isCurrentIntent()) setPreflightError({ intent, detail: formatUserError(error) });
          throw error;
        });
        if (!isCurrentIntent()) return;
        setPreflight({ intent, scan, overrides, report });
        setDependencyConfirmed(false);
        if (report.findings.length > 0) return;
        dependencyToken = report.token;
      }
      if (!isCurrentIntent()) return;
      setPreflight(null);
      setDependencyConfirmed(false);
      setCheckingDependencies(false);
      await startBuild({ ...request, dependencyPreflightToken: dependencyToken });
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
    buildStatus !== "idle" && buildStatus !== "success";

  const buildFailed = buildStatus === "failed";
  const showTaskRetry = buildFailed && !buildResult && buildRetryable && canBuild &&
    !checkingDependencies && !needsDependencyConfirmation;

  return (
    <BuildWorkspace
      steps={stageSteps}
      activeStep={currentStep}
      reachableStep={reachableStep}
      onSelect={toggleStep}
      blockedReason={navigationReason}
      showFooter={hasInstance}
      footerHint={footerHint}
      nextLabel={needsDependencyConfirmation && currentStep < 5 ? t("dependency.review")
        : currentStep === 4 ? t("build.nextGenerate") : undefined}
      nextStep={needsDependencyConfirmation && currentStep < 5 ? 5 : undefined}
      focusStageHeading={!needsDependencyConfirmation || currentStep === 5}
    >
        <PackDropHint />
        {/* 运行、失败与交付使用同一个可见反馈区。 */}
        <div ref={resultRef} className="build-status-stack scroll-mt-4">
          {buildResult && (
            <DonePanel
              result={buildResult}
              headingRef={resultHeading}
              hasRepairHistory={hasRepairHistory}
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
          {buildResult?.launch_failed && <LaunchRepairPanel key={buildResult.run_id} result={buildResult} />}
          {buildResult?.diagnosis && (
            <BuildDiagnosisDetails key={`diagnosis-${buildResult.run_id}`} diagnosis={buildResult.diagnosis} onOpenLog={openPathSafe} />
          )}
          {!!buildResult?.launch_attempts?.length && (
            <details className="build-inline-details text-meta" key={`attempts-${buildResult.run_id}`}>
              <summary>{t("launchAttempts.title")}</summary>
              <LaunchAttemptsPanel attempts={buildResult.launch_attempts} embedded onOpenPath={(path) => { void openPathSafe(path); }} />
            </details>
          )}

          <条件区块 show={taskVisible && !repairBusy && !hasRepairHistory && !buildResult}>
            <BuildRunTask failureDir={failureDir} onRetry={showTaskRetry ? () => { toggleStep(5); void doBuild(); } : undefined} />
          </条件区块>
          {building && buildStatus !== "running" && buildStatus !== "cancelling" && !repairBusy && (
            <p className="build-stage-summary" role="status">{t("build.guide.finishing")}</p>
          )}
        </div>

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
        {buildError && !buildFailed && (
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
          <WorkspaceEntry empty={!hasInstance}>
            <div className="build-instance-actions">
              {!hasInstance && <p id={instanceHintId} className="build-stage-summary">{t("build.workspace.chooseHint")}</p>}
              <Button
                variant={hasInstance ? "secondary" : "primary"}
                size={hasInstance ? "md" : "lg"}
                icon={<FolderOpen size={16} aria-hidden />}
                loading={pickingInstance}
                aria-busy={pickingInstance}
                aria-describedby={hasInstance ? undefined : instanceHintId}
                disabled={!IN_TAURI || building || scanning || importBusy || pickingInstance}
                disabledReason={!IN_TAURI ? t("error.browserPreview") : t("task.running")}
                onClick={() => void pickInstance()}
              >
                {t("build.workspace.browse")}
              </Button>
            </div>
          {clientInstance && (
            <>
              <dl className="build-result-facts build-instance-facts">
                <ResultFact label={t("build.workspace.directoryLabel")} value={clientInstance.root} mono wide />
                <ResultFact label={t("build.kv.loader")} value={[loaderLabel(clientInstance.loader), clientInstance.loader_version].filter(Boolean).join(" ")} />
                <ResultFact label={t("build.kv.gameVersion")} value={clientInstance.game_version ?? t("build.gameVersionUnknown")} mono />
                 <ResultFact label={t("build.kv.modCount")} value={clientInstance.mods_count === null ? t("dependency.unknown") : t("build.kv.modCountValue", { count: clientInstance.mods_count })} />
                {clientInstance.required_java && (
                  <ResultFact label={t("build.kv.requiredJava")} value={`Java ${clientInstance.required_java}`} mono />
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
          </WorkspaceEntry>
        </StepShell>

        <details className="build-instance-source-details" hidden={currentStep !== 1 && !importBusy && !importFailed}
          open={importExpanded || importBusy} onToggle={(event) => setImportExpanded(event.currentTarget.open)}>
          <summary className="build-guide-disclosure" aria-disabled={importBusy || undefined} onClick={(event) => { if (importBusy) event.preventDefault(); }}>
            <Package size={14} aria-hidden />
            {t("packImport.title")}
            <ChevronDown className="build-guide-chevron" size={14} aria-hidden />
          </summary>
          <PackImportPanel embedded />
        </details>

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
            <div className="build-phase-row build-workflow-panel">
              <div className="build-phase-copy">
                <p className="text-body leading-relaxed text-ink">
                  {t("build.section.classifyDesc")}
                </p>
                <p className="build-stage-summary selectable font-mono">
                  {t("build.classify.dirHint", { dir: modsDirOfInstanceRoot(clientInstance!.root) })}
                </p>
              </div>
              <Button
                variant={hasClassification || scanning || (selectedInstanceMods && retryableScan) ? "secondary" : "primary"}
                icon={<ScanPlay size={14} aria-hidden />}
                loading={scanning && selectedInstanceMods}
                disabled={scanning || clearingResult || building || importBusy || pickingInstance || !IN_TAURI}
                disabledReason={!IN_TAURI ? t("error.browserPreview") : t("task.running")}
                onClick={() => void scanInstanceMods()}
              >
                {instanceResult ? t("build.classify.rerun") : t("build.classify.run")}
              </Button>
            </div>

            {selectedInstanceMods && (
              <BuildScanTask onRetry={!scanning && !clearingResult && !building && !importBusy && !pickingInstance && IN_TAURI ? () => void scanInstanceMods() : undefined} />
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
              <div className="build-workflow-panel">
                <Checkbox checked={includeOptional} onChange={(keep) => setExcludedOptionalScan(keep ? null : scanKey)}
                  disabled={building} label={t("build.classify.includeOptional", { count: instanceResult?.summary.server_optional ?? 0 })}
                  hint={t("build.classify.optionalHint")} />
              </div>
            )}

            {hasClassification && instanceResult && !scanning && instanceResult.summary.unresolved > 0 && (
              <div className="build-stage-priority" data-tone={!acceptUnresolved ? "warning" : undefined}>
                <p className="build-stage-summary">{t("build.classify.pendingNote", { count: instanceResult.summary.unresolved })}</p>
                <Checkbox
                  checked={acceptUnresolved}
                  disabled={building || importBusy}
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
            {javaRecommendation !== null && <div className="build-stage-priority build-java-recommendation">
              <p className="font-semibold text-ink">{t("build.javaRecommended", { major: javaRecommendation })}</p>
              <p className="build-stage-summary">{t("build.javaRecommendedHint", { version: gameVersion ?? t("build.gameVersionUnknown") })}</p>
            </div>}
            <div className="build-phase-row build-java-toolbar">
              <p className="text-body leading-relaxed text-ink-muted">
                {t("build.section.javaDesc")}
              </p>
              <Button
                variant="secondary"
                icon={<RotateCcw size={12} aria-hidden />}
                loading={javaLoading}
                disabled={javaLoading || building}
                onClick={() => void findJava(true)}
              >
                {t("build.rescanJava")}
              </Button>
            </div>

            {javaRuntimes.length === 0 && !javaLoading && (
              <div className="build-workflow-panel">
                <p className="text-body font-semibold text-ink">
                  {t("build.noJava")}
                </p>
                <p className="mt-0.5 text-micro leading-relaxed text-ink-faint">
                  {t("build.javaEmptyFix")}
                </p>
              </div>
            )}

            {/*
              ── Java 选项：卡片里的行，单选 ──
              单选就用 `Radio`，不手写「小圆点 + 整行点击」——
              手写版本要么自己造选中标记（图标尺寸会脱离 12/14/20 三档），
              要么漏掉键盘与屏幕阅读器的语义。`Radio` 内部是原生
              `<input type="radio">`，整行可点、可 Tab、可空格。
              原来每一项还套一层 `Card`，于是「模块卡 → 小卡 → 每项一张卡」三层框。
            */}
            {javaRuntimes.length > 0 && <ul className="build-java-runtimes" aria-label={t("build.section.java")}>
            {javaRuntimes.map((j) => {
              const exact = j.arch !== "32" && requiredJava !== null && j.major === requiredJava;
              const tooLow = requiredJava !== null && j.major < requiredJava;
              const above = j.arch !== "32" && requiredJava !== null && j.major > requiredJava;

              return (
                <li key={j.path} data-selected={javaPath === j.path || undefined}>
                  <Radio
                    checked={javaPath === j.path}
                    disabled={building}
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
                </li>
              );
            })}
            </ul>}

            <div className="build-phase-row build-java-manual">
              <Button
                variant={javaPath || javaLoading ? "secondary" : "primary"}
                icon={<FolderOpen size={12} aria-hidden />}
                disabled={!IN_TAURI || building || javaLoading}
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
              <div className="build-risk-group">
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
                <div className="build-risk-confirmation">
                  <Checkbox
                    checked={javaRiskAccepted}
                    disabled={building}
                    onChange={setJavaRiskAccepted}
                    label={t("build.javaOverride.toggle")}
                    hint={t("build.javaOverride.hint")}
                  />
                </div>
              </div>
            )}
            <JavaVersionTable required={javaRecommendation} selectedMajor={selectedMajor} />
          </StepShell>
        )}

        {/* ════步骤 4：复制目。════*/}
        {clientInstance && (
          <StepShell
            n={4}
            isOpen={isExpanded(4)}
            title={t("build.section.options")}
            state={stepDirs}
            summary={copyPlan.advanced ? undefined : (
              <SummaryLine>
                {t("build.summary.dirs", { count: effectiveCopyCount })}
              </SummaryLine>
            )}
            lockedReason={t("build.locked.needJava")}
          >
            {!javaPath ? (
              <div className="px-4 py-2.5">
                <Callout tone="info" icon={<Lock size={12} aria-hidden />}>
                  {t("build.locked.needJava")}
                </Callout>
              </div>
            ) : (
              <BuildOptionGroup title={t("build.options.copyGroup")}>
                {copyPlan.advanced ? <>
                <p className="text-meta text-ink-muted">{t("build.copySpecs.hint")}</p>
                <div className="build-phase-row build-copy-toolbar">
                  <div className="build-phase-actions">
                    <Button size="sm" variant="secondary" onClick={() => setCopySelection(null)}>{t("build.dirs.selectAll")}</Button>
                    <Button size="sm" variant="ghost" onClick={() => setCopySelection({ mode: "none" })}>{t("build.dirs.clearAll")}</Button>
                  </div>
                  <span className="text-meta tabular-nums">{t("build.copySpecs.count", { count: effectiveCopyCount })}</span>
                </div>
                <ul className="build-copy-rules">
                  {copyPlan.rules.map(({ key, spec, selected, blocked }) => (
                    <li key={key} data-selected={selected || undefined}>
                      <Checkbox checked={selected} disabled={Boolean(blocked)}
                        label={describeCopyRoute(spec)}
                        hint={describeCopyFilters(spec)}
                        onChange={(checked) => {
                          const keys = copySpecKeys ?? copyPlan.rules.map((rule) => rule.key);
                          const values = checked ? Array.from(new Set([...keys, key])) : keys.filter((value) => value !== key);
                          setCopySelection(values.length ? { mode: "specs", values } : { mode: "none" });
                        }} />
                      {blocked && <p className="mt-1 text-meta text-ink-muted">{t(blocked === "world" ? "build.copySpecs.worldBlocked" : "build.copySpecs.managedBlocked")}</p>}
                    </li>
                  ))}
                </ul>
                </> : <>
                <p className="text-meta leading-relaxed text-ink-muted">
                  {t("build.section.dirsDesc")}
                </p>

                {/* 全。/ 全部不。+ 计数。全部不选是**明确的选择**。                    不能把它当成「还没动过」而回落到推荐项。*/}
                <div className="build-phase-row build-copy-toolbar">
                  <div className="build-phase-actions">
                    <Button
                      size="sm"
                      variant="secondary"
                      onClick={() => setCopySelection({ mode: "dirs", values: knownDirs })}
                    >
                      {t("build.dirs.selectAll")}
                    </Button>
                    <Button
                      size="sm"
                      variant="ghost"
                      onClick={() => setCopySelection({ mode: "none" })}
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
                    <div key={d.name} data-selected={effectiveCopyDirs.includes(d.name) || undefined}>
                      <Checkbox
                        checked={effectiveCopyDirs.includes(d.name)}
                        disabled={d.loader_managed || isModsDir(d.name) || (currentWorld?.selected != null && d.name.toLowerCase() === "saves")}
                        onChange={(v) => {
                          const values = v ? [...requestedCopyDirs, d.name] : requestedCopyDirs.filter((x) => x !== d.name);
                          setCopySelection(values.length ? { mode: "dirs", values } : { mode: "none" });
                        }}
                        label={
                          <span className="flex min-w-0 flex-wrap items-center gap-1.5">
                              <span className="min-w-0 wrap-anywhere font-mono">{d.name}</span>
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
                </>}
              </BuildOptionGroup>
            )}

            <div className="build-phase-row build-workflow-panel">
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
            <div className="build-workflow-panel build-phase-row">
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
                  variant="secondary"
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

            <BuildOptionGroup title={t("build.options.outputGroup")}>
              <div className="build-switch-list">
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
              </div>
            </BuildOptionGroup>
            <BuildOptionGroup title={t("build.options.launchGroup")}>
              <div className="build-switch-list">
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
            </BuildOptionGroup>
            <div className="build-embedded-settings">
              <ServerSettings />
            </div>
          </StepShell>
        )}

        {/* ════执行。════            与步骤卡一样带左侧留白（`pl-9`），让「开始搭建」按钮与上面。            步骤轴对齐——它是这条路径的终点，不该突然缩回左边。            本身不套卡片：按钮本身就是最强的视觉元素，再包一层框反而弱化它。*/}
        {clientInstance && (
          <StepShell
            n={5}
            isOpen={isExpanded(5)}
            title={t("build.section.generate")}
            state={stepGenerate}
            summary={<SummaryLine>{t("build.section.outDesc")}</SummaryLine>}
          >
          <div className="build-execution-stack">
            <section aria-label={t("build.plan.title")} className="build-plan build-option-group">
              <h3 className="build-group-title">{t("build.plan.title")}</h3>
              <dl className="build-result-facts build-plan-facts">
                <ResultFact label={t("build.kv.gameVersion")} value={gameVersion ?? t("build.gameVersionUnknown")} />
                <ResultFact label={t("build.kv.loader")} value={t("build.plan.loaderVersion", {
                  loader: loaderLabel(clientInstance.loader), version: loaderVersion ?? t("build.plan.resolveAtInstall"),
                })} />
                <ResultFact label="Java" value={selectedRuntime ? t("build.plan.javaVersion", { version: selectedRuntime.version }) : javaPath || t("build.needJava")} />
                {hasClassification && instanceResult && (
                  <>
                    <ResultFact label={t("build.plan.requiredMods")} value={t("build.plan.modCount", { count: instanceResult.summary.both_sides })} />
                    <ResultFact label={t("build.plan.optionalMods")} value={includeOptional
                      ? t("build.plan.modCount", { count: instanceResult.summary.server_optional ?? 0 })
                      : t("build.plan.optionalByDependency")} />
                    <ResultFact label={t("build.plan.pendingMods")} value={t("build.plan.modCount", { count: acceptUnresolved ? instanceResult.summary.unresolved : 0 })} />
                    {currentPreflight && <ResultFact label={t("build.plan.checkedCandidates")} value={t("build.plan.modCount", { count: currentPreflight.report.checked_mods })} />}
                  </>
                )}
                <ResultFact label={t("build.plan.output")} value={zipOnly ? t("build.plan.zipOnly") : effectiveZipAfter ? t("build.plan.directoryAndZip") : t("build.plan.directory")} />
                <ResultFact label={t("build.plan.download")} value={installerMirror ? t("build.plan.mirrorFirst") : t("build.plan.officialOnly")} />
                <ResultFact label={t("build.plan.launch")} value={effectiveVerifyLaunch || effectiveCheckLaunch
                  ? t(effectiveCheckLaunch && effectiveVerifyLaunch ? "build.plan.verifyAndCheck" : effectiveCheckLaunch ? "build.checkLaunch" : "build.verifyLaunch")
                   : t("build.plan.willNotLaunch")} />
              </dl>
              {(effectiveVerifyLaunch || effectiveCheckLaunch) && <Callout tone="warning">{t("build.plan.usesFormalListening")}</Callout>}
              <details className="build-inline-details text-meta">
                <summary>{t("build.plan.more")}</summary>
                <dl className="build-result-facts">
                  <ResultFact label={t("build.plan.javaPath")} value={javaPath || t("build.needJava")} mono wide />
                   <ResultFact label={t(copyPlan.advanced ? "build.copySpecs.title" : "build.plan.copyDirs")}
                     value={copyPlan.advanced && effectiveCopyCount > 0
                       ? t("build.copySpecs.count", { count: effectiveCopyCount })
                       : effectiveCopyDirs.join("、") || t("build.plan.noCopyDirs")} wide />
                  <ResultFact label={t("build.world.label")} value={currentWorld?.selected ?? t("build.world.none")} />
                  <ResultFact label={t("build.plan.eula")} value={acceptEula ? t("build.plan.writeEula") : t("build.plan.noEula")} />
                  <ResultFact label={t("build.plan.icon")} value={serverIcon || t("build.plan.noIcon")} />
                   {jvm && <ResultFact label={t("build.plan.heap")} value={t("build.plan.heapRange", { min: jvm.xms, max: jvm.xmx })} />}
                   {properties && <ResultFact label={t("build.plan.port")} value={String(properties.port)} />}
                 </dl>
                 {copyPlan.rules.some((rule) => rule.selected || rule.blocked) && <ul className="mt-2 space-y-1 break-all text-meta text-ink-muted" aria-label={t("build.copySpecs.title")}>
                   {copyPlan.rules.filter((rule) => rule.selected || rule.blocked).map(({ key, spec, blocked }) => <li key={key}>
                     <span className="font-medium text-ink">{describeCopyRoute(spec)}</span>{" · "}{describeCopyFilters(spec)}
                     {blocked && <p>{t(blocked === "world" ? "build.copySpecs.worldBlocked" : "build.copySpecs.managedBlocked")}</p>}
                   </li>)}
                 </ul>}
              </details>
              {requiredOptionalFiles.length > 0 && (
                <details className="build-inline-details text-meta">
                  <summary>{t("dependency.optionalRetained", { count: requiredOptionalFiles.length })}</summary>
                  <ul className="mt-2 space-y-1 break-all font-mono text-micro text-ink-muted">
                    {requiredOptionalFiles.map((name) => <li key={name}>{name}</li>)}
                  </ul>
                </details>
              )}
            </section>

            {needsDependencyConfirmation && currentPreflight && !building && (
              <DependencyPreflightPanel
                key={currentPreflight.report.token}
                report={currentPreflight.report}
                confirmed={dependencyConfirmed}
                disabled={!canBuild}
                checking={checkingDependencies}
                onConfirmChange={setDependencyConfirmed}
                onContinue={() => void doBuild()}
                headingRef={preflightHeading}
              />
            )}

            {!needsDependencyConfirmation && !building && !showTaskRetry && (
              <div className="build-stage-priority build-submit-panel" data-tone={!canBuild || preflightError?.intent === buildIntentKey ? "warning" : undefined}>
                {(checkingDependencies || preflightError?.intent === buildIntentKey || !canBuild || !buildResult) && <div className="build-submit-copy">
                {currentStep === 5 && checkingDependencies && (
                <p role="status" className="build-stage-summary">{t("build.guide.checkingDependencies")}</p>
                )}
                {preflightError?.intent === buildIntentKey && (
                  <p role="alert" className="build-stage-summary text-danger">
                    {t("build.guide.preflightError", { detail: preflightError.detail })}
                  </p>
                )}
                {!checkingDependencies && <p className="build-stage-summary">
                  {!canBuild ? navigationReason : !buildResult ? t("build.guide.generate") : null}
                </p>}
                </div>}
                <Button
                  variant={buildResult ? "secondary" : "primary"}
                  size="lg"
                  icon={buildResult ? <RotateCcw size={14} aria-hidden /> : <Server size={14} aria-hidden />}
                  disabled={!canBuild || checkingDependencies}
                  loading={checkingDependencies}
                  disabledReason={navigationReason}
                  onClick={() => void doBuild()}
                >
                  {t(buildResult ? "build.guide.rebuild" : "build.start")}
                </Button>
              </div>
            )}

            {workspaceActive && currentStep === 5 && loader && gameVersion && loaderSupported && IN_TAURI && !building && (
              <details className="build-inline-details text-meta" key={JSON.stringify([clientInstance.root, loader, gameVersion, loaderVersion])}>
                <summary>{t("build.guide.network")}</summary>
                <InstallNetworkCheck loader={loader} gameVersion={gameVersion} loaderVersion={loaderVersion}
                  disabled={importBusy || checkingDependencies} />
              </details>
            )}
          </div>
          </StepShell>
        )}
    </BuildWorkspace>
  );

}

/* ───────────────────────── 构建完成 ───────────────────────── */

function BuildDiagnosisDetails({ diagnosis, onOpenLog }: {
  diagnosis: LaunchDiagnosis;
  onOpenLog: (path: string) => Promise<boolean>;
}) {
  const details = useRef<HTMLDetailsElement>(null);
  const summary = useRef<HTMLElement>(null);
  return (
    <details ref={details} className="build-inline-details build-diagnosis-disclosure text-meta">
      <summary ref={summary}>{t("diag.openDiagnosis")}</summary>
      <LaunchDiagnosisPanel
        diagnosis={diagnosis}
        onOpenLog={() => { if (diagnosis.log_path) void onOpenLog(diagnosis.log_path); }}
        onDismiss={() => {
          if (details.current) details.current.open = false;
          summary.current?.focus();
        }}
      />
    </details>
  );
}

/** 首先呈现本次产物与验证结论，排障细节可按需展开。 */
function DonePanel({
  result,
  headingRef,
  hasRepairHistory,
  onOpenDir,
  onOpenLog,
  onOpenInstallLog,
  onOpenZip,
}: {
  result: BuildResult;
  headingRef: React.Ref<HTMLHeadingElement>;
  hasRepairHistory: boolean;
  onOpenDir: () => void;
  onOpenLog: () => void;
  onOpenInstallLog: () => void;
  onOpenZip: () => void;
}) {
  // 结果只依赖本次回执，不受工作区表单调整影响。
  const launchWasAttempted = result.launch_failed || Boolean(result.launch_log || result.launch_attempts?.length);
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
    <section className="build-finish" data-launch={launchTone} aria-label={t("build.section.done")}>
      <header className="build-phase-heading">
        <div className="build-finish-heading build-phase-heading-main">
          {result.launch_failed
            ? <AlertTriangle size={18} className="shrink-0 text-unsure" aria-hidden />
            : <CheckCircle2 size={18} className="shrink-0 text-keep" aria-hidden />}
          <div className="min-w-0">
            <h2 ref={headingRef} tabIndex={-1} className="text-title font-semibold text-ink">{t("build.doneTitle")}</h2>
            {result.launch_failed && <p className="build-stage-summary">{t("build.guide.launchFailed")}</p>}
            {result.launch_failed && result.diagnosis && <p className="build-stage-summary">{result.diagnosis.summary}</p>}
            {hasRepairHistory && <p className="build-stage-summary">{t("repair.initialResult")}</p>}
          </div>
        </div>
        <div className="flex flex-wrap items-center gap-2 text-meta text-ink-muted">
          {t("build.kv.launchVerified")}
          <Badge tone={launchTone}>{launchLabel}</Badge>
        </div>
      </header>

      <div className="build-phase-actions build-finish-actions">
        <Button
          size="sm"
          variant={result.zip_path || result.launch_failed ? "secondary" : "primary"}
          icon={<FolderOpen size={12} aria-hidden />}
          onClick={onOpenDir}
        >
          {t("build.openDir")}
        </Button>
        {result.zip_path && (
          <Button
            size="sm"
            variant={result.launch_failed ? "secondary" : "primary"}
            icon={<Package size={12} aria-hidden />}
            onClick={onOpenZip}
          >
            {t("build.openZip")}
          </Button>
        )}
        {result.launch_log && (
          <Button
            size="sm"
            variant={result.launch_failed ? "secondary" : "ghost"}
            icon={<FileText size={12} aria-hidden />}
            onClick={onOpenLog}
          >
            {t("build.openLaunchLog")}
          </Button>
        )}
        {result.install_log && (
          <Button size="sm" variant="ghost" icon={<FileText size={12} aria-hidden />} onClick={onOpenInstallLog}>
            {t("build.openInstallLog")}
          </Button>
        )}
      </div>
      <dl className="build-result-facts build-finish-facts">
        <ResultFact label={t("build.kv.copiedMods")} value={t("build.copiedModsValue", { count: result.copied_mods })} />
        <ResultFact label={t("build.kv.copiedConfigs")} value={t("build.copiedConfigsValue", { count: result.copied_configs })} />
        {result.included_unresolved != null && (
          <ResultFact label={t("build.kv.pendingPolicy")} value={result.included_unresolved === 0
            ? t("build.pendingNone") : t("build.pendingIncluded", { count: result.included_unresolved })} />
        )}
        <ResultFact label={t("build.kv.outDir")} value={result.out_dir} mono wide />
        {result.zip_path && <ResultFact label={t("build.kv.zip")} value={result.zip_path} mono wide />}
        {result.launch_log && <ResultFact label={t("build.kv.launchLog")} value={result.launch_log} mono wide />}
      </dl>
      {result.warnings.length > 0 && (
        <ul className="build-phase-block space-y-1">
          {result.warnings.map((warning, index) => (
            <li key={`${index}:${warning}`} className="flex items-start gap-1.5 text-meta leading-relaxed text-unsure">
              <AlertTriangle size={12} className="mt-0.5 shrink-0" aria-hidden />
              <span className="min-w-0 wrap-anywhere">{warning}</span>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

function describeCopyRoute(spec: CopySpec): string {
  return t("build.copySpecs.route", { source: spec.source || t("build.copySpecs.root"),
    target: spec.destination.trim() || spec.source || t("build.copySpecs.root") });
}

function describeCopyFilters(spec: CopySpec): string {
  return t("build.copySpecs.filters", { include: spec.include.map((item) => JSON.stringify(item)).join("、") || t("build.copySpecs.all"),
    exclude: spec.exclude.map((item) => JSON.stringify(item)).join("、") || t("build.copySpecs.none"),
    scope: t(spec.recursive ? "build.copySpecs.recursive" : "build.copySpecs.topOnly") });
}

function ResultFact({ label, value, mono, wide }: { label: string; value: string; mono?: boolean; wide?: boolean }) {
  return (
    <div className={wide ? "build-result-fact-wide" : undefined}>
      <dt>{label}</dt>
      <dd className={clsx("selectable", mono && "font-mono")}>{value}</dd>
    </div>
  );
}
