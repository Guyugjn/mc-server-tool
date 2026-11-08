import type { ReactNode } from "react";
import { Check, ChevronLeft, ChevronRight, Info } from "lucide-react";
import { Button } from "./ui";
import { t } from "../i18n";

export interface BuildWorkspaceStep {
  id: string;
  title: string;
  state: "done" | "current" | "pending";
}

/** 阶段轨道常驻，表单区独立滚动；阶段内容由调用方保留挂载。 */
export function BuildWorkspace({
  steps,
  activeStep,
  reachableStep,
  onSelect,
  blockedReason,
  context,
  children,
}: {
  steps: BuildWorkspaceStep[];
  activeStep: number;
  reachableStep: number;
  onSelect: (step: number) => void;
  blockedReason: string;
  context?: ReactNode;
  children: ReactNode;
}) {
  const next = steps[activeStep];

  return (
    <div className="build-workspace-root flex min-h-0 flex-1 flex-col">
      <nav className="build-workspace-track page-pad-x shrink-0" aria-label={t("build.workspace.currentStep")}>
        <ol className="button-group-surface build-step-group flex w-full items-center gap-2 overflow-x-auto">
          {steps.map((step, index) => {
            const number = index + 1;
            const active = number === activeStep;
            const locked = number > reachableStep;
            const label = step.state === "done"
              ? t("build.status.done")
              : step.state === "current"
                ? t("build.status.current")
                : t("build.status.locked");
            return (
              <li key={step.id} className="flex min-w-0 flex-1 items-center gap-2">
                {index > 0 && <span aria-hidden className="build-step-connector h-px min-w-2 flex-1 bg-line" />}
                <button
                  type="button"
                  className="build-step-item flex shrink-0 items-center gap-2 rounded-[var(--radius-control)] px-1 py-1.5 text-meta text-ink disabled:cursor-not-allowed"
                  data-state={step.state}
                  data-active={active ? "true" : undefined}
                  aria-current={active ? "step" : undefined}
                  aria-controls={`build-stage-${number}`}
                  aria-expanded={active}
                  aria-label={`${step.title} · ${label}`}
                  disabled={locked}
                  title={locked ? blockedReason : step.title}
                  onClick={() => onSelect(number)}
                >
                  <span className={`build-step-number flex size-6 shrink-0 items-center justify-center rounded-full font-mono text-micro font-semibold ${active ? "bg-primary text-primary-foreground" : step.state === "done" ? "bg-keep/10 text-keep" : "bg-faint-strong text-ink-faint"}`}>
                    {step.state === "done" && !active ? <Check size={12} aria-hidden /> : number}
                  </span>
                  <span className={active ? "font-semibold text-ink" : "text-ink-muted"}>{step.title}</span>
                </button>
              </li>
            );
          })}
        </ol>
      </nav>

      <div className="build-workspace-body">
          <div className="build-workspace-main">
            <div className="build-workspace-scroll">{children}</div>
            <footer className="build-workspace-footer flex flex-wrap items-center justify-between gap-3 border-t border-hairline pt-4">
              <Button
                variant="ghost"
                icon={<ChevronLeft size={14} />}
                disabled={activeStep === 1}
                disabledReason={t("build.workspace.stepHint")}
                onClick={() => onSelect(activeStep - 1)}
              >
                {t("build.workspace.back")}
              </Button>
              {next && (
                <Button
                  variant="secondary"
                  trailing={<ChevronRight size={14} />}
                  disabled={activeStep >= reachableStep}
                  disabledReason={blockedReason}
                  onClick={() => onSelect(activeStep + 1)}
                >
                  {t("build.workspace.next", { step: next.title })}
                </Button>
              )}
            </footer>
          </div>
          <aside className="build-context-panel">
            <details open>
              <summary className="flex cursor-pointer items-center gap-2 text-meta font-medium text-ink-muted">
                <Info size={14} aria-hidden />
                {t("build.workspace.helpTitle")}
              </summary>
              <div className="mt-3 space-y-3 text-meta leading-relaxed text-ink-muted">
                <p>{t("build.workspace.safeHint")}</p>
                <p>{t("build.workspace.stepHint")}</p>
                {context}
              </div>
            </details>
          </aside>
      </div>
    </div>
  );
}
