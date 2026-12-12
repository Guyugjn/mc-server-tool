/**
 * 开服检测失败诊断页。
 *
 * 目的很具体：让用户能**一次点完、拿着就能去问 AI**。
 * 所以这一页给三样东西，且都有各自的复制按钮：
 * 1. 一句人话结论（哪类问题、缺了谁）；
 * 2. 关键报错行（几十行，不是几千行）；
 * 3. 完整日志（折叠，需要时展开或直接复制）。
 *
 * 为什么不是弹窗而是页面内一整块：报告里几个字根本放不下异常栈，
 * 而弹窗在小窗口下会变成内部双层滚动条——用户按 Ctrl+A 选不全，
 * 复制出来是断的。
 */

import { useId, useState } from "react";
import {
  AlertTriangle,
  Check,
  Copy,
  FileText,
  FolderOpen,
  ServerCrash,
  Stethoscope,
} from "lucide-react";

import { Button, Callout } from "../components/ui";
import { copyToClipboard } from "../lib/bridge";
import { t } from "../i18n";
import type { LaunchDiagnosis } from "../lib/types";

/** 分享摘要仅输出固定文案与计数，不复制任何来自日志或归档的字符串。 */
function buildShareReport(d: LaunchDiagnosis): string {
  const kinds = new Map([
    ["MissingDependency", "diag.shareMissingDependency"],
    ["ClientClassOnServer", "diag.shareClientClass"],
    ["ModConflict", "diag.shareConflict"],
    ["ScriptIssue", "diag.shareScript"],
    ["WrongJava", "diag.shareJava"],
    ["OutOfMemory", "diag.shareMemory"],
    ["PortInUse", "diag.sharePortInUse"],
  ] as const);
  const kind = [...kinds].find(([id]) => id === d.kind)?.[1] ?? "diag.shareUnknown";
  return [
    t("diag.reportIntro"),
    `【${t("diag.kind")}】${t(kind)}`,
    t("diag.shareCounts", {
      mods: d.mods.length, candidates: d.mixin_candidates?.length ?? 0,
      warnings: d.warnings?.length ?? 0, highlights: d.highlights.length,
    }),
    t("diag.shareExcluded"),
  ].join("\n");
}

function matchLabel(kind: string): string {
  if (kind === "configuration-name") return t("diag.mixinConfiguration");
  if (kind === "mixin-class") return t("diag.mixinClass");
  return t("diag.mixinUnknown");
}

export function LaunchDiagnosisPanel({
  diagnosis,
  onOpenLog,
  onDismiss,
}: {
  diagnosis: LaunchDiagnosis;
  onOpenLog: () => void;
  onDismiss: () => void;
}) {
  const [reportCopy, setReportCopy] = useState<"copied" | "failed" | null>(null);
  const [logCopy, setLogCopy] = useState<"copied" | "failed" | null>(null);
  const [showFullLog, setShowFullLog] = useState(false);
  const [showSharePreview, setShowSharePreview] = useState(false);
  const headingId = useId();
  const fullLogId = useId();
  const sharePreviewId = useId();
  const shareReport = showSharePreview ? buildShareReport(diagnosis) : null;

  async function copyReport(report: string) {
    try {
      await copyToClipboard(report);
      setReportCopy("copied");
    } catch {
      setReportCopy("failed");
      setShowSharePreview(true);
    }
  }

  async function copyLog() {
    try {
      await copyToClipboard(diagnosis.log_text);
      setLogCopy("copied");
    } catch {
      setLogCopy("failed");
      setShowFullLog(true);
    }
  }

  return (
    <section aria-labelledby={headingId} className="launch-diagnosis">
          <header className="launch-diagnosis-heading">
            <ServerCrash size={20} className="shrink-0" aria-hidden />
            <div className="min-w-0 flex-1">
              <h2 id={headingId} className="build-group-title">{t("diag.title")}</h2>
            </div>
            <Button size="sm" variant="ghost" onClick={onDismiss}>{t("diag.dismiss")}</Button>
          </header>

          <dl className="launch-diagnosis-facts">
            <Row label={t("diag.kind")} value={diagnosis.title} />
            <Row label={t("diag.summary")} value={diagnosis.summary} />
            {diagnosis.mods.length > 0 && (
              <Row label={t("diag.mods")} value={diagnosis.mods.join("、")} mono />
            )}
          </dl>

          <div className="launch-diagnosis-part">
            <Callout tone="info" icon={<Stethoscope size={14} aria-hidden />}>
              <p className="text-meta leading-relaxed wrap-anywhere">{diagnosis.advice}</p>
            </Callout>
          </div>

          <div className="launch-diagnosis-part">
            <h3 className="build-group-title">{t("diag.highlights")}</h3>
            {diagnosis.highlights.length === 0 ? (
              <p className="build-stage-summary">{t("diag.noHighlights")}</p>
            ) : (
              <pre tabIndex={0} aria-label={t("diag.highlights")} className="launch-diagnosis-code selectable">
                {diagnosis.highlights.join("\n")}
              </pre>
            )}
          </div>

          {!!diagnosis.mixin_candidates?.length && (
            <div className="launch-diagnosis-part">
              <h3 className="build-group-title">{t("diag.mixinCandidates")}</h3>
              <p className="text-micro leading-relaxed text-ink-muted">{t("diag.mixinHint")}</p>
              <ul className="divide-y divide-hairline">
                {diagnosis.mixin_candidates.map((candidate, index) => (
                  <li key={`${candidate.file_name}:${candidate.config_path}:${index}`} className="space-y-1 py-2 first:pt-0 last:pb-0">
                    <p className="break-all font-mono text-micro text-ink">{candidate.file_name}</p>
                    <p className="break-all font-mono text-micro text-ink-muted">{candidate.config_path}</p>
                    <p className="break-all text-micro text-ink"><span className="text-ink-muted">{matchLabel(candidate.match_kind)}: </span>{candidate.matched}</p>
                    <p className="wrap-anywhere text-micro leading-relaxed text-ink-muted">{candidate.rationale}</p>
                  </li>
                ))}
              </ul>
            </div>
          )}
          {!!diagnosis.warnings?.length && (
            <div className="launch-diagnosis-part">
              <h3 className="build-group-title">{t("diag.warnings")}</h3>
              <ul className="list-disc space-y-1 ps-4 text-meta leading-relaxed text-ink-muted wrap-anywhere">
                {diagnosis.warnings.map((warning, index) => <li key={`${index}:${warning}`}>{warning}</li>)}
              </ul>
            </div>
          )}

          {/* 全文：默认折叠，避免把关键行挤出视野 */}
          <div className="launch-diagnosis-part">
            <div className="build-phase-row">
              <h3 className="build-group-title">
                {t("diag.fullLog")}
              </h3>
              <Button
                size="sm"
                variant="secondary"
                aria-expanded={showFullLog}
                aria-controls={fullLogId}
                onClick={() => setShowFullLog((v) => !v)}
              >
                {showFullLog ? t("diag.collapse") : t("diag.expand")}
              </Button>
            </div>
            <div id={fullLogId} hidden={!showFullLog}>
              {showFullLog && <>
                {logCopy === "failed" && <p role="alert" className="text-meta text-danger">{t("diag.copyFailedManual")}</p>}
                <pre tabIndex={0} aria-label={t("diag.fullLog")} className="launch-diagnosis-code selectable">
                  {diagnosis.log_text}
                </pre>
              </>}
            </div>
          </div>

          {/* 操作 */}
          <div className="launch-diagnosis-part launch-diagnosis-sharing">
            <p className="flex items-start gap-2 text-meta leading-relaxed text-ink-muted">
              <AlertTriangle size={12} className="mt-0.5 shrink-0" aria-hidden />
              <span>{t("diag.copyHint")}</span>
            </p>
            <div className="build-phase-actions">
              <Button
                size="sm"
                aria-expanded={showSharePreview}
                aria-controls={sharePreviewId}
                onClick={() => {
                  setReportCopy(null);
                  setShowSharePreview((visible) => !visible);
                }}
              >
                {t("diag.previewShare")}
              </Button>
              <Button
                size="sm"
                variant="ghost"
                icon={logCopy === "copied" ? <Check size={12} aria-hidden /> : <FileText size={12} aria-hidden />}
                onClick={() => void copyLog()}
              >
                {t("diag.copyLog")}
              </Button>
              {diagnosis.log_path && (
                <Button
                  size="sm"
                  variant="ghost"
                  icon={<FolderOpen size={12} />}
                  onClick={onOpenLog}
                >
                  {t("diag.openLog")}
                </Button>
              )}
            </div>
            <p role="status" className="text-meta text-ink-muted empty:hidden">{logCopy === "copied" && t("diag.copied")}</p>
            <div id={sharePreviewId} className="space-y-2" hidden={!showSharePreview}>
              {shareReport && <>
                {reportCopy === "failed" && <p role="alert" className="text-meta text-danger">{t("diag.copyFailedManual")}</p>}
                 <pre tabIndex={0} aria-label={t("diag.previewShare")} className="launch-diagnosis-code selectable">
                  {shareReport}
                </pre>
                <Button size="sm" icon={reportCopy === "copied" ? <Check size={12} aria-hidden /> : <Copy size={12} aria-hidden />} onClick={() => void copyReport(shareReport)}>
                  {t("diag.copyShare")}
                </Button>
                <p role="status" className="text-meta text-ink-muted empty:hidden">{reportCopy === "copied" && t("diag.copied")}</p>
              </>}
            </div>
          </div>
    </section>
  );
}

/** 一行「标签：值」。值可换行、可等宽。 */
function Row({
  label,
  value,
  mono = false,
}: {
  label: string;
  value: string;
  mono?: boolean;
}) {
  return (
    <div>
      <dt>{label}</dt>
      <dd className={mono ? "selectable font-mono" : undefined}>{value}</dd>
    </div>
  );
}
