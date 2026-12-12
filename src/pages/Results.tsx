/** 分类结果页：状态与操作在表格上方，分类计数和筛选由表格承载。 */
import { AlertTriangle, Copy, Ellipsis, FileDown, FolderOpen, Server, X } from "lucide-react";
import { useCallback, useContext, useEffect, useId, useMemo, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { checkPath, invalidatePathCheck, wasPathWarningAccepted } from "../lib/path-check";
import { Button, Checkbox } from "../components/ui";
import { DetailPanel, ResultsTable } from "../components/ResultsTable";
import { WorkspaceActiveContext } from "../components/WorkspaceHost";
import { useApp } from "../store/app";
import { summaryStats, tallyProfiles } from "../store/selectors";
import { useVisibleSelection } from "../store/visible-selection";
import { IN_TAURI } from "../lib/bridge";
import * as api from "../lib/bridge";
import type { ModProfile, OutputConfig as ExportFormats } from "../lib/types";
import { t } from "../i18n";
import { trimDirSeparators } from "../lib/paths";

const EMPTY_PROFILES: ModProfile[] = [];

export function Results({ embedded = false, viewOnly = false, classification = false, incompleteClassification = false, actions, secondaryActions }: {
  embedded?: boolean;
  viewOnly?: boolean;
  classification?: boolean;
  incompleteClassification?: boolean;
  actions?: ReactNode;
  secondaryActions?: ReactNode;
} = {}) {
  const workspaceActive = useContext(WorkspaceActiveContext);
  const inspectingId = useVisibleSelection(workspaceActive, (s) => s.inspectingId, null);
  const inspect = useApp((s) => s.inspect);
  const live = useVisibleSelection(workspaceActive, (s) => s.live, EMPTY_PROFILES);
  const result = useVisibleSelection(workspaceActive, (s) => s.result, null);
  const scanning = useVisibleSelection(workspaceActive, (s) => s.scanning, false);
  const scanRead = useVisibleSelection(workspaceActive, (s) => s.scanning ? s.scanRead : 0, 0);
  const config = useVisibleSelection(workspaceActive, (s) => s.config, null);
  const patchConfig = useApp((s) => s.patchConfig);
  const setModule = useApp((s) => s.setModule);
  const probeClient = useApp((s) => s.probeClient);
  const copySummary = useApp((s) => s.copySummary);
  const openPathSafe = useApp((s) => s.openPathSafe);
  const notify = useApp((s) => s.notify);
  const restored = useVisibleSelection(workspaceActive, (s) => s.restored, false);
  const module = useVisibleSelection(workspaceActive, (s) => s.module, "classify");
  const workspace = useRef<HTMLDivElement>(null);
  const [detailHost, setDetailHost] = useState<Element | null>(null);
  const bindWorkspace = useCallback((element: HTMLDivElement | null) => {
    workspace.current = element;
    if (element) setDetailHost(element.closest(".app-shell") ?? document.body);
  }, []);
  const [attentionOnly, setAttentionOnly] = useState(false);
  const [exporting, setExporting] = useState(false);
  const [publishing, setPublishing] = useState(false);
  const [exported, setExported] = useState<api.ExportResult | null>(null);
  const [exportMode, setExportMode] = useState<api.ExportMode>("share");
  const [exportError, setExportError] = useState<string | null>(null);
  const [showExport, setShowExport] = useState(false);
  const [draftFormats, setDraftFormats] = useState<ExportFormats | null>(null);
  const exportRevision = useRef(0);
  const publishingRevision = useRef<number | null>(null);
  const buildRevision = useRef(0);
  const exportDialog = useRef<HTMLDivElement>(null);
  const exportTitle = useRef<HTMLHeadingElement>(null);
  const exportTrigger = useRef<HTMLButtonElement>(null);
  const moreActions = useRef<HTMLDetailsElement>(null);
  const exportHeading = useId();
  const batchIdentity = scanning ? "scanning" : result ? `${result.directory}:${result.run_id}:${result.finished_at}` : "empty";
  const previousBatch = useRef(batchIdentity);

  useEffect(() => {
    if (!workspaceActive || !classification || showExport) return;
    const dismiss = (event: PointerEvent) => {
      const menu = moreActions.current;
      if (menu?.open && event.target instanceof Node && !menu.contains(event.target)) menu.open = false;
    };
    document.addEventListener("pointerdown", dismiss);
    return () => document.removeEventListener("pointerdown", dismiss);
  }, [classification, workspaceActive, showExport]);

  useEffect(() => {
    if (previousBatch.current === batchIdentity) return;
    previousBatch.current = batchIdentity;
    exportRevision.current++;
    buildRevision.current++;
    invalidatePathCheck("results-client");
    setShowExport(false);
    setDraftFormats(null);
    setExporting(false);
    setPublishing(false);
    setExported(null);
    setExportMode("share");
    setExportError(null);
    setAttentionOnly(false);
    if (moreActions.current) moreActions.current.open = false;
  }, [batchIdentity]);

  useEffect(() => () => {
    exportRevision.current++;
    buildRevision.current++;
    invalidatePathCheck("results-client");
  }, []);

  function closeExportPanel() {
    if (publishingRevision.current === exportRevision.current) return;
    exportRevision.current++;
    setShowExport(false);
    setDraftFormats(null);
    setExporting(false);
  }

  useEffect(() => {
    if (!showExport) return;
    if (!workspaceActive || viewOnly) {
      closeExportPanel();
      return;
    }
    const previous = exportTrigger.current;
    exportTitle.current?.focus();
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
      if (!previous?.isConnected || previous.closest("[hidden], [inert]")) return;
      const disclosure = previous.closest<HTMLDetailsElement>("details");
      if (disclosure && !disclosure.open) disclosure.querySelector("summary")?.focus();
      else if (!previous.disabled) previous.focus();
    };
  }, [showExport, module, workspaceActive, viewOnly]);

  const profiles = useMemo(
    () => scanning ? live.filter(Boolean) : result?.profiles ?? live.filter(Boolean),
    [scanning, live, result],
  );
  // 扫描中每批行都会换新引用；一次遍历出全部计数，避免 8 遍 filter。
  const tally = useMemo(() => tallyProfiles(profiles), [profiles]);
  const stats = useMemo(() => {
    if (!scanning && result) {
      const final = summaryStats(result.summary);
      return {
        total: final?.total ?? profiles.length,
        bothSides: final?.bothSides ?? 0,
        serverOptional: final?.serverOptional ?? 0,
        displayOnly: final?.displayOnly ?? 0,
        unresolved: final?.unresolved ?? 0,
        contested: final?.contested ?? 0,
        damaged: final?.damaged ?? 0,
        seconds: final?.seconds ?? null,
      };
    }
    return {
      total: tally.total,
      bothSides: tally.bothSides,
      serverOptional: tally.serverOptional,
      displayOnly: tally.displayOnly,
      unresolved: tally.unresolved,
      contested: tally.contested,
      damaged: tally.damaged,
      seconds: null as string | null,
    };
  }, [scanning, result, profiles, tally]);
  const inspecting = useMemo(() => inspectingId ? profiles.find((p) => p.id === inspectingId) ?? null : null, [profiles, inspectingId]);
  const attentionCount = tally.attention;
  const attentionDetail = useMemo(() => checkParts({
    ...stats,
    dependency: tally.dependency,
  }), [stats, tally]);
  const hasUsableResult = !viewOnly && !scanning && result !== null && stats.bothSides + stats.serverOptional + stats.displayOnly > 0;
  const autoOutput = classification && !scanning && !result?.cancelled ? result : null;
  const autoDirectory = autoOutput?.output_directory;
  const autoError = autoOutput?.output_error;
  const fileFailures = autoOutput?.output_report?.failed;
  const statusText = scanning ? t("results.status.scanning", { total: scanRead })
    : classification && incompleteClassification && !result?.cancelled
      ? t(result ? "results.status.previousBatch" : "results.status.partial", { total: stats.total })
    : classification && result && !result.cancelled && stats.total === 0 ? t("results.noMods")
    : result
      ? t(result.cancelled ? "results.status.cancelled" : restored ? "results.status.restored" : "results.status.complete", {
          total: stats.total, seconds: stats.seconds ?? t("common.dash"),
        })
      : t("results.empty.title");
  const nextHint = !classification || scanning || incompleteClassification ? null
    : autoError ? t("results.next.archiveError")
    : result && stats.total === 0 ? t("results.next.empty")
    : null;
  const primaryAction = !classification || scanning || incompleteClassification || autoError ? null
    : attentionCount > 0 ? "attention"
    : autoDirectory ? "output"
    : hasUsableResult && !embedded ? "build"
    : !viewOnly && result && profiles.length > 0 ? "export" : null;
  const showReportActions = !viewOnly && (!classification || profiles.length > 0);
  const showBuildAction = hasUsableResult && !embedded;

  const exportButton = showReportActions && (
    <Button ref={exportTrigger} size="sm" variant={primaryAction === "export" ? "primary" : "ghost"} icon={<FileDown size={13} aria-hidden />} onClick={openExportPanel}
      disabled={!config || !result || scanning} disabledReason={scanning ? t("task.running") : !config ? t("results.exportConfigUnavailable") : t("results.empty.desc")}>
      {t("results.export")}
    </Button>
  );
  const copyButton = showReportActions && (
    <Button size="sm" variant="ghost" icon={<Copy size={12} aria-hidden />} onClick={() => void copySummary()}
      disabled={profiles.length === 0 || scanning} disabledReason={scanning ? t("task.running") : t("results.empty.desc")}>
      {t("results.copySummary")}
    </Button>
  );
  const buildButton = showBuildAction && (
    <Button size="sm" variant={primaryAction === "build" ? "primary" : "ghost"} icon={<Server size={13} aria-hidden />} onClick={() => void takeToBuild()}>
      {t("results.complete.gotoBuild")}
    </Button>
  );

  function openExportPanel() {
    if (viewOnly || !config || !result || scanning) return;
    setDraftFormats({ ...config.output });
    setExportMode("share");
    setExportError(null);
    setShowExport(true);
  }

  async function handleExport() {
    if (viewOnly || !result || scanning || exporting) return;
    if (!IN_TAURI) {
      setExportError(t("results.exportNeedDesktop"));
      return;
    }
    const formats = draftFormats ?? config?.output;
    if (!formats || !Object.values(formats).some(Boolean)) return;
    const revision = ++exportRevision.current;
    setExporting(true);
    setExportError(null);
    setExported(null);
    try {
      publishingRevision.current = revision;
      setPublishing(true);
      const batch = await api.exportReport({
        mode: exportMode,
        profiles: result.profiles,
        summary: result.summary,
        formats: {
          csv: formats.write_csv, json: formats.write_json, summary: formats.write_summary,
          html: formats.write_html, markdown: formats.write_markdown,
        },
      });
      if (revision !== exportRevision.current || useApp.getState().result !== result || useApp.getState().scanning) return;
      setExported(batch);
      setShowExport(false);
      setDraftFormats(null);
      if (batch.failures.length === 0) {
        notify.success(t("notice.exported", { count: batch.files.length }));
        await patchConfig((c) => {
          c.output = { ...formats };
        });
      } else if (batch.files.length > 0) {
        notify.warning(t("export.partial", { count: batch.files.length, failed: batch.failures.length }));
      } else {
        notify.error(t("export.failed"));
      }
    } catch (error) {
      if (revision !== exportRevision.current) return;
      setExportError(api.formatUserError(error));
      notify.error(t("error.withNextStep", { detail: api.formatUserError(error) }));
    } finally {
      if (publishingRevision.current === revision) publishingRevision.current = null;
      if (revision === exportRevision.current) {
        setPublishing(false);
        setExporting(false);
      }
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
    <div ref={bindWorkspace} className={`results-workspace flex min-h-0 flex-1 flex-col${embedded ? " results-workspace-embedded" : ""}${classification ? " classify-results" : ""}`}>
      <div className="results-toolbar page-pad-x shrink-0 py-1.5">
        <div className="results-status-row flex min-w-0 flex-wrap items-center gap-x-3 gap-y-1">
          {classification ? <div className="classify-results-overview">
            <h2 className="classify-stage-title">{t("classify.tab.results")}</h2>
            <p role="status" className="text-meta text-ink-muted">{statusText}{autoDirectory && !autoError && !incompleteClassification && ` · ${t("results.autoSaved")}`}</p>
          </div> : <p role="status" className="min-w-0 text-meta text-ink-muted">{statusText}</p>}
          {!classification && (stats.unresolved > 0 || (scanning && stats.total > 0)) && (
            <span className={stats.unresolved > 0 ? "text-meta text-unsure" : "text-meta text-ink-muted"}>
              {scanning && result
                ? t("results.check.previousUnresolved", { count: stats.unresolved })
                : t("results.check.partUnresolved", { count: stats.unresolved })}
            </span>
          )}
          {attentionCount > 0 && (
            <Button
              size="sm" variant={primaryAction === "attention" && !attentionOnly ? "primary" : "ghost"} icon={attentionOnly ? <X size={12} /> : <AlertTriangle size={12} />}
              aria-pressed={attentionOnly}
              aria-label={attentionOnly ? t("results.check.clear") : t("results.check.only")}
              title={t("results.check.title", { parts: attentionDetail })}
              onClick={() => setAttentionOnly((value) => !value)}
            >
              {attentionOnly ? t("results.check.clear") : t("results.status.review", { count: attentionCount })}
            </Button>
          )}
          <div className={`${classification ? "classify-results-actions" : "button-group-surface"} ms-auto flex min-w-0 flex-wrap items-center gap-1`}>
            {autoDirectory && <Button size="sm" variant={primaryAction === "output" ? "primary" : "secondary"} icon={<FolderOpen size={13} aria-hidden />}
              title={autoDirectory} onClick={() => void openPathSafe(autoDirectory)}>{t("results.openAutoOutput")}</Button>}
             {(!classification || primaryAction === "export") && exportButton}
             {!classification && copyButton}
             {(!classification || primaryAction === "build") && buildButton}
             {actions}
             {classification && (showReportActions || (showBuildAction && primaryAction !== "build") || secondaryActions) && (
               <details ref={moreActions} className="classify-more" onKeyDown={(event) => {
                 if (event.key !== "Escape" || !event.currentTarget.open || event.defaultPrevented) return;
                 event.currentTarget.open = false;
                 event.currentTarget.querySelector("summary")?.focus();
                 event.stopPropagation();
               }}>
                  <summary><Ellipsis size={15} aria-hidden />{t("results.moreActions")}</summary>
                 <div className="classify-more-actions">
                   {primaryAction !== "export" && exportButton}
                   {copyButton}
                   {primaryAction !== "build" && buildButton}
                   {secondaryActions}
                 </div>
               </details>
             )}
          </div>
          {nextHint && <p className="classify-results-next w-full text-meta text-ink-muted">{nextHint}</p>}
          {autoError && <div className="classify-results-archive-error w-full min-w-0 text-meta">
            <p className="flex items-start gap-2" role="alert"><AlertTriangle size={14} className="mt-0.5 shrink-0" aria-hidden /><span className="min-w-0 break-words">{t("results.autoSaveError", { reason: autoError })}</span></p>
            {!!fileFailures?.length && <details>
              <summary className="cursor-pointer">{t("results.autoSaveDetails")}</summary>
              <ul className="max-h-28 overflow-auto" tabIndex={0}>{fileFailures.map(({ file_name, reason }, index) => (
                <li key={index} className="break-words">{file_name}：{reason}</li>
              ))}</ul>
            </details>}
          </div>}
          {exportError && !showExport && <p role="alert" title={exportError} className="max-w-full truncate text-meta text-danger">{exportError}</p>}
          {exported && (
            <div className="min-w-0 text-meta">
              {exported.failures.length > 0 ? (
                <div role="alert" className="text-danger">
                  <p>{exported.files.length ? t("export.partial", { count: exported.files.length, failed: exported.failures.length }) : t("export.failed")}</p>
                  <ul>{exported.failures.map(({ format, reason }) => (
                    <li key={format} className="break-words">{t("export.failedFormat", { format: reportFormatName(format), reason })}</li>
                  ))}</ul>
                </div>
              ) : null}
              {exported.directory && <Button size="sm" variant="secondary" icon={<FolderOpen size={12} />}
                onClick={() => { if (exported.directory) void openPathSafe(exported.directory); }}>{t("export.openFolder")}</Button>}
              {exported.files.length > 0 && <details open={exported.failures.length > 0 ? true : undefined}>
                <summary className="cursor-pointer text-keep">{t("results.exported", { count: exported.files.length })}</summary>
                <ul>{exported.files.map((path) => (
                  <li key={path} className="flex min-w-0 items-center gap-1">
                    <span title={path} className="break-all">{path}</span>
                    <Button size="sm" variant="ghost" icon={<FolderOpen size={12} />} onClick={() => void openPathSafe(path)}>{t("export.openFile")}</Button>
                  </li>
                ))}</ul>
              </details>}
            </div>
          )}
        </div>
      </div>

      <div className="results-table-shell page-pad-x flex min-h-0 flex-1 flex-col pb-3">
        <div className="card-module results-frame relative flex min-h-0 min-w-0 flex-1">
          <ResultsTable attentionOnly={attentionOnly} onAttentionOnlyChange={setAttentionOnly} viewOnly={viewOnly} compactEmpty={classification} />
        </div>
      </div>

      {inspecting && detailHost && createPortal(
        <div hidden={!workspaceActive} inert={!workspaceActive}>
          <DetailPanel key={inspecting.id} profile={inspecting} active={workspaceActive} viewOnly={viewOnly} onClose={() => inspect(null)} />
        </div>,
        detailHost,
      )}

      {showExport && config && draftFormats && createPortal(
        <div className="fixed inset-0 z-50 flex items-center justify-center bg-canvas/70 p-4"
          onMouseDown={(event) => { if (event.target === event.currentTarget) closeExportPanel(); }}>
          <div ref={exportDialog} role="dialog" aria-modal="true" aria-labelledby={exportHeading}
            className="surface-card flex max-h-[calc(100dvh-32px)] w-full max-w-xl flex-col overflow-y-auto rounded-[var(--radius-card)] p-4 shadow-2xl">
            <div className="mb-3 flex items-center justify-between gap-3">
              <h2 ref={exportTitle} id={exportHeading} tabIndex={-1} className="text-title font-semibold text-ink">{t("results.exportTitle")}</h2>
              <Button size="sm" variant="ghost" aria-label={t("common.close")} disabled={publishing} onClick={closeExportPanel} icon={<X size={14} />} />
            </div>
            <div className="results-export-formats grid gap-x-4 gap-y-3" style={{ gridTemplateColumns: "repeat(auto-fit, minmax(150px, 1fr))" }}>
              <Checkbox checked={draftFormats.write_csv} onChange={(value) => setDraftFormats((draft) => draft ? { ...draft, write_csv: value } : draft)} label={t("results.exportCsv")} hint={t("results.exportCsvHint")} />
              <Checkbox checked={draftFormats.write_json} onChange={(value) => setDraftFormats((draft) => draft ? { ...draft, write_json: value } : draft)} label={t("results.exportJson")} hint={t("results.exportJsonHint")} />
              <Checkbox checked={draftFormats.write_summary} onChange={(value) => setDraftFormats((draft) => draft ? { ...draft, write_summary: value } : draft)} label={t("results.exportSummary")} hint={t("results.exportSummaryHint")} />
              <Checkbox checked={draftFormats.write_html} onChange={(value) => setDraftFormats((draft) => draft ? { ...draft, write_html: value } : draft)} label={t("results.exportHtml")} hint={t("results.exportHtmlHint")} />
              <Checkbox checked={draftFormats.write_markdown} onChange={(value) => setDraftFormats((draft) => draft ? { ...draft, write_markdown: value } : draft)} label={t("results.exportMarkdown")} hint={t("results.exportMarkdownHint")} />
            </div>
            <div className="mt-3 space-y-2">
              <p className="text-meta text-ink-muted">{t("results.exportLocation")}</p>
              <p className="text-meta text-ink-muted">{t("results.exportShareHint")}</p>
              <Checkbox checked={exportMode === "diagnostic"} onChange={(checked) => setExportMode(checked ? "diagnostic" : "share")}
                label={t("results.exportDiagnostic")} hint={t("results.exportDiagnosticHint")} />
            </div>
            {exportError && <p role="alert" className="mt-3 whitespace-pre-wrap break-words text-meta text-danger">{exportError}</p>}
            <div className="mt-4 flex flex-wrap justify-end gap-2">
              <Button size="sm" variant="ghost" disabled={publishing} onClick={closeExportPanel}>{t("common.cancel")}</Button>
              <Button size="sm" variant="primary" loading={exporting} disabled={!Object.values(draftFormats).some(Boolean)} disabledReason={t("results.exportNeedFormat")} onClick={() => void handleExport()}>{t("results.exportNow")}</Button>
            </div>
          </div>
        </div>, document.body,
      )}
    </div>
  );
}

function reportFormatName(format: api.ExportResult["failures"][number]["format"]): string {
  switch (format) {
    case "csv": return t("results.exportCsv");
    case "json": return t("results.exportJson");
    case "summary": return t("results.exportSummary");
    case "html": return t("results.exportHtml");
    case "markdown": return t("results.exportMarkdown");
    case "text": return "TXT";
    case "jsonl": return "JSONL";
  }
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
