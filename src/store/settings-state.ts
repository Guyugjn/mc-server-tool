import type { AppInfo, BackgroundConfig, Config, Density, PaletteMode, PaletteTokens, SelfCheckReport, Skin, SourceView, WallpaperAppearance } from "../lib/types";
import type { AdaptiveText } from "../lib/bridge";

export interface SettingsState {
  appInfo: AppInfo | null;
  config: Config | null;
  sources: SourceView[];
  loadingConfig: boolean;
  configError: string | null;
  init: () => Promise<void>;
  selfCheck: SelfCheckReport | null;
  runSelfCheck: () => Promise<void>;
  showWizard: boolean;
  dismissWizard: () => Promise<void>;
  toggleSource: (id: string, enabled: boolean) => Promise<void>;
  setRecheck: (enabled: boolean) => Promise<void>;
  /** 改一处配置并落盘，返回的 Promise 在写盘完成后才 resolve */
  patchConfig: (fn: (c: Config) => void) => Promise<void>;
  /** 立刻把排队中的配置写盘。关闭窗口前与「保存」按钮用 */
  flushConfig: () => Promise<void>;
  retryConfigSave: () => Promise<void>;
  recoverConfig: () => Promise<boolean>;
}

export interface AppearanceState {
  setDensity: (d: Density) => Promise<void>;
  /** 换皮肤：同时把主题同步成该皮肤的明暗归属。 */
  setSkin: (s: Skin) => Promise<void>;
  setUiScale: (percent: number) => Promise<void>;
  setCompactLayout: (compact: boolean) => Promise<void>;
  resetAppearance: () => Promise<void>;

  /** 已选背景图的地址，关闭显示时仍供预览。 */
  backgroundUrl: string | null;
  /**
   * 当前生效的自适应配色。null 表示用的是 `styles.css` 的静态令牌。
   *
   * 只读展示用（比如外观页显示「当前主色」）。**真正的注入不走这个字段**，
   * 而是 `applyPalette` 直接写行内变量——让「界面长什么样」依赖
   * React 状态会有一次渲染延迟，换背景图时会闪一下。
   */
  palette: PaletteTokens | null;
  paletteMode: PaletteMode;
  paletteSource: "default" | "image" | "custom";
  customPaletteHex: string | null;
  setPaletteMode: (mode: PaletteMode) => Promise<void>;
  setCustomPalette: (hex: string) => Promise<boolean>;
  /**
   * 当前生效的自适应文字色。null 表示用的是 `styles.css` 的静态令牌。
   *
   * 与 `palette` 同理，**真正的注入不走这个字段**，而是 `applyAdaptiveText`
   * 直接写行内变量 `--app-ink*`。这里存一份是为了让外观页能显示
   * 「当前按壁纸解出的对比度是多少」，以及让「是否达标」有据可查。
   */
  adaptiveText: AdaptiveText | null;
  refreshBackground: () => Promise<void>;
  /**
   * 只重算自适应文字色，不碰背景图与品牌色。
   *
   * 切主题、改压暗/卡片浓度之后都要走这条路：那几项都会改变壁纸的
   * **合成基底**，而 `--app-ink*` 是按合成基底解出来的。
   */
  refreshAdaptiveTextOnly: () => Promise<void>;
  /** 从磁盘选一张图并设为背景；传空字符串清除 */
  chooseBackground: (path: string) => Promise<void>;
  /** 仅更新本次界面预览的 CSS 变量，不写配置、不触发后端采样。 */
  previewBackgroundStyle: (patch: Partial<BackgroundConfig>) => void;
  updateBackground: (patch: Partial<BackgroundConfig>) => Promise<void>;
  updateWallpaperAppearance: (patch: Partial<WallpaperAppearance>) => Promise<void>;
}
