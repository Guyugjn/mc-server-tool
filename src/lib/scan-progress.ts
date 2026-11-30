import type { ScanStage, StageEstimate } from "./types";

type Phase = "preparing" | "enumerating" | "reading" | "online" | "recheck" | "finished" | "finalizing" | "copying-output";
type Counter = { done: number; total: number };
type Sample = { at: number; done: number };
const phaseOrder: readonly Phase[] = ["preparing", "enumerating", "reading", "online", "recheck", "finished", "finalizing", "copying-output"];
const SAMPLE_INTERVAL_MS = 1_500;
const ESTIMATE_UPDATE_MS = 6_000;
const NO_PROGRESS_MS = 15_000;
const MAX_PROGRESS_WAIT_MS = 45_000;

function phaseOf(stage: ScanStage): Phase | undefined {
  switch (stage.kind) {
    case "preparing":
    case "enumerating":
    case "finished":
    case "copying-output":
    case "finalizing": return stage.kind;
    case "reading-metadata":
    case "local-verdict": return "reading";
    case "querying-source":
    case "online-progress": return "online";
    case "rechecking": return "recheck";
    case "retrying": return undefined;
  }
}

function createStageEstimator() {
  let sample: Sample | undefined;
  let lastAdvance: Sample | undefined;
  let intervals: number[] = [];
  let smoothed: number | undefined;
  let published: { at: number; remainingMs: number } | undefined;

  function expiresAt() {
    const timeout = Math.min(MAX_PROGRESS_WAIT_MS, Math.max(NO_PROGRESS_MS, (smoothed ?? 0) * 4));
    return Math.ceil((lastAdvance!.at + timeout) / 1_000) * 1_000;
  }

  return (done: number, total: number, now: number): StageEstimate | null => {
    if (done >= total) return null;
    if (!lastAdvance || (done > lastAdvance.done && now >= expiresAt())) {
      sample = lastAdvance = { at: now, done };
      intervals = [];
      smoothed = published = undefined;
    } else if (done > lastAdvance.done) {
      lastAdvance = { at: now, done };
      if (sample && now - sample.at >= SAMPLE_INTERVAL_MS) {
        intervals.push((now - sample.at) / (done - sample.done));
        if (intervals.length > 5) intervals.shift();
        sample = lastAdvance;
        if (intervals.length >= 3) {
          const ordered = [...intervals].sort((a, b) => a - b);
          const median = (ordered[Math.floor((ordered.length - 1) / 2)]! + ordered[Math.floor(ordered.length / 2)]!) / 2;
          smoothed = smoothed === undefined ? median : smoothed * 0.75 + median * 0.25;
          if (!published || now - published.at >= ESTIMATE_UPDATE_MS) {
            published = { at: now, remainingMs: (total - done) * smoothed };
          }
        }
      }
    }
    const deadline = expiresAt();
    return published
      ? { state: "estimated", remainingMs: published.remainingMs, expiresAt: deadline }
      : { state: "sampling", expiresAt: deadline };
  };
}

/** 用真实完成计数推进；当候选总量确定时，只重新分配尚未显示的进度。 */
export function createScanProgress(mayGoOnline: boolean, mayRecheck: boolean) {
  let phase: Phase = "preparing";
  let stageTime = -Infinity;
  let fileCount: number | null = null;
  let read = 0;
  let onlineTotal = 0;
  let counter: Counter | null = null;
  let percent: number | null = null;
  let phaseStart = 0;
  let phaseEnd = 0;
  let estimate = createStageEstimator();
  let description: ScanStage = { kind: "preparing" };

  return {
    get read() { return read; },
    get fileCount() { return fileCount; },
    update(stage: ScanStage, now: number) {
      const next = phaseOf(stage) ?? phase;
      if (now < stageTime || phaseOrder.indexOf(next) < phaseOrder.indexOf(phase)) return null;
      // 来源分派与重试不是完成回执，不参与计数、计时或阶段切换。
      if (stage.kind === "querying-source" || stage.kind === "retrying") return null;
      const changed = next !== phase;
      if ("done" in stage && !changed && counter && (stage.total !== counter.total || stage.done <= counter.done)) return null;
      if (!changed && (stage.kind === "finished" || stage.kind === "finalizing" || stage.kind === "copying-output")) return null;
      if (changed) {
        counter = null;
        estimate = createStageEstimator();
        phaseStart = percent ?? 0;
      }
      phase = next;
      stageTime = now;
      description = stage;

      switch (stage.kind) {
        case "enumerating":
          fileCount = stage.found;
          break;
        case "reading-metadata":
        case "local-verdict":
          fileCount = stage.total;
          read = Math.max(read, Math.min(stage.done, stage.total));
          break;
        case "online-progress":
          read = fileCount ?? read;
          onlineTotal = stage.total;
          break;
        case "rechecking":
          read = fileCount ?? read;
          break;
        case "finished":
        case "finalizing":
          // 核心扫描在取消时也会汇总；汇总与后置校验不折算为成功。
          read = Math.max(read, stage.total);
          if (stage.kind === "finalizing") fileCount ??= stage.total;
          break;
      }

      if ("done" in stage) {
        if (counter === null) {
          const future = phase === "reading"
            ? (mayGoOnline ? stage.total : 0) + (mayRecheck ? stage.total : 0)
            : phase === "online" && mayRecheck ? onlineTotal : 0;
          phaseEnd = stage.total > 0 ? phaseStart + (99 - phaseStart) * stage.total / (stage.total + future) : phaseStart;
        }
        const done = Math.max(0, Math.min(stage.done, stage.total));
        counter = { done, total: stage.total };
        if (stage.total > 0) percent = Math.max(phaseStart, phaseStart + (phaseEnd - phaseStart) * done / stage.total);
        description = { ...stage, done };
      }

      return {
        done: counter?.done ?? read,
        total: counter?.total ?? fileCount ?? 0,
        read,
        percent,
        eta: counter && counter.total > 0 ? estimate(counter.done, counter.total, now) : null,
        description,
      };
    },
  };
}
