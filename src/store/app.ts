/**
 * 全局状态。
 *
 * 用 zustand 而不是 Context：扫描过程中进度事件高频更新，
 * Context 会让整棵子树重渲染；zustand 的选择器订阅只更新用到的组件。
 *
 * 一个关键设计：扫描结果用**逐行合并**而不是整体替换。
 * 后端每判定完一个模组就推一条事件，这里把它插进列表对应位置，
 * 用户能看着结果一条条出现，而不是盯着空白等几分钟。
 */

import { create } from "zustand";
import { idleTask } from "../lib/types";
import { applyCompactLayout } from "../lib/ui-scale";
import { isVisualPaused, subscribeVisualPaused } from "../lib/visual-lifecycle";
import type { AppState } from "./app-types";
import { createAppearanceActions } from "./appearance-actions";
import { applyAppearance, applyDensity, applyTheme } from "./appearance-effects";
import { createClassifyLogActions } from "./classify-log-actions";
import { createConfigActions } from "./config-actions";
import { flushConfigSave } from "./config-persistence";
import { EMPTY_CLASSIFY_LOG } from "./classify-log";
import { createGenerationActions } from "./generation-actions";
import { createImportActions } from "./import-actions";
import { createNavigationActions } from "./navigation-actions";
import { createNoticeActions } from "./notice-actions";
import { createOverrideActions } from "./override-actions";
import { createScanActions } from "./scan-actions";
import { bindAppStore, runtime } from "./store-session";
import { createUtilityActions } from "./utility-actions";

export { clearConfigSaveError, pendingSaveState } from "./config-persistence";
export type { ClassifyTab, Module, SettingsTab, SideFilter } from "./app-types";

/**
 * 单一 useApp 状态入口。
 *
 * 初始字段只负责声明值；各域动作从相邻的 *-actions.ts 组合而来，
 * 共享运行时与待写句柄由 store-session.ts 统一提供。
 */
export const useApp = create<AppState>((set, get, store) => {
  bindAppStore(get, set);
  return {
    appInfo: null,
    config: null,
    sources: [],
    loadingConfig: true,
    configError: null,

    scanTask: idleTask(),
    buildTask: idleTask(),

    scanning: false,
    clearingResult: false,
    stage: null,
    progressText: "",
    progressPercent: null,
    scanRead: 0,
    scanPending: null,
    scanEta: null,
    scanEventRunId: 0,
    live: [],
    result: null,
    scanError: null,
    selectedDir: "",
    restored: false,
    baselineProfiles: [],


    classifyLog: EMPTY_CLASSIFY_LOG,
    classifyLogProblems: 0,
    classifyLogDropped: 0,
    classifyLogDroppedAtLeast: false,


    clientInstance: null,
    importBusy: false,
    importTask: idleTask(),
    importResult: null,
    importError: null,
    importArchivePath: null,
    importInstance: { status: "idle" },
    importCancelError: null,
    clientSwitched: false,
    javaRuntimes: [],
    javaScanned: false,
    javaLoading: false,
    javaPath: "",
    building: false,
    buildStageText: "",
    buildPercent: null,
    buildResult: null,
    buildError: null,
    buildFailureDir: null,
    buildFailureAttempt: null,
    launchRepair: null,

    selfCheck: null,

    backgroundUrl: null,
    palette: null,
    paletteMode: "auto",
    paletteSource: "default",
    customPaletteHex: null,
    adaptiveText: null,

    showWizard: false,

    ...createNoticeActions(() => ++runtime.noticeSeq)(set, get, store),
    ...createNavigationActions(set, get, store),
    ...createConfigActions(set, get, store),
    ...createAppearanceActions(set, get, store),
    ...createScanActions(set, get, store),
    ...createOverrideActions(set, get, store),
    ...createClassifyLogActions(set, get, store),
    ...createImportActions(set, get, store),
    ...createGenerationActions(set, get, store),
    ...createUtilityActions(set, get, store),
  };
});

// 关闭窗口前把还没落到磁盘的配置冲一次。
//
// ⚠ 这里只是**兜底**，不是主路径。`beforeunload` 里调异步函数，窗口不会
// 等 Promise 完成——300ms 合并窗口内的修改仍可能丢。
// 真正的保障在 App.tsx 里：拦 Tauri 的 CloseRequested，await 完才放行。
// 保留这一句是因为进程被外部结束时不会有 Tauri 的关闭事件。
if (typeof window !== "undefined") {
  window.addEventListener("beforeunload", () => {
    void flushConfigSave();
  });
}

// 视觉暂停不改扫描、下载、生成和日志订阅；只隔离已经发出的视觉请求。
subscribeVisualPaused(() => {
  if (isVisualPaused()) {
    ++runtime.appearance.bgSeq;
    return;
  }
  // 隐藏期间保存失败可能回滚配置；恢复时先按最终配置同步外观，再恢复采样。
  const ui = useApp.getState().config?.ui;
  if (!ui) return;
  applyTheme(ui.theme);
  applyDensity(ui.density);
  applyCompactLayout(ui.compact_layout ?? true);
  applyAppearance(ui.skin);
});
