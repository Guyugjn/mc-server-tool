/** 可见性、真实动画暂停、竞态和监听器清理的定向回归。 */
import { afterEach, expect, it, vi } from "vitest";
import { JSAnimation, visualElementStore } from "motion/react";
import { createAnimationPauseController, isVisualPaused, startVisualLifecycle } from "./visual-lifecycle";

const disposers: (() => void)[] = [];
afterEach(() => {
  disposers.splice(0).forEach((dispose) => dispose());
  document.body.replaceChildren();
  vi.restoreAllMocks();
  vi.useRealTimers();
});
function 动画(state = "running") {
  const animation = { state, pause: vi.fn(() => { animation.state = "paused"; }), play: vi.fn(() => { animation.state = "running"; }) };
  return animation;
}
function 可见性(hidden: boolean) {
  vi.spyOn(document, "visibilityState", "get").mockReturnValue(hidden ? "hidden" : "visible");
  document.dispatchEvent(new Event("visibilitychange"));
}
async function 完成微任务() { for (let i = 0; i < 8; i++) await Promise.resolve(); }

it("CSS原生、motion JS值和布局动画真实暂停，恢复时不播放原本暂停的动画", () => {
  const element = document.createElement("div");
  document.body.append(element);
  const js = 动画(), layout = 动画(), already = 动画("paused");
  const native = { playState: "running", pause: vi.fn(), play: vi.fn() };
  native.pause.mockImplementation(() => { native.playState = "paused"; });
  native.play.mockImplementation(() => { native.playState = "running"; });
  Object.defineProperty(document, "getAnimations", { configurable: true, value: vi.fn(() => [native]) });
  visualElementStore.set(element, { values: new Map([["height", { animation: js, on: vi.fn(() => () => {}) }], ["opacity", { animation: already, on: vi.fn(() => () => {}) }]]), projection: { currentAnimation: layout } } as never);
  const controller = createAnimationPauseController(document);
  disposers.push(controller.dispose);
  controller.setPaused(true);
  expect(js.pause).toHaveBeenCalledTimes(1);
  expect(layout.pause).toHaveBeenCalledTimes(1);
  expect(native.pause).toHaveBeenCalledTimes(1);
  expect(already.pause).not.toHaveBeenCalled();
  controller.setPaused(false);
  expect(js.play).toHaveBeenCalledTimes(1);
  expect(layout.play).toHaveBeenCalledTimes(1);
  expect(native.play).toHaveBeenCalledTimes(1);
  expect(already.play).not.toHaveBeenCalled();
});

it("隐藏期间新motion动画与新DOM节点同样暂停，重复暂停周期重新订阅", async () => {
  const element = document.createElement("div");
  document.body.append(element);
  let start: () => void = () => {};
  const unlisten = vi.fn();
  const value = { animation: 动画(), on: vi.fn((_name: string, callback: () => void) => { start = callback; return unlisten; }) };
  visualElementStore.set(element, { values: new Map([["height", value]]) } as never);
  const controller = createAnimationPauseController(document);
  disposers.push(controller.dispose);
  controller.setPaused(true);
  value.animation = 动画(); start();
  expect(value.animation.pause).toHaveBeenCalledTimes(1);
  const child = document.createElement("span");
  const newAnimation = 动画();
  visualElementStore.set(child, { values: new Map([["width", { animation: newAnimation, on: () => () => {} }]]) } as never);
  element.append(child);
  await 完成微任务();
  expect(newAnimation.pause).toHaveBeenCalledTimes(1);
  controller.setPaused(false);
  controller.setPaused(true);
  expect(value.on).toHaveBeenCalledTimes(2);
  expect(unlisten).toHaveBeenCalledTimes(1);
});

it("失焦不暂停，可见页面最小化/隐藏暂停并在恢复时同步，监听器完整清理", async () => {
  可见性(false);
  let resize = () => {}, focus = () => {};
  let visible = true, minimized = false;
  const unResize = vi.fn(), unFocus = vi.fn(), resume = vi.fn();
  const native = { isVisible: vi.fn(async () => visible), isMinimized: vi.fn(async () => minimized),
    onResized: vi.fn(async (callback: () => void) => { resize = callback; return unResize; }),
    onFocusChanged: vi.fn(async (callback: () => void) => { focus = callback; return unFocus; }) };
  const stop = startVisualLifecycle({ getWindow: async () => native, onResume: resume });
  disposers.push(stop);
  await 完成微任务();
  focus(); await 完成微任务();
  expect(isVisualPaused()).toBe(false);
  minimized = true; resize(); await 完成微任务();
  expect(document.documentElement.dataset.visualPaused).toBe("true");
  minimized = false; focus(); await 完成微任务();
  expect(isVisualPaused()).toBe(false);
  expect(resume).toHaveBeenCalledTimes(1);
  visible = false; resize(); await 完成微任务();
  expect(isVisualPaused()).toBe(true);
  stop();
  expect(unResize).toHaveBeenCalledTimes(1);
  expect(unFocus).toHaveBeenCalledTimes(1);
  expect(document.documentElement.dataset.visualPaused).toBeUndefined();
  disposers.pop();
});

it("页面隐藏也暂停且不影响业务回调，注册中卸载与权限失败都有安全出口", async () => {
  可见性(false);
  let finish!: (unlisten: () => void) => void;
  const unlisten = vi.fn(), business = vi.fn(), warn = vi.spyOn(console, "warn").mockImplementation(() => {});
  const stop = startVisualLifecycle({ getWindow: async () => ({ isVisible: async () => true, isMinimized: async () => false,
    onResized: () => new Promise((resolve) => { finish = resolve; }), onFocusChanged: async () => () => {} }) });
  await 完成微任务();
  可见性(true);
  expect(isVisualPaused()).toBe(true);
  await Promise.resolve().then(business);
  expect(business).toHaveBeenCalledTimes(1);
  stop(); finish(unlisten); await 完成微任务();
  expect(unlisten).toHaveBeenCalledTimes(1);
  const failureStop = startVisualLifecycle({ getWindow: async () => { throw new Error("权限不足"); } });
  disposers.push(failureStop);
  await 完成微任务();
  expect(warn).toHaveBeenCalledWith("[视觉生命周期] 注册窗口状态监听失败：", expect.any(Error));
});


it("实际motion JSAnimation保持暂停时间轴，不用零时长或跳终点冒充暂停", () => {
  const element = document.createElement("div");
  document.body.append(element);
  const update = vi.fn();
  const animation = new JSAnimation({ keyframes: [0, 100], duration: 1000, autoplay: false, onUpdate: update });
  animation.play();
  visualElementStore.set(element, { values: new Map([["height", { animation, on: () => () => {} }]]) } as never);
  const controller = createAnimationPauseController(document);
  disposers.push(() => { controller.dispose(); animation.stop(); });
  controller.setPaused(true);
  expect(animation.state).toBe("paused");
  expect(animation.duration).toBe(1);
  expect(animation.time).toBeLessThan(1);
  controller.setPaused(false);
  expect(animation.state).toBe("running");
});


it("没有任何窗口或页面事件时一秒检查发现原生隐藏并在恢复后同步", async () => {
  vi.useFakeTimers();
  可见性(false);
  let visible = true;
  const resume = vi.fn();
  const native = { isVisible: vi.fn(async () => visible), isMinimized: vi.fn(async () => false),
    onResized: async () => () => {}, onFocusChanged: async () => () => {} };
  const stop = startVisualLifecycle({ getWindow: async () => native, onResume: resume });
  disposers.push(stop);
  await 完成微任务();
  expect(isVisualPaused()).toBe(false);
  visible = false;
  await vi.advanceTimersByTimeAsync(999);
  expect(isVisualPaused()).toBe(false);
  await vi.advanceTimersByTimeAsync(1);
  expect(document.visibilityState).toBe("visible");
  expect(document.documentElement.dataset.visualPaused).toBe("true");
  visible = true;
  await vi.advanceTimersByTimeAsync(1000);
  expect(isVisualPaused()).toBe(false);
  expect(resume).toHaveBeenCalledTimes(1);
  stop(); disposers.pop();
  const queries = native.isVisible.mock.calls.length;
  await vi.advanceTimersByTimeAsync(5000);
  expect(native.isVisible).toHaveBeenCalledTimes(queries);
  expect(vi.getTimerCount()).toBe(0);
});

it("合并查询时只发一条 IPC，且照样发现原生隐藏", async () => {
  vi.useFakeTimers();
  可见性(false);
  let visible = true;
  const queryState = vi.fn(async (): Promise<[boolean, boolean]> => [visible, false]);
  const native = {
    isVisible: vi.fn(async () => true),
    isMinimized: vi.fn(async () => false),
    onResized: async () => () => {},
    onFocusChanged: async () => () => {},
  };
  const stop = startVisualLifecycle({ getWindow: async () => native, queryState });
  disposers.push(stop);
  await 完成微任务();
  expect(queryState).toHaveBeenCalledTimes(1);
  expect(native.isVisible).not.toHaveBeenCalled();
  expect(native.isMinimized).not.toHaveBeenCalled();
  visible = false;
  await vi.advanceTimersByTimeAsync(1000);
  expect(isVisualPaused()).toBe(true);
  visible = true;
  await vi.advanceTimersByTimeAsync(1000);
  expect(isVisualPaused()).toBe(false);
  stop(); disposers.pop();
});

it("慢查询不叠加且在途事件只合并一次复查，卸载不遗留检查", async () => {
  vi.useFakeTimers();
  可见性(false);
  let finish!: (visible: boolean) => void;
  let focus = () => {};
  const native = { isVisible: vi.fn(() => new Promise<boolean>((resolve) => { finish = resolve; })),
    isMinimized: vi.fn(async () => false), onResized: async () => () => {},
    onFocusChanged: async (callback: () => void) => { focus = callback; return () => {}; } };
  const stop = startVisualLifecycle({ getWindow: async () => native });
  disposers.push(stop);
  await 完成微任务();
  focus(); focus(); focus();
  await vi.advanceTimersByTimeAsync(5000);
  expect(native.isVisible).toHaveBeenCalledTimes(1);
  finish(true); await 完成微任务();
  expect(native.isVisible).toHaveBeenCalledTimes(2);
  stop(); disposers.pop();
  finish(false); await 完成微任务();
  await vi.advanceTimersByTimeAsync(5000);
  expect(native.isVisible).toHaveBeenCalledTimes(2);
  expect(vi.getTimerCount()).toBe(0);
  expect(document.documentElement.dataset.visualPaused).toBeUndefined();
});

it("低频查询相同失败只告警一次，成功后再次失败可重新告警", async () => {
  vi.useFakeTimers();
  可见性(false);
  const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
  const native = { isVisible: vi.fn(async () => { throw new Error("权限不足"); return true; }),
    isMinimized: vi.fn(async () => false), onResized: async () => () => {}, onFocusChanged: async () => () => {} };
  const stop = startVisualLifecycle({ getWindow: async () => native });
  disposers.push(stop);
  await 完成微任务();
  await vi.advanceTimersByTimeAsync(3000);
  expect(warn).toHaveBeenCalledTimes(1);
  native.isVisible.mockResolvedValueOnce(true);
  await vi.advanceTimersByTimeAsync(1000);
  await vi.advanceTimersByTimeAsync(1000);
  expect(warn).toHaveBeenCalledTimes(2);
});
