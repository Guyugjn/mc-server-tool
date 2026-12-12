import type { SideRequirement } from "../lib/types";

/** 三个主模块 */
export type Module = "classify" | "build" | "settings";

/** 分类模块内的二级标签 */
export type ClassifyTab = "flow" | "pick" | "scan" | "results";

/** 设置模块内的二级标签 */
export type SettingsTab =
  | "sources"
  | "scan"
  | "overrides"
  | "about"
  | "paths"
  | "appearance";

export type SettingsSection = "rules" | "environment" | "logs";
export type SettingsTarget = Readonly<{ section: SettingsSection }>;

/** 结果表的分类筛选 */
export type SideFilter = "all" | SideRequirement;

export interface NavigationState {
  module: Module;
  settingsReturnModule: Exclude<Module, "settings">;
  classifyTab: ClassifyTab;
  settingsTab: SettingsTab;
  settingsTarget: SettingsTarget | null;
  filter: SideFilter;
  search: string;
  /** 当前在详情面板里展开的模组 ID */
  inspectingId: string | null;
  setModule: (m: Module) => void;
  setClassifyTab: (t: ClassifyTab) => void;
  setSettingsTab: (t: SettingsTab) => void;
  goToSettingsSection: (section: SettingsSection) => void;
  setFilter: (f: SideFilter) => void;
  setSearch: (s: string) => void;
  inspect: (id: string | null) => void;
}
