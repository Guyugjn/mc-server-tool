import { memo, useId, useMemo, useRef, useState, type Ref } from "react";
import { AlertTriangle, ChevronDown } from "lucide-react";
import type { DependencyPreflightFinding, DependencyPreflightReport, DependencyVersionRequirement } from "../lib/types";
import { t } from "../i18n";
import { Badge, Button, Checkbox } from "./ui";

/** 组合关系使用界面文案，具体表达式保留加载器原文。 */
function formatRequirement(requirement: DependencyVersionRequirement): string {
  if (requirement.kind === "any") return t("dependency.version.any");
  if (requirement.kind === "unknown") return requirement.value || t("dependency.unknown");
  const { value } = requirement;
  if (value.length === 0) return t("dependency.unknown");
  if (value.length === 1) return value[0]!;
  return t(requirement.kind === "all" ? "dependency.version.all" : "dependency.version.anyOf", {
    parts: value.map((part) => t("dependency.version.part", { part })).join(t("dependency.version.separator")),
  });
}

const PAGE_SIZE = 40;

function FindingGroup({ label, rows, initiallyOpen = false }: {
  label: string;
  rows: DependencyPreflightFinding[];
  initiallyOpen?: boolean;
}) {
  const labelId = useId();
  const listId = useId();
  const list = useRef<HTMLUListElement>(null);
  const [open, setOpen] = useState(initiallyOpen);
  const [pageIndex, setPageIndex] = useState(0);
  if (rows.length === 0) return null;
  const pages = Math.ceil(rows.length / PAGE_SIZE);
  const page = Math.min(pageIndex, pages - 1);
  const start = page * PAGE_SIZE;
  function goToPage(next: number) {
    setPageIndex(next);
    if (list.current) list.current.scrollTop = 0;
  }
  return (
    <details open={open} onToggle={(event) => setOpen(event.currentTarget.open)} className="dependency-findings-group">
      <summary id={labelId}>
        <span>{t("dependency.groupCount", { label, count: rows.length })}</span>
        <ChevronDown size={15} aria-hidden />
      </summary>
      {open && <>
        <ul ref={list} id={listId} tabIndex={0} aria-labelledby={labelId} className="dependency-findings-list divide-y divide-hairline">
          {rows.slice(start, start + PAGE_SIZE).map((finding, index) => (
            <li key={`${start + index}:${finding.mod_id}:${finding.dependency_id}`} className="dependency-finding-row">
              <div className="flex flex-wrap items-center gap-2">
                <span className="selectable min-w-0 wrap-anywhere font-mono text-meta font-medium">{finding.file_name || finding.mod_id || t("dependency.unknown")}</span>
                <Badge tone={finding.severity === "error" ? "drop" : "unsure"}>{t(finding.severity === "error" ? "dependency.severity.error" : finding.severity === "warning" ? "dependency.severity.warning" : "dependency.severity.unknown")}</Badge>
              </div>
              <p className="whitespace-pre-wrap wrap-anywhere text-meta text-ink">{finding.message}</p>
              {(finding.dependency_id || finding.required_version || finding.actual_version) && (
                <dl className="dependency-finding-meta text-micro text-ink-muted">
                  {finding.dependency_id && <div><dt className="inline">{t("dependency.dependency")} · </dt><dd className="selectable inline break-all font-mono">{finding.dependency_id}</dd></div>}
                  {finding.required_version && <div><dt className="inline">{t("dependency.required")} · </dt><dd className="selectable inline break-all font-mono">{formatRequirement(finding.required_version)}</dd></div>}
                  {finding.actual_version && <div><dt className="inline">{t("dependency.actual")} · </dt><dd className="selectable inline break-all font-mono">{finding.actual_version}</dd></div>}
                </dl>
              )}
            </li>
          ))}
        </ul>
        {pages > 1 && <div className="dependency-findings-pagination text-meta">
          <Button size="sm" variant="ghost" aria-controls={listId} disabled={page === 0}
            onClick={() => goToPage(page - 1)}>{t("dependency.previousPage")}</Button>
          <span role="status">{t("dependency.pageStatus", { page: page + 1, pages })}</span>
          <Button size="sm" variant="ghost" aria-controls={listId} disabled={page + 1 === pages}
            onClick={() => goToPage(page + 1)}>{t("dependency.nextPage")}</Button>
        </div>}
      </>}
    </details>
  );
}

function groupFindings(report: DependencyPreflightReport) {
  const errors: DependencyPreflightFinding[] = [];
  const warnings: DependencyPreflightFinding[] = [];
  const unknown: DependencyPreflightFinding[] = [];
  const platforms: DependencyPreflightFinding[] = [];
  for (const finding of report.findings) {
    if (finding.severity === "error") errors.push(finding);
    else if (finding.severity === "warning") warnings.push(finding);
    else (finding.is_platform ? platforms : unknown).push(finding);
  }

  return { errors, warnings, unknown, platforms };
}

const Findings = memo(function Findings({ groups, token }: { groups: ReturnType<typeof groupFindings>; token: string }) {
  const { errors, warnings, unknown, platforms } = groups;
  return <div className="dependency-findings" key={token}>
        <FindingGroup label={t("dependency.severity.error")} rows={errors} initiallyOpen />
        <FindingGroup label={t("dependency.severity.warning")} rows={warnings} initiallyOpen />
        <FindingGroup label={t("dependency.group.unknown")} rows={unknown} initiallyOpen={errors.length === 0 && warnings.length === 0 && unknown.length <= 5} />
        <FindingGroup label={t("dependency.group.platform")} rows={platforms} />
  </div>;
});

export function DependencyPreflightPanel({ report, confirmed, disabled = false, checking = false,
  onConfirmChange, onContinue, headingRef }: {
  report: DependencyPreflightReport;
  confirmed: boolean;
  disabled?: boolean;
  checking?: boolean;
  onConfirmChange: (confirmed: boolean) => void;
  onContinue: () => void;
  headingRef?: Ref<HTMLHeadingElement>;
}) {
  const headingId = useId();
  const groups = useMemo(() => groupFindings(report), [report]);
  return (
    <section aria-labelledby={headingId} className="dependency-preflight">
      <h3 id={headingId} ref={headingRef} tabIndex={-1} className="build-group-title">
        <AlertTriangle size={15} aria-hidden />
        {t("dependency.title")}
      </h3>
      <p className="build-stage-summary">{t("dependency.description")}</p>
      <p className="dependency-preflight-counts">{t("dependency.findingCounts", {
        checked: report.checked_mods, errors: groups.errors.length, warnings: groups.warnings.length,
        unknown: groups.unknown.length + groups.platforms.length,
      })}</p>
      <div className="dependency-preflight-decision">
        <Checkbox checked={confirmed} onChange={onConfirmChange} disabled={disabled || checking} label={t("dependency.confirm")} />
        <Button variant="primary" disabled={!confirmed || disabled || checking} loading={checking} onClick={onContinue}>{t("dependency.continue")}</Button>
      </div>
      <Findings groups={groups} token={report.token} />
    </section>
  );
}
