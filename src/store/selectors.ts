import type { ModProfile, ScanSummary } from "../lib/types";
import type { SideFilter } from "./app-types";

const haystackCache = new WeakMap<ModProfile, string>();

/** 按当前筛选条件过滤结果 */
export function filterProfiles(
  profiles: ModProfile[],
  filter: SideFilter,
  search: string,
): ModProfile[] {
  const q = search.trim().toLowerCase();

  return profiles.filter((p) => {
    if (!p) return false;
    if (filter !== "all" && p.verdict.requirement !== filter) return false;
    if (!q) return true;
    return searchHaystack(p).includes(q);
  });
}

/**
 * 一条档案的可搜索文本；缓存键是档案对象本身，扫描/改判会产出新对象。
 */
function searchHaystack(p: ModProfile): string {
  const cached = haystackCache.get(p);
  if (cached !== undefined) return cached;

  const built = [
    p.file_name,
    p.display_name,
    p.mod_id,
    p.description,
    ...p.verdict.supporting.map((e) => e.rationale),
  ]
    .join(" ")
    .toLowerCase();

  haystackCache.set(p, built);
  return built;
}

/** 从汇总里取用于指标卡的数据 */
export function summaryStats(summary: ScanSummary | null) {
  if (!summary) return null;
  return {
    total: summary.total,
    bothSides: summary.both_sides,
    displayOnly: summary.display_only,
    serverOptional: summary.server_optional ?? 0,
    unresolved: summary.unresolved,
    contested: summary.contested,
    damaged: summary.damaged,
    seconds: (summary.elapsed_ms / 1000).toFixed(1),
  };
}
