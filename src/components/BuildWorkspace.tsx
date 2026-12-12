import { useEffect, useRef, type ReactNode } from "react";
import { ChevronDown, ChevronLeft, ChevronRight, Info } from "lucide-react";
import { Button } from "./ui";
import { BuildSteps, type BuildWorkspaceStep } from "./BuildSteps";
import { t } from "../i18n";

export type { BuildWorkspaceStep } from "./BuildSteps";

/** 阶段轨道常驻，表单区独立滚动；阶段内容由调用方保留挂载。 */
export function BuildWorkspace({
  steps,
  activeStep,
  reachableStep,
  onSelect,
  blockedReason,
  navigationLabel,
  stageIdPrefix,
  fillContent = false,
  showFooter = true,
  footerHint,
  nextLabel,
  nextStep,
  focusStageHeading = true,
  context,
  children,
}: {
  steps: BuildWorkspaceStep[];
  activeStep: number;
  reachableStep: number;
  onSelect: (step: number) => void;
  blockedReason: string;
  navigationLabel?: string;
  stageIdPrefix?: string;
  fillContent?: boolean;
  showFooter?: boolean;
  footerHint?: string;
  nextLabel?: string;
  nextStep?: number;
  focusStageHeading?: boolean;
  context?: ReactNode;
  children: ReactNode;
}) {
  const target = nextStep ?? activeStep + 1;
  const next = steps[target - 1];
  const scrollArea = useRef<HTMLDivElement>(null);
  const requestedFocus = useRef<number | null>(null);

  useEffect(() => {
    const area = scrollArea.current;
    if (!area) return;
    area.scrollTop = 0;
    if (requestedFocus.current === activeStep) {
      const headingId = `${stageIdPrefix ?? "build-stage"}-${activeStep}-heading`;
      const heading = area.ownerDocument.getElementById(headingId);
      if (heading && area.contains(heading)) heading.focus({ preventScroll: true });
    }
    requestedFocus.current = null;
  }, [activeStep, stageIdPrefix]);

  function selectFromFooter(step: number) {
    requestedFocus.current = focusStageHeading ? step : null;
    onSelect(step);
  }

  return (
    <div className="build-workspace-root build-launcher-workspace flex min-h-0 flex-1 flex-col" data-workspace-layout={fillContent ? "fill" : "guide"}>
      <BuildSteps
        steps={steps}
        activeStep={activeStep}
        reachableStep={reachableStep}
        onSelect={onSelect}
        blockedReason={blockedReason}
        navigationLabel={navigationLabel}
        stageIdPrefix={stageIdPrefix}
      />

      <div className="build-workspace-body">
          <div className="build-workspace-main">
            {fillContent ? children : <div ref={scrollArea} className="build-workspace-scroll">
              {children}
              <details className="build-context-bar">
                 <summary className="build-guide-disclosure">
                   <Info size={14} aria-hidden />
                   {t("build.workspace.helpTitle")}
                   <ChevronDown className="build-guide-chevron" size={14} aria-hidden />
                 </summary>
                 <div className="build-context-copy text-meta leading-relaxed text-ink-muted">
                  <p>{t("build.workspace.safeHint")}</p>
                  <p>{t("build.workspace.stepHint")}</p>
                  {context}
                </div>
              </details>
            </div>}
            {showFooter && <footer className="build-workspace-footer">
              <Button
                variant="ghost"
                icon={<ChevronLeft size={14} />}
                disabled={activeStep === 1}
                disabledReason={t("build.workspace.stepHint")}
                 onClick={() => selectFromFooter(activeStep - 1)}
              >
                {t("build.workspace.back")}
              </Button>
              {footerHint && <p className="build-workspace-footer-hint">{footerHint}</p>}
              {next && (
                <Button
                  variant={target <= reachableStep ? "primary" : "secondary"}
                  trailing={<ChevronRight size={14} />}
                  disabled={target > reachableStep}
                  disabledReason={blockedReason}
                  onClick={() => selectFromFooter(target)}
                >
                  {nextLabel ?? t("build.workspace.next", { step: next.title })}
                </Button>
              )}
            </footer>}
          </div>
      </div>
    </div>
  );
}
