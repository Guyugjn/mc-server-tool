import { useContext, useEffect, useId, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { Check, ChevronDown, ChevronRight, FileText, FolderInput, FolderOpen, RotateCw, Square, Trash2 } from "lucide-react";
import { open } from "@tauri-apps/plugin-dialog";
import { t } from "../i18n";
import { formatUserError, IN_TAURI } from "../lib/bridge";
import { classifyStepStates, FLOWS, isCompleteScanFor } from "../lib/flow";
import { checkPath, invalidatePathCheck } from "../lib/path-check";
import { normalizeDirPath } from "../lib/paths";
import { formatWhen } from "../lib/units";
import { useApp, type ClassifyTab } from "../store/app";
import { Results } from "../pages/Results";
import { BuildWorkspace } from "./BuildWorkspace";
import { ClassifyLogPanel } from "./ClassifyLogPanel";
import { ScanPlay } from "./ScanPlay";
import { ScanProgress } from "./ScanProgress";
import { WorkspaceActiveContext, WorkspaceHost } from "./WorkspaceHost";
import { WorkspaceEntry } from "./WorkspaceEntry";
import { Button, Callout, IconButton } from "./ui";
import "./classify-workbench.css";

const stagePrefix = "classify-stage";
const titles = [t("classify.steps.pick"), t("classify.steps.scan"), t("classify.tab.results")] as const;

export function ClassifyWorkspace({ tab, children }: { tab: ClassifyTab; children?: ReactNode }) {
  const selectedDir = useApp((s) => s.selectedDir);
  const result = useApp((s) => s.result);
  const scanning = useApp((s) => s.scanning);
  const scanStatus = useApp((s) => s.scanTask.status);
  const hasLive = useApp((s) => s.live.length > 0);
  const otherTasksActive = useApp(otherTasksBusy);
  const clearingResult = useApp((s) => s.clearingResult);
  const configReady = useApp((s) => s.config !== null);
  const setTab = useApp((s) => s.setClassifyTab);
  const active = useContext(WorkspaceActiveContext);
  const hasDirectory = Boolean(selectedDir.trim());
  const matchingResult = result && hasDirectory && normalizeDirPath(result.directory) === normalizeDirPath(selectedDir) ? result : null;
  const scanBusy = scanning || scanStatus === "running" || scanStatus === "cancelling";
  const hasCompleteScan = !scanBusy && scanStatus !== "failed" && scanStatus !== "cancelled" && !!matchingResult && !matchingResult.cancelled;
  const emptyScan = hasCompleteScan && matchingResult?.summary?.total === 0;
  const canReview = !!matchingResult || (!scanBusy && hasDirectory && !result && hasLive);
  const reachableStep = canReview ? 3 : hasDirectory ? 2 : 1;
  const requestedStep = FLOWS.classify.steps.findIndex((step) => step.classifyTab === tab) + 1;
  const defaultStep = hasDirectory ? 2 : 1;
  const activeStep = requestedStep > reachableStep ? defaultStep : requestedStep || defaultStep;
  const completedBatch = hasCompleteScan && matchingResult ? `${matchingResult.run_id}:${matchingResult.finished_at}` : null;
  const lastCompletion = useRef<string | null>(null);
  const scanStage = useRef<HTMLElement>(null);
  const reviewStage = useRef<HTMLElement>(null);
  const focusNext = useRef<number | null>(null);
  const { picking, pickDirectory } = useDirectoryPicker(active);
  const [logsOpen, setLogsOpen] = useState(false);
  const logId = useId();

  useEffect(() => {
    if (!completedBatch || lastCompletion.current === completedBatch) return;
    lastCompletion.current = completedBatch;
    if (tab === "flow" || tab === "scan") {
      if (active && scanStage.current?.contains(document.activeElement)) focusNext.current = 3;
      setTab("results");
    }
  }, [active, tab, completedBatch, setTab]);

  useLayoutEffect(() => {
    if (!active) { focusNext.current = null; return; }
    if (focusNext.current !== activeStep) return;
    focusNext.current = null;
    (activeStep === 2 ? scanStage.current : reviewStage.current)?.focus();
  }, [active, activeStep]);

  const browseDisabled = !IN_TAURI ? t("error.browserPreview") : scanBusy || clearingResult ? t("task.running")
    : otherTasksActive ? t("classify.steps.busy") : undefined;
  const scanDisabled = browseDisabled ?? (!configReady ? t("common.loading") : undefined);

  function startFromResult() {
    if (scanDisabled || picking || !hasDirectory) return;
    focusNext.current = 2;
    setTab("scan");
    void useApp.getState().runScan({ autoOutput: true });
  }

  async function chooseDirectory() {
    if (browseDisabled || picking) return;
    await pickDirectory(() => { if (activeStep !== 2) focusNext.current = 2; });
  }

  function goToStep(step: 2 | 3) {
    if (step > reachableStep) return;
    focusNext.current = step;
    selectStep(step);
  }

  function selectStep(step: number) {
    const route = FLOWS.classify.steps[step - 1]?.classifyTab;
    if (route && step <= reachableStep) setTab(route);
  }

  const states = classifyStepStates({ selectedDir, scanning: scanBusy, hasResult: hasCompleteScan });
  const blockedReason = !hasDirectory ? t("classify.steps.needDirectory") : t("classify.steps.needScan");

  return (
    <BuildWorkspace
      steps={FLOWS.classify.steps.map((step, index) => ({ id: step.id, title: titles[index]!, state: states[index]! }))}
      activeStep={activeStep}
      reachableStep={reachableStep}
      onSelect={selectStep}
      blockedReason={blockedReason}
      navigationLabel={t("classify.steps.navigation")}
      stageIdPrefix={stagePrefix}
      fillContent
      showFooter={false}
    >
      <WorkspaceHost active={activeStep === 1}>
        <section id={`${stagePrefix}-1`} aria-labelledby={`${stagePrefix}-directory-heading`} className="build-workspace-scroll classify-directory-stage">
          <DirectoryStep picking={picking} onPick={chooseDirectory} disabledReason={browseDisabled} onContinue={() => goToStep(2)} />
        </section>
      </WorkspaceHost>
      <WorkspaceHost active={activeStep === 2}>
        <section ref={scanStage} tabIndex={-1} id={`${stagePrefix}-2`} aria-label={titles[1]} className="classify-scan-stage">
          <ScanControls canStart={hasDirectory} onReview={hasCompleteScan ? () => goToStep(3) : undefined}
            onPick={chooseDirectory} picking={picking} browseDisabled={browseDisabled} />
          <Button className="classify-log-toggle" size="sm" variant="secondary" icon={<FileText size={14} aria-hidden />}
            trailing={<ChevronDown className="classify-log-chevron" size={14} aria-hidden />} aria-expanded={logsOpen} aria-controls={logId}
            onClick={() => setLogsOpen((open) => !open)}>{t("classify.tab.logs")}</Button>
          <div id={logId} className="classify-log-stage" hidden={!logsOpen}>
            <WorkspaceHost active={logsOpen}><ClassifyLogPanel standalone /></WorkspaceHost>
          </div>
        </section>
      </WorkspaceHost>
      <WorkspaceHost active={activeStep === 3}>
        <section ref={reviewStage} tabIndex={-1} id={`${stagePrefix}-3`} aria-label={titles[2]} className="classify-review-stage flex min-h-0 flex-1 flex-col">
          {scanBusy && <ScanControls canStart={false} />}
          {!scanBusy && !hasCompleteScan && <Callout tone="warning">{t("classify.steps.readOnly")}</Callout>}
          {children ?? <Results viewOnly={!hasCompleteScan || otherTasksActive} incompleteClassification={!hasCompleteScan} classification
            secondaryActions={hasDirectory && hasCompleteScan && !emptyScan ?
              <Button size="sm" variant="ghost" icon={<RotateCw size={13} aria-hidden />}
                disabled={Boolean(scanDisabled) || picking} disabledReason={scanDisabled} onClick={startFromResult}>{t("build.classify.rerun")}</Button> : undefined}
            actions={!scanBusy && hasDirectory ? <>
            {(!hasCompleteScan || emptyScan) && (
            <Button size="sm" variant={hasCompleteScan ? "ghost" : "primary"} icon={<RotateCw size={13} aria-hidden />}
              disabled={Boolean(scanDisabled) || picking} disabledReason={scanDisabled} onClick={startFromResult}>{t("build.classify.rerun")}</Button>)}
            <Button size="sm" variant={emptyScan ? "primary" : "ghost"} icon={<FolderInput size={13} aria-hidden />} loading={picking}
              disabled={Boolean(browseDisabled)} disabledReason={browseDisabled} onClick={() => void chooseDirectory()}>{t("results.changeDirectory")}</Button>
          </> : undefined} />}
        </section>
      </WorkspaceHost>
    </BuildWorkspace>
  );
}

type ClassifyTaskSnapshot = Pick<ReturnType<typeof useApp.getState>, "importBusy" | "building">;

function otherTasksBusy(state: ClassifyTaskSnapshot): boolean {
  return state.importBusy || state.building;
}

function useDirectoryPicker(active: boolean) {
  const scope = "classify-directory-picker";
  const pickRevision = useRef(0);
  const pickingRef = useRef(false);
  const [picking, setPicking] = useState(false);

  useLayoutEffect(() => {
    const unsubscribe = useApp.subscribe((next, previous) => {
      if (!pickingRef.current || (next.module === previous.module && next.classifyTab === previous.classifyTab
        && next.selectedDir === previous.selectedDir && !next.scanning && !next.clearingResult && !otherTasksBusy(next))) return;
      pickRevision.current++;
      invalidatePathCheck(scope);
    });
    return () => {
      unsubscribe();
      if (pickingRef.current) {
        pickRevision.current++;
        invalidatePathCheck(scope);
      }
    };
  }, [active]);

  async function pickDirectory(onAccepted: () => void) {
    const previous = useApp.getState();
    const blocked = (state: typeof previous) => state.scanning || state.clearingResult || otherTasksBusy(state);
    if (!active || !IN_TAURI || pickingRef.current || blocked(previous)) return;
    const revision = ++pickRevision.current;
    const isCurrent = () => {
      const current = useApp.getState();
      return revision === pickRevision.current && !blocked(current)
        && current.module === "classify" && current.classifyTab === previous.classifyTab && current.selectedDir === previous.selectedDir;
    };
    pickingRef.current = true;
    setPicking(true);
    try {
      const picked = await open({ directory: true, multiple: false });
      if (typeof picked !== "string" || !isCurrent()) return;
      const accepted = await checkPath(picked, "mods", { scope });
      if (accepted && isCurrent()) {
        onAccepted();
        useApp.getState().setSelectedDir(picked);
        useApp.getState().setClassifyTab("scan");
      }
    } catch (error) {
      if (isCurrent()) useApp.getState().notify.error(t("error.withNextStep", { detail: formatUserError(error) }));
    } finally {
      pickingRef.current = false;
      setPicking(false);
    }
  }

  return { picking, pickDirectory };
}

function DirectoryStep({ picking, onPick, disabledReason, onContinue }: {
  picking: boolean; onPick: () => Promise<void>; disabledReason?: string; onContinue: () => void;
}) {
  const selectedDir = useApp((s) => s.selectedDir);
  const result = useApp((s) => s.result);
  const clearResult = useApp((s) => s.clearResult);
  return (
    <WorkspaceEntry empty={!selectedDir}>
      <header className="classify-stage-heading">
        <h2 id={`${stagePrefix}-directory-heading`} className={selectedDir ? "classify-stage-title" : "workspace-entry-title"}>{titles[0]}</h2>
        {!selectedDir && <p id={`${stagePrefix}-directory-hint`} className="text-body text-ink-muted">{t("classify.steps.pickHint")}</p>}
      </header>
      <div className="classify-directory-row">
        {selectedDir && <DirectoryPath path={selectedDir} />}
        <div className="classify-directory-actions">
          <Button variant={selectedDir ? "secondary" : "primary"} size={selectedDir ? "md" : "lg"} icon={<FolderInput size={16} aria-hidden />} loading={picking}
            disabled={Boolean(disabledReason)} disabledReason={disabledReason} aria-describedby={selectedDir ? undefined : `${stagePrefix}-directory-hint`}
            onClick={() => void onPick()}>{t("build.workspace.browse")}</Button>
          {result && <IconButton icon={<Trash2 size={14} aria-hidden />} label={t("classify.clearResult")} disabled={Boolean(disabledReason) || picking}
             onClick={() => void clearResult()} />}
          {selectedDir && <Button variant="primary" trailing={<ChevronRight size={14} aria-hidden />}
             disabled={picking} onClick={onContinue}>{t("classify.steps.goScan")}</Button>}
        </div>
      </div>
    </WorkspaceEntry>
  );
}

function DirectoryPath({ path }: { path: string }) {
  return (
    <div className="classify-directory-path">
      <div className="classify-directory-path-mark" aria-hidden="true"><FolderOpen size={18} /></div>
      <dl className="classify-directory-path-copy">
        <dt>{t("classify.directory.current")}</dt>
        <dd><span className="selectable" title={path}>{path}</span></dd>
      </dl>
    </div>
  );
}

function ScanControls({ canStart, onReview, onPick, picking, browseDisabled }: {
  canStart: boolean; onReview?: () => void; onPick?: () => Promise<void>; picking?: boolean; browseDisabled?: string;
}) {
  const selectedDir = useApp((s) => s.selectedDir);
  const runScan = useApp((s) => s.runScan);
  const cancel = useApp((s) => s.cancel);
  const scanning = useApp((s) => s.scanning);
  const clearingResult = useApp((s) => s.clearingResult);
  const scanTask = useApp((s) => s.scanTask);
  const result = useApp((s) => s.result);
  const restored = useApp((s) => s.restored);
  const stage = useApp((s) => s.stage);
  const config = useApp((s) => s.config);
  const busy = useApp(otherTasksBusy);
  const setTab = useApp((s) => s.setClassifyTab);
  const openPathSafe = useApp((s) => s.openPathSafe);
  const hintId = useId();
  const failed = scanTask.status === "failed";
  const cancelling = scanTask.status === "cancelling";
  const started = scanning || cancelling || scanTask.status === "running";
  const copying = started && stage?.kind === "copying-output";
  const actionDisabledReason = copying ? t("classify.steps.copyingLocked") : cancelling ? t("task.cancelling") : started ? undefined
    : !IN_TAURI ? t("error.browserPreview")
    : !canStart ? t("classify.steps.needDirectory") : clearingResult ? t("task.running") : busy ? t("classify.steps.busy") : !config ? t("common.loading") : undefined;
  const statusText = copying ? t("stage.copyingOutput") : cancelling ? t("task.cancelling")
    : started ? (stage?.kind === "finalizing" ? t("classify.steps.saving") : scanTask.stage || t("classify.preparing"))
    : failed ? scanTask.error || t("task.failed", { title: t("task.scanTitle") })
    : restored && result && isCompleteScanFor(result, selectedDir) ? t("classify.restoredHint", { when: formatWhen(result.finished_at) })
    : (scanTask.status === "success" || scanTask.status === "cancelled") && scanTask.stage ? scanTask.stage
    : selectedDir ? t("classify.steps.ready") : t("classify.steps.needDirectory");
  const guidance = copying ? actionDisabledReason
    : actionDisabledReason && !started && !onReview ? actionDisabledReason
    : started ? undefined
    : failed ? t("classify.steps.retryNext")
    : undefined;

  return (
    <div className="classify-scan-controls" data-scan-busy={started} data-status={scanTask.status}>
      <div className="classify-scan-header">
        {canStart && <h2 className="classify-stage-title">{titles[1]}</h2>}
        {canStart && selectedDir && <DirectoryPath path={selectedDir} />}
      </div>
      <div className="classify-scan-command">
        <div className="classify-scan-status">
          <div className="classify-task-mark" aria-hidden="true">
            {failed ? <FileText size={17} /> : !started && scanTask.status === "success" ? <Check size={17} /> : <ScanPlay size={17} />}
          </div>
          <div className="min-w-0">
            <p className="selectable classify-task-line text-meta" role="status" aria-live={failed ? "assertive" : "polite"} aria-atomic="true" data-status={scanTask.status}>{statusText}</p>
            {guidance && <p id={hintId} className="classify-scan-guidance text-meta text-ink-muted">{guidance}</p>}
          </div>
        </div>
        <div className="classify-scan-actions">
          {failed && scanTask.logPath && <IconButton icon={<FileText size={14} />} label={t("task.viewLog")} onClick={() => void openPathSafe(scanTask.logPath!)} />}
          {failed && selectedDir && <IconButton icon={<FolderOpen size={14} />} label={t("task.openDir")} onClick={() => void openPathSafe(selectedDir)} />}
          {!started && onPick && <Button variant="ghost" loading={picking} disabled={Boolean(browseDisabled)} disabledReason={browseDisabled}
            onClick={() => void onPick()}>{t("results.changeDirectory")}</Button>}
          <Button variant={started && !copying ? "danger" : onReview ? "ghost" : "primary"}
            icon={copying ? <FolderOpen size={14} aria-hidden /> : started ? <Square size={14} aria-hidden /> : <ScanPlay size={14} aria-hidden />}
            disabled={Boolean(actionDisabledReason) || (!started && picking)} disabledReason={guidance ? undefined : actionDisabledReason} aria-describedby={guidance ? hintId : undefined}
            onClick={() => {
              if (started) { void cancel(); return; }
              setTab("scan");
              void runScan({ autoOutput: true });
            }}>
            {copying ? t("classify.steps.copying") : cancelling ? t("classify.stopping") : started ? t("classify.stop") : failed && scanTask.retryable ? t("task.retry") : isCompleteScanFor(result, selectedDir) ? t("build.classify.rerun") : t("classify.startScan")}
          </Button>
          {onReview && <Button variant="primary" trailing={<ChevronRight size={14} aria-hidden />}
            onClick={onReview}>{t("classify.steps.goResults")}</Button>}
        </div>
      </div>
      <ScanProgress className="classify-scan-progress" />
    </div>
  );
}
