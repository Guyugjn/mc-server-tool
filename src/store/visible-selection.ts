import { useLayoutEffect, useRef } from "react";
import { useApp } from "./app";

/** 隐藏时保留最后一次可见快照，不随后台数据更新重渲染。 */
export function useVisibleSelection<T>(active: boolean, select: (state: ReturnType<typeof useApp.getState>) => T, fallback: T): T {
  const current = useApp((state) => active ? select(state) : fallback);
  const previous = useRef(current);
  useLayoutEffect(() => {
    if (active) previous.current = current;
  }, [active, current]);
  return active ? current : previous.current;
}
