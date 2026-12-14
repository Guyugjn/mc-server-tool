import type { StateCreator } from "zustand";
import type { PackImportFailure, PackImportResult } from "../lib/types";
import { idleTask } from "../lib/types";
import * as api from "../lib/bridge";
import { formatUserError } from "../lib/bridge";
import { t } from "../i18n";
import type { AppState } from "./app-types";
import type { ImportState, PackImportRun } from "./import-state";
import { runtime } from "./store-session";
import { taskSuccess } from "./store-helpers";

type ImportActions = Pick<ImportState, "importPack" | "cancelPackImport" | "retryImportedInstance">;

/** 整合包导入、取消与导入实例探测。 */
export const createImportActions: StateCreator<AppState, [], [], ImportActions> = (set, get) => {
  function cancelledPackBeforeStart(): PackImportFailure {
    return {
      message: t("packImport.cancelled"), retryable: true, cancelled: true,
      workspace: null, completed: 0, total: 0, reused: 0,
    };
  }

  async function loadImportedInstance(result: PackImportResult): Promise<void> {
    const state = get();
    if (state.importResult !== result || state.importInstance.status !== "loading") return;
    try {
      await state.probeClient(result.instance_root, false, result);
    } catch (reason) {
      const current = get();
      if (current.importResult === result && current.importInstance.status === "loading") {
        set({ importBusy: false, importInstance: { status: "failed", error: formatUserError(reason) } });
      }
    } finally {
      const current = get();
      if (current.importResult === result && current.importInstance.status === "loading") {
        set({ importBusy: false, importInstance: { status: "failed", error: t("packImport.loadNotSelected") } });
      }
    }
  }

  return {
    async importPack(archivePath) {
      const current = get();
      if (!archivePath || current.importBusy || current.scanning || current.building) {
        current.notify.warning(t("packImport.locked"));
        return;
      }
      const previousRun = runtime.packImport.lastImportRun;
      const run: PackImportRun = {
        id: 0, started: false, finished: false, stage: t("packImport.phase.preparing"),
        cancel: "idle", cancelInFlight: false,
      };
      runtime.packImport.activePackImport = run;
      let unlisten: (() => void) | undefined;
      let result: PackImportResult;
      set({ importBusy: true, importArchivePath: archivePath, importResult: null, importError: null,
        importInstance: { status: "idle" }, importCancelError: null,
        importTask: { ...idleTask(), status: "running", stage: run.stage } });
      try {
        unlisten = await api.onPackImportProgress((progress) => {
          if (runtime.packImport.activePackImport !== run || !run.started || progress.run_id <= previousRun
            || (run.id !== 0 && progress.run_id !== run.id)) return;
          run.id = progress.run_id;
          runtime.packImport.lastImportRun = Math.max(runtime.packImport.lastImportRun, run.id);
          const labels = {
            preparing: t("packImport.phase.preparing"), extracting: t("packImport.phase.extracting"),
            resolving: t("packImport.phase.resolving"), downloading: t("packImport.phase.downloading"),
            verifying: t("packImport.phase.verifying"), finished: t("packImport.phase.finished"),
          };
          run.stage = labels[progress.phase];
          run.finished = progress.phase === "finished";
          set((state) => ({ importTask: { ...state.importTask,
            status: run.cancel === "idle" ? "running" : "cancelling",
            stage: run.cancel === "idle" ? run.stage : t("packImport.cancelling"),
            current: progress.current, done: progress.completed, total: progress.total, reused: progress.reused,
            percent: progress.total > 0 ? Math.min(99, Math.round(progress.completed / progress.total * 100)) : null,
          } }));
          if (run.cancel === "waiting" && !run.finished) void get().cancelPackImport();
        });
        if (run.cancel !== "idle") throw cancelledPackBeforeStart();
        run.started = true;
        result = await api.importPack(archivePath);
        if (runtime.packImport.activePackImport !== run) return;
        runtime.packImport.lastImportRun = Math.max(runtime.packImport.lastImportRun, result.run_id);
      } catch (error: unknown) {
        if (runtime.packImport.activePackImport !== run) return;
        const object = !run.started && run.cancel !== "idle" ? cancelledPackBeforeStart()
          : error !== null && typeof error === "object" ? error as Partial<PackImportFailure> : {};
        const failure: PackImportFailure = {
          message: typeof object.message === "string" ? object.message : formatUserError(error),
          retryable: object.retryable !== false, cancelled: object.cancelled === true,
          workspace: typeof object.workspace === "string" ? object.workspace : null,
          completed: typeof object.completed === "number" ? object.completed : get().importTask.done,
          total: typeof object.total === "number" ? object.total : get().importTask.total,
          reused: typeof object.reused === "number" ? object.reused : 0,
        };
        runtime.packImport.activePackImport = null;
        set({ importBusy: false, importError: failure, importCancelError: null,
          importTask: { ...get().importTask, status: failure.cancelled ? "cancelled" : "failed",
            stage: t(failure.cancelled ? "packImport.cancelled" : "packImport.failed"),
            error: failure.message, retryable: failure.retryable, done: failure.completed, total: failure.total } });
        get().notify.error(failure.message);
        return;
      } finally {
        if (runtime.packImport.activePackImport === run) runtime.packImport.activePackImport = null;
        unlisten?.();
      }
      if (run.cancel !== "idle") get().notify.warning(t("task.warning.cancelTooLate"));
      set({ importResult: result, importCancelError: null, importInstance: { status: "loading" },
        importTask: { ...taskSuccess(result.files, result.files, t("packImport.success")), reused: result.reused } });
      await loadImportedInstance(result);
    },

    async cancelPackImport() {
      const run = runtime.packImport.activePackImport;
      if (!run || run.cancelInFlight || run.cancel === "accepted" || run.finished) return;
      run.cancel = "requested";
      set((state) => ({ importCancelError: null,
        importTask: { ...state.importTask, status: "cancelling", stage: t("packImport.cancelling") } }));
      if (!run.started) return;

      run.cancelInFlight = true;
      const ready = run.id !== 0;
      let accepted = false;
      let error: string | null = null;
      try { accepted = await api.cancelPackImport(); }
      catch (reason) { error = formatUserError(reason); }
      if (runtime.packImport.activePackImport !== run) return;
      run.cancelInFlight = false;
      if (accepted && ready) {
        run.cancel = "accepted";
        return;
      }
      if (!ready && error === null) {
        // 首条本轮事件前，原生取消可能早于准入或标志复位；就绪后只补发一次。
        run.cancel = "waiting";
        if (run.id !== 0 && !run.finished) await get().cancelPackImport();
        return;
      }
      run.cancel = "idle";
      const detail = error === null ? t("packImport.cancelRejected") : t("packImport.cancelFailed", { detail: error });
      set((state) => ({ importCancelError: detail,
        importTask: { ...state.importTask, status: "running", stage: run.stage } }));
      get().notify.warning(detail);
    },

    async retryImportedInstance() {
      const current = get();
      if (!current.importResult || current.importInstance.status !== "failed" || current.importBusy || current.scanning || current.building) return;
      set({ importBusy: true, importInstance: { status: "loading" } });
      await loadImportedInstance(current.importResult);
  },
  };
};
