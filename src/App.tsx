/**
 * 应用入口。
 *
 * 布局是固定侧栏、顶部标题区和工作区。侧栏负责模块导航，工作区内保留独立步骤和滚动位置。
 *
 * 这里还承担三件「全应用只有一处能做对」的事：
 * 1. 配置的一次性初始化（必须只跑一次，StrictMode 下会跑两遍）；
 * 2. **关闭窗口前把配置冲干净**——否则改完设置立刻关窗会丢；
 * 3. 通知条与拖放目录的全局挂载点。
 */

import { lazy, memo, Suspense, useCallback, useEffect, useRef, useState, type ComponentType } from "react";
import { AnimatePresence, motion, useReducedMotion } from "motion/react";
import { RotateCcw } from "lucide-react";
import { startVisualLifecycle } from "./lib/visual-lifecycle";
import { Sidebar } from "./components/Sidebar";
import { TopBar } from "./components/TopBar";
import { TitleBar } from "./components/TitleBar";
import { Wizard } from "./components/Wizard";
import { PathCheckDialog } from "./components/PathCheckDialog";
import { checkPath, invalidatePathCheck } from "./lib/path-check";
import { decideDroppedPaths } from "./lib/drop-path";
import { DataLocationNotice } from "./components/DataLocationNotice";
import { WorkspaceHost } from "./components/WorkspaceHost";
import { RenderErrorBoundary } from "./components/RenderErrorBoundary";
import { ClassifyWorkspace } from "./components/ClassifyWorkspace";
import { 时长, 缓动 } from "./lib/motion";
import { clearConfigSaveError, pendingSaveState, useApp } from "./store/app";
import { Button, Callout } from "./components/ui";
import { AppNotices } from "./components/AppNotices";
import { IN_TAURI, copyToClipboard, finishWindowClose, formatUserError, getAppInfo, initStatus, retryInit, probePath, windowVisualState, type InitStatus } from "./lib/bridge";
import { t } from "./i18n";
import { waitForBuildShutdown } from "./store/build-shutdown";
import { setAppClosing } from "./lib/task-admission";

type LoadWorkspace = () => Promise<{ default: ComponentType }>;
const loadBuild = () => import("./pages/Build").then((module) => ({ default: module.Build }));
const loadSettings = () => import("./pages/Settings").then((module) => ({ default: module.Settings }));

export default function App({ loadBuildPage = loadBuild }: { loadBuildPage?: LoadWorkspace } = {}) {
  const module = useApp((s) => s.module);
  const init = useApp((s) => s.init);
  const scanError = useApp((s) => s.scanError);
  const scanning = useApp((s) => s.scanning);
  const building = useApp((s) => s.building);
  const configError = useApp((s) => s.configError);
  const startupLoggingWarning = useApp((s) => s.appInfo?.logging_warning);
  const loggingWarning = useLoggingWarning(startupLoggingWarning);
  const showWizard = useApp((s) => s.showWizard);
  const loadingConfig = useApp((s) => s.loadingConfig);
  const initialLoadSettled = useRef(!loadingConfig);
  if (!loadingConfig) initialLoadSettled.current = true;
  const showInitialLoading = !initialLoadSettled.current;
  const [noticeSettled, setNoticeSettled] = useState(!IN_TAURI);
  const finishDataNotice = useCallback(() => setNoticeSettled(true), []);

  // 只初始化一次。
  //
  // StrictMode 下 effect 会跑两遍：`init()` 里有两次 IPC（读配置 + 读上次结果）
  // 加一次后台读图，跑两遍既浪费也可能让「恢复上次结果」与「切换主题」交错。
  // 用一个模块级标志挡住第二次，比把 `init` 改成幂等更直接。
  const initedRef = useRef(false);
  useEffect(() => {
    if (initedRef.current) return;
    initedRef.current = true;
    void init();
  }, [init]);

  // ⚠ 这两个 hook 都**返回 JSX**（关闭拦截弹窗、拖放覆盖层），
  // 必须接住并渲染。曾经写成裸调用，返回值被丢弃，于是
  // 「关闭窗口时配置保存失败」这条最需要提示的路径变成
  // 「点叉号没反应、窗口关不掉、屏幕上一句话都没有」，
  // 拖放覆盖层也永远不显示。
  const closeGuard = useCloseGuard();
  const dragDropLayer = useDragDrop();
  useEffect(() => startVisualLifecycle({
    getWindow: IN_TAURI ? async () => {
      const { getCurrentWindow } = await import("@tauri-apps/api/window");
      return getCurrentWindow();
    } : undefined,
    // 合并成一条 IPC：这条兜底检查是常驻的，每秒两次和每秒一次差别在长期。
    queryState: IN_TAURI ? () => windowVisualState() : undefined,
    onResume: () => { void useApp.getState().refreshBackground(); },
  }), []);
  useInitStatus();

  return (
    <>
      <PathCheckDialog />
      {/* 背景图层：固定在最底下，不进任何布局。没有背景时整层不可见。
          z 轴顺序（自下而上）：
            .bg-layer  0  图片本体 + 压暗（唯一的遮罩）
            .app-frame 1  主面板（压在背景之上）

          ⚠ 第十四轮删掉了 `.bg-mask` / `.bg-noise` / `.glow-layer` 三个 div：
          它们分别早就被置为 `opacity: 0` 与「只影响边缘」，留着只会多三次
          合成、并在阅读 DOM 时让人误以为界面还有几层遮罩。
          背景图现在**只有一层压暗**，其余全交给主面板自己的底色。 */}
      <div className="bg-layer" aria-hidden />

      {/* 窗口在初始配置与首屏就绪后显示，外壳不再从透明和位移状态重播入场。 */}
      <div className="app-frame">
        {/*
          ── 主面板：标题栏 + 侧栏 + 内容区 ──
          标题栏在主面板**内部**（第十三轮变更）。

          ⚠ 为什么必须放进来：原来它在 `.app-shell` 外面，是全透明的，
          于是窗口最上方那 36px 是一条没有任何底色的透明带，壁纸直接露出来，
          它下面才是圆角面板的顶边。两者之间没有过渡，读起来像
          「面板上方悬空浮着三个窗口按钮」。

          放进来之后标题栏拿到面板底色，文字对比度恒定，不再依赖壁纸明暗；
          面板的四条圆角也从窗口顶部开始，形状完整。

          它的实色底、圆角、投影、overflow 全部在 `.app-shell` 里定义
          （见 styles.css），这里只负责 flex 布局。
          不要在 tsx 上加 `bg-*` / `rounded-*` —— 那会与 CSS 争同一属性。
        */}
        <div className="app-shell flex min-h-0 flex-1 flex-col">
          <TitleBar onClose={closeGuard.requestClose} />

          <div className="flex min-h-0 flex-1">
            <Sidebar />

            <div className="flex min-w-0 flex-1 flex-col" data-workspace-module={module}>
              <TopBar />

              {/*
                ── 内容区：唯一负责留白的地方 ──
                三条全局提示（浏览器预览 / 扫描错误 / 配置错误）从「各自
                `px-5 pt-3`」改成统一在 `.page-pad` 容器里纵向排列，
                与下面的页面共用同一条左右对齐线。
                原来三处各自写 padding，窗口一窄就和页面内容错开。
              */}
              <main className="flex min-h-0 flex-1 flex-col overflow-hidden">
                {(!IN_TAURI || scanError || loggingWarning || scanning || building || (configError && IN_TAURI)) && (
                  <div className="page-pad shrink-0 space-y-2 pb-0">
                    {!IN_TAURI && (
                      <Callout tone="warning">{t("error.browserPreview")}</Callout>
                    )}
                    {scanning && <Callout tone="warning"><span role="status">{t("task.warning.scanRunning")}</span></Callout>}
                    {building && <Callout tone="warning"><span role="status">{t("task.warning.buildRunning")}</span></Callout>}
                    {scanError && <Callout tone="danger">{scanError}</Callout>}
                    {loggingWarning && (
                      <Callout tone="warning" className="break-words"><span role="status">{t("error.loggingUnavailable", { detail: loggingWarning })}</span></Callout>
                    )}
                    {configError && IN_TAURI && (
                      <Callout tone="warning">
                        <div className="flex flex-wrap items-center gap-2">
                          <span className="min-w-0">
                            {t("error.configIo", { detail: configError })}
                          </span>
                          {/*
                            ⚠ 必须有重试入口。
                            配置读取失败时，各页面（输出页、四个设置子页）
                            都会停在「加载中」——它们只判断 `!config`。
                            没有这个按钮，用户唯一的出路是重启应用，
                            而重启大概率还是失败（配置文件还是坏的）。
                            这里给他一个「修好之后不用重启」的路径。
                          */}
                          <Button
                            size="sm"
                            variant="ghost"
                            icon={<RotateCcw size={12} />}
                            onClick={() => void init()}
                          >
                            {t("common.retry")}
                          </Button>
                        </div>
                      </Callout>
                    )}
                  </div>
                )}

                {showInitialLoading ? (
                  <LoadingSkeleton />
                ) : (
                  /* 分类、生成保持挂载；设置分区只对进入的内容做短淡入。 */
                  <>
                    <WorkspaceHost active={module === "build"}>
                      <LazyWorkspace load={loadBuildPage} context="generation" />
                    </WorkspaceHost>
                     <ClassificationWorkspaceHost active={module === "classify"} />
                     {module === "settings" && <SettingsWorkspace />}
                  </>
                )}
              </main>
            </div>

            {/* 引导覆盖层 */}
            {showWizard && !loadingConfig && noticeSettled && <Wizard />}

            {/* 首次启动：告知数据放在哪。
                ⚠ 必须在 `loadingConfig` 结束后才显示——它要读配置目录
                才拿得到真实占用；抢在配置加载前弹会显示 0 字节。 */}
            {!loadingConfig && <DataLocationNotice onSettled={finishDataNotice} />}

            {/* 通知条：右下角。挂在这里而不是各页面里，
                这样切模块时已有的通知不会被连带卸载 */}
            <AppNotices />

            {/* 拖放覆盖层：拖文件夹进窗口时显示的那一圈虚线框。
                由 `useDragDrop()` 返回，必须在这里渲染。 */}
            {dragDropLayer}
          </div>
        </div>
      </div>

      {/* 关闭拦截弹窗：保存失败时让用户决定「重试 / 不保存直接关」。
          由 `useCloseGuard()` 返回，必须在这里渲染——
          丢掉它等于把「窗口关不掉且没有任何提示」做成默认行为。 */}
      {closeGuard.dialog}
      {closeGuard.warning}
      <TaskWarningDialog />
    </>
  );
}

const ClassificationWorkspaceHost = memo(function ClassificationWorkspaceHost({ active }: { active: boolean }) {
  const classifyTab = useApp((s) => s.classifyTab);
  return <WorkspaceHost active={active}><ClassifyWorkspace tab={classifyTab} /></WorkspaceHost>;
});

function SettingsWorkspace() {
  const settingsTab = useApp((s) => s.settingsTab);
  return <ViewFade viewKey={`settings:${settingsTab}`}><LazyWorkspace load={loadSettings} context="settings" /></ViewFade>;
}

const LazyWorkspace = memo(function LazyWorkspace({ load, context }: { load: LoadWorkspace; context: "generation" | "settings" }) {
  const [attempt, setAttempt] = useState(() => ({ Page: lazy(load), key: 0 }));
  const { Page, key } = attempt;
  return (
    <RenderErrorBoundary key={key} context={context} fallback={(error) => (
      <WorkspaceFailure error={error} retry={() => setAttempt({ Page: lazy(load), key: key + 1 })} />
    )}>
      <Suspense fallback={<LoadingSkeleton />}><Page /></Suspense>
    </RenderErrorBoundary>
  );
});

function WorkspaceFailure({ error, retry }: { error: unknown; retry: () => void }) {
  const notify = useApp((s) => s.notify);
  const diagnostic = error instanceof Error ? error.stack ?? error.message : String(error);
  const copyDiagnostic = async () => {
    try {
      if (IN_TAURI) await copyToClipboard(diagnostic);
      else await navigator.clipboard.writeText(diagnostic);
      notify.success(t("notice.workspaceDiagnosticCopied"));
    } catch (error) {
      notify.error(t("notice.copyFailed", { detail: formatUserError(error) }));
    }
  };
  return (
    <div className="page-pad">
      <Callout tone="danger">
        <p role="alert">{t("error.workspaceFailed")}</p>
        <div className="mt-2 flex flex-wrap gap-2">
          <Button size="sm" onClick={retry}>{t("common.retry")}</Button>
          <Button size="sm" variant="ghost" onClick={() => void copyDiagnostic()}>{t("error.copyWorkspaceDiagnostic")}</Button>
        </div>
      </Callout>
    </div>
  );
}

export function TaskWarningDialog() {
  const warning = useApp((s) => s.taskWarnings[0]);
  const acknowledge = useApp((s) => s.acknowledgeTaskWarning);
  const dialogRef = useRef<HTMLDivElement>(null);
  const focusButton = () => dialogRef.current?.querySelector<HTMLButtonElement>("button")?.focus();
  useEffect(() => {
    if (!warning) return;
    const previous = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    if (!document.querySelector("[data-close-guard]")) focusButton();
    const onKey = (event: KeyboardEvent) => {
      if (document.querySelector("[data-close-guard]")) return;
      if (event.key === "Escape" || event.key === "Tab") {
        event.preventDefault();
        event.stopImmediatePropagation();
        if (event.key === "Tab") focusButton();
      }
    };
    const onFocus = (event: FocusEvent) => {
      if (document.querySelector("[data-close-guard]")) return;
      if (!dialogRef.current?.contains(event.target as Node)) focusButton();
    };
    document.addEventListener("keydown", onKey, true);
    document.addEventListener("focusin", onFocus, true);
    return () => {
      document.removeEventListener("keydown", onKey, true);
      document.removeEventListener("focusin", onFocus, true);
      if (!document.querySelector("[data-close-guard]")) previous?.focus();
    };
  }, [warning]);
  if (!warning) return null;
  const title = warning.outcome === "cancelFailed" ? t("task.warning.cancelFailedTitle")
    : warning.outcome === "cancelled" ? t(warning.kind === "scan" ? "task.warning.scanCancelledTitle" : "task.warning.buildCancelledTitle")
      : t(warning.kind === "scan" ? "task.warning.scanTitle" : "task.warning.buildTitle");
  const message = warning.outcome === "cancelFailed" ? t("task.warning.cancelFailedMessage")
    : warning.outcome === "cancelled" ? t(warning.kind === "scan" ? "task.warning.scanCancelledMessage" : "task.warning.buildCancelledMessage")
      : t(warning.kind === "scan" ? "task.warning.scanMessage" : "task.warning.buildMessage");
  return (
    <div className="ui-dialog-overlay fixed inset-0 z-[110]" role="presentation">
      <div ref={dialogRef} role="alertdialog" aria-modal="true" aria-labelledby="task-warning-title" aria-describedby="task-warning-message" className="surface-card ui-dialog-panel">
        <h2 id="task-warning-title" className="text-title font-semibold text-ink">{title}</h2>
        <p id="task-warning-message" className="mt-3 whitespace-pre-wrap break-words text-meta text-ink-muted">{message} {warning.detail}</p>
        <div className="ui-dialog-actions"><Button variant="primary" onClick={acknowledge}>{t("task.warning.confirm")}</Button></div>
      </div>
    </div>
  );
}

/** 新视图即时接替旧视图，只做短淡入，不等待退出或叠放两份页面。 */
function ViewFade({
  viewKey,
  children,
}: {
  viewKey: string;
  children: React.ReactNode;
}) {
  const reduce = useReducedMotion();
  const mounted = useRef(false);
  useEffect(() => { mounted.current = true; }, []);

  return (
    <motion.div
      key={viewKey}
      data-view={viewKey}
      className="flex min-h-0 flex-1 flex-col"
      initial={reduce || !mounted.current ? false : { opacity: 0 }}
      animate={{ opacity: 1 }}
      transition={{ duration: reduce ? 0 : 时长.fast, ease: 缓动.进入 }}
    >
      {children}
    </motion.div>
  );
}

/** 读取日志设施的独立健康告警。 */
function useLoggingWarning(startupWarning: string | null | undefined) {
  const [latest, setLatest] = useState<string | null>(null);
  useEffect(() => {
    if (!IN_TAURI) return;
    let disposed = false;
    let inFlight = false;
    async function readWarning() {
      if (inFlight || document.visibilityState === "hidden") return;
      inFlight = true;
      try {
        const info = await getAppInfo();
        if (!disposed) setLatest(info.logging_warning ?? null);
      } catch {
        // 诊断失败不抹掉已知的故障状态。
      } finally {
        inFlight = false;
      }
    }
    const timer = window.setInterval(() => void readWarning(), 5000);
    document.addEventListener("visibilitychange", readWarning);
    return () => {
      disposed = true;
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", readWarning);
    };
  }, []);
  return latest ?? startupWarning;
}

const INIT_STATUS_POLL_MS = 1000;
const INIT_STATUS_MAX_POLLS = 60;

/** 后台缓存准备不阻塞首屏；只在确认准备中时有界复查。 */
export function useInitStatus(enabled = IN_TAURI) {
  const notify = useApp((s) => s.notify);
  const configReady = useApp((s) => s.config !== null);

  useEffect(() => {
    if (!enabled || !configReady) return;

    let disposed = false;
    let retrying = false;
    let timer: number | undefined;
    let polling = 0;
    let queryVersion = 0;
    let shown: { message: string; stage: string | null; id?: number } | undefined;

    function dismiss() {
      if (shown?.id !== undefined) useApp.getState().dismissNotice(shown.id);
      shown = undefined;
    }

    function showFailure(status: InitStatus) {
      const detail = status.detail ?? status.stage ?? t("error.unknown");
      const cache = status.cache_warning;
      const cacheOnly = status.http_ready && cache && status.stage === cache.stage && status.detail === cache.detail;
      const message = cacheOnly ? t("error.cacheStartupFailed", { detail: cache.detail })
        : t("error.initFailed", { detail: cache && cache.detail !== detail ? `${detail}；${cache.detail}` : detail });
      if (shown?.message === message && shown.stage === status.stage) return;
      dismiss();
      const action = { label: t("common.retry"), run: () => retry(status.stage) };
      notify.error(message, action);
      shown = { message, stage: status.stage, id: useApp.getState().notices.find((notice) => notice.action === action)?.id };
    }

    async function query(): Promise<"ready" | "failed" | "pending" | "unavailable"> {
      const version = ++queryVersion;
      try {
        const status = await initStatus();
        if (disposed || version !== queryVersion) return "unavailable";
        if (status.failed || status.cache_warning) showFailure(status);
        if (status.cache_pending === true) {
          if (polling < INIT_STATUS_MAX_POLLS) {
            polling += 1;
            timer = window.setTimeout(() => void query(), INIT_STATUS_POLL_MS);
          }
          return "pending";
        }
        if (status.failed || status.cache_warning) return "failed";
        dismiss();
        return "ready";
      } catch {
        // 健康查询失败时不清除已知告警，也不猜测缓存状态。
        return "unavailable";
      }
    }

    async function retry(stage: string | null) {
      if (disposed || retrying) return;
      retrying = true;
      window.clearTimeout(timer);
      queryVersion += 1;
      polling = 0;
      try {
        const ok = stage === "读取配置" ? await useApp.getState().recoverConfig() : await retryInit();
        if (disposed) return;
        const status = await query();
        if (disposed) return;
        if (ok && status === "ready") notify.success(t("notice.initRetried"));
        else if (!ok && status === "unavailable") notify.error(t("error.initRetryFailed"));
      } catch (error) {
        if (!disposed) notify.error(t("error.saveFailed", { detail: formatUserError(error) }));
      } finally {
        retrying = false;
      }
    }

    queueMicrotask(() => { if (!disposed) void query(); });
    return () => {
      disposed = true;
      window.clearTimeout(timer);
      dismiss();
    };
  }, [configReady, enabled, notify]);
}

/**
 * 关闭窗口前把配置冲干净。
 *
 * **这是文档 P0「关闭窗口时异步保存可能丢配置」的修法。**
 *
 * 原来的做法只在 `beforeunload` 里调 `flushConfigSave()`，而窗口关闭
 * **不会等 Promise**：300ms 合并窗口内的修改直接丢掉。
 * 表现是「改了主题、立刻关掉、重开又是旧主题」，而且只有手快才复现。
 *
 * 现在改成两步：
 * 1. 拦 Tauri 的 `CloseRequested`（`api.prevent_close()`）；
 * 2. `await flushConfig()`，成功才真正关闭。
 *
 * 失败时**不静默关闭**：把选择权交给用户（重试 / 不保存直接关）。
 * 悄悄关掉等于让他以为存好了，下次打开发现全没了。
 */
function scanFinishing(): boolean {
  const { scanning, stage } = useApp.getState();
  return scanning && (stage?.kind === "finalizing" || stage?.kind === "copying-output");
}

function useCloseGuard() {
  const [saving, setSaving] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);
  const [buildClose, setBuildClose] = useState<"confirm" | "stopping" | "failed" | null>(null);
  const [buildCloseError, setBuildCloseError] = useState<string | null>(null);
  const buildCloseRef = useRef(false);
  const dialogRef = useRef<HTMLDivElement>(null);
  const closingRef = useRef(false);
  const requestInFlight = useRef(false);
  const registrationInFlight = useRef(false);
  const [guardError, setGuardError] = useState<string | null>(null);
  const [registrationAttempt, setRegistrationAttempt] = useState(0);
  const reduce = useReducedMotion();

  const flushConfig = useApp((s) => s.flushConfig);

  /** 原生命令重新核对任务守卫后销毁窗口，不再发起第二次关闭请求。 */
  const reallyClose = useCallback(async () => {
    if (useApp.getState().building) {
      setBuildCloseError(null);
      setBuildClose("confirm");
      setSaving(false);
      return;
    }
    if (useApp.getState().importBusy) {
      useApp.getState().notify.warning(t("packImport.closeBusy"));
      setAppClosing(false);
      setSaving(false);
      return;
    }
    if (useApp.getState().scanning) {
      useApp.getState().notify.warning(t(scanFinishing() ? "classify.closeSaving" : "close.scanBusy"));
      setAppClosing(false);
      setSaving(false);
      return;
    }
    closingRef.current = true;
    try {
      await finishWindowClose();
    } catch (error) {
      closingRef.current = false;
      setAppClosing(false);
      setSaving(false);
      useApp.getState().notify.error(formatUserError(error));
    }
  }, []);

  const saveAndClose = useCallback(async () => {
    setAppClosing(true);
    setSaving(true);
    setFailed(null);
    try {
      await flushConfig();
      const after = pendingSaveState();
      if (after.error) throw new Error(after.error);
      await reallyClose();
    } catch (error) {
      setFailed(formatUserError(error));
      setSaving(false);
    }
  }, [flushConfig, reallyClose]);

  const stopBuildAndClose = async () => {
    if (buildCloseRef.current) return;
    buildCloseRef.current = true;
    setBuildClose("stopping");
    setBuildCloseError(null);
    try {
      const stopping = useApp.getState().cancelBuild();
      await waitForBuildShutdown(60000, stopping);
      setBuildClose(null);
      await saveAndClose();
    } catch (error) {
      setBuildCloseError(formatUserError(error));
      setBuildClose("failed");
    } finally {
      buildCloseRef.current = false;
    }
  };

  const requestClose = useCallback(async () => {
    if (!IN_TAURI || closingRef.current || requestInFlight.current || buildCloseRef.current) return;
    if (useApp.getState().importBusy) {
      useApp.getState().notify.warning(t("packImport.closeBusy"));
      return;
    }
    if (useApp.getState().scanning) {
      useApp.getState().notify.warning(t(scanFinishing() ? "classify.closeSaving" : "close.scanBusy"));
      return;
    }
    setAppClosing(true);
    if (useApp.getState().building) {
      setBuildCloseError(null);
      setBuildClose("confirm");
      return;
    }
    requestInFlight.current = true;
    try {
      const state = pendingSaveState();
      if (state.hasPending || state.error) await saveAndClose();
      else await reallyClose();
    } finally {
      requestInFlight.current = false;
    }
  }, [reallyClose, saveAndClose]);

  useEffect(() => {
    if (!IN_TAURI) return;

    let unlisten: (() => void) | undefined;
    let disposed = false;

    void (async () => {
      try {
        const { getCurrentWindow } = await import("@tauri-apps/api/window");
        if (disposed) return;
        const un = await getCurrentWindow().onCloseRequested(async (event) => {
          event.preventDefault();
          if (!disposed) await requestClose();
        });
        if (disposed) un();
        else {
          unlisten = un;
          setGuardError(null);
        }
      } catch (error) {
        if (!disposed) setGuardError(formatUserError(error));
      } finally {
        if (!disposed) registrationInFlight.current = false;
      }
    })();

    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [registrationAttempt, requestClose]);

  useEffect(() => () => setAppClosing(false), []);

  const show = saving || Boolean(failed) || buildClose !== null;
  useEffect(() => {
    if (!show) return;
    const previous = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const focusFirst = () => (dialogRef.current?.querySelector<HTMLElement>("button:not(:disabled)") ?? dialogRef.current)?.focus();
    focusFirst();
    const key = (event: KeyboardEvent) => {
      if (event.key !== "Tab") return;
      const controls = Array.from(dialogRef.current?.querySelectorAll<HTMLButtonElement>("button:not(:disabled)") ?? []);
      const first = controls[0];
      const last = controls[controls.length - 1];
      if (!first) { event.preventDefault(); dialogRef.current?.focus(); return; }
      if (event.shiftKey && (document.activeElement === first || !dialogRef.current?.contains(document.activeElement))) {
        event.preventDefault(); last?.focus();
      } else if (!event.shiftKey && (document.activeElement === last || !dialogRef.current?.contains(document.activeElement))) {
        event.preventDefault(); first.focus();
      }
    };
    document.addEventListener("keydown", key, true);
    return () => { document.removeEventListener("keydown", key, true); if (previous?.isConnected) previous.focus(); };
  }, [show, buildClose, failed]);

  /*
   * ⚠ **不要在这里写 `if (!saving && !failed) return null`。**
   *
   * 这个弹窗只在「关闭窗口时配置还没写完 / 写失败了」出现。
   * 它的退出动画要求元素在决定隐藏的那一帧仍留在 DOM 里；
   * 一旦提前 return null，React 会立刻卸载整棵树，
   * AnimatePresence 没有机会播放退出——表现是「该淡出的地方直接消失」。
   *
   * 现在由下面的 `<AnimatePresence>` 根据 `show` 决定挂不挂载。
   * 注意它**没有外层容器包裹**（返回的是 Fragment 里的 AnimatePresence），
   * 所以不会多出一层影响 `fixed` 定位的 div。
   */
  const dialog = (
    <AnimatePresence>
      {show && (
      <motion.div
        key="close-guard"
        ref={dialogRef}
        data-close-guard
        tabIndex={-1}
        className="ui-dialog-overlay fixed inset-0 z-[120]"
        role="dialog"
        aria-modal="true"
        aria-labelledby="close-guard-title"
        initial={{ opacity: 0 }}
        animate={{ opacity: 1 }}
        exit={{ opacity: 0 }}
        transition={{ duration: reduce ? 0 : 时长.base, ease: 缓动.标准 }}
      >
        <motion.div
          className="surface-card ui-dialog-panel"
          data-dialog-size="compact"
          initial={reduce ? { opacity: 0 } : { opacity: 0, scale: 0.96 }}
          animate={reduce ? { opacity: 1 } : { opacity: 1, scale: 1 }}
          exit={reduce ? { opacity: 0 } : { opacity: 0, scale: 0.98 }}
          transition={{ duration: reduce ? 0 : 时长.base, ease: 缓动.进入 }}
        >
          <h2
            id="close-guard-title"
            className="text-title font-semibold text-ink"
          >
            {buildClose ? t(buildClose === "confirm" ? "close.buildConfirmTitle" : buildClose === "stopping" ? "close.buildStopping" : "close.buildStopFailed") : failed ? t("close.failedTitle") : t("close.saving")}
          </h2>

          {buildClose && <p className="mt-2 text-meta text-ink-muted">{buildCloseError ?? t(buildClose === "confirm" ? "close.buildConfirmMessage" : "close.buildWaitMessage")}</p>}
          {!buildClose && failed && (
            <p className="mt-1.5 text-meta leading-relaxed text-ink-muted selectable">
              {t("close.failed", { detail: failed })}
            </p>
          )}

          <div className="ui-dialog-actions">
            {buildClose ? (
              buildClose === "stopping" ? <span role="status" className="text-meta text-ink-muted">{t("close.buildStopping")}</span> : <>
                <Button size="sm" variant="ghost" onClick={() => { setAppClosing(false); setBuildClose(null); setBuildCloseError(null); }}>{t("close.keepOpen")}</Button>
                <Button size="sm" variant="primary" onClick={() => void stopBuildAndClose()}>{t(buildClose === "confirm" ? "close.cancelBuildAndClose" : "close.retryBuildStop")}</Button>
              </>
            ) : failed ? (
              <>
                <Button
                  size="sm"
                  variant="ghost"
                  onClick={() => {
                    // 明确表示「不保存」，清掉失败记录后直接关
                    clearConfigSaveError();
                    setFailed(null);
                    void reallyClose();
                  }}
                >
                  {t("close.discard")}
                </Button>
                <Button
                  size="sm"
                  variant="primary"
                  onClick={() => {
                    setFailed(null);
                    setSaving(true);
                    void useApp.getState().retryConfigSave().then(() => {
                      const after = pendingSaveState();
                      if (after.error) {
                        setFailed(after.error);
                        setSaving(false);
                        return;
                      }
                      void reallyClose();
                    }).catch((error: unknown) => {
                      setFailed(formatUserError(error));
                      setSaving(false);
                    });
                  }}
                >
                  {t("close.retry")}
                </Button>
              </>
            ) : (
              <span className="anim-pulse text-meta text-ink-faint">
                {t("close.saving")}
              </span>
            )}
          </div>
        </motion.div>
      </motion.div>
      )}
    </AnimatePresence>
  );
  return {
    requestClose,
    dialog,
    warning: guardError !== null && (
      <div className="fixed bottom-5 left-5 z-[105] max-w-sm">
        <Callout tone="warning">
          <div role="alert">{t("close.guardUnavailable", { detail: guardError })}</div>
          <Button size="sm" variant="ghost" onClick={() => {
            if (registrationInFlight.current) return;
            registrationInFlight.current = true;
            setRegistrationAttempt((value) => value + 1);
          }}>{t("common.retry")}</Button>
        </Callout>
      </div>
    ),
  };
}

/**
 * 把文件夹拖进窗口直接开始扫描。
 *
 * `dragDropEnabled: true` 在 `tauri.conf.json` 里早就开着，但前端从未
 * 监听 `onDragDropEvent`——拖进来什么都不会发生。
 *
 * 两条必须守住的规则：
 * 1. **拖进来的可能不是 mods 目录**。判断并给出提示，而不是直接拿去扫；
 * 2. 全局只注册一次，卸载时 `unlisten`。
 */
function useDragDrop() {
  const setSelectedDir = useApp((s) => s.setSelectedDir);
  const notify = useApp((s) => s.notify);
  const allow = useApp((s) => s.config?.ui.allow_drag_drop ?? true);
  const [dragging, setDragging] = useState(false);
  const warned = useRef(false);
  const reduce = useReducedMotion();

  useEffect(() => {
    if (!IN_TAURI || !allow) {
      setDragging(false);
      warned.current = false;
      return;
    }

    let unlisten: (() => void) | undefined;
    let disposed = false;
    let dropSequence = 0;

    void (async () => {
      try {
        const { getCurrentWebview } = await import("@tauri-apps/api/webview");
        const un = await getCurrentWebview().onDragDropEvent((event) => {
          if (disposed) return;
          if (event.payload.type === "enter" || event.payload.type === "over") {
            setDragging(true);
            return;
          }
          if (event.payload.type === "leave") {
            setDragging(false);
            return;
          }

          // type === "drop"
          setDragging(false);

          const tasks = useApp.getState();
          if (tasks.importBusy || tasks.building) { notify.warning(t("packImport.locked")); return; }
          if (tasks.scanning) { notify.warning(t("task.warning.scanBusy")); return; }

          const paths = event.payload.paths ?? [];
          if (paths.length === 0) return;

          const moduleAtDrop = useApp.getState().module;
          if (moduleAtDrop !== "classify" && moduleAtDrop !== "build") return;
          const sequence = ++dropSequence;
          void (async () => {
            try {
              const entries = await Promise.all(paths.map(async (path) => ({ path, probe: await probePath(path, "drop") })));
              if (disposed || sequence !== dropSequence || useApp.getState().module !== moduleAtDrop) return;
              const decision = decideDroppedPaths(entries, moduleAtDrop);
              if (decision.kind === "ignore") return;
              if (decision.kind === "pack") {
                 const packs = entries.filter(({ path, probe }) => probe.entry_type === "file" && /\.(?:zip|mrpack)$/i.test(path));
                 if (packs.length !== 1 || entries.length !== 1) { notify.warning(t("drop.onePack")); return; }
                 await useApp.getState().importPack(packs[0]!.path);
                 return;
               }
              if (decision.kind === "multiple") { notify.warning(t("drop.oneDirectory")); return; }
              if (decision.kind === "missing") { notify.warning(t("drop.notDir")); return; }
              const dir = decision.path;
              if (!await checkPath(dir, "mods", { scope: "mods-choice" }) || disposed || sequence !== dropSequence || useApp.getState().module !== moduleAtDrop) return;
              if (useApp.getState().scanning) { notify.warning(t("task.warning.scanBusy")); return; }
              setSelectedDir(dir);
              notify.success(t("drop.picked", { path: dir }));
            } catch (error) {
              if (!disposed && sequence === dropSequence) notify.warning(formatUserError(error));
            }
          })();
        });

        if (disposed) un();
        else {
          unlisten = un;
          warned.current = false;
        }
      } catch (error) {
        if (!disposed && !warned.current) {
          warned.current = true;
          console.warn("系统拖放监听未能注册", error);
          notify.warning(t("drop.unavailable"));
        }
      }
    })();

    return () => {
      disposed = true;
      invalidatePathCheck("mods-choice");
      unlisten?.();
    };
  }, [allow, notify, setSelectedDir]);

  if (!dragging) return null;

  return (
    <motion.div
      className="pointer-events-none fixed inset-3 z-40 flex items-center justify-center rounded-[var(--radius-card)] border-2 border-dashed border-brand/60 bg-brand/8"
      aria-hidden
      /*
       * 拖放覆盖层：进入时淡入 + 轻微放大（0.98 → 1）。
       *
       * ⚠ 它是 `pointer-events-none` 的纯视觉层，所以这里可以放心做缩放——
       * 不会有「动画期间点不到」的问题。
       * ⚠ 退出动画在这里**不做**：拖放事件是 Tauri 从系统层推过来的，
       * 松手那一刻用户已经在看拖进来的东西了，多一段淡出只会让界面
       * 看起来「反应慢半拍」。它就应该是「立刻消失」。
       */
      initial={reduce ? { opacity: 0 } : { opacity: 0, scale: 0.98 }}
      animate={reduce ? { opacity: 1 } : { opacity: 1, scale: 1 }}
      transition={{ duration: reduce ? 0 : 时长.view, ease: 缓动.进入 }}
    >
      <div className="text-center">
        <p className="text-title font-semibold text-ink">{t("drop.title")}</p>
        <p className="mt-1 text-meta text-ink-muted">{t("drop.hint")}</p>
      </div>
    </motion.div>
  );
}

/** 配置读取时的占位。比白屏友好，也让布局不跳 */
function LoadingSkeleton() {
  return (
    <div className="page-pad flex min-h-0 flex-1 flex-col gap-3" role="status" aria-label={t("common.loading")}>
      <div className="skeleton h-8 w-full shrink-0 rounded-[var(--radius-control)]" />
      <div className="min-h-0 flex-1 space-y-1.5 overflow-hidden">
        {[0, 1, 2, 3, 4, 5].map((i) => (
          <div key={i} className="skeleton h-8 rounded-[var(--radius-control)]" />
        ))}
      </div>
    </div>
  );
}
