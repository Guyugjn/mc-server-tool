import { useEffect, useRef, type ReactNode } from "react";
import { ChevronLeft, ChevronRight, Info } from "lucide-react";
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
  context?: ReactNode;
  children: ReactNode;
}) {
  const next = steps[activeStep];
  const scrollArea = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (scrollArea.current) scrollArea.current.scrollTop = 0;
  }, [activeStep]);

  return (
    <div className="build-workspace-root build-launcher-workspace flex min-h-0 flex-1 flex-col">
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
                <summary className="flex cursor-pointer items-center gap-2 text-meta font-medium text-ink-muted">
                  <Info size={14} aria-hidden />
                  {t("build.workspace.helpTitle")}
                </summary>
                <div className="mt-3 grid gap-3 text-meta leading-relaxed text-ink-muted sm:grid-cols-2">
                  <p>{t("build.workspace.safeHint")}</p>
                  <p>{t("build.workspace.stepHint")}</p>
                  {context}
                </div>
              </details>
            </div>}
            {showFooter && <footer className="build-workspace-footer flex flex-wrap items-center justify-between gap-3">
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
            </footer>}
          </div>
      </div>
    </div>
  );
}
