/** 首次启动时提示便携数据目录。 */

import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { AnimatePresence, motion, useReducedMotion } from "motion/react";
import { FolderOpen, Info, X } from "lucide-react";

import { Button, Callout } from "../components/ui";
import * as api from "../lib/bridge";
import { IN_TAURI } from "../lib/bridge";
import { useApp } from "../store/app";
import { t } from "../i18n";

import { formatSize } from "../lib/units";
import { 时长, 缓动 } from "../lib/motion";

export function DataLocationNotice({ onSettled }: { onSettled?: () => void } = {}) {
  const openPathSafe = useApp((s) => s.openPathSafe);
  const [report, setReport] = useState<api.DirReport | null>(null);
  const [open, setOpen] = useState(false);
  const dialog = useRef<HTMLDivElement>(null);
  const acknowledge = useRef<HTMLButtonElement>(null);
  const dismissed = useRef(false);
  const returnFocus = useRef<HTMLElement | null>(null);
  const reduce = useReducedMotion();

  useEffect(() => {
    if (!IN_TAURI) {
      onSettled?.();
      return;
    }
    let disposed = false;

    void (async () => {
      try {
        const seen = await api.dataLocationSeen();
        if (disposed) return;
        if (seen) {
          onSettled?.();
          return;
        }
        const r = await api.probeDataDir();
        if (disposed) return;
        setReport(r);
        setOpen(true);
      } catch {
        // 说明检查失败不阻塞后续引导。
        if (!disposed) onSettled?.();
      }
    })();

    return () => {
      disposed = true;
    };
  }, [onSettled]);

  /**
   * 关闭并记下「已提示过」。
   *
   * ⚠ 标记必须在这里写，不能等用户点「打开目录」才写：
   * 用户点了关闭就说明他看到了，而「看到了但没点打开」是最常见的情况。
   * 等到点打开才写标记，会导致下次启动又弹一次。
   */
  const dismiss = useCallback(() => {
    if (dismissed.current) return;
    dismissed.current = true;
    setOpen(false);
    void api.markDataLocationSeen().catch(() => {
      // 写失败最多下次再弹一次，不该报错打扰用户
    });
  }, []);

  useLayoutEffect(() => {
    const host = dialog.current;
    if (!open || !host) return;
    if (!host.contains(document.activeElement)) {
      returnFocus.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    }
    acknowledge.current?.focus();
    function handleKey(event: KeyboardEvent) {
      if (!host || event.defaultPrevented || event.isComposing || document.querySelector('[role="alertdialog"][aria-modal="true"]')) return;
      if (event.key === "Escape") {
        event.preventDefault();
        dismiss();
      } else if (event.key === "Tab") {
        const controls = [...host.querySelectorAll<HTMLElement>("button:not(:disabled), summary")];
        const first = controls[0];
        const last = controls.at(-1);
        if (!host.contains(document.activeElement) || document.activeElement === (event.shiftKey ? first : last)) {
          event.preventDefault();
          (event.shiftKey ? last : first)?.focus();
        }
      }
    }
    document.addEventListener("keydown", handleKey);
    return () => document.removeEventListener("keydown", handleKey);
  }, [open, dismiss]);

  function finishExit() {
    const previous = returnFocus.current;
    if (document.activeElement === document.body && previous?.isConnected && !previous.closest("[inert], [hidden]") &&
        !document.querySelector('[aria-modal="true"]')) previous.focus();
    onSettled?.();
  }

  /*
   * ⚠ 这里**只判 `report`，不判 `open`**。
   *
   * 退出动画要求元素在「已经不该显示」的那一帧仍然留在 DOM 里——
   * 它的 opacity 才开始往下走。若这里写成 `if (!open || !report) return null`，
   * React 会在 `setOpen(false)` 的同一个渲染帧里直接卸载整棵树，
   * AnimatePresence 根本拿不到机会播放退出动画，表现是「关闭时还是瞬间消失」。
   *
   * 所以渲染与否交给 `<AnimatePresence>` 判断（它看的是内部子元素的 key 在不在），
   * 外层只负责「有没有数据可显示」。
   */
  if (!report) return null;

  const hasKnown = report.known.length > 0;

  return (
    <AnimatePresence onExitComplete={finishExit}>
      {open && (
    <motion.div
      key="data-location"
      ref={dialog}
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/45 p-6"
      role="dialog"
      aria-modal="true"
      aria-labelledby="data-location-title"
      initial={{ opacity: 0 }}
      animate={{ opacity: 1 }}
      exit={{ opacity: 0 }}
      transition={{ duration: reduce ? 0 : 时长.base, ease: 缓动.标准 }}
    >
      <motion.div
        className="surface-card flex max-h-full w-full max-w-[620px] flex-col overflow-hidden rounded-[var(--radius-card)] border border-line"
        /*
         * 与详情弹层同一套进出场。
         *
         * ⚠ 旧实现挂的是 `.anim-pop`（只有进入、没有退出），
         * 而且进入动画是 CSS keyframes —— 它跑完之后不留任何样式，
         * 所以「关闭」时元素直接被 React 卸载，没有任何过渡。
         * 换成 motion 的 initial/animate/exit 三件套之后，
         * 关闭时才真的会缩一下再消失。
         */
        initial={reduce ? { opacity: 0 } : { opacity: 0, scale: 0.96 }}
        animate={reduce ? { opacity: 1 } : { opacity: 1, scale: 1 }}
        exit={reduce ? { opacity: 0 } : { opacity: 0, scale: 0.98 }}
        transition={{ duration: reduce ? 0 : 时长.base, ease: 缓动.进入 }}
      >
        {/* 标题栏 */}
        <div className="flex shrink-0 items-center gap-2 border-b border-hairline px-4 py-3">
          <Info size={14} className="text-brand" />
          <h2 id="data-location-title" className="flex-1 text-title font-semibold">
            {t("dataLoc.title")}
          </h2>
          <button
            type="button"
            onClick={dismiss}
            aria-label={t("common.close")}
            className="flex size-7 items-center justify-center rounded-[var(--radius-control)] text-ink-faint transition-colors hover:bg-surface-hover hover:text-ink"
          >
            <X size={14} />
          </button>
        </div>

        {/* 内容 */}
        <div className="min-h-0 flex-1 space-y-3 overflow-auto px-4 py-3">
          <p className="text-meta text-ink-muted">{t("dataLoc.intro")}</p>

          {/* 数据目录路径 */}
          <div className="space-y-1 rounded-[var(--radius-control)] bg-sunken px-3 py-2">
            <div className="text-micro text-ink-faint">{t("dataLoc.dataDir")}</div>
            <div className="selectable break-all font-mono text-micro leading-relaxed">
              {report.dataDir}
            </div>
            <div className="flex items-center gap-2 pt-1">
              <Button
                size="sm"
                variant="ghost"
                icon={<FolderOpen size={12} />}
                onClick={() => void openPathSafe(report.dataDir)}
              >
                {t("dataLoc.openDir")}
              </Button>
              <span className="text-micro text-ink-faint">
                {report.dataDirExisted || report.totalBytesIncomplete
                  ? t(report.totalBytesIncomplete ? "dataLoc.sizeIncomplete" : "dataLoc.sizeExisting", {
                      n: formatSize(report.totalBytes),
                    })
                  : t("dataLoc.firstRun")}
              </span>
            </div>
          </div>

          {(hasKnown || report.dataEntriesIncomplete) && (
            <details className="text-meta text-ink-muted">
              <summary className="cursor-pointer">{t("dataLoc.details")}</summary>
              {report.dataEntriesIncomplete && <p className="mt-1">{t("dataLoc.entriesIncomplete")}</p>}
              <div className="flex flex-wrap gap-1">
                {report.known.map((e) => (
                  <span
                    key={e.name}
                    className="rounded-[var(--radius-control)] bg-faint px-1.5 py-0.5 font-mono text-micro text-ink-muted"
                  >
                    {e.name}
                    {(!e.isDir && e.size > 0 || e.sizeIncomplete)
                      ? ` · ${e.sizeIncomplete ? t("dataLoc.entrySizeIncomplete", { n: formatSize(e.size) }) : formatSize(e.size)}` : ""}
                  </span>
                ))}
              </div>
            </details>
          )}

          {/* 数据目录里有用户自己放的东西 */}
          {report.unknown.length > 0 && (
            <Callout tone="warning">
              <p className="font-medium">{t("dataLoc.unknownTitle")}</p>
              <p className="mt-0.5">{t("dataLoc.unknownBody")}</p>
              <div className="mt-1 flex flex-wrap gap-1">
                {report.unknown.map((e) => (
                  <span
                    key={e.name}
                    className="rounded-[var(--radius-control)] bg-faint px-1.5 py-0.5 font-mono text-micro"
                  >
                    {e.name}
                    {e.sizeIncomplete ? ` · ${t("dataLoc.entrySizeIncomplete", { n: formatSize(e.size) })}` : ""}
                  </span>
                ))}
              </div>
            </Callout>
          )}

        </div>

        {/* 底部 */}
        <div className="flex shrink-0 items-center justify-end gap-2 border-t border-hairline px-4 py-3">
          <Button ref={acknowledge} size="sm" variant="primary" onClick={dismiss}>
            {t("dataLoc.gotIt")}
          </Button>
        </div>
      </motion.div>
    </motion.div>
      )}
    </AnimatePresence>
  );
}
