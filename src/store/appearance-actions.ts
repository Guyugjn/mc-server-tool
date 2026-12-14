import type { StateCreator } from "zustand";
import type { Config, Density, PaletteTokens, Theme, UiConfig } from "../lib/types";
import * as api from "../lib/bridge";
import { formatUserError } from "../lib/bridge";
import { t } from "../i18n";
import { isLightSkin } from "../lib/skins";
import { isVisualPaused } from "../lib/visual-lifecycle";
import { applyCompactLayout, DEFAULT_UI_SCALE, normalizeUiScale } from "../lib/ui-scale";
import type { AppState } from "./app-types";
import {
  applyAdaptiveText, applyAppearance, applyBackground, applyDensity, applyPalette, applyTheme,
  applyTrackedUiScale, applyWallpaperAppearance, normalizeAppearance, normalizeBackground, refreshPalette,
  runBackgroundFileOperation, sampleAdaptiveText,
} from "./appearance-effects";
import { markConfigSaveError, replayConfigChanges, retainFailedConfig } from "./config-persistence";
import type { AppearanceState } from "./settings-state";
import { runtime, trackPendingWrite } from "./store-session";

type AppearanceActions = Pick<AppearanceState,
  "setDensity" | "setSkin" | "setUiScale" | "setCompactLayout" | "resetAppearance" |
  "setPaletteMode" | "setCustomPalette" | "updateWallpaperAppearance" | "refreshBackground" |
  "chooseBackground" | "updateBackground" | "previewBackgroundStyle" | "refreshAdaptiveTextOnly">;

/** 皮肤、壁纸、配色与自适应文字。 */
export const createAppearanceActions: StateCreator<AppState, [], [], AppearanceActions> = (set, get) => ({
  async refreshAdaptiveTextOnly() {
    if (!api.IN_TAURI || isVisualPaused()) return;
    /*
     * ⚠ **必须自增 `bgSeq`，不能只读快照。**
     *
     * 这个函数与 `refreshBackground` 共用同一个序号，用来丢弃过期结果。
     * 如果这里只读不自增，那么「改背景参数（在途）→ 立刻切主题」时两边
     * 拿到的是**同一个序号**，两个 `get_adaptive_text` 都能通过
     * `seq === bgSeq` 的检查，谁后返回谁覆盖——终态文字色取决于网络顺序。
     * 快速连切两次主题同理：两次都不自增，两个结果都写。
     *
     * 自增之后，每次调用都是一轮新世代，在途的旧请求会被自己那句
     * `seq !== bgSeq` 挡掉。
     */
    const seq = ++runtime.appearance.bgSeq;
    if (!get().config?.ui.glass) {
      applyAdaptiveText(null);
      set({ adaptiveText: null });
      return;
    }
    await sampleAdaptiveText(seq, (adaptiveText) => set({ adaptiveText }));
  },

  async setDensity(_density) {
    const density: Density = "compact";
    runtime.appearance.appearanceEditSeq.density += 1;
    applyDensity(density);
    set((s) => ({
      config: s.config ? { ...s.config, ui: { ...s.config.ui, density } } : null,
    }));
    await get().patchConfig((c) => {
      c.ui.density = density;
    });
  },

  async setSkin(skin) {
    if (!get().config || runtime.config.configRecovering || runtime.config.configRecoveryBlocked) return;
    runtime.appearance.appearanceEditSeq.skin += 1;
    runtime.appearance.appearanceEditSeq.theme += 1;
    /*
     * 皮肤自带明暗归属，切皮肤时把主题一起拨过去。
     *
     * ⚠ 这里**必须**同步 `theme`，否则会得到一套自相矛盾的界面：
     * 选了浅色皮肤而 `theme` 还停在深色，
     * 标题栏明暗判定、弹层字色、背景压暗遮罩全按深色走——
     * 表现为「内容区是浅的，顶部那条和弹窗却是深的」。
     *
     * 顺序：先让 DOM 换肤（视觉立刻变），再落盘，最后按新主题重算
     * 壁纸文字。重算必须在落盘之后：`get_adaptive_text` 读的是
     * 后端那份配置，顺序反了会按旧主题解出字色。
     */
    const light = isLightSkin(skin);
    const nextTheme: Theme = light ? "light" : "dark";
    const seq = ++runtime.appearance.bgSeq;

    applyTheme(nextTheme);
    applyAppearance(skin);
    const automaticPalette = get().paletteMode === "auto";
    if (automaticPalette) {
      ++runtime.appearance.paletteSeq;
      applyPalette(null);
    }
    applyAdaptiveText(null);
    /*
     * ⚠⚠ 这里**不能**先 `set({ config })` 写乐观值。 ⚠⚠
     *
     * `patchConfig` 用 `const before = get().config` 记录「回滚前值」，
     * 并在写盘失败时回滚到它。若我们在调用它之前就把新皮肤写进 config，
     * 那么 `before` 拿到的**已经是新值**——失败回滚会「回滚到自己」，
     * 界面停在保存失败的那个皮肤上，而错误提示说保存失败。
     *
     * 正确做法：DOM 立刻改（视觉上立即生效），config 状态交给
     * `patchConfig` 内部那句 `set({ config: next })`——它是同步的，
     * 所以「立即生效」并不依赖我们提前写状态。
     */
    set(automaticPalette ? { palette: null, paletteSource: "default", adaptiveText: null } : { adaptiveText: null });

    await get().patchConfig((c) => {
      c.ui.skin = skin;
      c.ui.theme = nextTheme;
    });
    if (seq !== runtime.appearance.bgSeq || isVisualPaused()) return;

    // 保存失败可能回滚配置，DOM 必须跟随实际留下的值
    const kept = get().config?.ui;
    applyTheme(kept?.theme ?? nextTheme);
    applyAppearance(kept?.skin ?? skin);
    if (automaticPalette && kept && get().paletteMode === "auto") void refreshPalette(kept);
    await get().refreshAdaptiveTextOnly();
  },

  async setCompactLayout(compact) {
    if (!get().config || runtime.config.configRecovering || runtime.config.configRecoveryBlocked) return;
    runtime.appearance.appearanceEditSeq.layout += 1;
    const revision = runtime.appearance.appearanceEditSeq.layout;
    const saved = get().patchConfig((c) => { c.ui.compact_layout = compact; });
    applyCompactLayout(compact);
    await saved;
    const config = get().config;
    if (revision === runtime.appearance.appearanceEditSeq.layout && config?.ui.compact_layout !== compact) {
      applyCompactLayout(config?.ui.compact_layout ?? true);
    }
  },

  async setUiScale(percent) {
    if (!get().config || runtime.config.configRecovering || runtime.config.configRecoveryBlocked) return;
    const version = ++runtime.appearance.appearanceEditSeq.scale;
    const next = normalizeUiScale(percent);
    // 原生拒绝或失败时不保存尚未生效的选择。
    try {
      await applyTrackedUiScale(next);
    } catch (error) {
      if (version === runtime.appearance.appearanceEditSeq.scale) {
        await applyTrackedUiScale(get().config?.ui.scale_percent).catch(() => {});
      }
      throw error;
    }
    if (version !== runtime.appearance.appearanceEditSeq.scale) return;
    await get().patchConfig((c) => {
      c.ui.scale_percent = next;
    });
    // 布局同步只读取最新配置；即使缩放请求过期，也要同步配置回滚后的排版。
    applyCompactLayout(get().config?.ui.compact_layout ?? true);
    // 写盘完成后只按当前保留配置同步原生比例，不使用此动作的旧请求值。
    // 即使请求已过期，也需覆盖旧保存失败后恢复出的比例。
    await applyTrackedUiScale(get().config?.ui.scale_percent);
  },

  /**
   * 恢复默认外观：主题 + 风格 + 背景 + 密度四项一起。
   *
   * 逐个改会让界面连续闪四次（每步都重渲染一遍主题/风格），
   * 所以这里一次性算好新配置、一次性应用、一次性落盘。
   */
  async resetAppearance() {
    if (runtime.config.configRecovering || runtime.config.configRecoveryBlocked) return;
    const resetRevision = ++runtime.appearance.appearanceEditSeq.reset;
    runtime.appearance.backgroundFileRevision += 1;
    const versions = { ...runtime.appearance.appearanceEditSeq };
    let preservationSave: Promise<void> | undefined;
    await get().flushConfig();
    await runBackgroundFileOperation(async () => {
      const before = get().config?.ui;
      if (!before) return;
      // 先确认原生默认比例可应用，权限失败时不落盘未生效的默认缩放。
      await applyTrackedUiScale(DEFAULT_UI_SCALE);
      let saved;
      try {
        saved = normalizeAppearance(await api.resetAppearanceConfig());
      } catch (error) {
        await applyTrackedUiScale(get().config?.ui.scale_percent).catch(() => {});
        throw error;
      }
      const current = get().config;
      if (!current) return;
      // 在途期间用户可能更改了其他外观项；这些修改优先于较早的重置。
      const latest = current.ui;
      const keepPalette = runtime.appearance.appearanceEditSeq.palette !== versions.palette;
      const scaleIsNewer = runtime.appearance.appearanceEditSeq.scale !== versions.scale;
      const layoutIsNewer = runtime.appearance.appearanceEditSeq.layout !== versions.layout;
      const wallpaperIsNewer = runtime.appearance.appearanceEditSeq.wallpaper !== versions.wallpaper;
      const skinIsNewer = runtime.appearance.appearanceEditSeq.skin !== versions.skin;
      const themeIsNewer = runtime.appearance.appearanceEditSeq.theme !== versions.theme;
      const ui: UiConfig = {
        ...latest,
        theme: !themeIsNewer && latest.theme === before.theme ? saved.theme : latest.theme,
        density: runtime.appearance.appearanceEditSeq.density === versions.density && latest.density === before.density ? saved.density : latest.density,
        skin: !skinIsNewer && latest.skin === before.skin ? saved.skin : latest.skin,
        material: "frosted" as const,
        glass: true,
        lightweight: false,
        scale_percent: !scaleIsNewer && latest.scale_percent === before.scale_percent ? normalizeUiScale(saved.scale_percent) : normalizeUiScale(latest.scale_percent),
        compact_layout: !layoutIsNewer && latest.compact_layout === before.compact_layout ? (saved.compact_layout ?? true) : (latest.compact_layout ?? true),
        background: saved.background,
        wallpaper_appearance: !wallpaperIsNewer ? saved.wallpaper_appearance : latest.wallpaper_appearance,
        palette_mode: keepPalette ? latest.palette_mode : saved.palette_mode,
        custom_palette_hex: keepPalette ? latest.custom_palette_hex : saved.custom_palette_hex,
      };
      if (resetRevision !== runtime.appearance.appearanceEditSeq.reset) return;
      if (runtime.config.failedConfig) runtime.config.failedConfig.desired = { ...runtime.config.failedConfig.desired, ui };
      ++runtime.appearance.bgSeq;
      applyTheme(ui.theme);
      applyDensity(ui.density);
      applyAppearance(ui.skin);
      applyCompactLayout(ui.compact_layout);
      applyBackground(null, undefined);
      applyWallpaperAppearance(ui.wallpaper_appearance);
      applyAdaptiveText(null);
      set({
        config: { ...current, ui },
        backgroundUrl: null,
        adaptiveText: null,
      });
      if (!keepPalette || get().paletteMode !== "custom") void refreshPalette(ui, null);
      await applyTrackedUiScale(ui.scale_percent);
      if (ui.theme !== saved.theme || ui.density !== saved.density || ui.skin !== saved.skin ||
          ui.scale_percent !== normalizeUiScale(saved.scale_percent) || ui.compact_layout !== (saved.compact_layout ?? true) ||
          ui.wallpaper_appearance !== saved.wallpaper_appearance || ui.palette_mode !== saved.palette_mode || ui.custom_palette_hex !== saved.custom_palette_hex) {
        preservationSave = get().patchConfig(() => {});
      }
      get().notify.success(t("notice.configSaved"));
    });
    if (preservationSave) await preservationSave;
  },

  async setPaletteMode(mode) {
    if (!get().config || runtime.config.configRecovering || runtime.config.configRecoveryBlocked) return;
    if (get().paletteMode === mode && !runtime.appearance.backgroundFileFlight) return;
    const version = ++runtime.appearance.appearanceEditSeq.palette;
    const saved = get().patchConfig((c) => { c.ui.palette_mode = mode; });
    const ui = get().config?.ui;
    if (ui) void refreshPalette(ui);
    await saved;
    const kept = get().config?.ui;
    if (kept && version === runtime.appearance.appearanceEditSeq.palette && kept.palette_mode !== mode) {
      void refreshPalette(kept);
      const error = get().configError;
      if (error) throw new Error(error);
    }
  },

  async setCustomPalette(hex) {
    if (get().paletteMode !== "custom" || !get().config || runtime.config.configRecovering || runtime.config.configRecoveryBlocked) return false;
    const input = hex.trim().toUpperCase();
    const version = ++runtime.appearance.appearanceEditSeq.palette;
    const seq = ++runtime.appearance.paletteSeq;
    const current = () => seq === runtime.appearance.paletteSeq && get().paletteMode === "custom";
    let tokens: PaletteTokens | null;
    const calculation = trackPendingWrite(api.paletteFromAccent(input));
    runtime.appearance.paletteCalculations.add(calculation);
    try {
      tokens = await calculation;
    } catch (error) {
      if (!current()) return false;
      throw error;
    } finally {
      runtime.appearance.paletteCalculations.delete(calculation);
    }
    if (!current()) return false;
    if (!tokens) throw new Error(t("ap.palette.applyFailed"));
    const saved = get().patchConfig((c) => { c.ui.custom_palette_hex = input; });
    applyPalette(tokens);
    set({ palette: tokens, paletteSource: "custom", customPaletteHex: input });
    await saved;
    const kept = get().config?.ui;
    if (!kept || version !== runtime.appearance.appearanceEditSeq.palette) return false;
    if (kept.palette_mode === "custom" && kept.custom_palette_hex === input) return true;
    void refreshPalette(kept);
    const error = get().configError;
    if (error) throw new Error(error);
    return false;
  },

  async updateWallpaperAppearance(patch) {
    if (!get().config || runtime.config.configRecovering || runtime.config.configRecoveryBlocked) return;
    runtime.appearance.appearanceEditSeq.wallpaper += 1;
    const revision = runtime.appearance.appearanceEditSeq.wallpaper;
    const saved = get().patchConfig((c) => {
      c.ui.wallpaper_appearance = { position: "center", content_opacity: 80, ...c.ui.wallpaper_appearance, ...patch };
    });
    const current = get().config?.ui.wallpaper_appearance;
    if (current) applyWallpaperAppearance(current);
    await saved;
    const retained = get().config?.ui.wallpaper_appearance;
    if (retained && revision === runtime.appearance.appearanceEditSeq.wallpaper) applyWallpaperAppearance(retained);
    const error = get().configError;
    if (error) throw new Error(error);
  },

  async refreshBackground() {
    if (!api.IN_TAURI || isVisualPaused()) return;
    // 记住这次请求的序号：用户快速连点两下「选图」时，
    // 先发出去的那次可能后返回，把新的覆盖掉。
    const seq = ++runtime.appearance.bgSeq;
    try {
      const url = await api.backgroundUrl();
      if (seq !== runtime.appearance.bgSeq || isVisualPaused()) return;
      const bg = get().config?.ui.background;
      applyBackground(url, bg);
      set({ backgroundUrl: url });
    } catch {
      // 读背景失败不该打扰用户：回落到底色即可
      if (seq === runtime.appearance.bgSeq && !isVisualPaused()) {
        applyBackground(null, undefined);
        set({ backgroundUrl: null });
      }
    }

    /*
     * 自适应配色。
     *
     * ⚠ 放在 `refreshBackground` 里而不是另起一个 effect：
     * 「背景图变了吗」只有这里知道得最准（上面刚拿到新的 url）。
     * 另起一处判断背景状态，就会出现「换了图但配色没跟着换」。
     *
     * ⚠ 先清掉旧配色再取新的：取色要解码 + 聚类（约 100ms），
     * 期间如果旧配色还挂着，用户会看到「新背景 + 旧品牌色」的中间态，
     * 那比直接闪回默认色更别扭。
     */
    if (seq !== runtime.appearance.bgSeq || isVisualPaused()) return;
    const ui = get().config?.ui;
    if (ui && ui.palette_mode !== "custom") void refreshPalette(ui);

    /*
     * 自适应文字色。
     *
     * ⚠ 必须放在「背景图已经确定」之后，且与配色**分开**两段 try：
     * 取色与算文字色是两条独立的链路，一条失败不该拖累另一条。
     *
     * ⚠ 依赖 `applyBackground` 刚刚写入的 `--app-bg-*` 变量吗？不依赖——
     * 后端算合成色时用的是**配置里的参数**，不是 DOM 上的变量。
     * 两条链路各自读同一份配置，所以顺序无关；放在这里只是因为它
     * 同样只在「背景变了」时需要重算。
     */
    if (ui?.background.enabled && ui.background.opacity !== 0 && get().backgroundUrl) {
      await sampleAdaptiveText(seq, (adaptiveText) => set({ adaptiveText }));
    } else {
      set({ adaptiveText: null });
    }
  },

  async chooseBackground(path) {
    if (runtime.config.configRecovering || runtime.config.configRecoveryBlocked) return;
    runtime.appearance.backgroundFileRevision += 1;
    await get().flushConfig();
    await runBackgroundFileOperation(async () => {
      const bg = normalizeBackground(await api.setBackground(path));
      set((s) => ({
        config: s.config ? { ...s.config, ui: { ...s.config.ui, background: bg } } : null,
      }));
      if (runtime.config.failedConfig) runtime.config.failedConfig.desired = {
        ...runtime.config.failedConfig.desired, ui: { ...runtime.config.failedConfig.desired.ui, background: bg },
      };
      await get().refreshBackground();
    });
  },

  async updateBackground(patch) {
    if (runtime.appearance.backgroundFileFlight) {
      const waiting = runtime.appearance.backgroundFileFlight.catch(() => {}).then(() => get().updateBackground(patch));
      trackPendingWrite(waiting);
      runtime.appearance.backgroundWaiting.add(waiting);
      try {
        await waiting;
      } finally {
        runtime.appearance.backgroundWaiting.delete(waiting);
      }
      return;
    }
    const originalConfig = get().config;
    const cur = originalConfig?.ui.background;
    if (!cur || runtime.config.configRecovering || runtime.config.configRecoveryBlocked) return;
    if (!runtime.appearance.backgroundSaveFlight) runtime.appearance.backgroundSaved = normalizeBackground(cur);
    const retryBackground = runtime.config.failedConfig
      ? (replayConfigChanges(runtime.config.failedConfig.before, runtime.config.failedConfig.desired, originalConfig) as Config).ui.background
      : cur;
    const next = normalizeBackground({ ...retryBackground, ...patch });
    if (runtime.config.failedConfig) runtime.config.failedConfig.desired = { ...runtime.config.failedConfig.desired, ui: { ...runtime.config.failedConfig.desired.ui, background: next } };
    const seq = ++runtime.appearance.backgroundEditSeq;
    ++runtime.appearance.bgSeq;
    set((s) => ({
      config: s.config ? { ...s.config, ui: { ...s.config.ui, background: next } } : null,
    }));
    applyBackground(next.enabled ? get().backgroundUrl : null, next);

    const previous = runtime.appearance.backgroundSaveFlight;
    const flight = (async () => {
      if (previous) await previous;
      // 整份配置写入已经开始时，必须等它结束再发送背景参数。
      if (runtime.config.configSaveFlight) await runtime.config.configSaveFlight;
      try {
        const saved = normalizeBackground(await api.updateBackgroundOptions({
          enabled: next.enabled,
          fit: next.fit,
          dim: next.dim,
          blur: next.blur,
          opacity: next.opacity,
          backdrop_blur: next.backdrop_blur,
          card_opacity: next.card_opacity,
        }));
        const wasVisible = runtime.appearance.backgroundSaved?.opacity !== 0;
        runtime.appearance.backgroundSaved = saved;
        if (seq !== runtime.appearance.backgroundEditSeq) return;
        set((s) => ({
          config: s.config ? { ...s.config, ui: { ...s.config.ui, background: saved } } : null,
        }));
        const requestedFile = runtime.appearance.backgroundFileRevision;
        if (patch.enabled !== undefined || (saved.enabled && !get().backgroundUrl)) {
          await get().refreshBackground();
        } else {
          applyBackground(saved.enabled ? get().backgroundUrl : null, saved);
          if (requestedFile === runtime.appearance.backgroundFileRevision &&
              (wasVisible !== (saved.opacity !== 0) || (!saved.opacity && get().paletteSource === "image"))) {
            const ui = get().config?.ui;
            if (ui && get().paletteMode === "auto") void refreshPalette(ui);
          }
          await get().refreshAdaptiveTextOnly();
        }
      } catch (error) {
        if (seq !== runtime.appearance.backgroundEditSeq) return;
        const saved = runtime.appearance.backgroundSaved;
        const desired = get().config;
        if (desired && originalConfig) retainFailedConfig(desired, {
          ...originalConfig, ui: { ...originalConfig.ui, background: saved ?? originalConfig.ui.background },
        });
        const detail = markConfigSaveError(error);
        set({ configError: detail });
        if (saved) {
          set((s) => ({
            config: s.config ? { ...s.config, ui: { ...s.config.ui, background: saved } } : null,
          }));
          applyBackground(saved.enabled ? get().backgroundUrl : null, saved);
        }
        get().notify.error(t("error.saveFailed", { detail: formatUserError(error) }));
        await get().refreshAdaptiveTextOnly();
      }
    })();
    trackPendingWrite(flight);
    runtime.appearance.backgroundSaveFlight = flight;
    try {
      await flight;
    } finally {
      if (runtime.appearance.backgroundSaveFlight === flight) {
        runtime.appearance.backgroundSaveFlight = null;
        runtime.appearance.backgroundSaved = null;
      }
    }
  },

  previewBackgroundStyle(patch) {
    const cur = get().config?.ui.background;
    if (!cur || runtime.config.configRecovering || runtime.config.configRecoveryBlocked) return;
    const base = runtime.config.failedConfig
      ? (replayConfigChanges(runtime.config.failedConfig.before, runtime.config.failedConfig.desired, get().config) as Config).ui.background
      : cur;
    const next = normalizeBackground({ ...base, ...patch });
    applyBackground(next.enabled ? get().backgroundUrl : null, next);
  },
});
