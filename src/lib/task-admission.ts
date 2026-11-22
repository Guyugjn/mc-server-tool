let closing = false;

/** 关闭确认与保存期间不接受新的构建，已运行的任务仍由原收尾流程负责。 */
export function setAppClosing(value: boolean): void {
  closing = value;
}

export function isAppClosing(): boolean {
  return closing;
}
