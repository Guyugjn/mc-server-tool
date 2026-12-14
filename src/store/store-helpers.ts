import type { ModProfile, ScanSummary, SideRequirement, TaskState } from "../lib/types";
import { t } from "../i18n";

/** 把任务状态推进到「成功」并带上最终计数 */
export function taskSuccess(done: number, total: number, stage: string): TaskState {
  return {
    status: "success",
    stage,
    percent: 100,
    current: null,
    error: null,
    retryable: false,
    logPath: null,
    done,
    total,
  };
}

/** 把任务状态推进到「失败」。`retryable` 决定界面给不给重试按钮 */
export function taskFailed(
  stage: string,
  error: string,
  opts: { retryable?: boolean; logPath?: string | null; done?: number; total?: number } = {},
): TaskState {
  return {
    status: "failed",
    stage,
    percent: null,
    current: null,
    error,
    retryable: opts.retryable ?? true,
    logPath: opts.logPath ?? null,
    done: opts.done ?? 0,
    total: opts.total ?? 0,
  };
}

/** 把任务状态推进到「已取消」，保留已处理数量用于告知「做到哪了」 */
export function taskCancelled(done: number, total: number, stage: string): TaskState {
  return {
    status: "cancelled",
    stage,
    percent: null,
    current: null,
    error: null,
    retryable: true,
    logPath: null,
    done,
    total,
  };
}

/** 构造一个空汇总。局部重扫合并时作为找不到旧汇总时的兜底 */
export function emptySummary(): ScanSummary {
  return {
    total: 0,
    both_sides: 0,
    display_only: 0,
    server_optional: 0,
    unresolved: 0,
    contested: 0,
    damaged: 0,
    elapsed_ms: 0,
  };
}

/** 把一侧需求转成显示名。通知文案要用，不给参数就退化成原值 */
export function sideLabel(req: SideRequirement): string {
  switch (req) {
    case "both-sides":
      return t("side.both");
    case "server-optional":
      return t("side.optional");
    case "display-only":
      return t("side.client");
    case "unresolved":
      return t("side.unresolved");
    default:
      return String(req);
  }
}

/** 人工标记与人工依据任一存在，都不能冒充自动裁决。 */
function hasManualVerdict(profile: ModProfile): boolean {
  return profile.overridden || [
    ...profile.verdict.supporting,
    ...profile.verdict.dissenting,
    ...profile.verdict.inconclusive,
  ].some((evidence) => evidence.provider === "manual");
}

export function automaticBaselines(profiles: ModProfile[]): ModProfile[] {
  return profiles.filter((profile) => !hasManualVerdict(profile));
}

/**
 * 重新统计汇总。
 *
 * 改判、恢复结果之后都要调一次，否则指标卡的数会和列表对不上。
 */
export function recountAll(profiles: ModProfile[], base: ScanSummary): ScanSummary {
  const s: ScanSummary = {
    ...base,
    total: profiles.length,
    both_sides: 0,
    display_only: 0,
    server_optional: 0,
    unresolved: 0,
    contested: 0,
    damaged: 0,
  };

  for (const p of profiles) {
    if (!p.readable) s.damaged += 1;
    if (p.verdict.dissenting.length > 0) s.contested += 1;
    switch (p.verdict.requirement) {
      case "both-sides":
        s.both_sides += 1;
        break;
      case "server-optional":
        s.server_optional = (s.server_optional ?? 0) + 1;
        break;
      case "display-only":
        s.display_only += 1;
        break;
      case "unresolved":
        s.unresolved += 1;
        break;
    }
  }

  return s;
}

// 视觉暂停不改扫描、下载、生成和日志订阅；只隔离已经发出的视觉请求。
