import { AlertTriangle } from "lucide-react";
import type { DependencyPreflightReport } from "../lib/types";
import { t } from "../i18n";
import { Badge, Button, Checkbox, Section } from "./ui";

/** 每条预检发现都展示；未知约束和警告不因没有阻断级别而隐藏。 */
export function DependencyPreflightPanel({
  report,
  confirmed,
  disabled = false,
  checking = false,
  onConfirmChange,
  onContinue,
}: {
  report: DependencyPreflightReport;
  confirmed: boolean;
  disabled?: boolean;
  checking?: boolean;
  onConfirmChange: (confirmed: boolean) => void;
  onContinue: () => void;
}) {
  return (
    <Section title={t("dependency.title")} description={t("dependency.description")} panel={false}>
      <div className="space-y-3">
        <p className="text-micro text-ink-muted">{t("dependency.checked", { count: report.checked_mods })}</p>
        <ul className="divide-y divide-hairline" aria-label={t("dependency.title")}>
          {report.findings.map((finding, index) => (
            <li key={`${index}:${finding.mod_id}:${finding.dependency_id}`} className="space-y-1 py-2">
              <div className="flex flex-wrap items-center gap-2">
                <AlertTriangle size={13} className="shrink-0 text-unsure" aria-hidden="true" />
                <span className="selectable min-w-0 break-all font-mono text-meta font-medium">{finding.file_name || finding.mod_id || t("dependency.unknown")}</span>
                <Badge tone={finding.severity === "error" ? "drop" : "unsure"}>{t(finding.severity === "error" ? "dependency.severity.error" : finding.severity === "warning" ? "dependency.severity.warning" : "dependency.severity.unknown")}</Badge>
              </div>
              <p className="whitespace-pre-wrap break-words text-meta text-ink">{finding.message}</p>
              {(finding.dependency_id || finding.required_version || finding.actual_version) && (
                <dl className="flex flex-wrap gap-x-4 gap-y-1 text-micro text-ink-muted">
                  {finding.dependency_id && <div><dt className="inline">{t("dependency.dependency")} · </dt><dd className="selectable inline break-all font-mono">{finding.dependency_id}</dd></div>}
                  {finding.required_version && <div><dt className="inline">{t("dependency.required")} · </dt><dd className="selectable inline break-all font-mono">{finding.required_version}</dd></div>}
                  {finding.actual_version && <div><dt className="inline">{t("dependency.actual")} · </dt><dd className="selectable inline break-all font-mono">{finding.actual_version}</dd></div>}
                </dl>
              )}
            </li>
          ))}
        </ul>
        <Checkbox checked={confirmed} onChange={onConfirmChange} disabled={disabled || checking} label={t("dependency.confirm")} />
        <Button variant="primary" disabled={!confirmed || disabled || checking} loading={checking} onClick={onContinue}>{t("dependency.continue")}</Button>
      </div>
    </Section>
  );
}
