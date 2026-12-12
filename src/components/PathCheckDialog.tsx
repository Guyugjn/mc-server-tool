import { useEffect, useRef, useSyncExternalStore } from "react";
import { answerPathPrompt, getPathPrompt, subscribePathPrompt } from "../lib/path-check";
import { Button } from "./ui";
import { t } from "../i18n";
import { useApp } from "../store/app";

export function PathCheckDialog() {
  const current = useSyncExternalStore(subscribePathPrompt, getPathPrompt, getPathPrompt);
  const dialogRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!current) return;
    const previous = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const dialog = dialogRef.current;
    dialog?.querySelector<HTMLButtonElement>("button")?.focus();
    const onKey = (event: KeyboardEvent) => {
      if (useApp.getState().taskWarnings.length > 0) return;
      if (event.key === "Escape") { event.preventDefault(); answerPathPrompt(false); return; }
      if (event.key !== "Tab" || !dialog) return;
      const buttons = Array.from(dialog.querySelectorAll<HTMLButtonElement>("button:not(:disabled)"));
      if (!buttons.length) { event.preventDefault(); return; }
      const index = buttons.indexOf(document.activeElement as HTMLButtonElement);
      if (event.shiftKey && index <= 0) { event.preventDefault(); buttons[buttons.length - 1]?.focus(); }
      else if (!event.shiftKey && (index < 0 || index === buttons.length - 1)) { event.preventDefault(); buttons[0]?.focus(); }
    };
    document.addEventListener("keydown", onKey, true);
    return () => { document.removeEventListener("keydown", onKey, true); previous?.focus(); };
  }, [current]);
  if (!current) return null;
  const { result, path } = current;
  const canContinue = result.severity === "warning" && result.can_continue;
  return (
    <div className="ui-dialog-overlay fixed inset-0 z-[100]" role="presentation">
      <div ref={dialogRef} role="alertdialog" aria-modal="true" aria-labelledby="path-check-title" aria-describedby="path-check-message" className="surface-card ui-dialog-panel">
        <h2 id="path-check-title" className="text-title font-semibold text-ink">{t("pathCheck.title")}</h2>
        <p id="path-check-message" className="mt-3 whitespace-pre-wrap text-body text-ink-muted">{result.message}</p>
        <p className="selectable mt-2 rounded-[var(--radius-control)] bg-faint px-3 py-2 font-mono text-meta text-ink-muted">{path}</p>
        {result.suggested_path && <p className="selectable mt-2 text-meta text-ink">{t("pathCheck.suggestion", { path: result.suggested_path })}</p>}
        <div className="ui-dialog-actions">
          <Button onClick={() => answerPathPrompt(false)}>{canContinue ? t("pathCheck.chooseAgain") : t("common.close")}</Button>
          {canContinue && <Button variant="primary" onClick={() => answerPathPrompt(true)}>{t("pathCheck.continue")}</Button>}
        </div>
      </div>
    </div>
  );
}
