import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { MotionConfig } from "motion/react";
import App from "./App";
import { VISUAL_WINDOW_STATE_EVENT } from "./lib/visual-lifecycle";
import { IN_TAURI, reportFrontendReady } from "./lib/bridge";
import { useApp } from "./store/app";
import "./styles.css";

const container = document.getElementById("root");
if (!container) {
  throw new Error("找不到挂载点 #root");
}

/**
 * 渲染期错误兜底。
 *
 * 没有这个的话，React 树里任何一处抛错都会留下纯白页面——
 * 用户看到白屏，开发者什么线索都没有。这里把错误直接画到页面上，
 * 至少能知道是哪一行、什么信息。
 *
 * 生产环境也不隐藏：这是个本地桌面工具，用户就是最接近现场的排查者，
 * 把错误藏起来只会让问题更难定位。
 *
 * **但它只该兜「界面已经活不下去」的情况。**
 *
 * 之前 `unhandledrejection` 也直接走这里，后果是：任何一次后台 IPC 失败
 * （比如点「打开配置文件夹」时目录不存在、explorer 被占用）都会把
 * `#root` 的 innerHTML 整个替换掉，React 树被摧毁，用户只能重启。
 * 那不是一个「界面启动失败」，只是一个操作失败了。
 *
 * 所以现在分两档：
 * - 未捕获异常（同步，渲染链路上）→ 整页兜底，因为 React 可能已经挂了
 * - 未处理的 Promise 拒绝 → 只打日志，界面继续可用
 */
function showFatal(err: unknown) {
  const text = err instanceof Error ? `${err.name}: ${err.message}\n\n${err.stack ?? ""}` : String(err);
  container!.innerHTML = `
    <div style="padding:32px;font:13px/1.6 ui-monospace,Consolas,monospace;color:#f87171;background:#0d0d12;height:100vh;box-sizing:border-box;overflow:auto">
      <div style="color:#ececf3;font-size:15px;font-weight:600;margin-bottom:8px">界面启动失败</div>
      <div style="color:#a1a1b5;margin-bottom:16px">请重新启动程序。若反复出现，请将下方信息提供给支持人员。</div>
      <pre style="white-space:pre-wrap;word-break:break-all;margin:0">${text.replace(/[<>&]/g, (c) => ({ "<": "&lt;", ">": "&gt;", "&": "&amp;" })[c]!)}</pre>
    </div>`;
  // ⚠ 出错时也要把窗口显示出来。
  // 窗口是以 `visible: false` 启动的，白闪是靠「首帧渲染完再 show」消除的；
  // 但如果首帧就崩了，不在这里补一次 show，用户看到的是「双击没反应」——
  // 比白屏更糟，因为连错误信息都看不到。
  void showWindow();
}

window.addEventListener("error", (e) => showFatal(e.error ?? e.message));

// 后台异步操作的失败不摧毁界面。
// 这类失败绝大多数是「某一次 IPC 调用出错了」，界面本身是好的；
// 真正需要用户知道的时候，调用点自己会把错误显示在该显示的地方。
window.addEventListener("unhandledrejection", (e) => {
  console.error("[未处理的异步错误]", e.reason);
});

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
  createRoot(container).render(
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
      <MotionConfig reducedMotion="user">
        <App />
      </MotionConfig>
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
