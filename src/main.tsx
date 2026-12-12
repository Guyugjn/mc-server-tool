/// <reference types="vite/client" />
import { StrictMode, useEffect } from "react";
import { createRoot } from "react-dom/client";
import { MotionConfig } from "motion/react";
import App from "./App";
import { RenderErrorBoundary } from "./components/RenderErrorBoundary";
import { VISUAL_WINDOW_STATE_EVENT } from "./lib/visual-lifecycle";
import { IN_TAURI, reportFrontendReady } from "./lib/bridge";
import { captureFrontendError, listenForFrontendErrors } from "./lib/frontend-errors";
import { useApp } from "./store/app";
import "./styles.css";

const stopListeningForErrors = listenForFrontendErrors(window, () => {
  const { loadingConfig, module } = useApp.getState();
  if (loadingConfig) return "startup";
  return module === "classify" ? "classification" : module === "build" ? "generation" : "settings";
});
if (import.meta.hot) import.meta.hot.dispose(stopListeningForErrors);

const container = document.getElementById("root");
if (!container) {
  throw new Error("找不到挂载点 #root");
}

const fatalTitle = "界面启动失败";
const fatalHint = "请重新启动程序。若反复出现，请将下方信息提供给支持人员。";

function diagnosticText(error: unknown) {
  return error instanceof Error ? error.stack ?? error.message : String(error);
}

function RootFailure({ error }: { error: unknown }) {
  useEffect(() => { void showWindow(); }, []);
  return (
    <div role="alert" className="h-screen overflow-auto bg-canvas p-8 text-ink">
      <h1 className="text-title font-semibold">{fatalTitle}</h1>
      <p className="mt-2 text-meta text-ink-muted">{fatalHint}</p>
      <pre className="mt-4 whitespace-pre-wrap break-all text-meta selectable">{diagnosticText(error)}</pre>
    </div>
  );
}

/** React 根本身不可用时，提供不依赖 React 的最后兜底。 */
function showFatal(error: unknown) {
  captureFrontendError("root_boundary", error, "root");
  const fallback = document.createElement("pre");
  fallback.className = "h-screen overflow-auto whitespace-pre-wrap break-all bg-canvas p-8 text-ink selectable";
  fallback.setAttribute("role", "alert");
  fallback.textContent = `${fatalTitle}\n${fatalHint}\n\n${diagnosticText(error)}`;
  container!.replaceChildren(fallback);
  void showWindow();
}

/**
 * 显示窗口，并上报「前端已就绪」。
 *
 * ── 为什么要手动 show ──
 * `tauri.conf.json` 里窗口是 `visible: false` 启动的。这样在 WebView
 * 完成首次绘制之前，用户看不到一个白底的空窗口（「启动白闪」）。
 * 代价是**必须有人把它显示出来**，否则程序启动了但窗口永远不出现。
 *
 * ── 时机 ──
 * 等待 store 的初始配置、历史结果和有界的背景准备结束，再经过两次 rAF 显示。
 * `createRoot().render()` 只安排 React 挂载，不代表异步初始化已经结束；
 * 仅等首帧会先显示默认主题骨架，随后再切换成用户主题和真实结果。
 *
 * ⚠ 双重保障：Rust 侧有一个 3 秒定时兜底（见 `lib.rs` 的 setup），
 * 前端若在这之前崩溃、或模块加载期就挂了，兜底会强制显示窗口。
 * 两者都是幂等的，先到先得不会出错。
 *
 * ⚠ IPC 走 `bridge.ts`，**不在这里直接 import `invoke`**。
 * 项目约定所有 IPC 调用收敛在 `src/lib/bridge.ts`（单一对照表 + 浏览器降级），
 * 这里多写一处 invoke 就等于在这条约定上开了个口子。
 */
async function showWindow() {
  if (!IN_TAURI) {
    requestAnimationFrame(() => document.documentElement.removeAttribute("data-booting"));
    return;
  }

  try {
    const { getCurrentWindow } = await import("@tauri-apps/api/window");
    await getCurrentWindow().show();
    window.dispatchEvent(new Event(VISUAL_WINDOW_STATE_EVENT));
  } catch {
    // 拿不到窗口句柄：Rust 侧的 3 秒兜底会补上，这里不阻断
  }
  // 保留首屏首个可见绘制的静态样式，随后恢复正常交互与模块切换动效。
  requestAnimationFrame(() => document.documentElement.removeAttribute("data-booting"));

  // 打点独立于 show：即使 show 失败，也要留下「前端何时挂载完成」这条记录
  try {
    await reportFrontendReady(Math.round(performance.now()));
  } catch {
    // 打点失败无所谓，不影响任何功能
  }
}

try {
  createRoot(container, { onUncaughtError: showFatal }).render(
    <StrictMode>
      {/*
        ── 全局动效配置 ──

        `reducedMotion="user"` 让 motion 自动跟随系统的「减少动效」偏好：
        用户开启后，所有 transform / scale 动画会被自动跳过，
        只留 opacity。这是 WCAG 2.3.3 与「前庭功能障碍」用户的实际需求，
        不是锦上添花。

        ⚠ **但它不能替代组件里的 `useReducedMotion()` 判断。**
        `reducedMotion="user"` 的处理是「把 transform 从动画里去掉」，
        它不改变 `initial` / `animate` 的目标值。对于「从 y:8 到 y:0」
        这类动画，去掉 transform 之后元素会**直接停在 y:8**，
        而不是「停在正确位置的 y:0」——视觉上就是元素偏了 8px。

        所以本项目两者都做：
          1. 这里兜底，覆盖那些没写 useReducedMotion 的零散动画；
          2. 关键组件（弹层、视图切换、侧栏指示器）各自判断，
             显式给出「只淡入」的变体，位置永远正确。

        `skipAnimations` 只在启动阶段用，这里不设。
      */}
      <RenderErrorBoundary context="root" fallback={(error) => <RootFailure error={error} />}>
        <MotionConfig reducedMotion="user">
          <App />
        </MotionConfig>
      </RenderErrorBoundary>
    </StrictMode>,
  );

  const showPreparedFrame = () => {
    requestAnimationFrame(() => {
      requestAnimationFrame(() => void showWindow());
    });
  };
  if (useApp.getState().loadingConfig) {
    const unsubscribe = useApp.subscribe((state) => {
      if (state.loadingConfig) return;
      unsubscribe();
      showPreparedFrame();
    });
  } else {
    showPreparedFrame();
  }
} catch (e) {
  showFatal(e);
}
