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

/**
 * 由实例目录推出它下面的 `mods` 目录。
 *
 * 后端返回的 `instance_dir` 是**实例根**，而分类页要的是 `mods` 本身。
 *
 * ⚠ 分隔符跟随输入：实例路径来自后端（Windows 上就是反斜杠），
 * 但测试与未来可能的跨平台构建会传正斜杠。统一取**已有分隔符**，
 * 而不是硬编码 `\`，否则会出现 `D:/x/mods\` 这种混合路径。
 *
 * 已经以 `mods` 结尾时原样返回，避免拼成 `mods\mods`——
 * 那种路径会让扫描器在 `mods/mods` 里找 jar，扫出 0 个。
 */
export function modsDirOf(instanceDir: string): string {
  const trimmed = trimDirSeparators(instanceDir);
  if (/[\\/]mods$/i.test(trimmed)) return trimmed;
  const sep = trimmed.includes("\\") ? "\\" : "/";
  return `${trimmed}${sep}mods`;
}
