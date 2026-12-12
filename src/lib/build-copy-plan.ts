import type { CopyableDir, CopySpec } from "./types";

export const isModsDir = (name: string) => name.toLowerCase() === "mods";

// 后端仍做权威路径校验；这里仅标出配置中可直接辨认的停用项。
const runtimeDirectories = new Set([".fabric", "libraries", "versions", "cache"]);
const launchArtifacts = new Set([
  "run.bat", "run.sh", "win_args.txt", "unix_args.txt", "fabric-server-launcher.properties", "variables.txt", "user_jvm_args.txt",
  "启动服务器.bat", "启动服务器.sh", "启动服务器.ps1", "启动验证未完成-正式属性恢复",
]);
const firstComponent = (path: string) => path.replaceAll("\\", "/").split("/")
  .find((part) => part && part !== ".")?.split(":")[0]?.replace(/[. ]+$/, "").toLowerCase() ?? "";

/** 高级规格优先；不适用或被取消的规格永远不会改为整目录复制。 */
export function resolveBuildCopyPlan(
  dirs: readonly CopyableDir[],
  configuredDirs: readonly string[] | undefined,
  specs: readonly CopySpec[] | undefined,
  selectedDirs: string[] | null,
  selectedSpecs: string[] | null,
  hasWorld: boolean,
) {
  const selectableDirs = dirs.filter((d) => !d.loader_managed && !isModsDir(d.name));
  const knownDirs = selectableDirs.map((d) => d.name);
  const requestedDirs = (selectedDirs ?? (configuredDirs?.length ? configuredDirs : selectableDirs.filter((d) => d.recommended).map((d) => d.name)))
    .filter((name) => knownDirs.includes(name));
  const managed = new Set([...runtimeDirectories, ...dirs.filter((d) => d.loader_managed).map((d) => d.name.toLowerCase())]);
  const advanced = Boolean(specs?.length);
  const selectedKeys = selectedSpecs === null ? null : new Set(selectedSpecs);
  const rules = (specs ?? []).map((spec, index) => {
    const source = firstComponent(spec.source);
    const target = firstComponent(spec.destination.trim() || spec.source);
    const invalidWorld = hasWorld && (!source || source === "saves" || !target || target === "world");
    const reserved = isModsDir(source) || isModsDir(target) || managed.has(source) || managed.has(target) ||
      target.endsWith(".jar") || launchArtifacts.has(target);
    const blocked = invalidWorld ? "world" as const : reserved ? "managed" as const : null;
    const key = JSON.stringify([index, spec]);
    return { key, spec, blocked, selected: !blocked && (selectedKeys === null || selectedKeys.has(key)) };
  });
  return {
    advanced, rules, selectableDirs, knownDirs, requestedDirs,
    copyDirs: advanced ? [] : requestedDirs.filter((name) => !(hasWorld && name.toLowerCase() === "saves")),
    copySpecs: rules.filter((rule) => rule.selected).map((rule) => rule.spec),
  };
}
