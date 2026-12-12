/** 本次构建各轮启动的只读观察记录。 */
import { FileText, FolderOpen } from "lucide-react";
import { t } from "../i18n";
import type { LaunchAttempt } from "../lib/types";
import { Button, Callout, Section } from "./ui";

const REASON_KEYS = {
  ready: "launchAttempts.reason.ready",
  "configuration-generated": "launchAttempts.reason.configuration-generated",
  "exited-before-ready": "launchAttempts.reason.exited-before-ready",
  "abnormal-exit": "launchAttempts.reason.abnormal-exit",
  "timed-out": "launchAttempts.reason.timed-out",
  "forced-stop": "launchAttempts.reason.forced-stop",
  cancelled: "launchAttempts.reason.cancelled",
  "infrastructure-error": "launchAttempts.reason.infrastructure-error",
} as const satisfies Record<LaunchAttempt["termination_reason"], string>;

export function LaunchAttemptsPanel({
  attempts,
  onOpenPath,
  title = t("launchAttempts.title"),
  embedded = false,
}: {
  title?: string;
  attempts: LaunchAttempt[];
  onOpenPath: (path: string) => void;
  embedded?: boolean;
}) {
  if (attempts.length === 0) return null;

  const rounds = (
      <ol className="divide-y divide-hairline">
        {attempts.map((attempt, index) => (
          <li key={attempt.attempt_id} className="space-y-2 py-3 first:pt-0 last:pb-0">
            <div className="flex flex-wrap items-baseline justify-between gap-2">
              <h3 className="text-meta font-medium text-ink">
                {t("launchAttempts.round", { count: index + 1 })}
                <span className="ml-2 text-ink-muted">
                  {t(attempt.phase === "configuration" ? "launchAttempts.phase.configuration" : "launchAttempts.phase.verification")}
                </span>
              </h3>
              <span className="text-micro tabular-nums text-ink-muted">
                {t("launchAttempts.duration", { seconds: (Math.max(0, attempt.duration_ms) / 1000).toFixed(2) })}
              </span>
            </div>
            <div className="flex flex-wrap gap-x-4 gap-y-1 text-micro text-ink">
              <span>{t(REASON_KEYS[attempt.termination_reason] ?? "launchAttempts.reason.infrastructure-error")}</span>
              <span>{t("launchAttempts.exit")}: <span className="font-mono">{attempt.exit_code ?? t("launchAttempts.noExit")}</span></span>
            </div>
            {attempt.failure && <p className="break-words text-micro leading-relaxed text-ink-muted">{attempt.failure}</p>}
            {attempt.log_truncated && <Callout tone="warning">{t("launchAttempts.truncated")}</Callout>}
            <div className="flex flex-wrap gap-1">
              {attempt.log_path && <Button size="sm" variant="ghost" icon={<FolderOpen size={12} />} onClick={() => onOpenPath(attempt.log_path)}>{t("launchAttempts.openLog")}</Button>}
              {attempt.observation_path && <Button size="sm" variant="ghost" icon={<FileText size={12} />} onClick={() => onOpenPath(attempt.observation_path)}>{t("launchAttempts.openRecord")}</Button>}
            </div>
          </li>
        ))}
      </ol>
  );
  return embedded ? rounds : <Section title={title} panel={false}>{rounds}</Section>;
}
