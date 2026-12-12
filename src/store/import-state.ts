import type { PackImportFailure, PackImportResult, TaskState } from "../lib/types";

export type ImportInstanceState =
  | { status: "idle" | "loading" }
  | { status: "loaded"; root: string }
  | { status: "failed"; error: string };
export type PackImportRun = {
  id: number;
  started: boolean;
  finished: boolean;
  stage: string;
  cancel: "idle" | "requested" | "waiting" | "accepted";
  cancelInFlight: boolean;
};

export function createImportRuntime() {
  return { lastImportRun: 0, activePackImport: null as PackImportRun | null };
}

export interface ImportState {
  importBusy: boolean;
  importTask: TaskState & { reused?: number };
  importResult: PackImportResult | null;
  importError: PackImportFailure | null;
  importArchivePath: string | null;
  importInstance: ImportInstanceState;
  importCancelError: string | null;
  importPack: (archivePath: string) => Promise<void>;
  cancelPackImport: () => Promise<void>;
  retryImportedInstance: () => Promise<void>;
}
