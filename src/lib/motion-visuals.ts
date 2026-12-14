/** 对 motion 内部 visualElementStore 的唯一访问点。 */
import { visualElementStore } from "motion/react";

export type MotionValueLike = {
  animation?: unknown;
  on?: (event: "animationStart", callback: () => void) => () => void;
};

export type MotionVisualLike = {
  values?: Iterable<MotionValueLike>;
  projection?: { currentAnimation?: unknown };
};

export interface MotionVisualSource {
  get(element: Element): MotionVisualLike | undefined;
}

/**
 * 读取 motion 的视觉元素记录；内部结构变化或字段缺失时退回只用
 * `document.getAnimations()` 的路径，而不是让整个暂停功能报错。
 */
export function defaultMotionVisualSource(): MotionVisualSource {
  const store = visualElementStore as unknown as {
    get?: (element: Element) => unknown;
  };
  return {
    get(element) {
      if (typeof store.get !== "function") return undefined;
      try {
        const visual = store.get(element);
        return visual && typeof visual === "object"
          ? (visual as MotionVisualLike)
          : undefined;
      } catch {
        return undefined;
      }
    },
  };
}
