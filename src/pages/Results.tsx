/** 分类结果页：单行状态与操作，分类计数和筛选统一由表格标签承载。 */
import { AlertTriangle, Copy, Download, FolderOpen, Hammer, X } from "lucide-react";
import { useEffect, useId, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { open } from "@tauri-apps/plugin-dialog";
import { checkPath, invalidatePathCheck, wasPathWarningAccepted } from "../lib/path-check";
import { Button, Checkbox } from "../components/ui";
import { DetailPanel, ResultsTable } from "../components/ResultsTable";
import { useApp, summaryStats } from "../store/app";
import { IN_TAURI } from "../lib/bridge";
import * as api from "../lib/bridge";
import { needsAttention } from "../lib/types";
import type { OutputConfig as ExportFormats } from "../lib/types";
import { t } from "../i18n";
import { trimDirSeparators } from "../lib/paths";

export function Results({ embedded = false }: { embedded?: boolean } = {}) {
  const inspectingId = useApp((s) => s.inspectingId);
  const inspect = useApp((s) => s.inspect);
  const live = useApp((s) => s.live);
  const result = useApp((s) => s.result);
  const scanning = useApp((s) => s.scanning);
  const config = useApp((s) => s.config);
  const patchConfig = useApp((s) => s.patchConfig);
  const setModule = useApp((s) => s.setModule);
  const probeClient = useApp((s) => s.probeClient);
  const copySummary = useApp((s) => s.copySummary);
  const openPathSafe = useApp((s) => s.openPathSafe);
  const notify = useApp((s) => s.notify);
  const restored = useApp((s) => s.restored);
  const module = useApp((s) => s.module);
  const classifyTab = useApp((s) => s.classifyTab);
  const workspace = useRef<HTMLDivElement>(null);
  const [attentionOnly, setAttentionOnly] = useState(false);
  const [exporting, setExporting] = useState(false);
  const [exported, setExported] = useState<string[] | null>(null);
  const [exportDir, setExportDir] = useState<string | null>(null);
  const [exportError, setExportError] = useState<string | null>(null);
  const [showExport, setShowExport] = useState(false);
  const [draftFormats, setDraftFormats] = useState<ExportFormats | null>(null);
  const exportRevision = useRef(0);
  const buildRevision = useRef(0);
  const exportDialog = useRef<HTMLDivElement>(null);
  const exportHeading = useId();
  const batchIdentity = scanning ? "scanning" : result ? `${result.directory}:${result.run_id}:${result.finished_at}` : "empty";
  const previousBatch = useRef(batchIdentity);

  useEffect(() => {
    if (previousBatch.current === batchIdentity) return;
    previousBatch.current = batchIdentity;
    exportRevision.current++;
    buildRevision.current++;
    invalidatePathCheck("results-report-output");
    invalidatePathCheck("results-client");
    setShowExport(false);
    setDraftFormats(null);
    setExporting(false);
    setExported(null);
    setExportDir(null);
    setExportError(null);
    setAttentionOnly(false);
  }, [batchIdentity]);

  useEffect(() => () => {
    exportRevision.current++;
    buildRevision.current++;
    invalidatePathCheck("results-report-output");
    invalidatePathCheck("results-client");
  }, []);

  function closeExportPanel() {
    exportRevision.current++;
    invalidatePathCheck("results-report-output");
    setShowExport(false);
    setDraftFormats(null);
    setExporting(false);
  }

  useEffect(() => {
    if (!showExport) return;
    if (workspace.current?.closest("[hidden], [inert]")) {
      closeExportPanel();
      return;
    }
    const previous = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    exportDialog.current?.querySelector<HTMLElement>("button:not(:disabled)")?.focus();
    const onKey = (event: KeyboardEvent) => {
      if (event.defaultPrevented || document.querySelector('[role="alertdialog"][aria-modal="true"]')) return;
      if (event.key === "Escape") {
        event.preventDefault();
        closeExportPanel();
        return;
      }
      if (event.key !== "Tab" || !exportDialog.current) return;
      const controls = Array.from(exportDialog.current.querySelectorAll<HTMLElement>(
        'button:not(:disabled), input:not(:disabled):not([aria-hidden="true"]), [tabindex="0"]',
      ));
      const first = controls[0];
      const last = controls[controls.length - 1];
      const active = document.activeElement;
      if (event.shiftKey && (active === first || !exportDialog.current.contains(active))) {
        event.preventDefault();
        last?.focus();
      } else if (!event.shiftKey && (active === last || !exportDialog.current.contains(active))) {
        event.preventDefault();
        first?.focus();
      }
    };
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("keydown", onKey);
      if (previous?.isConnected && !previous.closest("[hidden], [inert]")) previous.focus();
    };
  }, [showExport, module, classifyTab]);

  const profiles = useMemo(
    () => scanning ? live.filter(Boolean) : result?.profiles ?? live.filter(Boolean),
    [scanning, live, result],
  );
  const stats = useMemo(() => {
    if (!scanning && result) {
      const final = summaryStats(result.summary);
      return {
        total: final?.total ?? profiles.length,
        bothSides: final?.bothSides ?? 0,
        displayOnly: final?.displayOnly ?? 0,
        unresolved: final?.unresolved ?? 0,
        contested: final?.contested ?? 0,
        damaged: final?.damaged ?? 0,
        seconds: final?.seconds ?? null,
      };
    }
    return {
      total: profiles.length,
      bothSides: profiles.filter((p) => p.verdict.requirement === "both-sides").length,
      displayOnly: profiles.filter((p) => p.verdict.requirement === "display-only").length,
      unresolved: profiles.filter((p) => p.verdict.requirement === "unresolved").length,
      contested: profiles.filter((p) => p.verdict.dissenting.length > 0).length,
      damaged: profiles.filter((p) => !p.readable).length,
      seconds: null as string | null,
    };
  }, [scanning, result, profiles]);
  const inspecting = profiles.find((p) => p.id === inspectingId) ?? null;
  const attentionCount = useMemo(() => profiles.filter(needsAttention).length, [profiles]);
  const attentionDetail = checkParts({
    ...stats,
    dependency: profiles.filter((p) => p.verdict.inconclusive?.some((e) => e.provider === "dependency-rescue")).length,
  });
  const hasUsableResult = !scanning && result !== null && stats.bothSides + stats.displayOnly > 0;
  const statusText = scanning
    ? t("results.status.scanning", { total: stats.total })
    : result
      ? t(result.cancelled ? "results.status.cancelled" : restored ? "results.status.restored" : "results.status.complete", {
          total: stats.total, seconds: stats.seconds ?? t("common.dash"),
        })
      : t("results.empty.title");

  function openExportPanel() {
    if (!config || !result || scanning) return;
    setDraftFormats({ ...config.output });
    setExportError(null);
    setShowExport(true);
  }

  async function handleExport() {
    if (!result || scanning || exporting) return;
    if (!IN_TAURI) {
      setExportError(t("results.exportNeedDesktop"));
      return;
    }
    const formats = draftFormats ?? config?.output;
    if (!formats || !Object.values(formats).some(Boolean)) return;
    const revision = ++exportRevision.current;
    invalidatePathCheck("results-report-output");
    setExporting(true);
    setExportError(null);
    setExported(null);
    setExportDir(null);
    try {
      const dir = await open({ directory: true, multiple: false });
      if (typeof dir !== "string" || revision !== exportRevision.current) return;
      const accepted = await checkPath(dir, "output", { scope: "results-report-output", sourcePath: result.directory });
      if (!accepted || revision !== exportRevision.current || useApp.getState().result !== result || useApp.getState().scanning) return;
      const files = await api.exportReport({
        directory: dir,
        profiles: result.profiles,
        summary: result.summary,
        formats: {
          csv: formats.write_csv, json: formats.write_json, summary: formats.write_summary,
          html: formats.write_html, markdown: formats.write_markdown,
        },
      });
      if (revision !== exportRevision.current || useApp.getState().result !== result || useApp.getState().scanning) return;
      setExported(files);
      setExportDir(dir);
      setShowExport(false);
      setDraftFormats(null);
      notify.success(t("notice.exported", { count: files.length }));
      await patchConfig((c) => {
        c.paths.last_export_dir = dir;
        c.output = { ...formats };
      });
    } catch (error) {
      if (revision !== exportRevision.current) return;
      setExportError(api.formatUserError(error));
      notify.error(t("error.withNextStep", { detail: api.formatUserError(error) }));
    } finally {
      if (revision === exportRevision.current) setExporting(false);
    }
  }

  async function takeToBuild() {
    const revision = ++buildRevision.current;
    invalidatePathCheck("results-client");
    const modsDir = result?.directory || useApp.getState().selectedDir || "";
    const scan = result;
    const root = modsDir ? parentOfModsDir(modsDir) : null;
    if (!root) {
      setModule("build");
      notify.warning(t("build.section.pickDesc"));
      return;
    }
    const accepted = await checkPath(root, "client", { scope: "results-client" });
    const current = useApp.getState();
    if (!accepted || revision !== buildRevision.current || current.result !== scan ||
        (current.result?.directory || current.selectedDir || "") !== modsDir) return;
    setModule("build");
    await probeClient(root, wasPathWarningAccepted("results-client", root, "client"));
  }

  return (
    <div ref={workspace} className={`results-workspace flex min-h-0 flex-1 flex-col${embedded ? " results-workspace-embedded" : ""}`}>
      <div className="results-toolbar page-pad-x shrink-0 py-1.5">
        <div className="results-status-row flex min-w-0 flex-wrap items-center gap-x-3 gap-y-1">
          <p role="status" className="min-w-0 text-meta text-ink-muted">{statusText}</p>
          {stats.unresolved > 0 && <span className="text-meta text-unsure">{t("results.check.partUnresolved", { count: stats.unresolved })}</span>}
          {attentionCount > 0 && (
            <Button
              size="sm" variant="ghost" icon={attentionOnly ? <X size={12} /> : <AlertTriangle size={12} />}
              aria-pressed={attentionOnly}
              aria-label={attentionOnly ? t("results.check.clear") : t("results.check.only")}
              title={t("results.check.title", { parts: attentionDetail })}
              onClick={() => setAttentionOnly((value) => !value)}
            >
              {attentionOnly ? t("results.check.clear") : t("results.status.review", { count: attentionCount })}
            </Button>
          )}
          <div className="button-group-surface ml-auto flex shrink-0 items-center gap-1">
            <Button size="sm" variant="ghost" icon={<Download size={12} />} onClick={openExportPanel}
              disabled={!result || scanning} disabledReason={scanning ? t("task.running") : t("results.empty.desc")}>
              {t("results.export")}
            </Button>
            <Button size="sm" variant="ghost" icon={<Copy size={12} />} onClick={() => void copySummary()}
              disabled={profiles.length === 0 || scanning} disabledReason={scanning ? t("task.running") : t("results.empty.desc")}>
              {t("results.copySummary")}
            </Button>
            {hasUsableResult && !embedded && (
              <Button size="sm" variant="ghost" icon={<Hammer size={12} />} onClick={() => void takeToBuild()}>
                {t("results.complete.gotoBuild")}
              </Button>
            )}
          </div>
          {exportError && !showExport && <p role="alert" title={exportError} className="max-w-full truncate text-meta text-destructive">{exportError}</p>}
          {exported && exported.length > 0 && (
            <span className="inline-flex min-w-0 items-center gap-1 text-meta text-keep" title={exported.join("\n")}>
              {t("results.exported", { count: exported.length })}
              {exportDir && IN_TAURI && <Button size="sm" variant="ghost" icon={<FolderOpen size={12} />} onClick={() => void openPathSafe(exportDir)}>{t("common.openFolder")}</Button>}
            </span>
          )}
        </div>
      </div>

      <div className="results-table-shell page-pad-x flex min-h-0 flex-1 flex-col pb-3">
        <div className="card-module results-frame relative flex min-h-0 min-w-0 flex-1">
          <ResultsTable attentionOnly={attentionOnly} onAttentionOnlyChange={setAttentionOnly} />
          {inspecting && <DetailPanel key={inspecting.id} profile={inspecting} onClose={() => inspect(null)} />}
        </div>
      </div>

      {showExport && config && draftFormats && createPortal(
        <div className="fixed inset-0 z-50 flex items-center justify-center bg-canvas/70 p-4"
          onMouseDown={(event) => { if (event.target === event.currentTarget) closeExportPanel(); }}>
          <div ref={exportDialog} role="dialog" aria-modal="true" aria-labelledby={exportHeading}
            className="surface-card flex max-h-[calc(100dvh-32px)] w-full max-w-xl flex-col overflow-y-auto rounded-[var(--radius-card)] p-4 shadow-2xl">
            <div className="mb-3 flex items-center justify-between gap-3">
              <h2 id={exportHeading} className="text-title font-semibold text-ink">{t("results.exportTitle")}</h2>
              <Button size="sm" variant="ghost" aria-label={t("common.close")} onClick={closeExportPanel} icon={<X size={14} />} />
            </div>
            <div className="results-export-formats grid gap-x-4 gap-y-3" style={{ gridTemplateColumns: "repeat(auto-fit, minmax(150px, 1fr))" }}>
              <Checkbox checked={draftFormats.write_csv} onChange={(value) => setDraftFormats((draft) => draft ? { ...draft, write_csv: value } : draft)} label={t("results.exportCsv")} hint={t("results.exportCsvHint")} />
              <Checkbox checked={draftFormats.write_json} onChange={(value) => setDraftFormats((draft) => draft ? { ...draft, write_json: value } : draft)} label={t("results.exportJson")} hint={t("results.exportJsonHint")} />
              <Checkbox checked={draftFormats.write_summary} onChange={(value) => setDraftFormats((draft) => draft ? { ...draft, write_summary: value } : draft)} label={t("results.exportSummary")} hint={t("results.exportSummaryHint")} />
              <Checkbox checked={draftFormats.write_html} onChange={(value) => setDraftFormats((draft) => draft ? { ...draft, write_html: value } : draft)} label={t("results.exportHtml")} hint={t("results.exportHtmlHint")} />
              <Checkbox checked={draftFormats.write_markdown} onChange={(value) => setDraftFormats((draft) => draft ? { ...draft, write_markdown: value } : draft)} label={t("results.exportMarkdown")} hint={t("results.exportMarkdownHint")} />
            </div>
            {exportError && <p role="alert" className="mt-3 whitespace-pre-wrap break-words text-meta text-destructive">{exportError}</p>}
            <div className="mt-4 flex flex-wrap justify-end gap-2">
              <Button size="sm" variant="ghost" onClick={closeExportPanel}>{t("common.cancel")}</Button>
              <Button size="sm" variant="primary" loading={exporting} disabled={!Object.values(draftFormats).some(Boolean)} disabledReason={t("results.exportNeedFormat")} onClick={() => void handleExport()}>{t("results.exportPickDir")}</Button>
            </div>
          </div>
        </div>, document.body,
      )}
    </div>
  );
}

/** 异常明细只列非零项，供紧凑筛选按钮的完整说明使用。 */
function checkParts(stats: { unresolved: number; contested: number; damaged: number; dependency: number }): string {
  const parts: string[] = [];
  if (stats.unresolved > 0) parts.push(t("results.check.partUnresolved", { count: stats.unresolved }));
  if (stats.contested > 0) parts.push(t("results.check.partContested", { count: stats.contested }));
  if (stats.damaged > 0) parts.push(t("results.check.partDamaged", { count: stats.damaged }));
  if (stats.dependency > 0) parts.push(t("results.check.partDependency", { count: stats.dependency }));
  return parts.join(" · ");
}

/** 只在末级目录确为 mods 时使用父目录，不猜测实例根目录。 */
function parentOfModsDir(path: string): string | null {
  const trimmed = trimDirSeparators(path);
  const sep = Math.max(trimmed.lastIndexOf("\\"), trimmed.lastIndexOf("/"));
  if (sep <= 0 || trimmed.slice(sep + 1).toLowerCase() !== "mods") return null;
  const parent = trimmed.slice(0, sep);
  return parent.length > 0 ? parent : null;
}
