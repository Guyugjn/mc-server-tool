/** 失败启动的单轮确认区。后端持有计划与文件权限，界面只回传本轮标识。 */
import { useContext, useEffect, useRef } from "react";
import { FileText, RotateCcw, Square } from "lucide-react";
import { t } from "../i18n";
import { IN_TAURI } from "../lib/bridge";
import type { BuildResult, LaunchRepairChange } from "../lib/types";
import { useApp } from "../store/app";
import { LaunchAttemptsPanel } from "./LaunchAttemptsPanel";
import { Badge, Button, Callout, KV, Section } from "./ui";
import { WorkspaceActiveContext } from "./WorkspaceHost";

const operationLabels = {
  "move-aside": "repair.move", restore: "repair.restore", "script-aside": "repair.script",
} as const;

function ChangeDetails({ change }: { change: LaunchRepairChange }) {
  return <div className="selectable min-w-0 space-y-1.5 text-meta">
    <KV label={t("repair.reason")} value={change.reason} wrap />
    <KV label={t("repair.from")} value={change.from} wrap mono />
    <KV label={t("repair.to")} value={change.to} wrap mono />
    <KV label="SHA-256" value={change.sha256} wrap mono />
  </div>;
}

export function LaunchRepairPanel({ result }: { result: BuildResult }) {
  const workspaceActive = useContext(WorkspaceActiveContext);
  const session = useApp((s) => s.launchRepair?.runId === result.run_id ? s.launchRepair : null);
  const run = useApp((s) => s.runLaunchRepair);
  const dismiss = useApp((s) => s.dismissRepairPlan);
  const stop = useApp((s) => s.cancelBuild);
  const cancelling = useApp((s) => s.buildTask.status === "cancelling");
  const locked = useApp((s) => s.building || s.importBusy || s.scanning);
  const openPath = useApp((s) => s.openPathSafe);
  const view = session?.view;
  const attemptId = view?.attempt_id ?? result.launch_attempts?.at(-1)?.attempt_id;
  const recovery = useRef<HTMLDivElement>(null);
  const operationFocus = useRef<HTMLElement | null>(null);
  const previewButton = useRef<HTMLButtonElement>(null);
  const planHeading = useRef<HTMLHeadingElement>(null);
  const errorMessage = useRef<HTMLParagraphElement>(null);
  const statusMessage = useRef<HTMLParagraphElement>(null);
  const busy = session?.busy;
  const action = view?.action;

  useEffect(() => {
    const origin = operationFocus.current;
    if (!origin) return;
    const active = origin.ownerDocument.activeElement;
    if (!workspaceActive || (active !== origin && active !== origin.ownerDocument.body && active !== recovery.current && active?.isConnected)) {
      operationFocus.current = null;
      return;
    }
    if (busy) {
      recovery.current?.focus({ preventScroll: true });
      return;
    }
    operationFocus.current = null;
    (planHeading.current ?? errorMessage.current ?? statusMessage.current ?? previewButton.current ?? recovery.current)?.focus();
  }, [workspaceActive, busy, action, session?.error, view?.stop_reason]);

  if (!result.launch_failed) return null;
  if (!result.repair_available || !attemptId) {
    return <Callout tone="info">{t("repair.unavailable")}</Callout>;
  }
  const disabled = !IN_TAURI || locked || !!busy;
  const disabledReason = IN_TAURI ? t("task.running") : t("error.browserPreview");
  const undoId = session?.error ? null : view?.undo_plan_id;
  const canPreview = !view?.stop_reason && (!view || view.round <= view.max_rounds);

  return <Section title={t("repair.title")} panel={false}>
    <div ref={recovery} tabIndex={-1} className="card-module space-y-3 px-4 py-3">
      <p className="text-meta leading-relaxed text-ink-muted">{t("repair.intro")}</p>
      {result.zip_path && <Callout tone="warning">{t("repair.zip")}</Callout>}
      {busy && <p role="status" className="text-meta text-ink">{t(busy === "preview" ? "repair.previewing" : busy === "undo" ? "repair.undoing" : "repair.running")}</p>}
      {session?.error && <p ref={errorMessage} tabIndex={-1} role="alert" className="selectable break-words text-meta text-danger">{session.error}</p>}
      {view?.stop_reason && <p ref={statusMessage} tabIndex={-1} role="status" className="selectable break-words text-meta text-ink">{t("repair.stopped", { reason: view.stop_reason })}</p>}
      {canPreview && action && view ? <div className="space-y-2 border-t border-hairline pt-3">
        <p className="text-micro text-ink-muted">{t("repair.round", { round: view.round, max: view.max_rounds })}</p>
        <h3 ref={planHeading} tabIndex={-1} className="selectable break-all text-meta font-semibold text-ink">{t(operationLabels[action.kind])}：{action.file_name}</h3>
        <ChangeDetails change={action} />
        <Callout tone="warning">{t("repair.launchWarning")}</Callout>
        <div className="flex flex-wrap gap-2">
          <Button variant="primary" disabled={disabled} disabledReason={disabledReason} onClick={(event) => {
            operationFocus.current = event.currentTarget;
            void run("apply", result.run_id, attemptId, action.plan_id);
          }}>{t("repair.apply")}</Button>
          <Button variant="ghost" disabled={disabled} onClick={(event) => {
            operationFocus.current = event.currentTarget;
            dismiss();
          }}>{t("repair.decline")}</Button>
        </div>
      </div> : (canPreview || session?.error) && !busy && <Button ref={previewButton} disabled={disabled} disabledReason={disabledReason} onClick={(event) => {
        operationFocus.current = event.currentTarget;
        void run("preview", result.run_id, attemptId);
      }}>{t("repair.preview")}</Button>}
      {busy === "apply" && <Button icon={<Square size={14} />} disabled={cancelling} onClick={() => void stop()}>{t(cancelling ? "task.cancelling" : "build.stop")}</Button>}
      {!!view?.history.length && <div className="space-y-2 border-t border-hairline pt-3">
        <h3 className="text-meta font-medium text-ink">{t("repair.history")}</h3>
        <ol className="space-y-1.5">
          {view.history.map((change) => <li key={`${change.round}:${change.attempt_id}`}>
            <details>
              <summary className="cursor-pointer break-all text-meta text-ink">
                {t("repair.entry", { round: change.round, operation: t(operationLabels[change.kind]), name: change.file_name })}{" "}
                <Badge tone="neutral">{t(change.undone ? "repair.undone" : "repair.applied")}</Badge>
              </summary>
              <div className="pt-2"><ChangeDetails change={change} /></div>
            </details>
          </li>)}
        </ol>
      </div>}
      {!!view?.attempts.length && <LaunchAttemptsPanel title={t("repair.verifyHistory")} attempts={view.attempts} onOpenPath={(path) => void openPath(path)} />}
      {(view?.log_path || undoId) && <div className="space-y-2 border-t border-hairline pt-2">
        <div className="flex flex-wrap gap-2">
          {undoId && <Button icon={<RotateCcw size={14} />} disabled={disabled} disabledReason={disabledReason} onClick={(event) => {
            operationFocus.current = event.currentTarget;
            void run("undo", result.run_id, attemptId, undoId);
          }}>{t("repair.undo")}</Button>}
          {view?.log_path && <Button variant="ghost" icon={<FileText size={14} />} onClick={() => void openPath(view.log_path!)}>{t("repair.audit")}</Button>}
        </div>
        {undoId && <p className="text-micro text-ink-muted">{t("repair.undoHint")}</p>}
      </div>}
    </div>
  </Section>;
}
