import type { WallpaperAppearance, BackgroundConfig, Density, PaletteTokens, Skin, Theme, UiConfig } from "../lib/types";
import * as api from "../lib/bridge";
import { isVisualPaused } from "../lib/visual-lifecycle";
import { applyUiScale } from "../lib/ui-scale";
import { appStore, runtime, trackPendingWrite } from "./store-session";

export async function applyTrackedUiScale(percent: unknown): Promise<void> {
  const pending = trackPendingWrite(applyUiScale(percent));
  runtime.appearance.scaleApplications.add(pending);
  try { await pending; } finally { runtime.appearance.scaleApplications.delete(pending); }
}

/** 选图和重置先完成，再处理期间提交的背景参数。 */
export async function runBackgroundFileOperation(action: () => Promise<void>): Promise<void> {
  while (runtime.appearance.backgroundFileFlight) await runtime.appearance.backgroundFileFlight.catch(() => {});
  const flight = trackPendingWrite(action());
  runtime.appearance.backgroundFileFlight = flight;
  try {
    await flight;
  } finally {
    if (runtime.appearance.backgroundFileFlight === flight) runtime.appearance.backgroundFileFlight = null;
  }
}

/** 应用主题到 DOM。单独抽出来，组件里不必重复这段 */export function applyTheme(theme: Theme) {
  const root = document.documentElement;
  if (theme === "light") {
    root.classList.add("light");
  } else {
    root.classList.remove("light");
  }

  // 让**原生标题栏**跟着切换。
  //
  // 不做这一步的话，`tauri.conf.json` 里写死的 `theme: "Dark"` 会一直生效：
  // 用户切到浅色模式后，窗口内容是浅色的，而最顶部那条标题栏仍是黑的——
  // 浅色模式下唯一一块漏出来的深色，而且位置最显眼。
  //
  // 必须包在 try/catch 里：窗口 API 在某些运行环境下不存在，
  // 不兜住会让整个界面白屏。
  // 用动态 import 而不是顶层 import，避免它在模块加载期就把界面拖挂。
  void (async () => {
    try {
      const { getCurrentWindow } = await import("@tauri-apps/api/window");
      await getCurrentWindow().setTheme(theme === "light" ? "light" : "dark");
    } catch {
      // 该平台不支持设置标题栏主题——不该影响界面本身
    }
  })();
}

/** 兼容字段只接受固定毛玻璃；不影响皮肤、缩放和壁纸显示参数。 */
export function normalizeBackground(bg: BackgroundConfig): BackgroundConfig {
  return { ...bg, blur: 0.12, card_opacity: 0.62 };
}

export function normalizeAppearance(ui: UiConfig): UiConfig {
  return { ...ui, material: "frosted", glass: true, lightweight: false, background: normalizeBackground(ui.background) };
}

export function applyWallpaperAppearance(preferences?: WallpaperAppearance) {
  const style = document.documentElement.style;
  style.setProperty("--app-bg-position", preferences?.position ?? "center");
  style.setProperty("--wallpaper-content-opacity", `${Math.min(100, Math.max(70, preferences?.content_opacity ?? 80))}%`);
}

export function applyDensity(_density: Density) {
  const root = document.documentElement;
  root.classList.remove("density-comfortable", "density-compact");
  root.classList.add("density-compact");
}

/** 皮肤作用于整个窗口，材质始终固定为毛玻璃。 */
export function applyAppearance(skin: Skin): void {
  const root = document.documentElement;
  root.dataset.skin = skin;
  root.dataset.material = "frosted";
  root.classList.add("panel-glass");
  delete root.dataset.lightweight;
  root.classList.remove("style-glass", "style-refined");
}

/**
 * 把自适应配色令牌注入为行内 CSS 变量。
 *
 * ── 为什么是「覆盖层」而不是「替换」 ──
 *
 * 这些变量是**行内样式**，优先级高于 `styles.css` 里任何选择器
 * （包括 `html.light` / `html.style-glass` 那些）。
 * 也就是说：注入了就覆盖，移除就自动回到静态默认值。
 *
 * 于是三条回落路径全都不需要额外代码：
 * 没设背景图 / 取色失败 / 用户关掉自适应 —— 只要不注入即可。
 *
 * ⚠ 传 `null` 时必须**逐个 removeProperty**，不能只清 `--color-brand` 之类：
 * 少清一个，那个令牌就会一直停在上一张图的颜色上，
 * 表现为「换了背景图，按钮变色了但边框还是旧颜色」。
 *
 * ⚠ 这里注入的是 `--color-*` 这类**语义令牌本身**，不是另造一套 `--adaptive-*`。
 * 后者会导致组件必须同时写两套变量，且改一处漏一处。
 */
export function applyPalette(tokens: PaletteTokens | null) {
  const root = document.documentElement;

  /** 令牌 → CSS 变量名。字段与 Rust `PaletteTokens` 逐字对应 */
  const mapping: [keyof PaletteTokens, string][] = [
    ["brand", "--color-brand"],
    ["brandSolid", "--color-brand-solid"],
    ["brandHover", "--color-brand-hover"],
    ["brandDim", "--color-brand-dim"],
    ["canvas", "--color-canvas"],
    ["surface", "--color-surface"],
    ["surfaceRaised", "--color-surface-raised"],
    ["line", "--color-line"],
  ];

  for (const [key, cssVar] of mapping) {
    if (tokens) {
      root.style.setProperty(cssVar, tokens[key]);
    } else {
      root.style.removeProperty(cssVar);
    }
  }

  /*
   * ⚠⚠ 第十四轮：**不再注入任何表面色（tint）。** ⚠⚠
   *
   * 上一版在这里按壁纸取到的色相重算 `--surface-tint` / `--card-tint` /
   * `--chrome-tint`，让三层表面各差一档明度。那在「多层表面」的方案下
   * 是必要的，但现在表面收敛成**一个色**，且这个色是用户明确选定的
   * `rgb(52 54 57)`——它不该再被壁纸的色相拉走。
   *
   * 表面色不能同时由样式表与运行时分别计算：
   * 一半的色值在 CSS、一半在 JS 运行时注入，从源码完全看不出来，
   * 表现是「面板暖灰、卡片偏蓝紫，混在一起发脏」。
   * 现在表面色只由 `styles.css` 的 `--surface-rgb` 一处定义，
   * 这里只负责撤回历史遗留的行内值。
   *
   * ⚠ 保留 `removeProperty`：老版本的运行态可能还挂着这些行内变量，
   * 不清会让「统一表面」在升级后的一段时间内失效。
   */
  root.style.removeProperty("--surface-tint");
  root.style.removeProperty("--card-tint");
  root.style.removeProperty("--chrome-tint");

  if (tokens) {
    const soft = withAlpha(tokens.brand, "0.12");
    if (soft) root.style.setProperty("--color-brand-soft", soft);
  } else {
    root.style.removeProperty("--color-brand-soft");
  }
}

export async function refreshPalette(ui: UiConfig, wallpaperUrl = appStore().get().backgroundUrl) {
  const sequence = ++runtime.appearance.paletteSeq;
  const mode = ui.palette_mode ?? "auto";
  const hex = ui.custom_palette_hex ?? null;
  const state = appStore().get();
  const custom = mode === "custom" && hex !== null;
  const fromImage = mode === "auto" && ui.background.enabled && ui.background.opacity !== 0 && wallpaperUrl !== null;
  if (custom && state.paletteSource === "custom" && state.customPaletteHex === hex) {
    appStore().set({ paletteMode: mode });
    return;
  }
  applyPalette(null);
  appStore().set({ paletteMode: mode, palette: null, paletteSource: "default", customPaletteHex: hex });
  if (!custom && !fromImage) return;
  try {
    const palette = custom ? await api.paletteFromAccent(hex) : await api.getAdaptivePalette();
    if (sequence !== runtime.appearance.paletteSeq || (fromImage && isVisualPaused()) || !palette) return;
    applyPalette(palette);
    appStore().set({ palette, paletteSource: custom ? "custom" : "image" });
  } catch {
    // 配色计算失败时使用当前皮肤配色。
  }
}

/**
 * 把 `#RRGGBB` 转成 `rgb(r g b / <alpha>)`。
 *
 * `alpha` 允许传表达式（例如 `calc(var(--app-card-opacity, 0.62) * 1.15)`），
 * 因为 `rgb()` 的 alpha 位置接受 `<alpha-value>`，`calc()` 是合法值。
 *
 * 返回 null 表示输入不是预期的十六进制形态——**不要静默兜底成黑色**，
 * 那会让「令牌值异常」看起来像「界面变黑」，排查方向完全跑偏。
 * 调用方拿到 null 时跳过这次设置，让 CSS 回落到静态令牌。
 */
function withAlpha(hex: string, alpha: string): string | null {
  const m = /^#([0-9a-fA-F]{6})$/.exec(hex.trim());
  const body = m?.[1];
  if (!body) return null;
  const r = parseInt(body.slice(0, 2), 16);
  const g = parseInt(body.slice(2, 4), 16);
  const b = parseInt(body.slice(4, 6), 16);
  return `rgb(${r} ${g} ${b} / ${alpha})`;
}

/**
 * 把自适应文字色写到根元素上。
 *
 * ── 为什么需要这一层 ──
 *
 * 静态令牌（`--color-ink*`）是按**实色面板**算的：文字压 `#343639`。
 * 背景图一透出，实际基底变成壁纸，那套值就不再成立。实测：
 * 页面标题 3.18:1、说明文字 3.47:1，都低于 AA 的 4.5。
 *
 * 而 `npm run check:contrast` 依然全绿——它测的底是 `#343639`，
 * **不是用户看到的底**。这是「背景修好了但还是看不清」的结构性原因。
 *
 * ── 做法 ──
 *
 * 后端按窗口切三块（侧栏 / 顶栏 / 内容区）分别取样壁纸，
 * 每块算「浅色字 vs 深色字」哪个对比度高，再汇总成一套。
 * 这里只负责写变量，`styles.css` 里 `--color-ink*` 引用它们。
 *
 * `null` 表示没有结论（没背景图 / 实色主题 / 解码失败）——
 * 清空覆盖，回落到静态令牌。**这不是错误**，不该弹提示。
 */
export function applyAdaptiveText(t: api.AdaptiveText | null) {
  const root = document.documentElement;
  const props = ["--app-ink", "--app-ink-muted", "--app-ink-faint"] as const;

  if (!t) {
    for (const p of props) root.style.removeProperty(p);
    delete root.dataset.globalInk;
    root.classList.remove("adaptive-text", "ink-contrast-low");
    return;
  }

  // 三个值都必须是合法 `#RRGGBB`，否则跳过那一个让 CSS 回落。
  // ⚠ 不要在这里做「不合法就填黑色」的兜底：那会让「令牌异常」
  // 看起来像「界面文字变黑」，排查方向完全跑偏。
  const set = (prop: string, hex: string) => {
    if (/^#[0-9a-fA-F]{6}$/.test(hex)) {
      root.style.setProperty(prop, hex);
    } else {
      root.style.removeProperty(prop);
    }
  };

  set("--app-ink", t.ink);
  set("--app-ink-muted", t.inkMuted);
  set("--app-ink-faint", t.inkFaint);

  // `adaptive-text` 这个类供 CSS 判断「自适应已生效」，
  // 用于关掉那些只在静态令牌下才成立的硬编码色。
  root.classList.add("adaptive-text");
  root.dataset.globalInk = t.tone === "on-light" ? "black" : "white";
  // `ink-contrast-low` 让界面能提示「这张壁纸怎么调都吃力」。
  root.classList.toggle("ink-contrast-low", !t.meetsAa);
}

/** 按已有的外观世代提交采样；失败时仅当前世代回落到静态令牌。 */
export async function sampleAdaptiveText(sequence: number, publish: (ink: api.AdaptiveText | null) => void) {
  const current = () => sequence === runtime.appearance.bgSeq && !isVisualPaused();
  if (!current()) return;
  let ink: api.AdaptiveText | null;
  try {
    ink = await api.getAdaptiveText();
  } catch {
    ink = null;
  }
  if (!current()) return;
  applyAdaptiveText(ink);
  publish(ink);
}

/**
 * 应用背景图到 DOM。
 *
 * 图片地址由后端给（走 `bg://` 协议），这里只负责写 CSS 变量，
 * 具体怎么铺、压暗多少、模糊多少由样式层决定。
 *
 * `url` 为 null 时清空——包括「关掉背景」和「文件没了」两种情况。
 *
 * ── 五个变量各管什么 ──
 *
 * | 变量 | 作用 |
 * |---|---|
 * | `--app-bg-image` | 图片地址 |
 * | `--app-bg-size` / `--app-bg-repeat` | 铺排方式 |
 * | `--app-bg-dim` | 图上压暗遮罩的浓度 |
 * | `--app-bg-opacity` | **图片自身**的不透明度 |
 * | `--app-bg-blur` | **图片自身**的高斯模糊半径 |
 *
 * 卡片不透明度与磨砂始终写入固定值，不随壁纸参数或旧配置变化。
 */
export function applyBackground(
  url: string | null,
  bg: BackgroundConfig | undefined,
) {
  const root = document.documentElement;
  root.style.setProperty("--app-card-opacity", "0.62");
  root.style.setProperty("--user-blur", "2.40px");

  if (!url || !bg?.enabled || bg.opacity === 0) {
    root.classList.remove("has-bg");
    root.style.removeProperty("--app-bg-image");
    applyAdaptiveText(null);
    return;
  }

  root.classList.add("has-bg");
  // 用 CSS.escape 不适用于 url()，这里用引号包住并转义内部的引号与反斜杠
  const safe = url.replace(/["\\]/g, "\\$&");
  root.style.setProperty("--app-bg-image", `url("${safe}")`);

  const fit = bg?.fit ?? "cover";
  const size =
    fit === "tile" ? "auto" : fit === "contain" ? "contain" : fit === "stretch" ? "100% 100%" : "cover";
  root.style.setProperty("--app-bg-size", size);
  root.style.setProperty("--app-bg-repeat", fit === "tile" ? "repeat" : "no-repeat");

  // 三个 0–1 的参数都在后端夹过一次，这里再兜一层：
  // 配置是可手改的文件，写进 2 或 -1 会让 CSS 变量变成非法值。
  const clamp01 = (v: number | undefined, fallback: number) =>
    typeof v === "number" && Number.isFinite(v)
      ? Math.min(1, Math.max(0, v))
      : fallback;

  root.style.setProperty("--app-bg-dim", String(clamp01(bg?.dim, 0.10)));

  // 图片自身不透明度。
  //
  // ⚠ 允许 0：等于「关掉背景」，是合法诉求（用户想看纯色界面）。
  // 卡片不透明度独立固定，不随图片隐藏而变化。
  const opacity = clamp01(bg?.opacity, 1);
  root.style.setProperty("--app-bg-opacity", String(opacity));

  // 背景图自身的高斯模糊。上限取 40px：
  // 再高在 4K 壁纸上会明显拖慢首帧，观感也不再提升。
  const backdropBlur = clamp01(bg?.backdrop_blur, 0);
  root.style.setProperty("--app-bg-blur", `${Math.round(backdropBlur * 40)}px`);
  root.style.setProperty("--app-bg-filter", Math.round(backdropBlur * 40) > 0 ? "blur(var(--app-bg-blur))" : "none");
}
