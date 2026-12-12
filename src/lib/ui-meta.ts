import { t } from "../i18n";
import type { Confidence, Loader, SideRequirement } from "./types";

/* ───────────────────────── 展示用元数据 ───────────────────────── */

/**
 * 分类的展示配置。
 *
 * `label` 与 `advice` 做成函数而不是字符串：它们要经过 `t()` 取文案，
 * 而 `t()` 必须在运行时调用（将来切语言时才拿得到当前语言包的值）。
 * 写成属性会让语言在模块加载时就被固化，换语言不生效。
 *
 * `tone` 与 `dot` 是纯样式，与语言无关，保持字符串。
 */
export const SIDE_META: Record<
  SideRequirement,
  { label: () => string; advice: () => string; tone: string; dot: string; badge: "keep" | "drop" | "neutral" | "unsure" }
> = {
  "both-sides": {
    label: () => t("side.both"),
    advice: () => t("side.bothAdvice"),
    badge: "keep",
    tone: "text-keep",
    dot: "bg-keep",
  },
  "display-only": {
    label: () => t("side.client"),
    advice: () => t("side.clientAdvice"),
    badge: "drop",
    tone: "text-drop",
    dot: "bg-drop",
  },
  "server-optional": {
    label: () => t("side.optional"),
    advice: () => t("side.optionalAdvice"),
    badge: "neutral",
    tone: "text-ink-muted",
    dot: "bg-ink-faint",
  },
  unresolved: {
    badge: "unsure",
    label: () => t("side.unresolved"),
    advice: () => t("side.unresolvedAdvice"),
    tone: "text-unsure",
    dot: "bg-unsure",
  },
};

export const CONFIDENCE_META: Record<
  Confidence,
  { label: () => string; tone: string }
> = {
  certain: { label: () => t("conf.certain"), tone: "text-keep" },
  verified: { label: () => t("conf.verified"), tone: "text-keep" },
  curated: { label: () => t("conf.curated"), tone: "text-unsure" },
  probable: { label: () => t("conf.probable"), tone: "text-unsure" },
  hint: { label: () => t("conf.hint"), tone: "text-ink-faint" },
};

/**
 * 加载器显示名。
 *
 * 键必须与后端 `Loader` 的序列化值逐字一致（kebab-case）。
 * 取不到时回退到「未知」，而不是让 `undefined()` 把整个界面打白——
 * 后端将来加了新的加载器而这里忘了补，至少还能看到结果。
 */
export const LOADER_LABEL: Record<Loader, () => string> = {
  fabric: () => "Fabric",
  quilt: () => "Quilt",
  forge: () => "Forge",
  "neo-forge": () => "NeoForge",
  unknown: () => t("loader.unknown"),
};

/** 安全取加载器名称：未知值不抛错。 */
export function loaderLabel(loader: string): string {
  const fn = LOADER_LABEL[loader as Loader];
  return typeof fn === "function" ? fn() : t("loader.unknown");
}
