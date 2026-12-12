import { loaderLabel } from "../lib/ui-meta";
import { needsAttention, type ModProfile, type ScanSummary } from "../lib/types";
import type { SideFilter } from "./app-types";

const haystackCache = new WeakMap<ModProfile, string>();
const separators = /(?<=[a-z0-9])([._-])(?=[a-z0-9])|[\s\p{P}]+/gu;

function normalizeSearch(value: string): string {
  return value.normalize("NFKC").toLowerCase()
    // 保留版本号、文件名与模组 ID 内部的点、连字符和下划线。
    .replace(separators, (_, internalPunctuation?: string) => internalPunctuation ?? " ")
    .trim();
}

/** 空格、标点分隔关键词；只输入分隔符不视为搜索。 */
export function profileSearchTerms(search: string): string[] {
  const normalized = normalizeSearch(search);
  return normalized ? [...new Set(normalized.split(" "))] : [];
}

/** 按当前筛选条件过滤结果 */
export function filterProfiles(
  profiles: ModProfile[],
  filter: SideFilter,
  search: string,
): ModProfile[] {
  return filterProfilesByTerms(profiles, filter, profileSearchTerms(search));
}

export function filterProfilesByTerms(
  profiles: ModProfile[],
  filter: SideFilter,
  terms: readonly string[],
): ModProfile[] {
  return profiles.filter((p) => {
    if (!p) return false;
    if (filter !== "all" && p.verdict.requirement !== filter) return false;
    if (terms.length === 0) return true;
    const haystack = searchHaystack(p);
    return terms.every((term) => haystack.includes(term));
  });
}

/**
 * 一条档案的可搜索文本；缓存键是档案对象本身，扫描/改判会产出新对象。
 */
function searchHaystack(p: ModProfile): string {
  const cached = haystackCache.get(p);
  if (cached !== undefined) return cached;

  const fields = [
    p.file_name,
    p.display_name,
    p.mod_id,
    p.description,
    p.version,
    p.loader,
    loaderLabel(p.loader),
    ...(p.provides ?? []),
  ];
  for (const mod of p.bundled_mods ?? []) fields.push(mod.mod_id, mod.version);
  for (const group of [p.verdict.supporting, p.verdict.dissenting, p.verdict.inconclusive]) {
    for (const evidence of group ?? []) fields.push(evidence.provider, evidence.provider_label, evidence.rationale);
  }
  const built = normalizeSearch(fields.join(" "));

  haystackCache.set(p, built);
  return built;
}

/** 结果页需要的全部计数，一次遍历得出。 */
export interface ProfileTally {
  total: number;
  bothSides: number;
  serverOptional: number;
  displayOnly: number;
  unresolved: number;
  contested: number;
  damaged: number;
  /** `needsAttention` 为真的条目数 */
  attention: number;
  /** 带 `dependency-rescue` 未决证据的条目数 */
  dependency: number;
}

/**
 * 一次遍历算出结果页的全部计数。
 *
 * 扫描过程中每 50ms 就会有一批新行，旧实现为每个计数各做一次
 * `profiles.filter(...)`；这里把 8 遍遍历合成 1 遍，判定条件仍复用
 * `needsAttention`，不新增第二套口径。
 */
export function tallyProfiles(
  profiles: readonly (ModProfile | null | undefined)[],
): ProfileTally {
  const tally: ProfileTally = {
    total: 0,
    bothSides: 0,
    serverOptional: 0,
    displayOnly: 0,
    unresolved: 0,
    contested: 0,
    damaged: 0,
    attention: 0,
    dependency: 0,
  };
  for (const profile of profiles) {
    if (!profile) continue;
    tally.total += 1;
    switch (profile.verdict.requirement) {
      case "both-sides":
        tally.bothSides += 1;
        break;
      case "display-only":
        tally.displayOnly += 1;
        break;
      case "server-optional":
        tally.serverOptional += 1;
        break;
      case "unresolved":
        tally.unresolved += 1;
        break;
    }
    if (profile.verdict.dissenting.length > 0) tally.contested += 1;
    if (!profile.readable) tally.damaged += 1;
    if (profile.verdict.inconclusive?.some((evidence) => evidence.provider === "dependency-rescue")) {
      tally.dependency += 1;
    }
    if (needsAttention(profile)) tally.attention += 1;
  }
  return tally;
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
