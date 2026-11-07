/**
 * 应用入口。
 *
 * 布局是固定侧栏 + 顶部工具/标签栏 + 内容区。内容区自己管滚动，
 * 这样表格的表头能 sticky 住，而外层不会整体滚动。
 *
 * 模块切换在侧栏，模块内的视角切换在顶部标签栏，两级导航各管一件事。
 *
 * 这里还承担三件「全应用只有一处能做对」的事：
 * 1. 配置的一次性初始化（必须只跑一次，StrictMode 下会跑两遍）；
 * 2. **关闭窗口前把配置冲干净**——否则改完设置立刻关窗会丢；
 * 3. 通知条与拖放目录的全局挂载点。
 */

import { useCallback, useEffect, useRef, useState } from "react";
import { AnimatePresence, motion, useReducedMotion } from "motion/react";
import { RotateCcw } from "lucide-react";
import { Sidebar } from "./components/Sidebar";
import { TopBar } from "./components/TopBar";
import { TitleBar } from "./components/TitleBar";
import { Wizard } from "./components/Wizard";
import { PathCheckDialog } from "./components/PathCheckDialog";
import { checkPath, invalidatePathCheck } from "./lib/path-check";
import { decideDroppedPaths } from "./lib/drop-path";
import { DataLocationNotice } from "./components/DataLocationNotice";
import { WorkspaceHost } from "./components/WorkspaceHost";
import { Results } from "./pages/Results";
import { Output } from "./pages/Output";
import { About } from "./pages/About";
import { Build } from "./pages/Build";
import { Settings } from "./pages/Settings";
import { clearConfigSaveError, pendingSaveState, useApp } from "./store/app";
import { Button, Callout, NoticeStack } from "./components/ui";
import { IN_TAURI, formatUserError, initStatus, retryInit, probePath } from "./lib/bridge";
import { t } from "./i18n";

export default function App() {
  const module = useApp((s) => s.module);
  const classifyTab = useApp((s) => s.classifyTab);
  const settingsTab = useApp((s) => s.settingsTab);
  const init = useApp((s) => s.init);
  const scanError = useApp((s) => s.scanError);
  const configError = useApp((s) => s.configError);
  const showWizard = useApp((s) => s.showWizard);
  const loadingConfig = useApp((s) => s.loadingConfig);
  const reduce = useReducedMotion();
  const [noticeSettled, setNoticeSettled] = useState(!IN_TAURI);
  const finishDataNotice = useCallback(() => setNoticeSettled(true), []);

  /*
   * 「这一批结果」的身份，用来给结果区做刷新过渡。
   *
   * `run_id` 每跑一轮就变；`finished_at` 兜住「同一 run_id 但结果被重新载入」
   * 的情况（例如启动时恢复上次结果）。两者拼起来才能唯一标识一批数据。
   *
   * ⚠ 扫描进行中归零成常量 `"scanning"`：那期间逐条填充会不断产生新结果，
   * 若跟着变 key，整个结果区会每来一条就重新挂载一次——表格疯狂闪烁。
   */
  const 结果标识 = useApp((s) => {
    if (s.scanning) return "scanning";
    const r = s.result;
    return r ? `${r.run_id}:${r.finished_at}` : "empty";
  });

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
  useDragPerformance();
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

      {/*
        ── 启动入场：整窗淡入 + 轻微上浮 ──

        为什么放在 `.app-frame` 而不是 `<App>` 根节点：
        `.bg-layer`（壁纸）必须是**静止**的。壁纸跟着上浮会让人以为
        桌面在动，而它其实是「已经在那里的背景」。只有面板浮起来，
        「软件起来了」这个信号才清楚。

        ── 参数为什么是 0.5s / 10px ──
        启动动画比普通切换**允许慢一档**：用户此刻本来就在等软件打开，
        0.5 秒属于「等待的一部分」而不是「多出来的延误」。
        但也不能更长——窗口是 `visible: false` 启动、首帧画完才 show，
        用户看到的第一帧就已经是这个动画的起点，再慢就会显得拖沓。

        ⚠ 位移只有 10px：整窗大幅上浮会与「窗口刚出现在屏幕上」这个
        系统动画叠在一起，看起来像抖了两下。

        ⚠ 减少动效时完全不做位移，只 120ms 淡入——启动阶段的前庭
        敏感度最高（视野整体移动），这一条比别处更严格。
      */}
      <motion.div
        className="app-frame"
        initial={reduce ? { opacity: 0 } : { opacity: 0, y: 10 }}
        animate={reduce ? { opacity: 1 } : { opacity: 1, y: 0 }}
        transition={{
          duration: reduce ? 0.12 : 0.5,
          ease: [0.16, 1, 0.3, 1],
        }}
      >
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
          <TitleBar />

          <div className="flex min-h-0 flex-1">
            <Sidebar />

            <div className="flex min-w-0 flex-1 flex-col">
              <TopBar />

              {/*
                ── 内容区：唯一负责留白的地方 ──
                三条全局提示（浏览器预览 / 扫描错误 / 配置错误）从「各自
                `px-5 pt-3`」改成统一在 `.page-pad` 容器里纵向排列，
                与下面的页面共用同一条左右对齐线。
                原来三处各自写 padding，窗口一窄就和页面内容错开。
              */}
              <main className="flex min-h-0 flex-1 flex-col overflow-hidden">
                {(!IN_TAURI || scanError || (configError && IN_TAURI)) && (
                  <div className="page-pad shrink-0 space-y-2 pb-0">
                    {!IN_TAURI && (
                      <Callout tone="warning">{t("error.browserPreview")}</Callout>
                    )}
                    {scanError && <Callout tone="danger">{scanError}</Callout>}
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

                {loadingConfig ? (
                  <LoadingSkeleton />
                ) : (
                  /* ── 视图切换淡入 ──
                     `key` 变化时整块重新挂载，触发 150ms 的 opacity 过渡。
                     标题栏与左侧栏在这个 div **之外**，所以它们保持静止——
                     切换模块时只有右侧内容区淡入，整窗不会抖。

                     ⚠ 为什么不用 `.anim-page`（它带 translateY）：
                     那个是「同一屏里换内容」用的（设置子页、标签切换）。
                     模块切换如果带位移，静止的标题栏与移动的内容区
                     会在视觉上打架，看起来像整窗在抖一下。 */
                  <>
                    <WorkspaceHost active={module === "build"}>
                      <Build />
                    </WorkspaceHost>
                    {module !== "build" && (
                      <ViewFade
                        viewKey={`${module}:${module === "classify" ? classifyTab : module === "settings" ? settingsTab : ""}`}
                      >
                        {module === "classify" && (
                          <>
                            {classifyTab === "results" && <Results key={结果标识} />}
                            {classifyTab === "output" && <Output />}
                            {classifyTab === "about" && <About />}
                          </>
                        )}
                        {module === "settings" && <Settings />}
                      </ViewFade>
                    )}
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
            <NoticeStack />

            {/* 拖放覆盖层：拖文件夹进窗口时显示的那一圈虚线框。
                由 `useDragDrop()` 返回，必须在这里渲染。 */}
            {dragDropLayer}
          </div>
        </div>
      </motion.div>

      {/* 关闭拦截弹窗：保存失败时让用户决定「重试 / 不保存直接关」。
          由 `useCloseGuard()` 返回，必须在这里渲染——
          丢掉它等于把「窗口关不掉且没有任何提示」做成默认行为。 */}
      {closeGuard}
    </>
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

  return (
    <motion.div
      key={viewKey}
      data-view={viewKey}
      className="flex min-h-0 flex-1 flex-col"
      initial={reduce ? false : { opacity: 0 }}
      animate={{ opacity: 1 }}
      transition={{ duration: reduce ? 0 : 0.12, ease: [0.16, 1, 0.3, 1] }}
    >
      {children}
    </motion.div>
  );
}

/**
 * 拖动窗口期间临时关掉面板磨砂。
 *
 * 为什么需要它：`backdrop-filter` 是**每帧重新合成整层**的操作。
 * 拖动窗口时窗口内容本身不动，但窗口位置每帧都在变，
 * 合成器必须为每一帧重新算一遍模糊——在 144Hz 屏上这是 144 次/秒。
 * 表现是面板内容「跟不上窗口」，看起来像掉帧。
 *
 * 做法：拖动开始时给 `<html>` 挂 `is-dragging`，结束时移除。
 * CSS 里那条规则把 `.surface-card` / `.surface-chrome` / `.results-toolbar`
 * 的 `backdrop-filter` 置为 `none`。
 *
 * ⚠ 怎么知道「正在拖动」：
 * 无边框窗口的拖动由 Tauri 的 `data-tauri-drag-region` 处理，
 * 它内部走 `startDragging()`，**没有**"drag start/end" 事件。
 * 所以这里用两条兜底信号：
 *   1. `mousedown` 在拖拽区上 → 认为开始拖动；
 *   2. `mouseup` / `blur` / 鼠标离开窗口 → 认为结束。
 * 宁可多关一次（一次多余的重合成）也不要漏关（一直掉帧）。
 *
 * ⚠ 只关磨砂，不动不透明度与底色——否则拖动时面板会「闪一下变透明」，
 * 比掉帧更刺眼。
 */
function useDragPerformance() {
  useEffect(() => {
    const root = document.documentElement;

    const start = (e: MouseEvent) => {
      // 只认拖拽区：点在按钮、输入框上不该关磨砂（那不是拖窗口）
      const target = e.target as HTMLElement | null;
      if (!target) return;
      const draggable = target.closest("[data-tauri-drag-region]");
      if (!draggable) return;
      // 点在拖拽区里的交互元素上（窗口按钮）不算拖动
      if (target.closest("button, a, input, textarea, select")) return;

      root.classList.add("is-dragging");
    };

    const end = () => root.classList.remove("is-dragging");

    document.addEventListener("mousedown", start, true);
    document.addEventListener("mouseup", end, true);
    // 鼠标在窗口外松开时收不到 mouseup，补两条
    window.addEventListener("blur", end);
    document.addEventListener("mouseleave", end);

    return () => {
      document.removeEventListener("mousedown", start, true);
      document.removeEventListener("mouseup", end, true);
      window.removeEventListener("blur", end);
      document.removeEventListener("mouseleave", end);
      root.classList.remove("is-dragging");
    };
  }, []);
}

/**
 * 后台初始化失败的提示与重试入口。
 *
 * ── 为什么需要这个 hook ──
 * `setup` 里那些「非首帧必须」的初始化（缓存目录预热、网络客户端）
 * 被挪进了 `tauri::async_runtime::spawn`——那是消除启动阻塞的正确做法，
 * 但代价是**失败后没有人接住**。
 *
 * 只写日志的话，用户看到的是「点扫描没反应」或者「一直提示网络错误」，
 * 而真正的原因在 `logs/modtriage.log` 里，只有开发者会去看。
 * 这不是「静默吞掉」，但效果一样。
 *
 * 所以这里：启动后查一次 `init_status`，失败就推一条带「重试」按钮的通知。
 * 重试成功后再查一次，把提示撤掉。
 *
 * ⚠ 只查一次，不轮询。初始化是**一次性**的后台任务，不存在「过一会儿自己好了」——
 * 轮询只会让日志变吵，而不会改变结果。
 */
function useInitStatus() {
  const notify = useApp((s) => s.notify);
  const configReady = useApp((s) => s.config !== null);

  useEffect(() => {
    if (!IN_TAURI) return;
    // 等配置就绪再查：`init_status` 内部会读 `cache_ttl_secs`，
    // 太早调用拿到的是默认值，会误导判断。
    if (!configReady) return;

    let disposed = false;

    void (async () => {
      try {
        const status = await initStatus();
        if (disposed || !status.failed) return;

        const detail = status.detail ?? status.stage ?? t("error.unknown");
        notify.error(t("error.initFailed", { detail }), {
          label: t("common.retry"),
          run: async () => {
            try {
              const ok = await retryInit();
              if (ok) {
                notify.success(t("notice.initRetried"));
              } else {
                // 重试又失败了：不要把上一条错误撤掉，用户需要继续看到原因
                notify.error(t("error.initRetryFailed"));
              }
            } catch (e) {
              notify.error(t("error.saveFailed", { detail: formatUserError(e) }));
            }
          },
        });
      } catch {
        // 查不到状态（浏览器预览 / 权限缺失）：不打扰用户。
        // 这不是「吞掉错误」——它本身就是可选的诊断信息，
        // 真正影响功能的失败会在用户操作时报出来。
      }
    })();

    return () => {
      disposed = true;
    };
  }, [configReady, notify]);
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
function useCloseGuard() {
  const [saving, setSaving] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);
  const closingRef = useRef(false);
  const reduce = useReducedMotion();

  const flushConfig = useApp((s) => s.flushConfig);

  /** 真正关闭窗口。调用前会先把 closingRef 置位，让拦截逻辑放行 */
  const reallyClose = useCallback(async () => {
    closingRef.current = true;
    try {
      const { getCurrentWindow } = await import("@tauri-apps/api/window");
      await getCurrentWindow().close();
    } catch {
      // 浏览器预览没有窗口 API。`beforeunload` 那条兜底仍然生效。
    }
  }, []);

  useEffect(() => {
    if (!IN_TAURI) return;

    let unlisten: (() => void) | undefined;
    let disposed = false;

    void (async () => {
      try {
        const { getCurrentWindow } = await import("@tauri-apps/api/window");
        const win = getCurrentWindow();

        const un = await win.onCloseRequested(async (event) => {
          // 已经放行过一次就直接关，否则会无限拦自己
          if (closingRef.current) return;

          event.preventDefault();

          // 没有待写内容、也没有未解决的失败：直接关，不给用户看白等
          const state = pendingSaveState();
          if (!state.hasPending && !state.error) {
            await reallyClose();
            return;
          }

          setSaving(true);
          setFailed(null);
          try {
            await flushConfig();
            const after = pendingSaveState();
            if (after.error) {
              // 写盘失败：停下来让用户决定，不要替他放弃修改
              setFailed(after.error);
              setSaving(false);
              return;
            }
            await reallyClose();
          } catch (e) {
            setFailed(e instanceof Error ? e.message : String(e));
            setSaving(false);
          }
        });

        if (disposed) un();
        else unlisten = un;
      } catch {
        // 拿不到窗口句柄（浏览器预览 / 权限不足）：
        // 依赖 store 里的 beforeunload 兜底，不阻断界面。
      }
    })();

    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [flushConfig, reallyClose]);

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
  const show = saving || Boolean(failed);

  return (
    <AnimatePresence>
      {show && (
      <motion.div
        key="close-guard"
        className="fixed inset-0 z-50 flex items-center justify-center bg-black/45 px-6"
        role="dialog"
        aria-modal="true"
        aria-labelledby="close-guard-title"
        initial={{ opacity: 0 }}
        animate={{ opacity: 1 }}
        exit={{ opacity: 0 }}
        transition={{ duration: reduce ? 0 : 0.18, ease: [0.2, 0, 0, 1] }}
      >
        <motion.div
          className="surface-card w-full max-w-md rounded-[var(--radius-card)] border border-line p-4"
          initial={reduce ? { opacity: 0 } : { opacity: 0, scale: 0.96 }}
          animate={reduce ? { opacity: 1 } : { opacity: 1, scale: 1 }}
          exit={reduce ? { opacity: 0 } : { opacity: 0, scale: 0.98 }}
          transition={{ duration: reduce ? 0 : 0.18, ease: [0.16, 1, 0.3, 1] }}
        >
          <h2
            id="close-guard-title"
            className="text-title font-semibold text-ink"
          >
            {failed ? t("close.failedTitle") : t("close.saving")}
          </h2>

          {failed && (
            <p className="mt-1.5 text-meta leading-relaxed text-muted-foreground selectable">
              {t("close.failed", { detail: failed })}
            </p>
          )}

          <div className="mt-3.5 flex justify-end gap-2">
            {failed ? (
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
                    void flushConfig().then(() => {
                      const after = pendingSaveState();
                      if (after.error) {
                        setFailed(after.error);
                        setSaving(false);
                        return;
                      }
                      void reallyClose();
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
  const reduce = useReducedMotion();

  useEffect(() => {
    if (!IN_TAURI) return;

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

          // 用户关掉了拖放：静默忽略是刻意的——他自己关的，
          // 每次拖都弹一条提示反而是骚扰。
          if (!allow) return;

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
              if (decision.kind === "pack") { notify.warning(t("build.packDropHint")); return; }
              if (decision.kind === "multiple") { notify.warning(t("drop.oneDirectory")); return; }
              if (decision.kind === "missing") { notify.warning(t("drop.notDir")); return; }
              const dir = decision.path;
              if (!await checkPath(dir, "mods", { scope: "mods-choice" }) || disposed || sequence !== dropSequence || useApp.getState().module !== moduleAtDrop) return;
              setSelectedDir(dir);
              notify.success(t("drop.picked", { path: dir }));
            } catch (error) {
              if (!disposed && sequence === dropSequence) notify.warning(formatUserError(error));
            }
          })();
        });

        if (disposed) un();
        else unlisten = un;
      } catch {
        // 没有 webview API（浏览器预览），拖放不可用，不影响其它功能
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
      transition={{ duration: reduce ? 0 : 0.15, ease: [0.16, 1, 0.3, 1] }}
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
    <div className="page-pad module-stack">
      <div className="skeleton h-9 w-full rounded-[var(--radius-control)]" />
      <div className="stats-grid grid gap-3">
        {[0, 1, 2, 3].map((i) => (
          <div key={i} className="skeleton h-24 rounded-[var(--radius-card)]" />
        ))}
      </div>
      <div className="space-y-1.5">
        {[0, 1, 2, 3, 4, 5].map((i) => (
          <div key={i} className="skeleton h-8 rounded-md" />
        ))}
      </div>
    </div>
  );
}
