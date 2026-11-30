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

import { useState } from "react";
import {
  AlertTriangle,
  Check,
  Copy,
  FileText,
  FolderOpen,
  ServerCrash,
  Stethoscope,
} from "lucide-react";

import { Button, Callout, Section } from "../components/ui";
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
  // 两个复制按钮各自记状态：共用一个会让「复制日志」显示成「复制报告」的反馈
  const [copiedReport, setCopiedReport] = useState(false);
  const [copiedLog, setCopiedLog] = useState(false);
  const [showFullLog, setShowFullLog] = useState(false);
  const [showSharePreview, setShowSharePreview] = useState(false);
  const shareReport = showSharePreview ? buildShareReport(diagnosis) : null;

  async function copyReport(report: string) {
    try {
      await copyToClipboard(report);
      setCopiedReport(true);
      window.setTimeout(() => setCopiedReport(false), 2000);
    } catch {
      setShowSharePreview(true);
    }
  }

  async function copyLog() {
    try {
      await copyToClipboard(diagnosis.log_text);
      setCopiedLog(true);
      window.setTimeout(() => setCopiedLog(false), 2000);
    } catch {
      setShowFullLog(true);
    }
  }

  return (
    <Section title={t("diag.title")} panel={false}>
      <div className="card-module">
        <div className="divide-y divide-hairline">
          {/* 标题行：失败态用 danger 底色，与「搭建完成」的绿底区分开 */}
          <div className="flex items-start gap-2 bg-danger/8 px-4 py-2.5">
            <ServerCrash size={20} className="mt-px shrink-0 text-danger" />
            <div className="min-w-0 flex-1">
              <p className="text-title font-semibold text-ink">{t("diag.title")}</p>
              <p className="mt-0.5 text-micro leading-relaxed text-ink-muted">
                {t("diag.subtitle")}
              </p>
            </div>
          </div>

          {/* 结论 */}
          <div className="space-y-1.5 px-4 py-2.5">
            <Row label={t("diag.kind")} value={diagnosis.title} />
            <Row label={t("diag.summary")} value={diagnosis.summary} />
            {diagnosis.mods.length > 0 && (
              <Row label={t("diag.mods")} value={diagnosis.mods.join("、")} mono />
            )}
          </div>

          {/* 下一步：这条必须是能直接做的动作 */}
          <div className="px-4 py-2.5">
            <Callout tone="info" icon={<Stethoscope size={12} />}>
              <p className="text-micro leading-relaxed">{diagnosis.advice}</p>
            </Callout>
          </div>

          {!!diagnosis.mixin_candidates?.length && (
            <div className="space-y-2 px-4 py-2.5">
              <h3 className="text-micro font-medium text-ink">{t("diag.mixinCandidates")}</h3>
              <p className="text-micro leading-relaxed text-ink-muted">{t("diag.mixinHint")}</p>
              <ul className="divide-y divide-hairline">
                {diagnosis.mixin_candidates.map((candidate, index) => (
                  <li key={`${candidate.file_name}:${candidate.config_path}:${index}`} className="space-y-1 py-2 first:pt-0 last:pb-0">
                    <p className="break-all font-mono text-micro text-ink">{candidate.file_name}</p>
                    <p className="break-all font-mono text-micro text-ink-muted">{candidate.config_path}</p>
                    <p className="break-all text-micro text-ink"><span className="text-ink-muted">{matchLabel(candidate.match_kind)}: </span>{candidate.matched}</p>
                    <p className="break-words text-micro leading-relaxed text-ink-muted">{candidate.rationale}</p>
                  </li>
                ))}
              </ul>
            </div>
          )}
          {!!diagnosis.warnings?.length && (
            <div className="space-y-2 px-4 py-2.5">
              <h3 className="text-micro font-medium text-ink">{t("diag.warnings")}</h3>
              <ul className="list-disc space-y-1 pl-4 text-micro leading-relaxed text-ink-muted">
                {diagnosis.warnings.map((warning, index) => <li key={`${index}:${warning}`}>{warning}</li>)}
              </ul>
            </div>
          )}

          {/* 关键行 */}
          <div className="space-y-1 px-4 py-2.5">
            <p className="text-micro font-medium text-ink-muted">
              {t("diag.highlights")}
            </p>
            {diagnosis.highlights.length === 0 ? (
              <p className="text-micro text-ink-muted">
                {t("diag.noHighlights")}
              </p>
            ) : (
              <pre className="max-h-72 overflow-auto rounded-[calc(var(--radius-control)-2px)] bg-sunken px-3 py-2 font-mono text-micro leading-relaxed whitespace-pre-wrap break-all text-ink">
                {diagnosis.highlights.join("\n")}
              </pre>
            )}
          </div>

          {/* 全文：默认折叠，避免把关键行挤出视野 */}
          <div className="space-y-1.5 px-4 py-2.5">
            <div className="flex items-center gap-2">
              <p className="text-micro font-medium text-ink-muted">
                {t("diag.fullLog")}
              </p>
              <Button
                size="sm"
                variant="ghost"
                onClick={() => setShowFullLog((v) => !v)}
              >
                {showFullLog ? t("diag.collapse") : t("diag.expand")}
              </Button>
            </div>
            {showFullLog && (
              <pre className="max-h-80 overflow-auto rounded-[calc(var(--radius-control)-2px)] bg-sunken px-3 py-2 font-mono text-micro leading-relaxed whitespace-pre-wrap break-all text-ink">
                {diagnosis.log_text}
              </pre>
            )}
          </div>

          {/* 操作 */}
          <div className="space-y-2 px-4 py-2.5">
            <div className="flex flex-wrap gap-1">
              <Button
                size="sm"
                aria-expanded={showSharePreview}
                onClick={() => {
                  setCopiedReport(false);
                  setShowSharePreview((visible) => !visible);
                }}
              >
                {t("diag.previewShare")}
              </Button>
              <Button
                size="sm"
                variant="ghost"
                icon={copiedLog ? <Check size={12} /> : <FileText size={12} />}
                onClick={() => void copyLog()}
              >
                {copiedLog ? t("diag.copied") : t("diag.copyLog")}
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
              <Button size="sm" variant="ghost" onClick={onDismiss}>
                {t("diag.dismiss")}
              </Button>
            </div>
            {shareReport && (
              <div className="space-y-2">
                <pre aria-label={t("diag.previewShare")} className="max-h-48 overflow-auto bg-sunken px-3 py-2 whitespace-pre-wrap break-all">
                  {shareReport}
                </pre>
                <Button size="sm" icon={copiedReport ? <Check size={12} /> : <Copy size={12} />} onClick={() => void copyReport(shareReport)}>
                  {copiedReport ? t("diag.copied") : t("diag.copyShare")}
                </Button>
              </div>
            )}
            <p className="flex items-start gap-1.5 text-micro leading-relaxed text-ink-muted">
              <AlertTriangle size={12} className="mt-0.5 shrink-0" />
              <span>{t("diag.copyHint")}</span>
            </p>
          </div>
        </div>
      </div>
    </Section>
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
    <div className="flex items-start gap-2 text-micro leading-relaxed">
      <span className="w-20 shrink-0 text-ink-muted">{label}</span>
      <span
        className={
          mono ? "min-w-0 flex-1 font-mono break-all text-ink" : "min-w-0 flex-1 text-ink"
        }
      >
        {value}
      </span>
    </div>
  );
}
