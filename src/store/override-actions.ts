import type { StateCreator } from "zustand";
import type { ScanResult } from "../lib/types";
import * as api from "../lib/bridge";
import { formatUserError } from "../lib/bridge";
import { t } from "../i18n";
import { normalizeDirPath } from "../lib/paths";
import { overrideRecordKey } from "../lib/override-scope";
import type { AppState } from "./app-types";
import type { ScanState } from "./scan-state";
import { runtime } from "./store-session";
import { automaticBaselines, sideLabel } from "./store-helpers";

type OverrideActions = Pick<ScanState, "setOverride" | "clearOverride" | "clearAllOverrides">;

/** 人工改判与撤销。 */
export const createOverrideActions: StateCreator<AppState, [], [], OverrideActions> = (set, get) => ({
  async setOverride(modId, requirement, note, context) {
    const token = runtime.scan.scanToken;
    const { entry, result } = await api.setOverride(modId, requirement, note, context);
    const key = overrideRecordKey(entry);
    set((s) => ({
      config: s.config ? { ...s.config, overrides: [entry, ...s.config.overrides.filter((record) => overrideRecordKey(record) !== key)] } : null,
      ...acceptOverrideResult(s, result, token),
    }));
    if (token === runtime.scan.scanToken) for (const warning of result?.warnings ?? []) get().notify.warning(warning);
    get().notify.success(t("notice.overrideSet", { side: sideLabel(requirement) }));
  },

  async clearOverride(modId, recordKey) {
    const token = runtime.scan.scanToken;
    try {
      const result = await api.clearOverride(modId, recordKey);
      set((s) => ({
        config: s.config ? { ...s.config, overrides: s.config.overrides.filter((entry) => entry.mod_id !== modId ||
          (recordKey !== undefined && overrideRecordKey(entry) !== recordKey)) } : null,
        ...acceptOverrideResult(s, result, token),
      }));
      if (token === runtime.scan.scanToken) for (const warning of result?.warnings ?? []) get().notify.warning(warning);
      get().notify.success(t("notice.overrideCleared"));
    } catch (error) {
      get().notify.error(t("error.withNextStep", { detail: formatUserError(error) }));
    }
  },

  async clearAllOverrides() {
    const token = runtime.scan.scanToken;
    try {
      const result = await api.clearAllOverrides();
      set((s) => ({
        config: s.config ? { ...s.config, overrides: [] } : null,
        ...acceptOverrideResult(s, result, token),
      }));
      if (token === runtime.scan.scanToken) for (const warning of result?.warnings ?? []) get().notify.warning(warning);
      get().notify.success(t("notice.overrideCleared"));
    } catch (error) {
      get().notify.error(t("error.withNextStep", { detail: formatUserError(error) }));
    }
  },
});

function acceptOverrideResult(state: AppState, result: ScanResult | null, token: number): Partial<AppState> {
  if (!result || !state.result || runtime.scan.scanToken !== token || state.scanning || state.result.run_id !== result.run_id ||
    normalizeDirPath(state.result.directory) !== normalizeDirPath(result.directory)) return {};
  const { output_directory, output_report, output_error } = state.result;
  return {
    result: output_directory || output_report || output_error
      ? { ...result, output_directory, output_report, output_error }
      : result,
    live: result.profiles,
    baselineProfiles: automaticBaselines(result.profiles),
  };
}
