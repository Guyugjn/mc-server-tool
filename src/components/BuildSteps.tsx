import { useId, useRef, type KeyboardEvent } from "react";
import { Check } from "lucide-react";
import { t } from "../i18n";
import "./build-steps.css";

export interface BuildWorkspaceStep {
  id: string;
  title: string;
  state: "done" | "current" | "pending";
}

/** 业务状态与正在查看的阶段分开表达，导航本身不推导或放宽可达性。 */
export function BuildSteps({
  steps,
  activeStep,
  reachableStep,
  onSelect,
  blockedReason,
  navigationLabel = t("build.workspace.currentStep"),
  stageIdPrefix = "build-stage",
}: {
  steps: BuildWorkspaceStep[];
  activeStep: number;
  reachableStep: number;
  onSelect: (step: number) => void;
  blockedReason: string;
  navigationLabel?: string;
  stageIdPrefix?: string;
}) {
  const hintId = useId();
  const blockedId = useId();
  const list = useRef<HTMLOListElement>(null);
  const hasLockedStep = steps.length > reachableStep;

  function moveFocus(event: KeyboardEvent<HTMLButtonElement>) {
    const buttons = Array.from(list.current?.querySelectorAll<HTMLButtonElement>("button:not(:disabled)") ?? []);
    const index = buttons.indexOf(event.currentTarget);
    const rtl = getComputedStyle(event.currentTarget).direction === "rtl";
    let target: number;
    switch (event.key) {
      case "ArrowRight": target = index + (rtl ? -1 : 1); break;
      case "ArrowLeft": target = index + (rtl ? 1 : -1); break;
      case "ArrowDown": target = index + 1; break;
      case "ArrowUp": target = index - 1; break;
      case "Home": target = 0; break;
      case "End": target = buttons.length - 1; break;
      default: return;
    }
    event.preventDefault();
    buttons[Math.max(0, Math.min(target, buttons.length - 1))]?.focus();
  }

  return (
    <nav className="build-steps" aria-label={navigationLabel} aria-describedby={hintId}>
      <p id={hintId} className="sr-only">{t("build.steps.keyboardHint")}</p>
      <ol ref={list} className="build-steps-list" style={{ gridTemplateColumns: `repeat(${steps.length}, minmax(0, 1fr))` }}>
        {steps.map((step, index) => {
          const number = index + 1;
          const active = number === activeStep;
          const locked = number > reachableStep;
          const status = step.state === "done"
            ? t("build.status.done")
            : step.state === "current"
              ? t("build.status.current")
              : t("build.steps.pending");
          const viewing = active && step.state !== "current" ? t("build.steps.viewing") : "";
          return (
            <li key={step.id} className="build-steps-cell">
              <button
                type="button"
                className="build-steps-button"
                data-state={step.state}
                data-active={active ? "true" : undefined}
                aria-current={active ? "step" : undefined}
                aria-controls={`${stageIdPrefix}-${number}`}
                aria-expanded={active}
                aria-label={`${step.title} · ${status}${viewing ? ` · ${viewing}` : ""}`}
                aria-describedby={locked ? blockedId : undefined}
                disabled={locked}
                title={locked ? blockedReason : step.title}
                onKeyDown={moveFocus}
                onClick={() => onSelect(number)}
              >
                <span className="build-steps-number" aria-hidden="true">
                  {step.state === "done" ? <Check size={14} aria-hidden="true" /> : number}
                </span>
                <span className="build-steps-copy">
                  <span className="build-steps-title">{step.title}</span>
                  <span className="build-steps-meta">
                    <span className="build-steps-status">{status}</span>
                    {viewing && <span className="build-steps-viewing"> · {viewing}</span>}
                  </span>
                </span>
              </button>
            </li>
          );
        })}
      </ol>
      {hasLockedStep && <p id={blockedId} className="build-steps-blocked">{blockedReason}</p>}
    </nav>
  );
}
