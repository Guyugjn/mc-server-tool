import type { StateCreator } from "zustand";
import type { AppState } from "./app-types";
import type { NavigationState } from "./navigation-state";

export const createNavigationActions: StateCreator<AppState, [], [], NavigationState> = (set) => ({
  module: "classify",
  settingsReturnModule: "classify",
  classifyTab: "flow",
  settingsTab: "sources",
  settingsTarget: null,
  filter: "all",
  search: "",
  inspectingId: null,
  setModule: (module) => set((state) => {
    if (module === "settings") {
      return state.module === "settings" ? state : { module, settingsReturnModule: state.module };
    }
    return { module, settingsTarget: null };
  }),
  setClassifyTab: (classifyTab) => set({ classifyTab }),
  setSettingsTab: (settingsTab) => set({ settingsTab, settingsTarget: null }),
  goToSettingsSection: (section) => set({
    settingsTab: section === "rules" ? "scan" : "paths",
    settingsTarget: { section },
  }),
  setFilter: (filter) => set({ filter }),
  setSearch: (search) => set({ search }),
  inspect: (inspectingId) => set({ inspectingId }),
});
