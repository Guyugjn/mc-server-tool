/**
 * 外观设置。
 *
 * 顺序按「从大局到细节」排列：
 * 皮肤 → 背景图 → 主色。
 *
 * 这里的每个控件都**立刻生效**：点一套皮肤，整个界面当场换掉，
 * 不需要点保存。用户调外观靠的是眼睛，不是记忆。
 */

import { useEffect, useRef, useState } from "react";
import { checkPath, invalidatePathCheck } from "../../lib/path-check";
import {
  CheckCircle2,
  ImagePlus,
  Info,
  RotateCcw,
  Trash2,
  XCircle,
} from "lucide-react";

import { open } from "@tauri-apps/plugin-dialog";
import {
  Button,
  Callout,
  Section,
  Segmented,
  SliderField,
  SwitchField,
} from "../../components/ui";
import { useApp } from "../../store/app";
import type { BackgroundConfig, BackgroundFit, PaletteMode, WallpaperPosition } from "../../lib/types";
import { skinsForScheme, type Skin } from "../../lib/skins";
import { IN_TAURI, formatUserError } from "../../lib/bridge";
import { t, type ZhKey } from "../../i18n";
import { DEFAULT_UI_SCALE, normalizeUiScale, UI_SCALE_OPTIONS } from "../../lib/ui-scale";
import "./launcher-appearance.css";

const SKIN_COPY = {
  void: { name: "ap.skin.void", desc: "ap.skin.voidDesc" },
  graphite: { name: "ap.skin.graphite", desc: "ap.skin.graphiteDesc" },
  harbor: { name: "ap.skin.harbor", desc: "ap.skin.harborDesc" },
  moss: { name: "ap.skin.moss", desc: "ap.skin.mossDesc" },
  clay: { name: "ap.skin.clay", desc: "ap.skin.clayDesc" },
  carbon: { name: "ap.skin.carbon", desc: "ap.skin.carbonDesc" },
  aurora: { name: "ap.skin.aurora", desc: "ap.skin.auroraDesc" },
  paper: { name: "ap.skin.paper", desc: "ap.skin.paperDesc" },
  frost: { name: "ap.skin.frost", desc: "ap.skin.frostDesc" },
  blush: { name: "ap.skin.blush", desc: "ap.skin.blushDesc" },
  cream: { name: "ap.skin.cream", desc: "ap.skin.creamDesc" },
  lavender: { name: "ap.skin.lavender", desc: "ap.skin.lavenderDesc" },
  sakura: { name: "ap.skin.sakura", desc: "ap.skin.sakuraDesc" },
} as const satisfies { [Id in Skin]: { name: `ap.skin.${Id}` & ZhKey; desc: `ap.skin.${Id}Desc` & ZhKey } };

const SKIN_GROUPS = [
  { label: "ap.skin.lightGroup", skins: skinsForScheme("light") },
  { label: "ap.skin.darkGroup", skins: skinsForScheme("dark") },
] as const;

const PALETTE_SOURCE_COPY = {
  default: "ap.palette.fromDefault",
  image: "ap.palette.fromImage",
  custom: "ap.palette.fromCustom",
} as const satisfies Record<"default" | "image" | "custom", ZhKey>;

const DEFAULT_PALETTE_HEX = "#7C6CF6";
const WALLPAPER_POSITIONS = {
  center: "ap.bg.position.center",
  top: "ap.bg.position.top",
  bottom: "ap.bg.position.bottom",
  left: "ap.bg.position.left",
  right: "ap.bg.position.right",
} as const satisfies Record<WallpaperPosition, ZhKey>;
const PALETTE_HINTS = {
  auto: "ap.palette.autoHint",
  skin: "ap.palette.skinHint",
  custom: "ap.palette.customHint",
} as const satisfies Record<PaletteMode, ZhKey>;

/** 图片预览独立于全窗铺排；换图时重新跟踪真实图片加载状态。 */
function BackgroundPreview({ file, url, enabled }: { file: string | null; url: string | null; enabled: boolean }) {
  const [loading, setLoading] = useState(true);
  const [failed, setFailed] = useState(false);
  const hasImage = !!file && !!url;
  const showFailure = !!file && (failed || (enabled && !url));

  return (
    <div className="appearance-background-preview-content">
      <div data-testid="background-preview" className="appearance-background-preview" aria-busy={hasImage && loading && !failed}>
        {hasImage && !failed ? (
          <img
            className="appearance-background-image"
            src={url ?? undefined}
            alt={t("ap.bg.title")}
            onLoad={() => setLoading(false)}
            onError={() => { setLoading(false); setFailed(true); }}
          />
        ) : (
          <div className="appearance-background-placeholder">
            {showFailure ? <XCircle size={20} aria-hidden="true" /> : <ImagePlus size={20} aria-hidden="true" />}
            {!file && <span className="text-meta">{t("ap.bg.none")}</span>}
          </div>
        )}
      </div>
      {hasImage && loading && !failed && <p role="status" className="text-micro text-ink-faint">{t("common.loading")}</p>}
      {showFailure && <p role="alert" className="text-meta text-unsure">{t("ap.bg.loadFailed")}</p>}
      {!!file && !enabled && <p role="status" className="text-micro text-ink-faint">{t("ap.bg.disabledHint")}</p>}
    </div>
  );
}

export function AppearanceSettings() {
  const config = useApp((s) => s.config);
  const setSkin = useApp((s) => s.setSkin);
  const setUiScale = useApp((s) => s.setUiScale);
  const setCompactLayout = useApp((s) => s.setCompactLayout);
  const resetAppearance = useApp((s) => s.resetAppearance);
  const chooseBackground = useApp((s) => s.chooseBackground);
  const updateBackground = useApp((s) => s.updateBackground);
  const previewBackgroundStyle = useApp((s) => s.previewBackgroundStyle);
  const updateWallpaperAppearance = useApp((s) => s.updateWallpaperAppearance);
  const backgroundUrl = useApp((s) => s.backgroundUrl);
  const palette = useApp((s) => s.palette);
  const paletteMode = useApp((s) => s.paletteMode);
  const paletteSource = useApp((s) => s.paletteSource);
  const customPaletteHex = useApp((s) => s.customPaletteHex);
  const setPaletteMode = useApp((s) => s.setPaletteMode);
  const setCustomPalette = useApp((s) => s.setCustomPalette);
  const notify = useApp((s) => s.notify);

  const [pickError, setPickError] = useState<string | null>(null);
  const [picking, setPicking] = useState(false);
  const imageRevision = useRef(0);
  useEffect(() => () => { imageRevision.current++; invalidatePathCheck("settings-background-image"); }, []);

  const [customDraft, setCustomDraft] = useState<string | null>(null);
  const customDraftRevision = useRef(0);
  const [customError, setCustomError] = useState(false);
  const customHex = customPaletteHex ?? DEFAULT_PALETTE_HEX;
  const pickerHex = customDraft && /^#[0-9a-fA-F]{6}$/.test(customDraft) ? customDraft : customHex;

  useEffect(() => {
    if (paletteMode !== "custom") {
      customDraftRevision.current++;
      setCustomDraft(null);
      setCustomError(false);
    }
  }, [paletteMode]);

  function applyCustom(raw: string) {
    const hex = raw.trim().toUpperCase();
    if (!/^#[0-9A-F]{6}$/.test(hex)) {
      setCustomError(true);
      return;
    }
    setCustomError(false);
    setCustomDraft(hex);
    const revision = ++customDraftRevision.current;
    void setCustomPalette(hex).then((applied) => {
      if (applied && revision === customDraftRevision.current) setCustomDraft(null);
    }).catch(() => {
      notify.error(t("ap.palette.applyFailed"));
    });
  }

  if (!config) {
    return (
      <div className="card-module px-4 py-2.5 text-meta text-ink-muted">
        {t("common.loading")}
      </div>
    );
  }

  const bg = config.ui.background;
  const [bgPreview, setBgPreview] = useState<Partial<BackgroundConfig>>({});
  useEffect(() => {
    setBgPreview({});
  }, [bg.file]);
  const wallpaper = config.ui.wallpaper_appearance;
  const currentSkin = SKIN_COPY[config.ui.skin];

  async function pickImage() {
    if (!IN_TAURI) return;

    const revision = ++imageRevision.current;
    invalidatePathCheck("settings-background-image");
    setPicking(true);
    setPickError(null);
    try {
      const picked = await open({
        multiple: false,
        filters: [
          {
            name: t("ap.bg.title"),
            extensions: ["jpg", "jpeg", "png", "webp", "gif", "bmp"],
          },
        ],
      });
      if (typeof picked !== "string" || revision !== imageRevision.current) return;
      const accepted = await checkPath(picked, "image", { scope: "settings-background-image" });
      if (!accepted || revision !== imageRevision.current) return;
      await chooseBackground(picked);
      if (revision === imageRevision.current) notify.success(t("ap.bg.picked"));
    } catch (e) {
      // 后端会把「太大」「不是图片」这类原因写在错误里，直接给用户看
      if (revision === imageRevision.current) setPickError(t("ap.bg.pickFailed", { detail: formatUserError(e) }));
    } finally {
      if (revision === imageRevision.current) setPicking(false);
    }
  }

  async function clearBackground() {
    imageRevision.current++;
    invalidatePathCheck("settings-background-image");
    setPicking(false);
    setPickError(null);
    try {
      await chooseBackground("");
    } catch (e) {
      notify.error(t("error.saveFailed", { detail: formatUserError(e) }));
    }
  }

  async function doReset() {
    imageRevision.current++;
    invalidatePathCheck("settings-background-image");
    setPicking(false);
    setPickError(null);
    try {
      await resetAppearance();
    } catch (e) {
      notify.error(t("error.saveFailed", { detail: formatUserError(e) }));
    }
  }

  /** 外观写盘失败统一反馈；状态回退由设置动作处理。 */
  function applyChange(change: Promise<void>) {
    void change.catch((error: unknown) => {
      notify.error(t("error.saveFailed", { detail: formatUserError(error) }));
    });
  }

  function applySkin(skin: Skin) {
    applyChange(setSkin(skin));
  }

  function previewBackground(patch: Partial<BackgroundConfig>) {
    setBgPreview((current) => ({ ...current, ...patch }));
    previewBackgroundStyle(patch);
  }

  function commitBackground(patch: Partial<BackgroundConfig>) {
    setBgPreview({});
    applyChange(updateBackground(patch));
  }

  return (
    <div className="module-stack appearance-settings">
      <Section
        className="appearance-section appearance-scale"
        title={t("ap.scale.title")}
        description={t("ap.scale.desc")}
        panel={false}
        action={<Button size="sm" variant="ghost" icon={<RotateCcw size={12} />}
          onClick={() => void setUiScale(DEFAULT_UI_SCALE).catch((error: unknown) => notify.error(t("ap.scale.failed", { detail: formatUserError(error) })))}>
          {t("ap.scale.reset")}
        </Button>}
      >
        <div className="appearance-setting-rows">
          <div className="appearance-setting-row">
            <div className="appearance-setting-copy">
              <h3 className="text-meta font-medium">{t("ap.layout.title")}</h3>
              <p className="text-micro leading-relaxed">{t("ap.layout.hint")}</p>
            </div>
            <div role="group" aria-label={t("ap.layout.title")} className="appearance-choice-buttons">
              {[true, false].map((compact) => (
                <Button key={String(compact)} variant={(config.ui.compact_layout ?? true) === compact ? "primary" : "secondary"}
                  aria-pressed={(config.ui.compact_layout ?? true) === compact}
                  onClick={() => applyChange(setCompactLayout(compact))}>
                  {compact ? t("ap.layout.compact") : t("ap.layout.standard")}
                </Button>
              ))}
            </div>
          </div>
          <div className="appearance-setting-row">
            <div className="appearance-setting-copy">
              <p role="status" className="text-meta font-medium" aria-live="polite">
                {t("ap.scale.current", { percent: normalizeUiScale(config.ui.scale_percent) })}
              </p>
              <p className="text-micro leading-relaxed">{t("ap.scale.hint")}</p>
            </div>
            <div role="group" aria-label={t("ap.scale.title")} className="appearance-choice-buttons">
              {UI_SCALE_OPTIONS.map((percent) => (
                <Button key={percent} variant={normalizeUiScale(config.ui.scale_percent) === percent ? "primary" : "secondary"}
                  aria-pressed={normalizeUiScale(config.ui.scale_percent) === percent}
                  onClick={() => void setUiScale(percent).catch((error: unknown) => notify.error(t("ap.scale.failed", { detail: formatUserError(error) })))}>
                  {percent}%
                </Button>
              ))}
            </div>
          </div>
        </div>
      </Section>
      {/* 每套皮肤自带配色，选择后自动同步对应明暗模式。 */}
      <Section
        className="appearance-section appearance-skins"
        title={t("ap.skin.title")}
        description={t("ap.skin.desc")}
        panel={false}
        action={
          <Button
            size="sm"
            variant="ghost"
            icon={<RotateCcw size={12} />}
            title={t("ap.resetHint")}
            onClick={() => void doReset()}
          >
            {t("ap.reset")}
          </Button>
        }
      >
        <fieldset>
          <legend className="sr-only">{t("ap.skin.title")}</legend>
          {currentSkin && (
            <output className="appearance-skin-current" aria-live="polite">
              <CheckCircle2 size={16} aria-hidden="true" />
              <strong>{t(currentSkin.name)}</strong>
              <span>{t(currentSkin.desc)}</span>
            </output>
          )}
          {SKIN_GROUPS.map((group) => (
            <div key={group.label} role="group" aria-label={t(group.label)} className="mb-3">
              <h3 className="mb-2 text-meta font-medium text-ink">{t(group.label)}</h3>
              <div className="skin-options">
                {group.skins.map((id) => (
                  <label key={id} className="skin-option relative">
                    <input
                      type="radio"
                      name="skin"
                      value={id}
                      checked={config.ui.skin === id}
                      onChange={(event) => {
                        const frame = document.querySelector<HTMLElement>(".app-frame");
                        const root = document.documentElement;
                        if (frame) {
                          const bounds = frame.getBoundingClientRect();
                          const pointer = event.nativeEvent instanceof MouseEvent ? event.nativeEvent : null;
                          const x = pointer?.clientX ?? bounds.left + bounds.width / 2;
                          const y = pointer?.clientY ?? bounds.top + bounds.height / 2;
                          root.style.setProperty("--skin-reveal-x", `${Math.max(0, Math.min(100, (x - bounds.left) / bounds.width * 100))}%`);
                          root.style.setProperty("--skin-reveal-y", `${Math.max(0, Math.min(100, (y - bounds.top) / bounds.height * 100))}%`);
                        }
                        root.classList.remove("skin-transition");
                        void root.offsetWidth;
                        root.classList.add("skin-transition");
                        window.setTimeout(() => root.classList.remove("skin-transition"), 450);
                        applySkin(id);
                      }}
                      className="sr-only"
                      aria-labelledby={`skin-${id}-name`}
                      aria-describedby={`skin-${id}-desc`}
                    />
                    <span className="skin-option-body">
                      <span className="skin-preview" data-skin-preview={id} aria-hidden="true">
                        <span className="skin-preview-titlebar"><i /><i /><i /></span>
                        <span className="skin-preview-workspace">
                          <span className="skin-preview-nav">
                            <span className="skin-preview-avatar" />
                            <span className="skin-preview-nav-item is-current" />
                            <span className="skin-preview-nav-item" />
                            <span className="skin-preview-nav-item" />
                          </span>
                          <span className="skin-preview-main">
                            <span className="skin-preview-toolbar"><i /><i /></span>
                            <span className="skin-preview-world">
                              <span className="skin-preview-cloud" />
                              <span className="skin-preview-ridge skin-preview-ridge-back" />
                              <span className="skin-preview-ridge skin-preview-ridge-front" />
                              <span className="skin-preview-block" />
                            </span>
                            <span className="skin-preview-footer">
                              <span className="skin-preview-instance"><i /><i /></span>
                              <span className="skin-preview-accent" />
                            </span>
                          </span>
                        </span>
                        <span className="skin-preview-palette" aria-hidden="true"><i /><i /><i /><i /></span>
                      </span>
                      <span className="skin-option-heading">
                        <span id={`skin-${id}-name`}>{t(SKIN_COPY[id].name)}</span>
                        <CheckCircle2 className="skin-option-check" size={14} aria-hidden="true" />
                      </span>
                      <span id={`skin-${id}-desc`} className="skin-option-desc">
                        {t(SKIN_COPY[id].desc)}
                      </span>
                    </span>
                  </label>
                ))}
              </div>
            </div>
          ))}
        </fieldset>
        <p className="mt-2 text-micro leading-relaxed text-ink-faint">
          {t("ap.skin.hint")}
        </p>
      </Section>

      <Section className="appearance-section appearance-background" title={t("ap.bg.title")} description={t("ap.bg.desc")} panel={false}>
        <div className="appearance-background-content">
          <div className="appearance-background-picker">
            <BackgroundPreview key={JSON.stringify([bg.file, backgroundUrl])} file={bg.file} url={backgroundUrl} enabled={bg.enabled} />

            <div className="flex flex-wrap items-center gap-2">
              <Button
                size="sm"
                icon={<ImagePlus size={12} />}
                loading={picking}
                onClick={() => void pickImage()}
                disabled={!IN_TAURI}
              >
                {bg.file ? t("ap.bg.change") : t("ap.bg.pick")}
              </Button>

              {bg.file && (
                <Button
                  size="sm"
                  variant="ghost"
                  icon={<Trash2 size={12} />}
                  onClick={() => void clearBackground()}
                >
                  {t("ap.bg.clear")}
                </Button>
              )}

              {bg.file && (
                <div className="ml-auto">
                  <SwitchField
                    label={t("ap.bg.enable")}
                    checked={bg.enabled}
                    onChange={(v) => applyChange(updateBackground({ enabled: v }))}
                  />
                </div>
              )}
            </div>

            {pickError && (
              <Callout tone="danger" icon={<XCircle size={12} />}>
                {pickError}
              </Callout>
            )}

            <p className="text-micro leading-relaxed text-ink-faint">
              {t("ap.bg.hint")}
            </p>
          </div>

          {/* 只有真的有背景时才显示这些参数，否则是一屏用不上的控件 */}
          {bg.file && (
            <div className="appearance-background-controls">
              <div className="appearance-setting-row appearance-background-fit">
                <p className="text-meta font-medium text-ink">{t("ap.bg.fit")}</p>
                <Segmented<BackgroundFit>
                  size="sm"
                  value={bg.fit}
                  onChange={(v) => applyChange(updateBackground({ fit: v }))}
                  options={[
                    { id: "cover", label: t("ap.bg.fit.cover") },
                    { id: "contain", label: t("ap.bg.fit.contain") },
                    { id: "tile", label: t("ap.bg.fit.tile") },
                    { id: "stretch", label: t("ap.bg.fit.stretch") },
                  ]}
                />
              </div>

              {bg.fit !== "stretch" && (
                <div className="appearance-setting-row appearance-background-fit">
                  <p className="text-meta font-medium text-ink">{t("ap.bg.position")}</p>
                  <Segmented<WallpaperPosition>
                    size="sm"
                    value={wallpaper?.position ?? "center"}
                    onChange={(position) => applyChange(updateWallpaperAppearance({ position }))}
                    options={(Object.keys(WALLPAPER_POSITIONS) as WallpaperPosition[]).map((id) => ({ id, label: t(WALLPAPER_POSITIONS[id]) }))}
                  />
                </div>
              )}

              <div className="appearance-slider-group">
                <p className="text-micro font-medium tracking-wide text-brand-solid uppercase">
                  {t("ap.bg.group.image")}
                </p>

                {/* 不透明度：0–100% 全开放（验收要求 0% 可用），
                    20%–50% 用刻度标出推荐区间。
                    ⚠ 刻度只是视觉引导，**不夹取值**——把滑块限制在 20%–50%
                    会让「设为 0% 看界面还清不清楚」这件事没法做。 */}
                <SliderField
                  label={t("ap.bg.opacity")}
                  hint={t("ap.bg.opacityHint")}
                  value={bgPreview.opacity ?? bg.opacity}
                  min={0}
                  max={1}
                  step={0.05}
                  marks={[0.2, 0.5]}
                  format={(v) => `${Math.round(v * 100)}%`}
                  onChange={(v) => previewBackground({ opacity: v })}
                  onCommit={(v) => commitBackground({ opacity: v })}
                />

                <SliderField
                  label={t("ap.bg.backdropBlur")}
                  hint={t("ap.bg.backdropBlurHint")}
                  value={bgPreview.backdrop_blur ?? bg.backdrop_blur}
                  min={0}
                  max={1}
                  step={0.05}
                  format={(v) => `${Math.round(v * 100)}%`}
                  onChange={(v) => previewBackground({ backdrop_blur: v })}
                  onCommit={(v) => commitBackground({ backdrop_blur: v })}
                />

                <SliderField
                  label={t("ap.bg.dim")}
                  hint={t("ap.bg.dimHint")}
                  value={bgPreview.dim ?? bg.dim}
                  min={0}
                  max={1}
                  step={0.05}
                  format={(v) => `${Math.round(v * 100)}%`}
                  onChange={(v) => previewBackground({ dim: v })}
                  onCommit={(v) => commitBackground({ dim: v })}
                />
                <SliderField
                  label={t("ap.bg.contentOpacity")}
                  hint={t("ap.bg.contentOpacityHint")}
                  value={wallpaper?.content_opacity ?? 80}
                  min={70}
                  max={100}
                  step={5}
                  format={(v) => `${v}%`}
                  onChange={(content_opacity) => applyChange(updateWallpaperAppearance({ content_opacity }))}
                />
              </div>

              <div className="appearance-background-reset">
                <Button
                  size="sm"
                  variant="ghost"
                  icon={<RotateCcw size={12} />}
                  onClick={() => {
                    applyChange(updateBackground({
                      fit: "cover",
                      dim: 0.10,
                      opacity: 1,
                      backdrop_blur: 0,
                    }));
                    applyChange(updateWallpaperAppearance({ position: "center", content_opacity: 80 }));
                  }}
                >
                  {t("ap.bg.resetLook")}
                </Button>
              </div>
            </div>
          )}
        </div>
      </Section>

      {/* ── 四、配色 ──
          主色可以「跟随背景图」（后端用 okmain 取色）或「手动指定」。
          两种方式都只覆盖色相，明度由后端的对比度校正兜底，
          所以不论用户输入什么颜色，文字都可读。 */}
      <Section
        className="appearance-section appearance-palette"
        title={t("ap.palette.title")}
        description={t("ap.palette.desc")}
        panel={false}
      >
        <div className="appearance-palette-content">
          <Segmented<PaletteMode>
            value={paletteMode}
            onChange={(mode) => applyChange(setPaletteMode(mode))}
            options={[
              { id: "auto", label: t("ap.palette.auto") },
              { id: "skin", label: t("ap.palette.skin") },
              { id: "custom", label: t("ap.palette.custom") },
            ]}
          />

          <p className="text-micro leading-relaxed text-ink-faint">
            {t(PALETTE_HINTS[paletteMode])}
          </p>

          {/* 当前主色：一个色块 + 色值。用户需要知道「现在到底是什么色」，
              否则改了背景图也说不清界面为什么变蓝了 */}
          <div className="flex items-center gap-2">
            <span className="text-micro text-ink-faint">
              {t("ap.palette.current")}
            </span>
            <span
              aria-hidden
              className="inline-block size-4 rounded-[4px] ring-1 ring-hairline-strong"
              style={{
                background: palette?.brand ?? "var(--color-brand)",
              }}
            />
            <span className="font-mono text-micro text-ink">
              {palette?.brand ?? ""}
            </span>
            <span className="text-micro text-ink-faint">
              {t(PALETTE_SOURCE_COPY[paletteSource])}
            </span>
          </div>

          {/* 自定义色：原生 color picker + 十六进制输入框。
              两个入口指向同一个值，用户想拖色板或想贴色号都行。 */}
          {paletteMode === "custom" && (
            <div className="flex flex-wrap items-center gap-2">
              <input
                type="color"
                aria-label={t("ap.palette.custom")}
                value={pickerHex}
                onChange={(e) => applyCustom(e.target.value)}
                className="h-8 w-12 cursor-pointer rounded-[var(--radius-control)] border border-line bg-transparent"
              />
              <input
                type="text"
                aria-label={t("ap.palette.custom")}
                value={customDraft ?? customHex}
                spellCheck={false}
                aria-invalid={customError}
                onChange={(event) => {
                  customDraftRevision.current++;
                  setCustomError(false);
                  setCustomDraft(event.target.value);
                }}
                onBlur={(event) => {
                  if (customDraft !== null) applyCustom(event.target.value);
                }}
                onKeyDown={(event) => {
                  if (event.key === "Enter" && !event.nativeEvent.isComposing) event.currentTarget.blur();
                }}
                className="h-8 w-28 rounded-[var(--radius-control)] border border-line bg-faint px-2 font-mono text-meta text-ink"
              />
              {customError && (
                <span className="text-micro text-danger">
                  {t("ap.palette.parseFailed")}
                </span>
              )}
            </div>
          )}
        </div>
      </Section>

      <div className="appearance-notes">
        <Info size={14} aria-hidden="true" />
        <div className="text-micro leading-relaxed">
          <p>{t("ap.resetHint")}</p>
          <p>{t("ap.hint")}</p>
        </div>
      </div>
    </div>
  );
}
