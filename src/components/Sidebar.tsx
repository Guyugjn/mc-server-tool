/** 主导航与设置分区共用左侧栏。 */

import "../pages/settings/settings-layout.css";
import { useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import clsx from "clsx";
import { motion, useReducedMotion } from "motion/react";
import {
  ArrowLeft,
  Database,
  FolderCog,
  Funnel,
  Info,
  Palette,
  PenLine,
  ScanLine,
  Search,
  Server,
  SlidersHorizontal,
  X,
} from "lucide-react";
import type { LucideIcon } from "lucide-react";
import { useApp, type Module, type SettingsTab } from "../store/app";
import type { SettingsSection } from "../store/navigation-state";
import { t } from "../i18n";
import { 导航过渡 } from "../lib/motion";
import { indicatorGeometry } from "../lib/indicator-geometry";

/**
 * 主导航。
 *
 * 用户的要求是「侧边栏分为两个不同的功能」：
 *
 *   ① 分类模组 —— **只**分类，终点是结论
 *   ② 生成服务端 —— 内部**也做分类**，但终点是能开服的目录
 *
 * 两者是并列的两条完整线，不是上下游。
 *
 * ⚠ 不按「先做①再做②」给序号：用户明确否掉了「①的产物交给②」这个模型。
 * 序号会暗示必须先走①，那是错的——②自己第一步就是选实例。
 */
const NAV_ITEMS: { id: Module; label: string; icon: LucideIcon; hint: string }[] = [
  { id: "classify", label: t("sidebar.nav.classify"), icon: Funnel, hint: t("sidebar.nav.classifyHint") },
  { id: "build", label: t("sidebar.nav.build"), icon: Server, hint: t("sidebar.nav.buildHint") },
  { id: "settings", label: t("sidebar.nav.settings"), icon: SlidersHorizontal, hint: t("sidebar.nav.settingsHint") },
];

type SettingsItem<Id extends string = SettingsTab | SettingsSection | "build"> = {
  id: Id;
  label: string;
  desc: string;
  keywords: string;
  icon: LucideIcon;
};

const SETTINGS_NAV: SettingsItem<SettingsTab>[] = [
  { id: "sources", label: t("settings.tab.sources"), desc: t("settings.desc.sources"), keywords: t("settings.search.sources"), icon: Database },
  { id: "scan", label: t("settings.tab.scan"), desc: t("settings.desc.scan"), keywords: t("settings.search.scan"), icon: ScanLine },
  { id: "overrides", label: t("settings.tab.overrides"), desc: t("settings.desc.overrides"), keywords: t("settings.search.overrides"), icon: PenLine },
  { id: "paths", label: t("settings.tab.paths"), desc: t("settings.desc.paths"), keywords: t("settings.search.paths"), icon: FolderCog },
  { id: "appearance", label: t("settings.tab.appearance"), desc: t("settings.desc.appearance"), keywords: t("settings.search.appearance"), icon: Palette },
  { id: "about", label: t("settings.tab.about"), desc: t("settings.desc.about"), keywords: t("settings.search.about"), icon: Info },
];

const SETTINGS_DESTINATIONS: SettingsItem[] = [
  { id: "environment", label: t("ap.check.title"), desc: t("settings.tab.paths"), keywords: t("settings.search.environment"), icon: FolderCog },
  { id: "rules", label: t("rules.title"), desc: t("classify.tab.about"), keywords: t("settings.search.rules"), icon: ScanLine },
  { id: "logs", label: t("paths.logs.title"), desc: t("paths.logs.open"), keywords: t("settings.search.logs"), icon: FolderCog },
  { id: "build", label: t("settings.search.buildLabel"), desc: t("sidebar.nav.buildHint"), keywords: t("settings.search.build"), icon: Server },
];

const normalizeQuery = (value: string) => value.normalize("NFKC").toLowerCase().trim();
const SETTINGS_SEARCH = [...SETTINGS_DESTINATIONS, ...SETTINGS_NAV].map((item) => ({
  item, text: normalizeQuery(`${item.label} ${item.desc} ${item.keywords}`),
}));

export function Sidebar() {
  const module = useApp((s) => s.module);
  const setModule = useApp((s) => s.setModule);
  const setSettingsTab = useApp((s) => s.setSettingsTab);
  const settingsTab = useApp((s) => s.settingsTab);
  const settingsSection = useApp((s) => s.settingsTarget?.section);
  const goToSettingsSection = useApp((s) => s.goToSettingsSection);
  const returnModule = useApp((s) => s.settingsReturnModule);
  const unresolved = useApp((s) => s.result?.summary.unresolved ?? 0);
  const overrideCount = useApp((s) => s.config?.overrides.length ?? 0);
  const reduce = useReducedMotion();

  const inSettings = module === "settings";
  const sidebar = useRef<HTMLElement>(null);
  const transferFocus = useRef(false);

  function pickModule(next: Module) {
    if (next !== module && (inSettings || next === "settings")) transferFocus.current = true;
    setModule(next);
  }

  useLayoutEffect(() => {
    if (!transferFocus.current) return;
    const selector = inSettings ? 'input[type="search"]' : '[data-nav-active="true"]';
    sidebar.current?.querySelector<HTMLElement>(selector)?.focus();
    transferFocus.current = false;
  }, [inSettings]);

  /*
   * 主导航的选中竖线：与设置导航同一套「单元素 + 测量」做法。
   *
   * ⚠ 为什么不用 layoutId：同为平级按钮，看似可以，但模块导航与
   * 设置导航是**二选一渲染**的两套列表。当用户在两者之间切换时，
   * 同一个 layoutId 会在两套完全不同的容器之间做 crossfade，
   * 屏幕上会短暂出现一条乱窜的紫线（甚至两条）。
   *
   * 现在各自测各自的，互不影响，且任何时刻只有一条。
   */
  const 导航 = useRef<HTMLElement | null>(null);
  const [指示器, set指示器] = useState<{ top: number; height: number } | null>(null);

  useLayoutEffect(() => {
    if (inSettings) {
      set指示器(null);
      return;
    }

    const 量 = () => {
      const root = 导航.current;
      if (!root) return;
      const 活动 = root.querySelector<HTMLElement>('[data-nav-active="true"]');
      if (!活动) {
        set指示器(null);
        return;
      }
      const bounds = indicatorGeometry(root, 活动);
      set指示器({
        top: bounds.top + (bounds.height - 16) / 2,
        height: 16,
      });
    };

    量();

    if (typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(量);
    if (导航.current) {
      ro.observe(导航.current);
      const group = 导航.current.querySelector(".button-group-surface");
      if (group) ro.observe(group);
    }
    return () => ro.disconnect();
  }, [module, inSettings, unresolved]);

  return (
    <aside
      /*
       * 宽度来自 CSS 变量：`.app-shell` 定义 `--sidebar-w`（默认 200），
       * 窄窗口断点把它改成 176。这里给 200px 兜底——
       * 变量缺失时（例如组件被单独渲染）不能塌成 0 宽。
       *
       * ⚠ 本轮**去掉了 `border-r border-line`**。
       * 那条右侧硬分割线是「网页后台感」的主要来源之一：它把窗口切成
       * 左右两块硬边矩形。现在侧栏与内容区靠底色差异（chrome 比卡片深）
       * 与留白区分，边界是一条**看不见的线**。
       */
      ref={sidebar}
      className="app-navigation surface-chrome flex w-[var(--sidebar-w,200px)] shrink-0 flex-col"
    >
      {inSettings ? (
        <SettingsNav
          current={settingsTab}
          section={settingsSection}
          onPick={(id) => {
            if (id === "build") pickModule("build");
            else if (id === "rules" || id === "environment" || id === "logs") goToSettingsSection(id);
            else setSettingsTab(id);
          }}
          onBack={() => pickModule(returnModule)}
          overrideCount={overrideCount}
        />
      ) : (
        <nav ref={导航} className="relative flex flex-col gap-0.5 px-2 pt-2" aria-label={t("launcher.navigation")}>
          <p aria-hidden="true" className="workspace-nav-label">{t("launcher.navigation")}</p>
          {指示器 && (
            <motion.span
              aria-hidden
              className="nav-position-marker pointer-events-none absolute left-2 w-[3px] rounded-r-full bg-brand"
              initial={false}
              style={{ height: 指示器.height }}
              animate={{ y: 指示器.top }}
              transition={
                reduce
                  ? { duration: 0 }
                  : 导航过渡
              }
            />
          )}
          <div className="app-module-nav button-group-surface">
              {NAV_ITEMS.map(({ id, label, icon: Icon, hint }) => {
                const active = module === id;
                const pendingDescription = id === "classify" && unresolved > 0
                  ? t("results.check.partUnresolved", { count: unresolved })
                  : undefined;
                return (
                  <button
                    key={id}
                    type="button"
                    data-module={id}
                    onClick={() => pickModule(id)}
                    title={hint}
                    aria-description={pendingDescription}
                    /*
                     * `aria-current="page"` 让屏幕阅读器也能说出「当前在这一页」。
                     * 只靠底色与竖线，视觉用户能看出选中，非视觉用户完全无从得知。
                     */
                    aria-current={active ? "page" : undefined}
                    /* 供外层那条唯一的竖线定位（见 Sidebar 顶部的测量逻辑） */
                    data-nav-active={active ? "true" : undefined}
                    /*
                     * ── 选中态：左侧 3px 主色竖线 + 极淡底色 ──
                     * 原来是「整块实色填充 + 内高光」（`bg-brand-soft`），
                     * 一整条色块在侧栏里像一块被涂掉的矩形，与「去容器化」相悖。
                     * 现在底色只到 `bg-faint`（white/6），选中主要靠左侧那条竖线表达。
                     *
                     * 悬浮态同理：`hover:bg-faint`，只微亮一档，不做整块变色。
                     */
                    className={clsx(
                      "group relative flex h-9 w-full items-center gap-2.5 rounded-[var(--radius-control)] px-2.5",
                      "text-body font-medium transition-colors duration-150",
                      active
                        ? "bg-faint text-ink"
                        : "text-ink-muted hover:bg-faint hover:text-ink",
                    )}
                  >
                    {/*
                      选中竖线由**外层 nav 上那一条**统一绘制，这里不再各画一条。
                      ⚠ 早先这里挂的是 `motion.span` + `layoutId`，想让它在项之间
                      滑动；但模块导航与设置导航是二选一渲染的两套列表，
                      同名 layoutId 会在两者之间做 crossfade，屏幕上会短暂
                      出现乱窜的紫线（实测）。改成测量定位后，任何时刻只有一条。
                    */}
                    {/*
                      选中时图标也变主色：竖线只在左边缘，扫视时容易漏，
                      图标同色之后整条导航项的「归属」一眼可见。
                      尺寸取 14（工具栏档）——侧栏项本身就是一行工具栏。
                    */}
                    <Icon
                      size={14}
                      strokeWidth={2}
                      aria-hidden
                      className={
                        active ? "shrink-0 text-brand" : "shrink-0 text-current"
                      }
                    />
                    <span className="min-w-0 flex-1 truncate text-left">{label}</span>

                    {pendingDescription && (
                      <span
                        aria-hidden="true"
                        className="inline-flex h-5 min-w-5 shrink-0 items-center justify-center rounded-full bg-unsure/15 px-1 text-micro leading-none font-semibold whitespace-nowrap text-unsure tabular-nums"
                        title={pendingDescription}
                      >
                        {unresolved}
                      </span>
                    )}
                  </button>
                );
              })}
          </div>
        </nav>
      )}

    </aside>
  );
}

/* ───────────────────────── 设置分区导航 ───────────────────────── */

function SettingsNav({
  current,
  section,
  onPick,
  onBack,
  overrideCount,
}: {
  current: SettingsTab;
  section?: SettingsSection;
  onPick: (id: SettingsItem["id"]) => void;
  onBack: () => void;
  overrideCount: number;
}) {
  const [query, setQuery] = useState("");
  const reduce = useReducedMotion();
  const 导航 = useRef<HTMLElement | null>(null);
  const search = useRef<HTMLInputElement>(null);

  const q = normalizeQuery(query);
  const matched = useMemo(() => {
    if (!q) return SETTINGS_NAV;
    const terms = q.split(/\s+/);
    return SETTINGS_SEARCH.filter(({ text }) => terms.every((part) => text.includes(part))).map(({ item }) => item);
  }, [q]);

  function clearSearch() {
    setQuery("");
    search.current?.focus();
  }

  function handleSearchKeys(event: KeyboardEvent<HTMLElement>) {
    if (event.nativeEvent.isComposing || event.keyCode === 229 || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
    if (event.key === "Escape" && query) {
      event.preventDefault();
      clearSearch();
      return;
    }
    if (!q) return;
    const buttons = Array.from(导航.current?.querySelectorAll<HTMLButtonElement>("[data-settings-result]") ?? []);
    if (event.key === "Enter" && event.target === search.current && buttons[0]) {
      event.preventDefault();
      buttons[0].focus();
      if (matched.length === 1 && matched[0]?.id !== "build") buttons[0].click();
      return;
    }
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
    const index = buttons.findIndex((button) => button === event.target);
    if (index < 0 && (event.target !== search.current || event.key !== "ArrowDown")) return;
    const target = event.key === "ArrowDown" ? buttons[index + 1] : buttons[index - 1] ?? search.current;
    if (!target) return;
    event.preventDefault();
    target.focus();
  }

  // 选中竖线的位置相对于可滚动的导航区域。
  const [指示器, set指示器] = useState<{ top: number; height: number } | null>(null);

  useLayoutEffect(() => {
    const 量 = () => {
      const root = 导航.current;
      if (!root) return;
      const 活动 = root.querySelector<HTMLElement>('[data-nav-active="true"]');
      if (!活动) {
        set指示器(null);
        return;
      }
      /*
       * 按钮组可能独立定位，不能直接把 offsetTop 当作 nav 坐标。
       * 统一换算到 nav 的内容坐标，包含滚动补偿并排除边框。
       */
      const bounds = indicatorGeometry(root, 活动);
      set指示器({
        top: bounds.top + (bounds.height - 16) / 2,
        height: 16,
      });
    };

    量();

    // jsdom 没有 ResizeObserver；缺它不该让整个设置页渲染失败
    if (typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(量);
    if (导航.current) {
      ro.observe(导航.current);
      const group = 导航.current.querySelector(".button-group-surface");
      if (group) ro.observe(group);
    }
    return () => ro.disconnect();
  }, [current, section, q]);

  const activeId = q && section && matched.some((item) => item.id === section) ? section : current;

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="px-2 pt-2">
        <button
          type="button"
          onClick={onBack}
          title={t("settings.nav.backHint")}
          className={clsx(
            "group flex h-8 w-full items-center gap-2.5 rounded-[var(--radius-control)] px-2",
            "text-meta font-medium text-ink-muted",
            "transition-colors duration-150 hover:bg-faint hover:text-ink",
          )}
        >
          <ArrowLeft size={12} strokeWidth={2} className="shrink-0" aria-hidden />
          <span className="flex-1 text-left">{t("settings.nav.back")}</span>
        </button>
      </div>

      {/* 设置项列表可独立滚动。 */}
      <nav
        ref={导航}
        className="relative mt-2 min-h-0 flex-1 overflow-y-auto px-2 pb-2"
        aria-label={t("settings.nav.label")}
        onKeyDown={handleSearchKeys}
      >
        {/*
          唯一的选中竖线。在列表**之前**渲染，靠绝对定位贴左。
          ⚠ 必须在 nav 上（而不是每个按钮内），切换时也只有一条。
        */}
        {指示器 && (
          <motion.span
            aria-hidden
            className="nav-position-marker pointer-events-none absolute left-2 w-[3px] rounded-r-full bg-brand"
            initial={false}
            style={{ height: 指示器.height }}
            animate={{ y: 指示器.top }}
            transition={
              reduce
                ? { duration: 0 }
                : 导航过渡
            }
          />
        )}
        <div className="button-group-surface">
          <div className="settings-search-field relative mb-2">
            <Search
              size={12}
              aria-hidden
              className="pointer-events-none absolute top-1/2 left-2 -translate-y-1/2 text-ink-faint"
            />
            <input
              type="search"
              ref={search}
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder={t("settings.nav.search")}
              aria-label={t("settings.nav.search")}
              className={clsx(
                "h-9 w-full rounded-[var(--radius-control)] bg-transparent text-micro text-ink",
                "pl-6.5 pr-8 placeholder:text-ink-faint",
                "transition-colors duration-150 focus:outline-none",
              )}
            />
            {query && (
              <button
                type="button"
                onClick={clearSearch}
                aria-label={t("common.clearSearch")}
                className="absolute top-1/2 right-1 grid size-6 -translate-y-1/2 place-items-center rounded-[var(--radius-control)] text-ink-muted hover:bg-faint-strong hover:text-ink"
              >
                <X size={11} aria-hidden />
              </button>
            )}
          </div>
          {matched.length === 0 ? (
            <p role="status" className="px-2 py-1.5 text-meta text-ink-muted">
              {t("settings.nav.searchEmpty")}
            </p>
          ) : matched.map(({ id, label, desc, icon: Icon }) => {
            const active = activeId === id;
            return (
              <button
                key={id}
                type="button"
                onClick={() => onPick(id)}
                title={desc}
                aria-current={active ? "page" : undefined}
                data-settings-result=""
                data-nav-active={active ? "true" : undefined}
                className={clsx(
                  "group relative flex min-h-8 w-full items-center gap-2.5 rounded-[var(--radius-control)] px-2 py-1",
                  "text-meta font-medium transition-colors duration-150",
                  active ? "bg-faint text-ink" : "text-ink-muted hover:bg-faint hover:text-ink",
                )}
              >
                <Icon size={12} strokeWidth={2} aria-hidden className={active ? "shrink-0 text-brand" : "shrink-0 text-current"} />
                <span className="min-w-0 flex-1 break-words text-left">{label}</span>
                {id === "overrides" && overrideCount > 0 && (
                  <span className="shrink-0 rounded-full bg-faint-strong px-1.5 py-px font-mono text-micro text-ink-faint">
                    {overrideCount}
                  </span>
                )}
              </button>
            );
          })}
        </div>
      </nav>
    </div>
  );
}
