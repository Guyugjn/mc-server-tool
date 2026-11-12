import { describe, expect, it } from "vitest";
import { indicatorGeometry } from "./indicator-geometry";

describe("选中指示器定位", () => {
  it("中间定位按钮组不改变目标相对外层的坐标", () => {
    const root = document.createElement("nav");
    const group = document.createElement("div");
    group.style.position = "relative";
    const button = document.createElement("button");
    root.append(group); group.append(button);
    root.getBoundingClientRect = () => ({ left: 200, top: 100 } as DOMRect);
    button.getBoundingClientRect = () => ({ left: 232.5, top: 148.25, width: 78.75, height: 32 } as DOMRect);
    Object.defineProperties(button, { offsetLeft: { value: 0 }, offsetTop: { value: 0 }, offsetParent: { value: group } });
    expect(indicatorGeometry(root, button)).toEqual({ left: 32.5, top: 48.25, width: 78.75, height: 32 });
  });

  it("容器滚动及边框不能让指示线漂移", () => {
    const root = document.createElement("nav"), button = document.createElement("button");
    root.getBoundingClientRect = () => ({ left: 50, top: 100 } as DOMRect);
    button.getBoundingClientRect = () => ({ left: 65, top: 124, width: 140, height: 36 } as DOMRect);
    Object.defineProperties(root, { clientLeft: { value: 1 }, clientTop: { value: 2 }, scrollLeft: { value: 8 }, scrollTop: { value: 60 } });
    expect(indicatorGeometry(root, button)).toEqual({ left: 22, top: 82, width: 140, height: 36 });
  });
});
