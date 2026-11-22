import { useContext, useEffect, useRef, useState, type ReactNode } from "react";
import { FileText, FolderInput, FolderOpen, Play, Square, X } from "lucide-react";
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
import { ScanProgress } from "./ScanProgress";
import { WorkspaceActiveContext, WorkspaceHost } from "./WorkspaceHost";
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
  const setTab = useApp((s) => s.setClassifyTab);
  const hasDirectory = Boolean(selectedDir.trim());
  const matchingResult = result && hasDirectory && normalizeDirPath(result.directory) === normalizeDirPath(selectedDir) ? result : null;
  const scanBusy = scanning || scanStatus === "running" || scanStatus === "cancelling";
  const hasCompleteScan = !scanBusy && scanStatus !== "failed" && scanStatus !== "cancelled" && !!matchingResult && !matchingResult.cancelled;
  const canReview = !!matchingResult || (!scanBusy && hasDirectory && !result && hasLive);
  const reachableStep = canReview ? 3 : hasDirectory ? 2 : 1;
  const requestedStep = FLOWS.classify.steps.findIndex((step) => step.classifyTab === tab) + 1;
  const defaultStep = hasCompleteScan ? 3 : hasDirectory ? 2 : 1;
  const activeStep = requestedStep > reachableStep ? defaultStep : requestedStep || defaultStep;
  const completedBatch = hasCompleteScan && matchingResult ? `${matchingResult.run_id}:${matchingResult.finished_at}` : null;
  const lastCompletion = useRef<string | null>(null);

  useEffect(() => {
    if (!completedBatch || lastCompletion.current === completedBatch) return;
    lastCompletion.current = completedBatch;
    if (tab === "flow" || tab === "scan") setTab("results");
  }, [tab, completedBatch, setTab]);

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
          <DirectoryStep />
        </section>
      </WorkspaceHost>
      <WorkspaceHost active={activeStep === 2}>
        <section id={`${stagePrefix}-2`} aria-label={titles[1]} className="classify-scan-stage">
          <ScanControls canStart={hasDirectory} />
          <section aria-label={t("classify.tab.logs")} className="classify-log-stage">
            <ClassifyLogPanel standalone />
          </section>
        </section>
      </WorkspaceHost>
      <WorkspaceHost active={activeStep === 3}>
        <section id={`${stagePrefix}-3`} aria-label={titles[2]} className="classify-review-stage flex min-h-0 flex-1 flex-col">
          {scanBusy && <ScanControls canStart={false} />}
          {!scanBusy && !hasCompleteScan && <Callout tone="warning">{t("classify.steps.readOnly")}</Callout>}
          {children ?? <Results viewOnly={!hasCompleteScan || otherTasksActive} classification />}
        </section>
      </WorkspaceHost>
    </BuildWorkspace>
  );
}

type ClassifyTaskSnapshot = Pick<ReturnType<typeof useApp.getState>, "importBusy" | "building" | "applyTask">;

function otherTasksBusy(state: ClassifyTaskSnapshot): boolean {
  return state.importBusy || state.building || state.applyTask.status === "running" || state.applyTask.status === "cancelling";
}

function DirectoryStep() {
  const selectedDir = useApp((s) => s.selectedDir);
  const scanning = useApp((s) => s.scanning);
  const busy = useApp(otherTasksBusy);
  const result = useApp((s) => s.result);
  const clearResult = useApp((s) => s.clearResult);
  const active = useContext(WorkspaceActiveContext);
  const pickRevision = useRef(0);
  const pickingRef = useRef(false);
  const [picking, setPicking] = useState(false);

  useEffect(() => {
    if (!active) { pickingRef.current = false; setPicking(false); return; }
    return () => {
      pickRevision.current++;
      if (pickingRef.current) invalidatePathCheck("mods-choice");
    };
  }, [active]);

  async function pickDirectory() {
    const previous = useApp.getState();
    if (!IN_TAURI || pickingRef.current || previous.scanning || otherTasksBusy(previous)) return;
    const revision = ++pickRevision.current;
    const isCurrent = () => {
      const current = useApp.getState();
      return revision === pickRevision.current && !current.scanning && !otherTasksBusy(current)
        && current.module === "classify" && current.classifyTab === previous.classifyTab && current.selectedDir === previous.selectedDir;
    };
    pickingRef.current = true;
    setPicking(true);
    try {
      const picked = await open({ directory: true, multiple: false });
      if (typeof picked !== "string" || !isCurrent()) return;
      const accepted = await checkPath(picked, "mods", { scope: "mods-choice" });
      if (accepted && isCurrent()) {
        useApp.getState().setSelectedDir(picked);
        useApp.getState().setClassifyTab("scan");
      }
    } catch (error) {
      if (isCurrent()) useApp.getState().notify.error(t("error.withNextStep", { detail: formatUserError(error) }));
    } finally {
      if (revision === pickRevision.current) {
        pickingRef.current = false;
        setPicking(false);
      }
    }
  }

  return (
    <>
      <header className="classify-directory-heading">
        <h2 id={`${stagePrefix}-directory-heading`} className="text-title font-semibold">{titles[0]}</h2>
        <p className="text-meta text-ink-muted">{t("classify.steps.pickHint")}</p>
      </header>
      <div className="classify-directory-row">
        <p className="classify-directory-path" title={selectedDir || undefined}>
          <FolderOpen size={18} aria-hidden />
          <span className={selectedDir ? "selectable" : undefined}>{selectedDir || t("classify.dirPlaceholder")}</span>
        </p>
        <div className="classify-directory-actions">
          <Button variant={selectedDir ? "secondary" : "primary"} icon={<FolderInput size={14} aria-hidden />} loading={picking}
            disabled={scanning || busy || !IN_TAURI} disabledReason={scanning ? t("task.running") : busy ? t("classify.steps.busy") : !IN_TAURI ? t("error.browserPreview") : undefined}
            onClick={() => void pickDirectory()}>{t("build.workspace.browse")}</Button>
          {result && <IconButton icon={<X size={14} />} label={t("classify.clearResult")} disabled={scanning || busy}
            onClick={() => void clearResult()} />}
        </div>
      </div>
    </>
  );
}

function ScanControls({ canStart }: { canStart: boolean }) {
  const selectedDir = useApp((s) => s.selectedDir);
  const runScan = useApp((s) => s.runScan);
  const cancel = useApp((s) => s.cancel);
  const scanning = useApp((s) => s.scanning);
  const scanTask = useApp((s) => s.scanTask);
  const result = useApp((s) => s.result);
  const restored = useApp((s) => s.restored);
  const stage = useApp((s) => s.stage);
  const config = useApp((s) => s.config);
  const busy = useApp(otherTasksBusy);
  const setTab = useApp((s) => s.setClassifyTab);
  const openPathSafe = useApp((s) => s.openPathSafe);
  const failed = scanTask.status === "failed";
  const cancelling = scanTask.status === "cancelling";
  const started = scanning || cancelling || scanTask.status === "running";
  const actionDisabledReason = cancelling ? t("task.cancelling") : started ? undefined
    : !IN_TAURI ? t("error.browserPreview")
    : !canStart ? t("classify.steps.needDirectory") : busy ? t("classify.steps.busy") : !config ? t("common.loading") : undefined;
  const statusText = cancelling ? t("task.cancelling")
    : started ? (stage?.kind === "finalizing" && !result ? t("classify.steps.saving") : scanTask.stage || t("classify.preparing"))
    : failed ? scanTask.error || t("task.failed", { title: t("task.scanTitle") })
    : scanTask.status === "success" || scanTask.status === "cancelled" ? scanTask.stage
    : restored && result && isCompleteScanFor(result, selectedDir) ? t("classify.restoredHint", { when: formatWhen(result.finished_at) })
    : selectedDir || t("classify.steps.needDirectory");

  return (
    <div className="classify-scan-controls" data-scan-busy={started}>
      <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-2">
        <p className={`selectable classify-task-line min-w-0 flex-1 basis-52 text-meta text-ink-muted ${failed ? "break-all" : "truncate"}`} title={statusText} role="status" aria-live={failed ? "assertive" : "polite"} aria-atomic="true" data-status={scanTask.status}>{statusText}</p>
        <div className="flex shrink-0 flex-wrap items-center gap-2">
          {failed && scanTask.logPath && <IconButton icon={<FileText size={14} />} label={t("task.viewLog")} onClick={() => void openPathSafe(scanTask.logPath!)} />}
          {failed && selectedDir && <IconButton icon={<FolderOpen size={14} />} label={t("task.openDir")} onClick={() => void openPathSafe(selectedDir)} />}
          <Button variant={started ? "danger" : scanTask.status === "success" ? "ghost" : "primary"}
            icon={started ? <Square size={14} /> : <Play size={14} />}
            disabled={Boolean(actionDisabledReason)} disabledReason={actionDisabledReason}
            onClick={() => {
              if (started) { void cancel(); return; }
              setTab("scan");
              void runScan({ autoOutput: true });
            }}>
            {cancelling ? t("classify.stopping") : started ? t("classify.stop") : failed && scanTask.retryable ? t("task.retry") : isCompleteScanFor(result, selectedDir) ? t("build.classify.rerun") : t("classify.startScan")}
          </Button>
        </div>
      </div>
      <ScanProgress />
    </div>
  );
}
