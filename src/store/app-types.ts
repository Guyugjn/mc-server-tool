import type { GenerationState } from "./generation-state";
import type { ImportState } from "./import-state";
import type { NavigationState } from "./navigation-state";
import type { NoticeState } from "./notice-state";
import type { ScanState } from "./scan-state";
import type { AppearanceState, SettingsState } from "./settings-state";

export type { RepairOperation, RepairSession } from "./generation-state";
export type { ImportInstanceState, PackImportRun } from "./import-state";
export type { Module, ClassifyTab, SettingsTab, SideFilter } from "./navigation-state";

interface SystemActions {
  openPathSafe: (path: string, successMessage?: string) => Promise<boolean>;
  revealPath: (path: string) => Promise<boolean>;
  copyFileName: (name: string) => Promise<boolean>;
  copyText: (text: string) => Promise<boolean>;
}

/** 单一 useApp 外观；每个域独立维护其状态及动作契约。 */
export type AppState = AppearanceState & SettingsState & GenerationState & ImportState & NavigationState & NoticeState & ScanState & SystemActions;
