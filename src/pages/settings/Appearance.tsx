/**
 * 外观设置。
 *
 * 顺序按「从大局到细节」排列：
 * 皮肤 → 玻璃材质 → 背景图 → 主色 → 信息密度。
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
  Monitor,
  RefreshCw,
  RotateCcw,
  Trash2,
  XCircle,
} from "lucide-react";
import clsx from "clsx";
import { open } from "@tauri-apps/plugin-dialog";
import {
  Badge,
  Button,
  Callout,
  Section,
  Segmented,
  SliderField,
  SwitchField,
} from "../../components/ui";
import { useApp, applyCustomPalette } from "../../store/app";
import type { BackgroundFit, Density, Material, Skin } from "../../lib/types";
import { IN_TAURI, formatUserError } from "../../lib/bridge";
import { t } from "../../i18n";

/**
 * 皮肤清单，顺序与 Rust `Skin::ALL`、设置页展示顺序一致：
 * 先五套深色，再五套浅色。
 *
 * 每项只放"数据"，配色本身在 `styles.css` 的 `html[data-skin="…"]` 里。
 * 缩略图用 CSS 变量画，所以新增皮肤只要在 CSS 里加一段、
 * 在 i18n 里加两个词，不必再改这个文件的结构。
 */
const 皮肤选项 = [
  { id: "graphite", name: "ap.skin.graphite", desc: "ap.skin.graphiteDesc" },
  { id: "harbor", name: "ap.skin.harbor", desc: "ap.skin.harborDesc" },
  { id: "moss", name: "ap.skin.moss", desc: "ap.skin.mossDesc" },
  { id: "clay", name: "ap.skin.clay", desc: "ap.skin.clayDesc" },
  { id: "carbon", name: "ap.skin.carbon", desc: "ap.skin.carbonDesc" },
  { id: "paper", name: "ap.skin.paper", desc: "ap.skin.paperDesc" },
  { id: "frost", name: "ap.skin.frost", desc: "ap.skin.frostDesc" },
  { id: "blush", name: "ap.skin.blush", desc: "ap.skin.blushDesc" },
  { id: "cream", name: "ap.skin.cream", desc: "ap.skin.creamDesc" },
  { id: "lavender", name: "ap.skin.lavender", desc: "ap.skin.lavenderDesc" },
] as const satisfies readonly { id: Skin; name: string; desc: string }[];

/** 两档玻璃材质。顺序与键盘导航一致。 */
const 材质选项 = [
  { id: "frosted", title: "ap.material.frosted", desc: "ap.material.frostedDesc" },
  { id: "liquid", title: "ap.material.liquid", desc: "ap.material.liquidDesc" },
] as const satisfies readonly { id: Material; title: string; desc: string }[];

export function AppearanceSettings() {
  const config = useApp((s) => s.config);
  const appInfo = useApp((s) => s.appInfo);
  const setDensity = useApp((s) => s.setDensity);
  const setSkin = useApp((s) => s.setSkin);
  const setMaterial = useApp((s) => s.setMaterial);
  const setGlass = useApp((s) => s.setGlass);
  const resetAppearance = useApp((s) => s.resetAppearance);
  const chooseBackground = useApp((s) => s.chooseBackground);
  const updateBackground = useApp((s) => s.updateBackground);
  const backgroundUrl = useApp((s) => s.backgroundUrl);
  const refreshBackground = useApp((s) => s.refreshBackground);
  const palette = useApp((s) => s.palette);
  const selfCheck = useApp((s) => s.selfCheck);
  const runSelfCheck = useApp((s) => s.runSelfCheck);
  const notify = useApp((s) => s.notify);

  const [pickError, setPickError] = useState<string | null>(null);
  const [picking, setPicking] = useState(false);
  const imageRevision = useRef(0);
  useEffect(() => () => { imageRevision.current++; invalidatePathCheck("settings-background-image"); }, []);

  /*
   * ── 配色状态 ──
   *
   * `paletteMode` 是**纯前端状态**，不进后端配置：
   * 它只决定「这次要不要手动覆盖」，而覆盖值本身（`customPalette`）
   * 也只在会话内有效——刷新窗口就回到「跟随背景图」。
   *
   * 为什么不做成持久化配置：用户手动选色是一次「试色」行为，
   * 试完通常希望界面回到与当前壁纸协调的状态。把它持久化，
   * 用户换壁纸后不会记得自己锁死过一个橙色，只会觉得「配色坏了」。
   * 若将来确实需要持久化，再在 `UiConfig` 里加字段并三端同步。
   */
  const [paletteMode, setPaletteMode] = useState<"auto" | "custom">("auto");
  const [customHex, setCustomHex] = useState("#7C6CF6");
  const [customError, setCustomError] = useState(false);

  /**
   * 应用一个自定义主色。
   *
   * ⚠ 只校验形态（`#RRGGBB`），**不拦对比度**：
   * 用户明确选择「允许任意选色，只警告不拦」。
   * 推导侧会自动把明度校正到白字可读，所以这里不报警文是安全的。
   * 形态非法时给提示并保留旧值——否则整个界面会拿到一个非法 CSS 值。
   */
  function applyCustom(raw: string) {
    const hex = raw.trim();
    if (!/^#[0-9a-fA-F]{6}$/.test(hex)) {
      setCustomError(true);
      return;
    }
    setCustomError(false);
    setCustomHex(hex.toUpperCase());
    applyCustomPalette(hex);
  }

  if (!config) {
    return (
      <div className="card-module px-4 py-2.5 text-meta text-muted-foreground">
        {t("common.loading")}
      </div>
    );
  }

  const bg = config.ui.background;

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
      // 换图成功给一条反馈。原先这里是静默的：
      // 用户点完「选择图片」只看到预览条换了个图，如果那张图和底色接近，
      // 会怀疑「到底换成功了没有」。
      notify.success(t("ap.bg.picked"));
    } catch (e) {
      // 后端会把「太大」「不是图片」这类原因写在错误里，直接给用户看
      setPickError(t("ap.bg.pickFailed", { detail: formatUserError(e) }));
    } finally {
      setPicking(false);
    }
  }

  async function clearBackground() {
    imageRevision.current++;
    invalidatePathCheck("settings-background-image");
    try {
      await chooseBackground("");
    } catch (e) {
      notify.error(t("error.saveFailed", { detail: formatUserError(e) }));
    }
  }

  async function doReset() {
    imageRevision.current++;
    invalidatePathCheck("settings-background-image");
    try {
      await resetAppearance();
    } catch (e) {
      notify.error(t("error.saveFailed", { detail: formatUserError(e) }));
    }
  }

  /** 皮肤切换失败时给一条明确的错误，不要静默停在旧配色 */
  function applySkin(skin: Skin) {
    void setSkin(skin).catch((error: unknown) => {
      notify.error(t("error.saveFailed", { detail: formatUserError(error) }));
    });
  }

  return (
    <div className="module-stack">
      {/* 每套皮肤自带配色，选择后自动同步对应明暗模式。 */}
      <Section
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
          {([
            { label: t("ap.skin.darkGroup"), items: 皮肤选项.slice(0, 5) },
            { label: t("ap.skin.lightGroup"), items: 皮肤选项.slice(5) },
          ] as const).map((group) => (
            <div key={group.label} role="group" aria-label={group.label} className="mb-3">
              <h3 className="mb-2 text-meta font-medium text-ink">{group.label}</h3>
              <div className="skin-options">
                {group.items.map((item) => (
                  <label key={item.id} className="skin-option relative">
                    <input
                      type="radio"
                      name="skin"
                      value={item.id}
                      checked={config.ui.skin === item.id}
                      onChange={() => applySkin(item.id)}
                      className="sr-only"
                      aria-describedby={`skin-${item.id}-desc`}
                    />
                    <span className="skin-option-body">
                      <span className="skin-preview" data-skin-preview={item.id} aria-hidden="true">
                        <span className="skin-preview-nav" />
                        <span className="skin-preview-main">
                          <span className="skin-preview-card" />
                          <span className="skin-preview-accent" />
                        </span>
                      </span>
                      <span className="skin-option-heading">
                        <span>{t(item.name)}</span>
                        <CheckCircle2 className="skin-option-check" size={14} aria-hidden="true" />
                      </span>
                      <span id={`skin-${item.id}-desc`} className="skin-option-desc">
                        {t(item.desc)}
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

      {/* ── 三、玻璃材质 ──
          两档：毛玻璃 / 液态玻璃。只管质感，不管透明度；
          要不要玻璃由下面的开关决定。 */}
      <Section title={t("ap.material.title")} description={t("ap.material.desc")} panel={false}>
        <fieldset>
          <legend className="sr-only">{t("ap.material.title")}</legend>
          <div className="material-options">
            {材质选项.map((item) => (
              <label key={item.id} className="material-option relative">
                <input
                  type="radio"
                  name="material"
                  value={item.id}
                  checked={config.ui.material === item.id}
                  onChange={() => void setMaterial(item.id)}
                  className="sr-only"
                  aria-describedby={`material-${item.id}-desc`}
                />
                <span className="material-option-body">
                  <span className="material-preview" data-material={item.id} aria-hidden="true">
                    <span className="material-preview-pane">
                      <span className="material-preview-nav" />
                      <span className="material-preview-lines" />
                    </span>
                  </span>
                  <span className="material-option-heading">
                    <span>{t(item.title)}</span>
                    <CheckCircle2 className="material-option-check" size={14} aria-hidden="true" />
                  </span>
                  <span id={`material-${item.id}-desc`} className="material-option-desc">
                    {t(item.desc)}
                  </span>
                </span>
              </label>
            ))}
          </div>
        </fieldset>

        {/* 关闭玻璃：与材质是两件事。关掉之后是不透明纯色，
            材质选择保留，打开就回来。 */}
        <div className="card-module mt-2 px-4 py-2.5">
          <SwitchField
            label={t("ap.glass.off")}
            checked={!config.ui.glass}
            onChange={(off) => void setGlass(!off)}
          />
          <p className="mt-1 text-micro leading-relaxed text-ink-faint">
            {config.ui.glass ? t("ap.material.hint") : t("ap.glass.offHint")}
          </p>
        </div>
      </Section>

      {/* 背景图片与材质独立保存。 */}
      <Section title={t("ap.bg.title")} description={t("ap.bg.desc")} panel>
        <div className="divide-y divide-hairline">
          <div className="space-y-2.5 px-4 py-2.5">
            {/* 预览：直接显示当前生效的背景，缩略成一条 */}
            <div
              data-testid="background-preview"
              className={clsx(
                "relative h-24 overflow-hidden rounded-[var(--radius-control)]",
                "bg-faint",
              )}
              style={
                bg.file && backgroundUrl
                  ? {
                      backgroundImage: `url("${backgroundUrl.replace(/["\\]/g, "\\$&")}")`,
                      backgroundSize: bg.fit === "tile" ? "auto" : bg.fit === "stretch" ? "100% 100%" : bg.fit,
                      backgroundPosition: "center",
                      backgroundRepeat: bg.fit === "tile" ? "repeat" : "no-repeat",
                    }
                  : undefined
              }
            >
              {!bg.file && (
                <div className="flex h-full flex-col items-center justify-center gap-1 text-ink-faint">
                  <ImagePlus size={20} />
                  <span className="text-meta">{t("ap.bg.none")}</span>
                </div>
              )}
              {/* 配置里有图、但拿不到地址：文件被删/被移走/超过上限。
                  必须显式说出来——上一版这里什么都不画，用户看到的是
                  「选了图，预览区空白，背景也没生效」，完全无从判断哪里错了。 */}
              {bg.file && bg.enabled && !backgroundUrl && (
                <div className="flex h-full flex-col items-center justify-center gap-1 px-4 text-center text-unsure">
                  <XCircle size={20} />
                  <span className="text-meta">{t("ap.bg.loadFailed")}</span>
                </div>
              )}

              {/* 已选图但当前是关闭状态：明说一句，否则用户会以为坏了 */}
              {bg.file && !bg.enabled && (
                <div className="absolute inset-0 flex items-center justify-center bg-black/55">
                  <span className="rounded bg-black/60 px-2 py-1 text-meta text-white/90">
                    {t("ap.bg.disabledHint")}
                  </span>
                </div>
              )}
            </div>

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
                /* 布尔项改成右对齐的 Switch：标签左对齐、开关贴右边。
                   原来是原生 checkbox + label，勾选框在文字左边，
                   与上面那排按钮的左对齐起点冲突，整块看起来没有对齐线。 */
                <div className="ml-auto">
                  <SwitchField
                    label={t("ap.bg.enable")}
                    checked={bg.enabled}
                    onChange={(v) => void updateBackground({ enabled: v })}
                  />
                </div>
              )}
            </div>

            {pickError && (
              <Callout tone="danger" icon={<XCircle size={12} />}>
                {pickError}
              </Callout>
            )}

            {bg.file && !config.ui.glass && (
              <p role="status" className="text-micro leading-relaxed text-ink-faint">
                {t("ap.bg.glassDisabledHint")}
              </p>
            )}
            <p className="text-micro leading-relaxed text-ink-faint">
              {t("ap.bg.hint")}
            </p>
          </div>

          {/* 只有真的有背景时才显示这些参数，否则是一屏用不上的控件 */}
          {bg.file && (
            <>
              <div className="space-y-1.5 px-4 py-2.5">
                <p className="text-meta font-medium text-ink">{t("ap.bg.fit")}</p>
                <Segmented<BackgroundFit>
                  size="sm"
                  value={bg.fit}
                  onChange={(v) => void updateBackground({ fit: v })}
                  options={[
                    { id: "cover", label: t("ap.bg.fit.cover") },
                    { id: "contain", label: t("ap.bg.fit.contain") },
                    { id: "tile", label: t("ap.bg.fit.tile") },
                    { id: "stretch", label: t("ap.bg.fit.stretch") },
                  ]}
                />
              </div>

              {/* ── 分组一：图片本身 ──
                  这三个都作用在**背景图**上。分组标题把「作用对象」先说清楚，
                  否则用户分不清下面的「磨砂」到底糊的是图还是卡片。

                  ⚠ 两个分组**不再各套一个框**：原来是
                  `border + bg-surface/40 + p-2.5`，两组就是两个嵌套方框，
                  正好是本轮要拆的「大框套小框」。现在只用一条
                  极淡的分隔线 + 一个分组标题来区分作用对象。 */}
              <div className="space-y-2.5 px-4 py-2.5">
                <p className="text-micro font-medium tracking-wide text-primary uppercase">
                  {t("ap.bg.group.image")}
                </p>

                {/* 不透明度：0–100% 全开放（验收要求 0% 可用），
                    20%–50% 用刻度标出推荐区间。
                    ⚠ 刻度只是视觉引导，**不夹取值**——把滑块限制在 20%–50%
                    会让「设为 0% 看界面还清不清楚」这件事没法做。 */}
                <SliderField
                  label={t("ap.bg.opacity")}
                  hint={t("ap.bg.opacityHint")}
                  value={bg.opacity}
                  min={0}
                  max={1}
                  step={0.05}
                  marks={[0.2, 0.5]}
                  format={(v) => `${Math.round(v * 100)}%`}
                  onChange={(v) => void updateBackground({ opacity: v })}
                />

                <SliderField
                  label={t("ap.bg.backdropBlur")}
                  hint={t("ap.bg.backdropBlurHint")}
                  value={bg.backdrop_blur}
                  min={0}
                  max={1}
                  step={0.05}
                  format={(v) => `${Math.round(v * 100)}%`}
                  onChange={(v) => void updateBackground({ backdrop_blur: v })}
                />

                <SliderField
                  label={t("ap.bg.dim")}
                  hint={t("ap.bg.dimHint")}
                  value={bg.dim}
                  min={0}
                  max={1}
                  step={0.05}
                  format={(v) => `${Math.round(v * 100)}%`}
                  onChange={(v) => void updateBackground({ dim: v })}
                />
              </div>

              {config.ui.glass && (
              <div className="space-y-2.5 px-4 py-2.5">
                <p className="text-micro font-medium tracking-wide text-primary uppercase">
                  {t("ap.bg.group.surface")}
                </p>

                {/* 卡片透明度：整屏所有卡片、侧栏、顶栏一起变透或变实。
                    ⚠ 与上面的「图片不透明度」是两个不同的旋钮：
                    那个管壁纸多醒目，这个管卡片多实。 */}
                <SliderField
                  label={t("ap.bg.cardOpacity")}
                  hint={t("ap.bg.cardOpacityHint")}
                  value={bg.card_opacity}
                  min={0}
                  max={1}
                  step={0.02}
                  marks={[0.45, 0.8]}
                  format={(v) => `${Math.round(v * 100)}%`}
                  onChange={(v) => void updateBackground({ card_opacity: v })}
                />

                <SliderField
                  label={t("ap.bg.blur")}
                  hint={t("ap.bg.blurHint")}
                  value={bg.blur}
                  min={0}
                  max={1}
                  step={0.05}
                  format={(v) => `${Math.round(v * 100)}%`}
                  onChange={(v) => void updateBackground({ blur: v })}
                />
              </div>
              )}

              {/* 一键回到这套默认值。用户调乱了总得有个回来的地方。
                  ⚠ 数值必须与 Rust 侧 `BackgroundConfig::default()` 一致，
                  否则「恢复默认观感」与「首次安装的默认观感」会不一样。 */}
              <div className="flex justify-end px-4 py-2">
                <Button
                  size="sm"
                  variant="ghost"
                  icon={<RotateCcw size={12} />}
                  onClick={() =>
                    void updateBackground({
                      dim: 0.10,
                      blur: 0.12,
                      opacity: 1,
                      backdrop_blur: 0,
                      card_opacity: 0.62,
                    })
                  }
                >
                  {t("ap.bg.resetLook")}
                </Button>
              </div>
            </>
          )}
        </div>
      </Section>

      {/* ── 四、配色 ──
          主色可以「跟随背景图」（后端用 okmain 取色）或「手动指定」。
          两种方式都只覆盖色相，明度由后端的对比度校正兜底，
          所以不论用户输入什么颜色，文字都可读。 */}
      <Section
        title={t("ap.palette.title")}
        description={t("ap.palette.desc")}
        panel={false}
      >
        <div className="card-module space-y-2 px-4 py-2.5">
          <Segmented<"auto" | "custom">
            value={paletteMode}
            onChange={(v) => {
              setPaletteMode(v);
              // 切到「跟随背景图」时立刻重算一次；切到自定义时不动作，
              // 等用户选好颜色再应用（否则会先闪一下旧色）
              if (v === "auto") void refreshBackground();
            }}
            options={[
              { id: "auto", label: t("ap.palette.auto") },
              { id: "custom", label: t("ap.palette.custom") },
            ]}
          />

          <p className="text-micro leading-relaxed text-ink-faint">
            {paletteMode === "auto"
              ? t("ap.palette.autoHint")
              : t("ap.palette.customHint")}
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
              {palette?.brand ?? "—"}
            </span>
            <span className="text-micro text-ink-faint">
              {palette ? t("ap.palette.fromImage") : t("ap.palette.fromDefault")}
            </span>
          </div>

          {/* 自定义色：原生 color picker + 十六进制输入框。
              两个入口指向同一个值，用户想拖色板或想贴色号都行。 */}
          {paletteMode === "custom" && (
            <div className="flex flex-wrap items-center gap-2">
              <input
                type="color"
                aria-label={t("ap.palette.custom")}
                value={customHex}
                onChange={(e) => applyCustom(e.target.value)}
                className="h-8 w-12 cursor-pointer rounded-[var(--radius-control)] border border-line bg-transparent"
              />
              <input
                type="text"
                aria-label={t("ap.palette.custom")}
                value={customHex}
                spellCheck={false}
                onChange={(e) => setCustomHex(e.target.value)}
                onBlur={(e) => applyCustom(e.target.value)}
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

      {/* ── 五、信息密度 ── */}
      <Section
        title={t("ap.density.title")}
        description={t("ap.density.desc")}
        panel={false}
      >
        <div className="card-module px-4 py-2.5">
          <Segmented<Density>
            value={config.ui.density}
            onChange={(v) => void setDensity(v)}
            options={[
              { id: "comfortable", label: t("ap.density.comfortable") },
              { id: "compact", label: t("ap.density.compact") },
            ]}
          />
        </div>
      </Section>

      {/* 重置提示：属于整页的说明，放在密度之后、自检之前，不夹在中间 */}
      <Callout tone="info" icon={<Info size={12} />}>
        {t("ap.resetHint")}
      </Callout>

      {/* 环境自检 */}
      <Section
        title={t("ap.check.title")}
        description={t("ap.check.desc")}
        action={
          <Button
            size="sm"
            variant="ghost"
            icon={<RefreshCw size={12} />}
            onClick={() => void runSelfCheck()}
          >
            {t("ap.check.rerun")}
          </Button>
        }
        panel
      >
        <div className="divide-y divide-hairline">
          {(selfCheck?.items ?? []).map((item) => (
            <div key={item.id} className="flex items-start gap-2.5 px-4 py-2.5">
              {item.ok ? (
                <CheckCircle2 size={14} className="mt-px shrink-0 text-keep" />
              ) : (
                <XCircle size={14} className="mt-px shrink-0 text-destructive" />
              )}
              <div className="min-w-0 flex-1">
                {/* label 由后端按实际启用的来源动态生成，前端不拼站点名 */}
                <p className="text-meta font-medium text-ink">{item.label}</p>
                <p
                  className={clsx(
                    "mt-0.5 text-micro leading-relaxed",
                    item.ok ? "text-muted-foreground" : "text-destructive",
                  )}
                >
                  {item.detail}
                </p>
                {item.advice && (
                  <p className="mt-1 text-micro leading-relaxed text-unsure">
                    {item.advice}
                  </p>
                )}
              </div>
            </div>
          ))}

          {!selfCheck && (
            <div className="px-4 py-6 text-center">
              <p className="text-meta text-muted-foreground">
                {t("ap.check.never")}
              </p>
              <Button
                size="sm"
                className="mt-2"
                onClick={() => void runSelfCheck()}
              >
                {t("ap.check.start")}
              </Button>
            </div>
          )}
        </div>
      </Section>

      {selfCheck && !selfCheck.all_ok && (
        <Callout tone="warning">{t("ap.check.failedNotice")}</Callout>
      )}

      {/* 版本信息 */}
      <Section title={t("ap.version.title")} panel={false}>
        <div className="card-module divide-y divide-hairline">
          <div className="flex items-center justify-between px-4 py-2.5 text-meta">
            <span className="text-muted-foreground">{t("ap.version.app")}</span>
            <span className="font-mono text-ink">
              {appInfo ? `v${appInfo.version}` : "—"}
            </span>
          </div>
          <div className="flex items-center justify-between px-4 py-2.5 text-meta">
            <span className="text-muted-foreground">
              {t("ap.version.platform")}
            </span>
            <Badge tone="neutral">
              <Monitor size={12} />
              {appInfo?.platform ?? "—"}
            </Badge>
          </div>
          <div className="flex items-center justify-between px-4 py-2.5 text-meta">
            <span className="text-muted-foreground">
              {t("ap.version.license")}
            </span>
            <span className="text-ink">MIT</span>
          </div>
        </div>
      </Section>

      <Callout tone="info" icon={<Info size={12} />}>
        {t("ap.hint")}
      </Callout>
    </div>
  );
}
