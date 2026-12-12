import { useEffect, useId, useState } from "react";
import { DEFAULT_LOCALE, t } from "../i18n";
import type { ScanStage, StageEstimate } from "../lib/types";
import { useApp } from "../store/app";
import { ProgressBar } from "./ui";

const secondsFormat = new Intl.NumberFormat(DEFAULT_LOCALE, { style: "unit", unit: "second", unitDisplay: "long" });
const minutesFormat = new Intl.NumberFormat(DEFAULT_LOCALE, { style: "unit", unit: "minute", unitDisplay: "long" });
const hoursFormat = new Intl.NumberFormat(DEFAULT_LOCALE, { style: "unit", unit: "hour", unitDisplay: "long" });

function formatEstimate(ms: number) {
  const seconds = ms / 1_000;
  if (seconds <= 10) return t("task.etaSoon");
  if (seconds <= 60) return secondsFormat.format(Math.ceil(seconds / 10) * 10);
  if (seconds <= 300) return minutesFormat.format(Math.ceil(seconds / 60));
  if (seconds <= 3_600) return minutesFormat.format(Math.ceil(seconds / 300) * 5);
  return hoursFormat.format(Math.ceil(seconds / 3_600));
}

function useStageEstimate(estimate: StageEstimate | null, stage: ScanStage | null) {
  const [expiredAt, setExpiredAt] = useState<number | undefined>();
  const deadline = estimate?.expiresAt;
  useEffect(() => {
    if (deadline === undefined) return;
    const wait = deadline - performance.now();
    if (wait <= 0) {
      setExpiredAt(deadline);
      return;
    }
    const timer = setTimeout(() => setExpiredAt(deadline), Math.ceil(wait));
    return () => clearTimeout(timer);
  }, [deadline]);

  const expired = deadline !== undefined && (expiredAt === deadline || performance.now() >= deadline);
  if (stage?.kind === "copying-output") {
    return { state: "copying-output", text: t("task.scanCopyingOutput") };
  }
  if (stage?.kind === "finished" || stage?.kind === "finalizing") {
    return { state: "finalizing", text: t("task.scanFinalizing") };
  }
  if (stage && "done" in stage && stage.total > 0 && stage.done === stage.total) {
    return { state: "stage-complete", text: t("task.scanAwaitNext") };
  }
  if (expired) {
    if (stage?.kind === "online-progress") return { state: "waiting", text: t("task.scanAwaitOnline") };
    if (stage?.kind === "rechecking") return { state: "waiting", text: t("task.scanAwaitRecheck") };
    return { state: "stalled", text: t("task.etaStalled") };
  }
  if (estimate?.state === "estimated") {
    return { state: estimate.state, text: t("task.etaRemaining", { duration: formatEstimate(estimate.remainingMs) }) };
  }
  if (estimate?.state === "sampling") return { state: estimate.state, text: t("task.etaCalculating") };
  return { state: "unknown", text: t("task.etaUnknown") };
}

export function ScanProgress({ className }: { className?: string }) {
  const status = useApp((s) => s.scanTask.status);
  const percent = useApp((s) => s.scanTask.percent);
  const read = useApp((s) => s.scanRead);
  const pending = useApp((s) => s.scanPending);
  const eta = useApp((s) => s.scanEta);
  const stage = useApp((s) => s.stage);
  const estimate = useStageEstimate(status === "running" ? eta : null, stage);
  const estimateId = useId();
  if (status !== "running" && status !== "cancelling" && status !== "success") return null;

  const copying = status === "running" && stage?.kind === "copying-output";
  const finalizing = status === "running" && (stage?.kind === "finished" || stage?.kind === "finalizing");
  const value = status === "success" ? 100 : copying || finalizing ? null
    : percent === null || !Number.isFinite(percent) ? null
    : Math.max(0, Math.min(99, Math.round(percent)));
  return (
    <div data-scan-progress={status} className={className}>
      <div className="grid grid-cols-[minmax(0,1fr)_5ch] items-center gap-2">
        <ProgressBar value={value} label={t(copying ? "task.scanCopyPhase" : "task.scanTitle")} height={9} active={status === "running"}
          describedBy={status === "running" ? estimateId : undefined}
          tone={status === "success" ? "keep" : status === "cancelling" ? "unsure" : "brand"} />
        <span data-scan-percent aria-hidden="true" className="whitespace-nowrap text-right font-mono text-meta font-semibold text-ink tabular-nums">
          {value === null ? t("common.dash") : t("task.percentValue", { percent: value })}
        </span>
      </div>
      <div className="mt-1 grid min-h-4 grid-cols-[minmax(0,1fr)_minmax(0,14rem)] items-start gap-x-3">
        <div className="flex min-w-0 flex-wrap items-center gap-x-4 text-micro leading-4 text-ink-muted tabular-nums">
          <span data-scan-read>{t("task.scanRead", { count: read })}</span>
          <span data-scan-pending>{t("task.scanPending", { count: pending ?? t("common.dash") })}</span>
        </div>
        {status === "running" && (
          <span id={estimateId} data-scan-eta={estimate.state} className="min-w-0 text-right text-micro leading-4 text-ink-muted tabular-nums">
            {estimate.text}
          </span>
        )}
      </div>
    </div>
  );
}
