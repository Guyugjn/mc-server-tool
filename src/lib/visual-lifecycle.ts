/** 窗口视觉生命周期：仅暂停绘制与采样，业务事件及后台任务始终继续。 */
import { useSyncExternalStore } from "react";
import { defaultMotionVisualSource, type MotionVisualSource } from "./motion-visuals";

type PausableAnimation = {
  pause(): void;
  play(): void;
  state?: unknown;
  playState?: unknown;
  finished?: Promise<unknown>;
};

type WindowState = { isVisible(): Promise<boolean>; isMinimized(): Promise<boolean>;
  onResized(cb: () => void): Promise<() => void>;
  onFocusChanged(cb: () => void): Promise<() => void> };
let paused = false;
const subscribers = new Set<() => void>();
export const isVisualPaused = () => paused;
export function subscribeVisualPaused(listener: () => void) {
  subscribers.add(listener);
  return () => { subscribers.delete(listener); };
}
export function useVisualPaused() {
  return useSyncExternalStore(subscribeVisualPaused, isVisualPaused, () => false);
}
export const VISUAL_WINDOW_STATE_EVENT = "visual-window-state-change";

/** 真实暂停 motion 的 JS/原生动画、布局动画与浏览器动画；只恢复本模块暂停的实例。 */
export function createAnimationPauseController(
  doc: Document,
  visuals: MotionVisualSource = defaultMotionVisualSource(),
) {
  const owned = new Set<PausableAnimation>();
  const watched = new Map<Element, (() => void)[]>();
  let active = false;
  const pause = (candidate: unknown) => {
    if (!candidate || typeof candidate !== "object" || !("pause" in candidate) || !("play" in candidate) || typeof candidate.pause !== "function" || typeof candidate.play !== "function") return;
    const animation = candidate as PausableAnimation;
    if (owned.has(animation)) return;
    const state = "playState" in animation ? animation.playState : animation.state;
    if (state !== "running") return;
    animation.pause();
    owned.add(animation);
    if ("finished" in animation) void Promise.resolve(animation.finished).then(
      () => { owned.delete(animation); },
      () => { owned.delete(animation); },
    );
  };
  const scan = (records?: MutationRecord[]) => {
    if (!active) return;
    doc.getAnimations?.().forEach(pause);
    const elements = new Set<Element>();
    if (!records) doc.querySelectorAll("*").forEach((element) => elements.add(element));
    else for (const record of records) {
      if (record.target instanceof Element) elements.add(record.target);
      record.addedNodes.forEach((node) => {
        if (!(node instanceof Element)) return;
        elements.add(node);
        node.querySelectorAll("*").forEach((element) => elements.add(element));
      });
    }
    for (const element of elements) {
      const visual = visuals.get(element);
      if (!visual) continue;
      const cleanups = watched.get(element) ?? [];
      // 新值可能在同一节点上追加，重复扫描只处理尚未订阅的值。
      for (const value of visual.values ?? []) {
        pause(value.animation);
        const key = value;
        if (values.has(key)) continue;
        values.add(key);
        if (value.on) {
          cleanups.push(value.on("animationStart", () => { if (active) pause(value.animation); }));
        }
      }
      watched.set(element, cleanups);
      pause(visual.projection?.currentAnimation);
    }
    // 隐藏期间卸载的节点不保留引用或订阅。
    for (const [element, cleanups] of watched) {
      if (element.isConnected) continue;
      cleanups.forEach((cleanup) => cleanup());
      watched.delete(element);
    }
  };
  let values = new WeakSet<object>();
  const observer = new MutationObserver(scan);
  const release = () => {
    observer.disconnect();
    watched.forEach((cleanups) => cleanups.forEach((cleanup) => cleanup()));
    watched.clear();
    values = new WeakSet<object>();
    for (const animation of owned) {
      const state = "playState" in animation ? animation.playState : animation.state;
      if (state === "paused") animation.play();
    }
    owned.clear();
  };
  return {
    setPaused(next: boolean) {
      if (next === active) return;
      active = next;
      if (active) {
        scan();
        observer.observe(doc.documentElement, { childList: true, subtree: true, attributes: true, attributeFilter: ["style", "class"] });
      } else release();
    },
    dispose() { active = false; release(); },
  };
}

/**
 * 事件即时同步，并以一秒低频检查兜底无事件的原生隐藏；失焦本身绝不是暂停条件。
 *
 * `queryState` 给调用方把「可见 + 最小化」合并成一次 IPC 的机会：默认回退到
 * 窗口对象上的两个独立调用，行为不变，只是多一条 IPC。
 */
export function startVisualLifecycle(options: {
  doc?: Document;
  getWindow?: () => Promise<WindowState>;
  queryState?: () => Promise<[visible: boolean, minimized: boolean]>;
  onResume?: () => void;
}) {
  const doc = options.doc ?? document;
  const animations = createAnimationPauseController(doc);
  let disposed = false;
  let nativeHidden = false;
  let queryInFlight = false;
  let recheckRequested = false;
  let registered = false;
  let watchdog: ReturnType<typeof setTimeout> | undefined;
  let lastQueryError: string | undefined;
  const cleanups: (() => void)[] = [];
  const publish = () => {
    if (disposed) return;
    const next = doc.visibilityState === "hidden" || nativeHidden;
    if (next === paused) return;
    paused = next;
    if (next) doc.documentElement.dataset.visualPaused = "true";
    else delete doc.documentElement.dataset.visualPaused;
    animations.setPaused(next);
    subscribers.forEach((listener) => listener());
    if (!next) options.onResume?.();
  };
  let native: WindowState | undefined;
  const sync = async () => {
    if (disposed) return;
    publish();
    if (!native) return;
    if (queryInFlight) {
      recheckRequested = true;
      return;
    }
    clearTimeout(watchdog);
    queryInFlight = true;
    try {
      do {
        recheckRequested = false;
        try {
          const [visible, minimized] = options.queryState
            ? await options.queryState()
            : await Promise.all([native.isVisible(), native.isMinimized()]);
          if (disposed) return;
          lastQueryError = undefined;
          nativeHidden = !visible || minimized;
          publish();
        } catch (error) {
          if (disposed) return;
          nativeHidden = false;
          const detail = error instanceof Error ? error.message : String(error);
          if (detail !== lastQueryError) {
            lastQueryError = detail;
            console.warn("[视觉生命周期] 读取窗口可见/最小化状态失败，继续使用页面可见性：", error);
          }
          publish();
        }
      } while (recheckRequested && !disposed);
    } finally {
      queryInFlight = false;
      // WebView2 在失焦后被系统隐藏时可能没有任何页面或窗口事件。
      // 每轮查询结束后才安排下一轮，慢 IPC 不堆叠，卸载后不再安排。
      if (registered && !disposed) watchdog = setTimeout(() => { void sync(); }, 1000);
    }
  };
  const trigger = () => { void sync(); };
  doc.addEventListener("visibilitychange", trigger);
  window.addEventListener(VISUAL_WINDOW_STATE_EVENT, trigger);
  publish();
  if (options.getWindow) void (async () => {
    try {
      native = await options.getWindow!();
      if (disposed) return;
      // 每个监听器立即登记；后续注册失败或卸载都不会泄漏前一个。
      for (const listen of [native.onResized.bind(native), native.onFocusChanged.bind(native)]) {
        const unlisten = await listen(trigger);
        if (disposed) { unlisten(); break; }
        cleanups.push(unlisten);
      }
      if (!disposed) {
        registered = true;
        await sync();
      }
    } catch (error) {
      console.warn("[视觉生命周期] 注册窗口状态监听失败：", error);
    }
  })();
  return () => {
    disposed = true;
    clearTimeout(watchdog);
    doc.removeEventListener("visibilitychange", trigger);
    window.removeEventListener(VISUAL_WINDOW_STATE_EVENT, trigger);
    cleanups.forEach((cleanup) => cleanup());
    animations.dispose();
    paused = false;
    delete doc.documentElement.dataset.visualPaused;
    subscribers.forEach((listener) => listener());
  };
}
