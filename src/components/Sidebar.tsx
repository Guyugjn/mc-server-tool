/**
 * 左侧主导航。
 *
 * 三个模块是平级的独立功能，用竖向列表而不是顶部标签：
 * 点击目标更大，窄窗口下也不会挤成一行。
 *
 * 底部放主题切换与状态摘要——这两样每个模块都要用，
 * 放这里就不用每个页面重复实现。
 *
 * ── 这一版的核心改动：设置模式切换侧栏内容 ──
 * 进入设置模块后，侧栏从「三个模块」换成「设置分区 + 返回入口」，
 * 顶部标签栏因此整条去掉，纵向空间全部留给表单控件。
 *
 * 为什么把分区导航放侧栏而不是继续放顶部：
 * 顶部标签占一整行（36px），而这一行在设置页里**什么也没做**——
 * 它只是把「你在哪一页」再说一遍。侧栏本来就有一整列竖向空间，
 * 把设置分区放进去既不额外占地方，又能一眼看到各分区
 * （顶部标签在 1100px 以下会挤到换行）。
 *
 * ⚠ 设置模式下**品牌与主题切换保留在底部**，只换中间的导航列表。
 * 整条侧栏换掉会让「切进设置」这件事看起来像换了个程序。
 *
 * ── 历史改动（保留说明）──
 * 1. 宽度走 `--sidebar-w` 变量（默认 200，窄窗口 176 由 CSS 断点改）；
 * 2. 导航项带 `aria-current="page"`；
 * 3. 选中项的**图标与文字同时变主色**，左侧竖线保留；
 * 4. 待确认数量改成**带文字的徽章**——只有一个数字时，
 *    用户不知道它在数什么；
 * 5. 底部摘要改成明确的状态区（「上次扫描 / 128 个模组 · 12 个待确认」）；
 * 6. **品牌区搬到标题栏**。窗口改成无边框之后，标题栏是应用自己的，
 *    品牌（图标 + 名称 + 版本）放那里最自然；侧栏再放一遍会让同一屏
 *    出现两个 Logo，视线没有落点。侧栏因此直接从窗口顶端开始。
 */

import { useLayoutEffect, useMemo, useRef, useState } from "react";
import clsx from "clsx";
import { motion, useReducedMotion } from "motion/react";
import {
  ArrowLeft,
  Database,
  FileCode2,
  FolderCog,
  Hammer,
  ListFilter,
  Palette,
  PenLine,
  ScanLine,
  Search,
  Settings2,
  X,
} from "lucide-react";
import type { LucideIcon } from "lucide-react";
import { useApp, type Module, type SettingsTab } from "../store/app";
import { IconButton } from "./ui";
import { t } from "../i18n";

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
  { id: "classify", label: t("sidebar.nav.classify"), icon: ListFilter, hint: t("sidebar.nav.classifyHint") },
  { id: "build", label: t("sidebar.nav.build"), icon: Hammer, hint: t("sidebar.nav.buildHint") },
  { id: "settings", label: t("sidebar.nav.settings"), icon: Settings2, hint: t("sidebar.nav.settingsHint") },
];

/**
 * 设置分区导航项。
 *
 * 顺序与 `SettingsTab` 的类型声明一致。
 *
 * `desc` 是搜索用的长描述：用户记得的是「缓存」「Java」这类词，
 * 不是「扫描行为」这个标签名。搜索同时匹配 label 与 desc。
 */
const SETTINGS_NAV: {
  id: SettingsTab;
  label: string;
  desc: string;
  icon: LucideIcon;
}[] = [
  { id: "sources", label: t("settings.tab.sources"), desc: t("settings.desc.sources"), icon: Database },
  { id: "scan", label: t("settings.tab.scan"), desc: t("settings.desc.scan"), icon: ScanLine },
  { id: "overrides", label: t("settings.tab.overrides"), desc: t("settings.desc.overrides"), icon: PenLine },
  { id: "rules", label: t("settings.tab.rules"), desc: t("settings.desc.rules"), icon: FileCode2 },
  { id: "paths", label: t("settings.tab.paths"), desc: t("settings.desc.paths"), icon: FolderCog },
  { id: "appearance", label: t("settings.tab.appearance"), desc: t("settings.desc.appearance"), icon: Palette },
];

export function Sidebar() {
  const module = useApp((s) => s.module);
  const setModule = useApp((s) => s.setModule);
  const setSettingsTab = useApp((s) => s.setSettingsTab);
  const settingsTab = useApp((s) => s.settingsTab);
  const result = useApp((s) => s.result);
  const config = useApp((s) => s.config);
  const reduce = useReducedMotion();

  const total = result?.summary.total ?? 0;
  const unresolved = result?.summary.unresolved ?? 0;
  const overrideCount = config?.overrides.length ?? 0;

  const inSettings = module === "settings";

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
      set指示器({
        top: 活动.offsetTop + (活动.offsetHeight - 16) / 2,
        height: 16,
      });
    };

    量();

    if (typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(量);
    if (导航.current) ro.observe(导航.current);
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
      className="app-navigation surface-chrome flex w-[var(--sidebar-w,200px)] shrink-0 flex-col"
    >
      {inSettings ? (
        <SettingsNav
          current={settingsTab}
          onPick={setSettingsTab}
          onBack={() => setModule("classify")}
          overrideCount={overrideCount}
        />
      ) : (
        <nav ref={导航} className="relative flex flex-col gap-0.5 px-2 pt-3">
          {指示器 && (
            <motion.span
              aria-hidden
              className="pointer-events-none absolute left-2 w-[3px] rounded-r-full bg-brand"
              initial={false}
              animate={{ top: 指示器.top, height: 指示器.height }}
              transition={
                reduce
                  ? { duration: 0 }
                  : { type: "spring", stiffness: 520, damping: 40, mass: 0.6 }
              }
            />
          )}
          <div className="button-group-surface">
              {NAV_ITEMS.map(({ id, label, icon: Icon, hint }) => {
                const active = module === id;
                return (
                  <button
                    key={id}
                    type="button"
                    onClick={() => setModule(id)}
                    title={hint}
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
                      className={
                        active ? "shrink-0 text-brand" : "shrink-0 text-current"
                      }
                    />
                    <span className="flex-1 text-left">{label}</span>

                    {/*
                      待确认数量：**带文字**的胶囊徽章。
                      原先只有一个数字，用户不知道在数什么（是模组数？错误数？）；
                      而且数字用 monospace 小号灰字，读起来像次要信息。
                    */}
                    {id === "classify" && unresolved > 0 && (
                      <span
                        className="shrink-0 rounded-full bg-unsure/15 px-1.5 py-px text-micro font-medium whitespace-nowrap text-unsure"
                        title={t("results.stat.unresolved")}
                      >
                        {t("results.check.partUnresolved", { count: unresolved })}
                      </span>
                    )}
                  </button>
                );
              })}
          </div>
        </nav>
      )}

      {/* 设置导航独占剩余空间，主导航使用弹性占位。 */}
      {!inSettings && <div className="flex-1" />}

      {!inSettings && (
        <div className="px-3 pb-2">
          <p className="mb-1 px-0.5 text-micro font-medium text-ink-faint">
            {t("settings.group.ui")}
          </p>
          <IconButton
            className="appearance-shortcut"
            icon={<Palette size={14} />}
            label={t("sidebar.openAppearance")}
            size="sm"
            onClick={() => {
              setSettingsTab("appearance");
              setModule("settings");
            }}
          />
        </div>
      )}

      {/*
        ⚠ 设置模式下**不渲染**这块状态区。
        理由：设置页里「上次扫描 / 待确认」与当前正在做的事无关，
        而它固定占掉约 60px（`py-3` + 两行 micro 文字）——
        为设置分区留出更多空间。
        退出设置后它会回来，信息一点没丢。
      */}
      {!inSettings && (
        <div className="px-3.5 py-3">
          {result ? (
            <>
              <p
                className="truncate text-micro text-ink-faint"
                title={t("sidebar.status.scanned", { count: total })}
              >
                {t("sidebar.status.scanned", { count: total })}
              </p>
              {unresolved > 0 && (
                <p className="mt-0.5 truncate text-micro font-medium text-unsure">
                  {t("results.check.partUnresolved", { count: unresolved })}
                </p>
              )}
            </>
          ) : (
            <p className="truncate text-micro text-ink-faint">
              {t("sidebar.status.never")}
            </p>
          )}
        </div>
      )}
    </aside>
  );
}

/* ───────────────────────── 设置分区导航 ───────────────────────── */

/** 设置导航支持返回、按名称与说明搜索，以及空结果提示。 */
function SettingsNav({
  current,
  onPick,
  onBack,
  overrideCount,
}: {
  current: SettingsTab;
  onPick: (t: SettingsTab) => void;
  onBack: () => void;
  overrideCount: number;
}) {
  const [query, setQuery] = useState("");
  const reduce = useReducedMotion();
  const 导航 = useRef<HTMLElement | null>(null);

  const q = query.trim().toLowerCase();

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
       * 用相对 nav 的偏移而不是屏幕坐标：nav 自己会滚动，
       * 用 getBoundingClientRect 相减的话滚动后会算进 scrollTop，
       * 竖线会跟着往下漂。
       */
      set指示器({
        top: 活动.offsetTop + (活动.offsetHeight - 16) / 2,
        height: 16,
      });
    };

    量();

    // jsdom 没有 ResizeObserver；缺它不该让整个设置页渲染失败
    if (typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(量);
    if (导航.current) ro.observe(导航.current);
    return () => ro.disconnect();
    // 搜索过滤会改变列表高度与顺序，所以 q 也在依赖里
  }, [current, q]);

  const matched = useMemo(() => {
    if (!q) return SETTINGS_NAV;
    return SETTINGS_NAV.filter(
      (item) =>
        item.label.toLowerCase().includes(q) ||
        item.desc.toLowerCase().includes(q),
    );
  }, [q]);


  return (
    <div className="flex min-h-0 flex-1 flex-col">
      {/* 返回入口。高度从 h-9 收到 h-8：它与下面的分区列表同属导航，
          视觉上不该比导航项更重 */}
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
          <ArrowLeft size={12} strokeWidth={2} className="shrink-0" />
          <span className="flex-1 text-left">{t("settings.nav.back")}</span>
        </button>
      </div>

      {/* 分区标题与搜索合成一行。
          ⚠ 原来「设置分区」标题独占一行（约 22px），而它下面的搜索框
          已经用 placeholder「搜索设置…」表达了同一件事——两行说的是
          同一个意思。合并后省下 22px，这是让设置分区在小窗口里
          一屏放下所需空间的一部分。 */}
      <div className="mt-2 px-2">
        <div className="relative">
          <Search
            size={12}
            aria-hidden
            className="pointer-events-none absolute top-1/2 left-2 -translate-y-1/2 text-ink-faint"
          />
          <input
            type="search"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder={t("settings.nav.search")}
            aria-label={t("settings.nav.search")}
            className={clsx(
              /*
               * ⚠ 与 `Input` 组件同一套表面语言：极淡白底 + 内描边。
               * 原来写的是 `border border-line bg-surface/60`——
               * `bg-surface` 在玻璃模式下是**主面板色**，与侧栏的
               * `chrome-tint` 又不同，于是这个搜索框是侧栏里唯一
               * 一块第三种颜色的方形区域，看起来像贴上去的。
               */
              "h-7 w-full rounded-[var(--radius-control)] bg-faint text-micro text-ink",
              "pl-6.5 pr-6 shadow-[inset_0_0_0_1px_var(--color-line)]",
              "placeholder:text-ink-faint",
              "transition-colors duration-150",
              "hover:bg-faint-strong hover:shadow-[inset_0_0_0_1px_var(--color-line-strong)]",
              "focus:bg-faint-strong focus:shadow-[inset_0_0_0_1px_var(--color-primary)] focus:outline-none",
            )}
          />
          {query && (
            <button
              type="button"
              onClick={() => setQuery("")}
              aria-label={t("common.clearSearch")}
              className="absolute top-1/2 right-1 -translate-y-1/2 rounded-[4px] p-0.5 text-ink-faint hover:text-ink"
            >
              <X size={11} />
            </button>
          )}
        </div>
      </div>

      {/* 设置项列表可独立滚动。 */}
      <nav
        ref={导航}
        className="relative mt-1.5 min-h-0 flex-1 overflow-y-auto px-2 pb-2"
      >
        {/*
          唯一的选中竖线。在列表**之前**渲染，靠绝对定位贴左。
          ⚠ 必须在 nav 上（而不是每个按钮内），切换时也只有一条。
        */}
        {指示器 && (
          <motion.span
            aria-hidden
            className="pointer-events-none absolute left-2 w-[3px] rounded-r-full bg-brand"
            initial={false}
            animate={{ top: 指示器.top, height: 指示器.height }}
            transition={
              reduce
                ? { duration: 0 }
                : { type: "spring", stiffness: 520, damping: 40, mass: 0.6 }
            }
          />
        )}
        {matched.length === 0 ? (
          <p className="px-1.5 py-2 text-micro text-ink-faint">
            {t("settings.nav.searchEmpty")}
          </p>
        ) : (
          <div className="button-group-surface">
              {matched.map(({ id, label, desc, icon: Icon }) => {
                const active = current === id;
                return (
                  <button
                    key={id}
                    type="button"
                    onClick={() => onPick(id)}
                    title={desc}
                    aria-current={active ? "page" : undefined}
                    /* 供外层那条唯一的竖线定位（见 SettingsNav 顶部的测量逻辑） */
                    data-nav-active={active ? "true" : undefined}
                    /*
                     * 与主导航同一套选中态：左侧 3px 竖线 + 极淡底色。
                     * 原来是 `bg-brand-soft`（整块主色填充）——一列七项里
                     * 有一项被涂成紫色块，在侧栏里非常抢眼，也破坏了
                     * 「同一屏只有一条导航」的一致性。
                     */
                    className={clsx(
                      "group relative flex h-8 w-full items-center gap-2.5 rounded-[var(--radius-control)] px-2",
                      "text-meta font-medium transition-colors duration-150",
                      active
                        ? "bg-faint text-ink"
                        : "text-ink-muted hover:bg-faint hover:text-ink",
                    )}
                  >
                    <Icon
                      size={12}
                      strokeWidth={2}
                      className={active ? "shrink-0 text-brand" : "shrink-0 text-current"}
                    />
                    <span className="flex-1 truncate text-left">{label}</span>

                    {/* 改判记录数量：与模块导航里的待确认徽章同一套语言 */}
                    {id === "overrides" && overrideCount > 0 && (
                      <span className="shrink-0 rounded-full bg-faint-strong px-1.5 py-px font-mono text-micro text-ink-faint">
                        {overrideCount}
                      </span>
                    )}
                  </button>
                );
              })}
          </div>
        )}
      </nav>
    </div>
  );
}
