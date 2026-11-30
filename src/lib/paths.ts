/**
 * 路径换算的小工具。
 *
 * 实例目录与模组目录的换算由页面和状态管理共用。
 * 目录身份比较不折叠大小写：大小写敏感的网络盘可能有两个不同目录。
 * 输出目录重叠检查才使用折叠版本，以保守阻止可能相互覆盖的输出。
 */

/** 去掉目录末尾分隔符，保留输入的方向与大小写。 */
export function trimDirSeparators(path: string): string {
  return path.replace(/[\\/]+$/, "");
}

/** 仅供目录身份比较，不改变传给后端的实际路径。 */
export function normalizeDirPath(path: string): string {
  return trimDirSeparators(path.trim().replace(/\\/g, "/"));
}

/** 仅供输出目录重叠检查；不可用于结果复用或扫描目录身份判断。 */
export function normalizeDirPathFolded(path: string): string {
  return normalizeDirPath(path).toLowerCase();
}

/** 已确认的实例根始终有独立的 `mods` 子目录；分隔符跟随原路径。 */
export function modsDirOfInstanceRoot(root: string): string {
  const trimmed = trimDirSeparators(root);
  const sep = Math.max(root.lastIndexOf("\\"), root.lastIndexOf("/"));
  return `${trimmed}${root[sep] === "\\" ? "\\" : "/"}mods`;
}
