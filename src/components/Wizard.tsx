/** 首次启动时帮助用户选定分类目录，不启动分类或环境自检。 */

import { useCallback, useLayoutEffect, useRef, useState } from "react";
import { FolderOpen } from "lucide-react";
import { motion, useReducedMotion } from "motion/react";
import { open } from "@tauri-apps/plugin-dialog";
import { Button, Callout } from "./ui";
import { useApp } from "../store/app";
import { formatUserError, IN_TAURI } from "../lib/bridge";
import { checkPath, getPathPrompt, invalidatePathCheck } from "../lib/path-check";
import { t } from "../i18n";
import { AppMark } from "./AppMark";
import { 时长, 缓动 } from "../lib/motion";

const PICK_SCOPE = "wizard-directory-picker";
const HIGHER_MODAL = '[role="alertdialog"][aria-modal="true"], [data-close-guard]';
type State = ReturnType<typeof useApp.getState>;
type PickPhase = "native" | "checking";
type PickRequest = { stale: boolean; phase: PickPhase };
type LeaveTarget = "skipped" | "directory" | "environment";

function pickerBlocked(state: State) {
  return state.scanning || state.clearingResult || state.building || state.importBusy;
}

function higherModalOpen() {
  return Boolean(getPathPrompt() || document.querySelector(HIGHER_MODAL));
}

function invalidateSelection(request: PickRequest | null) {
  if (!request || request.stale) return;
  request.stale = true;
  invalidatePathCheck(PICK_SCOPE);
}

export function Wizard() {
  const blocked = useApp(pickerBlocked);
  const reduce = useReducedMotion();
  const dialogRef = useRef<HTMLDivElement>(null);
  const originalFocus = useRef<Element | null>(null);
  const selection = useRef<PickRequest | null>(null);
  const dismissed = useRef<LeaveTarget | null>(null);
  const [picking, setPicking] = useState<PickPhase | null>(null);
  const [error, setError] = useState<string | null>(null);

  const leave = useCallback((target: LeaveTarget) => {
    if (dismissed.current) return;
    dismissed.current = target;
    invalidateSelection(selection.current);
    const state = useApp.getState();
    if (target === "environment") {
      state.setModule("settings");
      state.goToSettingsSection("environment");
    }
    void state.dismissWizard();
  }, []);

  useLayoutEffect(() => {
    const dialog = dialogRef.current!;
    if (!dialog.contains(document.activeElement)) originalFocus.current = document.activeElement;
    const buttons = () => Array.from(dialog.querySelectorAll<HTMLButtonElement>("button:not(:disabled)"));
    const focusFirst = () => (buttons()[0] ?? dialog).focus();
    if (!higherModalOpen()) focusFirst();

    function onKey(event: KeyboardEvent) {
      if (event.defaultPrevented || higherModalOpen()) return;
      if (event.key === "Escape") {
        // 原生选择器尚未返回时，Escape 只用于取消系统选择。
        if (selection.current?.phase === "native") return;
        event.preventDefault();
        leave("skipped");
      } else if (event.key === "Tab") {
        const controls = buttons();
        const next = event.shiftKey ? controls.at(-1) : controls[0];
        const edge = event.shiftKey ? controls[0] : controls.at(-1);
        const index = controls.indexOf(document.activeElement as HTMLButtonElement);
        if (index < 0 || document.activeElement === edge) {
          event.preventDefault();
          (next ?? dialog).focus();
        }
      }
    }

    function onFocus(event: FocusEvent) {
      if (!higherModalOpen() && !dialog.contains(event.target as Node)) focusFirst();
    }

    const unsubscribe = useApp.subscribe((next, previous) => {
      if (pickerBlocked(next) || next.selectedDir !== previous.selectedDir || next.module !== previous.module
        || next.classifyTab !== previous.classifyTab || (previous.showWizard && !next.showWizard)) {
        invalidateSelection(selection.current);
      }
    });
    document.addEventListener("keydown", onKey, true);
    document.addEventListener("focusin", onFocus, true);
    return () => {
      unsubscribe();
      invalidateSelection(selection.current);
      document.removeEventListener("keydown", onKey, true);
      document.removeEventListener("focusin", onFocus, true);
      queueMicrotask(() => {
        if (dialog.isConnected || higherModalOpen() || document.querySelector('[aria-modal="true"]') || document.activeElement !== document.body) return;
        const previous = originalFocus.current;
        const scanStage = dismissed.current === "directory" ? document.getElementById("classify-stage-2") : null;
        const target = [scanStage, previous, document.querySelector('nav [data-nav-active="true"]')].find((element) => (
          element instanceof HTMLElement && element !== document.body && element.isConnected && !element.closest("[hidden], [inert]")
        ));
        if (target instanceof HTMLElement) target.focus();
      });
    };
  }, [leave]);

  async function chooseDirectory() {
    if (!IN_TAURI || selection.current || dismissed.current || pickerBlocked(useApp.getState())) return;
    const request: PickRequest = { stale: false, phase: "native" };
    selection.current = request;
    setError(null);
    setPicking("native");
    try {
      const picked = await open({ directory: true, multiple: false });
      if (typeof picked !== "string" || request.stale) return;
      request.phase = "checking";
      setPicking("checking");
      if (!await checkPath(picked, "mods", { scope: PICK_SCOPE }) || request.stale) return;
      selection.current = null;
      const state = useApp.getState();
      state.setSelectedDir(picked);
      state.setClassifyTab("scan");
      leave("directory");
    } catch (error) {
      if (!request.stale) {
        const detail = formatUserError(error);
        setError(request.phase === "native" ? t("wizard.pickFailed", { detail }) : detail);
      }
    } finally {
      selection.current = null;
      if (!dismissed.current && dialogRef.current) setPicking(null);
    }
  }

  const disabledReason = !IN_TAURI ? t("error.browserPreview") : blocked ? t("classify.steps.busy") : undefined;

  return (
    <motion.div
      className="ui-dialog-overlay absolute inset-0 z-50"
      initial={reduce ? false : { opacity: 0 }}
      animate={{ opacity: 1 }}
      transition={{ duration: reduce ? 0 : 时长.base, ease: 缓动.进入 }}
    >
      <div
        ref={dialogRef}
        role="dialog"
        aria-modal="true"
        aria-labelledby="wizard-title"
        aria-describedby="wizard-intro"
        tabIndex={-1}
        className="surface-card ui-dialog-panel"
        data-dialog-size="compact"
      >
        <div className="flex items-center gap-3">
          <AppMark size={32} />
          <h2 id="wizard-title" className="text-page font-semibold text-ink">{t("wizard.title")}</h2>
        </div>
        <p id="wizard-intro" className="mt-3 text-body leading-relaxed text-ink-muted">{t("wizard.subtitle")}</p>
        <div className="mt-4 flex flex-wrap items-center gap-2">
          <Button
            type="button"
            variant="primary"
            size="lg"
            icon={<FolderOpen size={14} aria-hidden />}
            disabled={Boolean(disabledReason)}
            disabledReason={disabledReason}
            aria-disabled={picking ? true : undefined}
            className="aria-disabled:cursor-wait aria-disabled:opacity-65"
            onClick={() => void chooseDirectory()}
          >
            {t("wizard.start")}
          </Button>
          <Button type="button" variant="ghost" onClick={() => leave("skipped")}>{t("wizard.skip")}</Button>
        </div>
        <div role="status" className="text-meta text-ink-muted">
          {picking === "checking" && <p className="mt-2">{t("wizard.validating")}</p>}
        </div>
        {error && <Callout tone="danger" className="mt-3 break-words"><span role="alert">{error}</span></Callout>}
        <div className="ui-dialog-actions">
          <Button type="button" size="sm" variant="ghost" onClick={() => leave("environment")}>
            {t("wizard.environment")}
          </Button>
        </div>
      </div>
    </motion.div>
  );
}
