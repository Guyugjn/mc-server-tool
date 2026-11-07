/**
 * 路径换算的小工具。
 *
 * 实例目录与模组目录的换算由页面和状态管理共用。
 */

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
  const trimmed = instanceDir.replace(/[\\/]+$/, "");
  if (/[\\/]mods$/i.test(trimmed)) return trimmed;
  const sep = trimmed.includes("\\") ? "\\" : "/";
  return `${trimmed}${sep}mods`;
}
