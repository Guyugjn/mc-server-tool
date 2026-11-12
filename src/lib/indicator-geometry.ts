/** 相对指示器定位容器的布局坐标，不依赖活动按钮的 offsetParent。 */
export function indicatorGeometry(container: HTMLElement, target: HTMLElement) {
  const origin = container.getBoundingClientRect();
  const bounds = target.getBoundingClientRect();
  return {
    left: bounds.left - origin.left - container.clientLeft + container.scrollLeft,
    top: bounds.top - origin.top - container.clientTop + container.scrollTop,
    width: bounds.width,
    height: bounds.height,
  };
}
