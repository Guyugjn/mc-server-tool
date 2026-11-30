import { useEffect, useRef, useState } from "react";
import { FolderOpen, PackageOpen, RotateCcw } from "lucide-react";
import { open } from "@tauri-apps/plugin-dialog";
import { IN_TAURI, formatUserError } from "../lib/bridge";
import { normalizeDirPath } from "../lib/paths";
import { useApp } from "../store/app";
import { t } from "../i18n";
import { Button, Callout, Section, TaskBar } from "./ui";

/** 导入状态由全局任务保存；切换页面不会丢失进度或重复订阅。 */
export function PackImportPanel() {
  const busy = useApp((s) => s.importBusy);
  const task = useApp((s) => s.importTask);
  const result = useApp((s) => s.importResult);
  const error = useApp((s) => s.importError);
  const archive = useApp((s) => s.importArchivePath);
  const importInstance = useApp((s) => s.importInstance);
  const instanceRoot = useApp((s) => s.clientInstance?.root);
  const cancelError = useApp((s) => s.importCancelError);
  const importPack = useApp((s) => s.importPack);
  const cancelPackImport = useApp((s) => s.cancelPackImport);
  const retryImportedInstance = useApp((s) => s.retryImportedInstance);
  const openPathSafe = useApp((s) => s.openPathSafe);
  const scanning = useApp((s) => s.scanning);
  const building = useApp((s) => s.building);
  const applying = useApp((s) => s.applyTask.status === "running" || s.applyTask.status === "cancelling");
  const [picking, setPicking] = useState(false);
  const sequence = useRef(0);
  const mounted = useRef(true);
  const locked = busy || scanning || building || applying;

  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; sequence.current++; };
  }, []);

  function reportError(reason: unknown) {
    if (mounted.current) useApp.getState().notify.error(formatUserError(reason));
  }

  async function chooseArchive() {
    const current = useApp.getState();
    if (!IN_TAURI || picking || current.importBusy || current.scanning || current.building || (current.applyTask.status === "running" || current.applyTask.status === "cancelling")) return;
    const request = ++sequence.current;
    setPicking(true);
    try {
      const path = await open({
        multiple: false,
        filters: [{ name: t("packImport.filter"), extensions: ["zip", "mrpack"] }],
      });
      const latest = useApp.getState();
      if (typeof path !== "string" || !mounted.current || request !== sequence.current ||
          latest.importBusy || latest.scanning || latest.building || (latest.applyTask.status === "running" || latest.applyTask.status === "cancelling")) return;
      await importPack(path);
    } catch (reason) {
      reportError(reason);
    } finally {
      if (mounted.current && request === sequence.current) setPicking(false);
    }
  }

  async function retry() {
    const latest = useApp.getState();
    if (!archive || !error?.retryable || locked || latest.importBusy || latest.scanning || latest.building || (latest.applyTask.status === "running" || latest.applyTask.status === "cancelling")) return;
    try { await importPack(archive); } catch (reason) { reportError(reason); }
  }

  const workspace = error?.workspace || result?.workspace;
  const finished = result !== null && task.status === "success";
  const interrupted = !busy ? error : null;
  const loadingInstance = importInstance.status === "loading";
  const loadFailed = importInstance.status === "failed" ? importInstance.error : null;
  const isCurrentInstance = importInstance.status === "loaded" && instanceRoot !== undefined
    && normalizeDirPath(instanceRoot) === normalizeDirPath(importInstance.root);

  return (
    <Section title={t("packImport.title")} description={t("packImport.description")} panel={false}>
      <div className="space-y-2">
        <div className="flex flex-wrap items-center gap-2">
          <Button
            variant="secondary"
            icon={<PackageOpen size={14} aria-hidden />}
            loading={picking}
            disabled={!IN_TAURI || locked || picking}
            disabledReason={!IN_TAURI ? t("error.browserPreview") : t("packImport.locked")}
            onClick={() => void chooseArchive()}
          >{t("packImport.choose")}</Button>
          {archive && <span className="selectable min-w-0 break-all font-mono text-micro text-ink-muted" title={archive}>{archive}</span>}
        </div>
        {busy && !finished && (
          <div className="space-y-1">
            <TaskBar
              task={task}
              title={t("packImport.title")}
              onCancel={task.status === "running" || task.status === "cancelling" ? () => { void cancelPackImport().catch(reportError); } : undefined}
            />
            <p className="text-micro text-ink-muted">{t("packImport.counts", { completed: task.done, total: task.total, reused: task.reused ?? 0 })}</p>
            {cancelError !== null && <Callout tone="warning"><p role="alert">{cancelError}</p></Callout>}
          </div>
        )}
        {finished && (
          <Callout tone={loadFailed !== null ? "warning" : "info"}>
            <p className="font-medium">{t("packImport.success")}{result.name ? ` · ${result.name}` : ""}</p>
            <p className="mt-1 text-micro">{t("packImport.counts", { completed: result.files, total: result.files, reused: result.reused })}</p>
            <div role="status" className="mt-1 text-micro">
              {loadingInstance && t("packImport.loadingInstance")}
              {importInstance.status === "loaded" && t(isCurrentInstance ? "packImport.next" : "packImport.loadInactive")}
            </div>
            {loadFailed !== null && (
              <>
                <div role="alert" className="mt-1 text-micro">
                  <p>{t("packImport.loadFailed")}</p>
                  <p className="whitespace-pre-wrap break-words">{loadFailed}</p>
                </div>
                <Button size="sm" icon={<RotateCcw size={12} aria-hidden />} disabled={!IN_TAURI || locked || picking}
                  onClick={() => { void retryImportedInstance().catch(reportError); }}>{t("packImport.retryLoad")}</Button>
              </>
            )}
          </Callout>
        )}
        {interrupted && (
          <Callout tone="warning">
            <p className="font-medium">{t(interrupted.cancelled ? "packImport.cancelled" : "packImport.failed")}</p>
            <p className="mt-1 whitespace-pre-wrap break-words text-micro">{interrupted.message}</p>
            <p className="mt-1 text-micro">{t("packImport.counts", { completed: interrupted.completed, total: interrupted.total, reused: interrupted.reused })}</p>
          </Callout>
        )}
        {finished && result.warnings.length > 0 && (
          <div className="text-micro text-ink-muted">
            <p className="font-medium">{t("packImport.warnings")}</p>
            <ul className="mt-1 list-disc space-y-1 pl-4">{result.warnings.map((warning, index) => <li key={`${index}:${warning}`}>{warning}</li>)}</ul>
          </div>
        )}
        {(workspace || interrupted?.retryable) && (
          <div className="flex flex-wrap items-center gap-2">
            {interrupted?.retryable && <Button size="sm" icon={<RotateCcw size={12} aria-hidden />} disabled={locked || picking || !archive} onClick={() => void retry()}>{t("packImport.retry")}</Button>}
            {workspace && <Button size="sm" variant="ghost" icon={<FolderOpen size={12} aria-hidden />} disabled={!IN_TAURI} onClick={() => { void openPathSafe(workspace).catch(reportError); }}>{t("packImport.openWorkspace")}</Button>}
            {workspace && <span className="selectable min-w-0 break-all font-mono text-micro text-ink-muted">{workspace}</span>}
          </div>
        )}
      </div>
    </Section>
  );
}
