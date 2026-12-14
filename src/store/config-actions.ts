import type { StateCreator } from "zustand";
import type { Config } from "../lib/types";
import * as api from "../lib/bridge";
import { formatUserError } from "../lib/bridge";
import { applyCompactLayout } from "../lib/ui-scale";
import { t } from "../i18n";
import type { AppState } from "./app-types";
import {
  applyAppearance, applyBackground, applyDensity, applyTheme, applyTrackedUiScale, applyWallpaperAppearance,
  normalizeAppearance, refreshPalette,
} from "./appearance-effects";
import {
  clearConfigSaveError, flushConfigSave, markConfigSaveError, replayConfigChanges, scheduleConfigSave,
} from "./config-persistence";
import type { SettingsState } from "./settings-state";
import { runtime } from "./store-session";
import { automaticBaselines, recountAll } from "./store-helpers";

type ConfigActions = Pick<SettingsState,
  "init" | "dismissWizard" | "toggleSource" | "setRecheck" | "patchConfig" | "flushConfig" | "retryConfigSave" | "recoverConfig">;

/** 配置读写、首次初始化与写盘失败恢复。 */
export const createConfigActions: StateCreator<AppState, [], [], ConfigActions> = (set, get) => ({
  async init() {
    if (runtime.initFlight) return runtime.initFlight;
    const before = get();
    const token = runtime.scan.scanToken;
    const flight = (async () => {
      set({ loadingConfig: true, configError: null });
      try {
        const history = before.config === null
          ? api.loadLastResult().then((last) => ({ last, error: null }), (error: unknown) => ({ last: null, error: formatUserError(error) }))
          : null;
        const [info, view] = await Promise.all([api.getAppInfo(), api.loadConfig()]);
        // 重试期间的新配置修改优先，不用迟到的整份配置覆盖用户输入。
        if (get().config !== before.config) return;

        view.config.ui = normalizeAppearance(view.config.ui);
        applyTheme(view.config.ui.theme);
        applyDensity(view.config.ui.density);
        applyCompactLayout(view.config.ui.compact_layout ?? true);
        applyAppearance(view.config.ui.skin);
        applyWallpaperAppearance(view.config.ui.wallpaper_appearance);
        try {
          await applyTrackedUiScale(view.config.ui.scale_percent);
        } catch (error) {
          get().notify.error(t("ap.scale.failed", { detail: formatUserError(error) }));
        }
        // 缩放等待期间的配置更改优先，不能被旧初始化快照覆盖。
        if (get().config !== before.config) return;

        const restoreDir = before.config === null && token === runtime.scan.scanToken &&
          get().selectedDir === before.selectedDir && !get().scanning && !get().clearingResult;
        const selectedDir = restoreDir ? view.config.paths.last_mods_dir ?? "" : get().selectedDir;
        set({
          appInfo: info,
          config: view.config,
          sources: view.sources,
          selectedDir,
          showWizard: !view.config.ui.first_run_done,
          loadingConfig: false,
        });
        if (!api.IN_TAURI || view.config.ui.palette_mode === "custom") void refreshPalette(view.config.ui, null);
        if (restoreDir && history) void history.then(({ last, error }) => {
          const current = get();
          if (token !== runtime.scan.scanToken || current.selectedDir !== selectedDir || current.scanning ||
              current.clearingResult || current.config?.overrides !== view.config.overrides ||
              current.result !== before.result) return;
          if (error !== null) {
            current.notify.warning(t("history.loadFailed", { detail: error }));
            return;
          }
          if (!last) return;
          const profiles = last.profiles;
          set({
            result: { ...last, profiles, summary: recountAll(profiles, last.summary) },
            live: profiles,
            baselineProfiles: automaticBaselines(profiles),
            restored: true,
          });
          for (const warning of last.warnings ?? []) current.notify.warning(warning);
        });

        // 静态皮肤已应用，先释放可操作首屏；可选壁纸、取色与文字色不阻塞窗口显示。
        // 延后到本轮同步收尾之后启动，refreshBackground 仍使用 bgSeq 隔离旧请求。
        void Promise.resolve().then(() => get().refreshBackground()).catch((error: unknown) => {
          console.warn("[init] 准备可选背景失败：", error);
        });
      } catch (error) {
        set({ configError: error instanceof Error ? error.message : String(error) });
      } finally {
        // 配置或可选外观读取失败也必须释放首屏，供用户查看原因并重试。
        set({ loadingConfig: false });
      }
    })();
    runtime.initFlight = flight;
    try {
      await flight;
    } finally {
      if (runtime.initFlight === flight) runtime.initFlight = null;
    }
  },

  async dismissWizard() {
    set({ showWizard: false });
    await get().patchConfig((c) => {
      c.ui.first_run_done = true;
    });
  },

  /**
   * 改一处配置并落盘。界面先响应，写盘失败再回滚。
   *
   * **写盘是整份覆盖的**，所以不能每次调用都立刻写。
   * 拖动压暗/磨砂滑块时，`<input type="range">` 每移动一格就触发一次，
   * 一次拖动就是几十次「读整份配置 → 序列化 → 覆盖写盘」；
   * 而且中途某次写失败会把界面回滚到 `before`，用户看到滑块自己弹回去。
   *
   * 所以这里对写盘做合并：300ms 内的连续修改只写最后一次。
   * 界面状态仍然每次立刻更新（用户要看到实时效果），只是磁盘少写几十次。
   *
   * ⚠ 合并窗口意味着「调用点 await 完」**不等于**「已经写盘」。
   * 文档 P0 那条「关闭窗口时异步保存可能丢配置」的另一半就在这里：
   * 曾经 `patchConfig` 返回一个立刻 resolve 的 Promise，调用方以为存好了。
   * 现在返回的 Promise 在**本次合并窗口真正落盘后**才 resolve —— 需要
   * 「改完就知道存好没有」的场景（关闭拦截、显式保存）await 它即可。
   * 拖动滑块那种高频路径没人 await，仍然享受合并。
   */
  async patchConfig(fn) {
    const current = get().config;
    if (!current || runtime.config.configRecovering || runtime.config.configRecoveryBlocked) return;
    const before = { ...current, ui: normalizeAppearance(current.ui) };

    const next = structuredClone(runtime.config.failedConfig
      ? replayConfigChanges(runtime.config.failedConfig.before, runtime.config.failedConfig.desired, before) as Config
      : before);
    fn(next);
    next.ui = normalizeAppearance(next.ui);
    runtime.config.failedConfig = null;
    set({ config: next });

    await scheduleConfigSave(next, before);
  },

  async flushConfig() {
    await flushConfigSave();
  },

  async retryConfigSave() {
    if (runtime.config.failedConfig && !runtime.config.pendingConfig && !runtime.config.configSaveFlight) {
      const scheduled = get().patchConfig(() => {});
      await flushConfigSave();
      await scheduled;
    } else {
      await flushConfigSave();
    }
    const ui = get().config?.ui;
    if (!ui) return;
    applyTheme(ui.theme);
    applyDensity(ui.density);
    applyAppearance(ui.skin);
    applyWallpaperAppearance(ui.wallpaper_appearance);
    applyCompactLayout(ui.compact_layout ?? true);
    applyBackground(ui.background.enabled ? get().backgroundUrl : null, ui.background);
    void refreshPalette(ui);
    await applyTrackedUiScale(ui.scale_percent);
  },

  async recoverConfig() {
    if (runtime.config.configRecovering) return false;
    runtime.config.configRecovering = true;
    try {
      // 先结束旧请求，再恢复；安全配置上的编辑不得覆盖重新读取的原配置。
      if (runtime.initFlight) await runtime.initFlight;
      await flushConfigSave();
      const initialized = await api.retryInit();
      // retry_init 的布尔值也包含网络初始化；配置可能已经恢复，不能继续重放旧安全快照。
      runtime.config.pendingConfig = null;
      runtime.config.pendingConfigBefore = null;
      runtime.config.failedConfig = null;
      runtime.config.configRecoveryBlocked = true;
      await get().init();
      if (get().configError) throw new Error(get().configError!);
      const status = await api.initStatus();
      if (status.failed && status.stage === "读取配置") {
        const detail = markConfigSaveError(status.detail ?? status.stage);
        set({ configError: detail });
        return false;
      }
      runtime.config.configRecoveryBlocked = false;
      clearConfigSaveError();
      return initialized;
    } finally {
      runtime.config.configRecovering = false;
    }
  },

  async toggleSource(id, enabled) {
    await get().patchConfig((c) => {
      const entry = c.sources.find((x) => x.id === id);
      if (entry) entry.enabled = enabled;
      else c.sources.push({ id, enabled, order: 99, concurrency: null });
    });
  },

  async setRecheck(enabled) {
    await get().patchConfig((c) => {
      c.recheck.enabled = enabled;
    });
  },
});
