import type { ModProfile, OverrideEntry } from "./types";

/** 与后端作用域键保持逐字一致，缺省作用域只解释为旧版全部版本。 */
export function overrideRecordKey(entry: OverrideEntry): string {
  const scope = entry.scope ?? "all";
  if (scope === "file") return JSON.stringify([entry.mod_id, scope, entry.file_sha256?.toLowerCase() ?? null]);
  if (scope === "version-loader") return JSON.stringify([entry.mod_id, scope, entry.mod_version ?? null, entry.loader ?? null]);
  return JSON.stringify([entry.mod_id, scope]);
}

export function matchesOverride(entry: OverrideEntry, profile: ModProfile): boolean {
  if (entry.mod_id !== profile.mod_id) return false;
  if (entry.scope === "file") return Boolean(entry.file_sha256 && profile.file_sha256
    && entry.file_sha256.toLowerCase() === profile.file_sha256.toLowerCase());
  if (entry.scope === "version-loader") return Boolean(entry.mod_version && entry.loader
    && entry.mod_version === profile.version && entry.loader === profile.loader);
  return true;
}

export function resolveOverride(entries: readonly OverrideEntry[], profile: ModProfile): OverrideEntry | undefined {
  let selected: OverrideEntry | undefined;
  let selectedPriority = 0;
  for (const entry of entries) {
    if (!matchesOverride(entry, profile)) continue;
    const priority = entry.scope === "file" ? 3 : entry.scope === "version-loader" ? 2 : 1;
    if (priority > selectedPriority) {
      selected = entry;
      selectedPriority = priority;
      if (priority === 3) break;
    }
  }
  return selected;
}

/** 批量恢复时只检索同标识记录；相同优先级保留原数组中第一条。 */
export function createOverrideResolver(entries: readonly OverrideEntry[]): (profile: ModProfile) => OverrideEntry | undefined {
  const groups = new Map<string, OverrideEntry[]>();
  for (const entry of entries) {
    const group = groups.get(entry.mod_id);
    if (group) group.push(entry);
    else groups.set(entry.mod_id, [entry]);
  }
  return (profile) => resolveOverride(groups.get(profile.mod_id) ?? [], profile);
}
