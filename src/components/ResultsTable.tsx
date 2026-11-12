/**
 * 分类结果表。
 *
 * 这是整个程序最重要的界面。设计取向：
 * - 高密度：一屏尽量多看到几个模组，桌面工具不是移动端
 * - 每行带「依据」：不只要结论，还要能一眼看到为什么
 * - 分歧行加标记：来源互相矛盾比单纯的待确认更值得人看
 * - 展开详情：需要深挖时再展开，不干扰扫描
 * - 扫描中逐行填充：每判定完一个就出现一行，用户能看着进度推进
 *
 * ── 键盘可操作（第 9.7.3 / 11 节） ──
 *
 * 展开动作放在**首列的独立按钮**里，不给 `<tr>` 加 `tabIndex`：
 * 整行可聚焦会让行内的链接与行展开争夺 Enter 语义，而给整行加
 * `role="button"` 又会让表格失去 `row` 语义、屏幕阅读器无法播报列结构。
 * 整行点击保留给鼠标用户（现有习惯），行内可交互元素自己 `stopPropagation`。
 */

import clsx from "clsx";
import { motion, useReducedMotion } from "motion/react";
import { useVirtualizer } from "@tanstack/react-virtual";
import {
  AlertTriangle,
  Check,
  ChevronRight,
  Copy,
  ExternalLink,
  FileText,
  FolderOpen,
  Hammer,
  RefreshCw,
  Search,
  Settings2,
  X,
} from "lucide-react";
import {
  memo,
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import {
  Badge,
  Button,
  Callout,
  ConfidenceTag,
  EmptyState,
  Input,
  KV,
  Textarea,
} from "./ui";
import {
  SIDE_META,
  loaderLabel,
  needsAttention,
  primaryEvidence,
  type Evidence,
  type ModProfile,
  type SideRequirement,
} from "../lib/types";
import { filterProfiles, useApp, type SideFilter } from "../store/app";
import * as api from "../lib/bridge";
import { IN_TAURI } from "../lib/bridge";
import { t } from "../i18n";
import { formatSize } from "../lib/units";
import { 时长, 缓动 } from "../lib/motion";

const NAME_COLLATOR = new Intl.Collator("zh-CN");

const FILTERS: { id: SideFilter; label: string }[] = [
  { id: "all", label: t("table.filter.all") },
  { id: "both-sides", label: t("table.filter.both") },
  { id: "display-only", label: t("table.filter.client") },
  { id: "unresolved", label: t("table.filter.unresolved") },
];

/**
 * 结果表。
 *
 * `attentionOnly`（只看需要检查）由结果页持有并传入：异常汇总条在页面上方、
 * 表格在下方，两处必须操作同一个开关。它**不是**第四种 `SideFilter`，
 * 而是叠加在筛选之上的本地视图（不改 store 的类型）。
 */
export function ResultsTable({
  attentionOnly = false,
  onAttentionOnlyChange,
}: {
  attentionOnly?: boolean;
  onAttentionOnlyChange?: (value: boolean) => void;
}) {
  const result = useApp((s) => s.result);
  const live = useApp((s) => s.live);
  const scanning = useApp((s) => s.scanning);
  const filter = useApp((s) => s.filter);
  const setFilter = useApp((s) => s.setFilter);
  const search = useApp((s) => s.search);
  const setSearch = useApp((s) => s.setSearch);
  const inspectingId = useApp((s) => s.inspectingId);
  const config = useApp((s) => s.config);
  const recheckPending = useApp((s) => s.recheckPending);

  const searchId = useId();

  /**
   * 滚动容器。虚拟滚动要拿它的可视高度与滚动位置。
   *
   * 用 `useRef` 而不是 `document.querySelector`：这个组件在设置页里也可能
   * 出现第二份（如改判页的候选列表），按类名查找会抓错元素。
   */
  const bodyRef = useRef<HTMLDivElement | null>(null);

  /**
   * 展开/收起。
   *
   * 用 `getState()` 读当前选中项而不是依赖 `inspectingId` 闭包：
   * 依赖它会让这个回调在每次选中变化时重建，`Row` 的 memo 随之全线失效
   * （几百行、每次选择都全量重渲染）。改成读快照后回调恒等，
   * 只有 `active` 真变了的那两行会重渲染。
   */
  const toggleInspect = useCallback((id: string) => {
    const { inspectingId: current, inspect } = useApp.getState();
    inspect(id === current ? null : id);
  }, []);

  // 扫描中看 live，结束后看 result。两者内容一致，但 live 是逐步填的。
  //
  // 这里必须 memo：`live.filter(Boolean)` 在渲染体里每渲染一次就是一个
  // 新数组引用，直接塞进下面 `useMemo` 的依赖数组会让它**永远失效**——
  // 后端每推一条 `scan-row`（几百个模组就是几百次）都会触发全量重算。
  const source = useMemo(
    () => (scanning ? live.filter(Boolean) : (result?.profiles ?? live.filter(Boolean))),
    [scanning, live, result],
  );

  const query = search.trim();

  // 先按分类与搜索词过滤（与 store 的筛选口径完全一致），再叠加「只看需要检查」。
  const rows = useMemo(() => {
    const list = filterProfiles(source, filter, search);
    const scoped = attentionOnly ? list.filter(needsAttention) : list;
    // 扫描期保留源索引顺序，避免每条事件重排全表；结束后才进行分类与中文名称排序。
    return scanning ? scoped : [...scoped].sort(byRequirementThenName);
  }, [source, filter, search, attentionOnly, scanning]);

  // 统计基于当前列表，而不是最终汇总——扫描中数字也要实时变
  const counts = useMemo(() => {
    let both = 0;
    let client = 0;
    let unresolved = 0;
    for (const p of source) {
      switch (p.verdict.requirement) {
        case "both-sides":
          both += 1;
          break;
        case "display-only":
          client += 1;
          break;
        case "unresolved":
          unresolved += 1;
          break;
      }
    }
    return { all: source.length, "both-sides": both, "display-only": client, unresolved };
  }, [source]);

  const density = config?.ui.density ?? "comfortable";
  /*
   * 行高：**压缩**。
   * 原来是 9px / 5px（comfortable / compact），一屏只能看到十来行；
   * 桌面工具的核心价值是「一屏尽量多看到几个模组」，所以整体再收一档：
   * comfortable 7px、compact 4px。字号不变，只改留白。
   */
  const rowPy = density === "compact" ? "py-1" : "py-[7px]";

  // 虚拟滚动。行数少时返回 null，表格走原路径。
  const windowed = useVirtualRows(bodyRef, rows, density);

  /*
   * 把「滚到第 N 行」的能力交给键盘导航。
   *
   * ⚠ 虚拟化之后，窗口外的行**根本不在 DOM 里**。键盘导航原来是靠
   * `querySelectorAll("[data-expand-for]")` 找目标行再 `scrollIntoView`，
   * 于是超过 120 行时：选中项继续往下走，表格却一动不动——
   * 详情面板弹的是屏幕上看不见的那一条。用户会以为「按 ↓ 没反应」，
   * 实际上选中已经跑到几百行之外了。
   *
   * ⚠ 用 `useRef` 而不是 `useCallback`：这个回调只被键盘事件调用，
   * 不需要参与 React 的依赖比较；而 `useCallback` 会引入一个新的
   * 依赖项，进而改变 `useTableKeyboard` 的 effect 重挂次数。
   * 这里多一个 effect 重挂就会多挂一个 keydown 监听器——
   * 表现为「按一次 ↓ 选中项走两格」。用 ref 就不存在这个问题。
   */
  const scrollToRowRef = useRef<(index: number) => void>(() => {});
  scrollToRowRef.current = (index: number) => {
    const box = bodyRef.current;
    if (!box) return;
    if (windowed) {
      windowed.scrollToRow(index);
      return;
    }
    const rowH = estimateRowHeight(density);
    // 让目标行落在视口中部偏上，而不是紧贴边缘
    const target = Math.max(0, index * rowH - box.clientHeight / 3);

    /*
     * ⚠ `scrollTo` 不是所有环境都有：jsdom（测试）只实现了
     * `scrollTop` 赋值，没有这个方法。直接调会抛 TypeError，
     * 而这段跑在键盘事件里，抛出去就是「按 ↓ 选中了但控制台报错」。
     * 真实 WebView2 一定有，所以两条路都要能走。
     */
    if (typeof box.scrollTo === "function") {
      box.scrollTo({ top: target, behavior: "auto" });
    } else {
      box.scrollTop = target;
    }
  };

  /** 当前按钮该用的筛选名（「只看需要检查」是叠加开关，优先显示） */
  const filterLabel = attentionOnly
    ? t("results.check.only")
    : (FILTERS.find((f) => f.id === filter)?.label ?? t("table.filter.all"));

  /**
   * 可见数量。
   *
   * **筛选与搜索是叠加关系，但必须分开说。**
   *
   * 原先只有一条「已叠加「X」筛选与搜索词」，纯点筛选（一个搜索字都没输）
   * 时也会显示「与搜索词」，用户会以为自己输过什么、或者以为还留着一笔
   * 没清掉的搜索。这是实机点验时发现的文案与事实不符——
   * 正好属于文档第 11 节点名要避免的那类误导。
   *
   * 现在三种情况各说各的：
   * - 只有筛选 → 「已叠加「待确认」筛选」
   * - 只有搜索 → 「已叠加搜索词」
   * - 两者都有 → 「已叠加「待确认」筛选与搜索词」
   * - 都没有 → 只报数字
   */
  const hasFilter = filter !== "all" || attentionOnly;
  const hasQuery = query.length > 0;

  const visibleLabel = (() => {
    const shown = rows.length;
    const total = source.length;

    if (hasQuery && hasFilter) {
      return t("results.visibleCountFiltered", {
        shown,
        total,
        filter: filterLabel,
      });
    }
    if (hasQuery) {
      return t("results.visibleCountSearchOnly", { shown, total });
    }
    if (hasFilter) {
      return t("results.visibleCountFilterOnly", {
        shown,
        total,
        filter: filterLabel,
      });
    }
    return t("results.visibleCount", { shown, total });
  })();

  const pendingCount = counts.unresolved;

  function clearAll() {
    setSearch("");
    setFilter("all");
    onAttentionOnlyChange?.(false);
  }

  // 扫描刚开始、还没有任何行时不显示「没有匹配」——那时确实什么都还没到
  const waitingFirstRows = scanning && source.length === 0;

  // 键盘导航：Ctrl+F 聚焦搜索、↑↓ 移动选中行、Home/End 跳首尾
  useTableKeyboard(rows, searchId, scrollToRowRef, bodyRef);

  return (
    <div className="results-table flex min-h-0 min-w-0 flex-1 flex-col">
      {/*
        ── 筛选工具栏：拆成左右两部分，**不带背景容器** ──
        左边是 Tabs（选中项下方主色下划线、取消背景块），右边是搜索框。
        整条工具栏直接悬浮在表格上方，底部一条发丝线，不再套一个带底色的盒子。

        ⚠ `.toolbar-row` 在窄档（<1100）会自动换行，并把搜索推到整行；
        `.search-field` 负责搜索框的宽度。两处都不要再写 `w-*` 覆盖。
      */}
      {/*
        ── 筛选工具栏：一行装下 Tabs + 可见计数 + 搜索 ──
        ⚠ 第十九轮：原来这里是「工具栏」+「可见数量行」两层，
        实测在 1024 宽下浪费掉 58px：
          1. `.toolbar-row` 在 <1100 时 `flex-wrap: wrap`，把搜索框推到整行，
             而 Tab 只占 288px，右侧约 500px 是空白 —— 白耗 37px；
          2. 「当前显示 9 / 9」又单独占一行（21px），
             而它与统计卡的「总数 9」说的是同一个数字。
        现在：Tabs 在左、可见计数居中、搜索在右，同一行；
        `.toolbar-row` 的窄档换行规则改成「只在真的放不下时才换」。
        可见计数改成 `text-micro` 的弱化文字，它只是核对用的次要信息。
      */}
      {!scanning && result?.warnings && result.warnings.length > 0 && (
        <div role="status" className="shrink-0 px-4 py-2">
          <Callout tone="warning" icon={<AlertTriangle size={12} />}>
            <p className="font-medium">{t("results.scanWarnings")}</p>
            <ul className="list-inside list-disc break-words">
              {result.warnings.map((warning, index) => <li key={index}>{warning}</li>)}
            </ul>
          </Callout>
        </div>
      )}
      <div className="toolbar-row shrink-0 border-b border-hairline px-4 py-2">
        <div role="tablist" className="button-group-surface flex shrink-0 gap-0.5">
          {FILTERS.map((f) => {
            const active = filter === f.id;
            return (
              <button
                key={f.id}
                type="button"
                role="tab"
                aria-selected={active}
                onClick={() => setFilter(f.id)}
                className={clsx(
                  "relative flex h-7 items-center gap-1.5 px-2 text-meta font-medium transition-colors duration-150",
                  active ? "text-ink" : "text-ink-muted hover:text-ink",
                )}
              >
                {f.label}
                <span
                  className={clsx(
                    "font-mono text-micro tabular-nums",
                    active ? "text-ink-muted" : "text-ink-faint",
                  )}
                >
                  {counts[f.id]}
                </span>
                {/*
                  选中态：**只有下划线**，不再有背景块。
                  原来选中项带 `bg-surface-hover` 实色块 + 下划线，
                  一行四个 tab 里有一个被涂成灰块，像按下的按钮。
                */}
                <span
                  aria-hidden
                  className={clsx(
                    "absolute inset-x-1 bottom-0 h-[2px] rounded-t-full bg-brand",
                    "transition-opacity duration-200",
                    active ? "opacity-100" : "opacity-0",
                  )}
                />
              </button>
            );
          })}
        </div>

        {/* 可见计数：次要信息，弱化成 micro 灰字，居中吸收剩余空间。
            原来它独占一整行，而数字与统计卡的「总数」重复。
            `truncate` + `min-w-0` 让它在极窄时先被压缩，不挤走搜索框。 */}
        <p className="mx-1 min-w-0 flex-1 truncate text-right text-micro text-ink-faint tabular-nums">
          {visibleLabel}
        </p>

        {filter === "unresolved" && (
          <Button
            size="sm"
            variant="ghost"
            icon={<RefreshCw size={12} />}
            disabled={pendingCount === 0 || scanning}
            disabledReason={
              pendingCount === 0
                ? t("results.recheckPendingEmpty")
                : t("results.recheckPendingHint")
            }
            title={t("results.recheckPendingHint")}
            onClick={() => void recheckPending()}
          >
            {t("results.recheckPending", { count: pendingCount })}
          </Button>
        )}

        {/* 搜索框宽度交给 CSS 的 `.search-field`：
            ≥1280 固定 240、1100–1279 弹性 clamp(160,22vw,240)、<1100 弹性不换行。
            ⚠ 不要再加 `w-*` 工具类覆盖它。 */}
        <div className="search-field shrink-0">
          <Input
            id={searchId}
            dense
            ghost
            leading={<Search size={12} />}
            value={search}
            onChange={(e) => setSearch(e.target.value)}
            placeholder={t("table.searchPlaceholder")}
            title={t("table.searchHint")}
            aria-label={t("table.searchPlaceholder")}
            // 有清除按钮时把右侧内边距让出来，否则长文本会跑到按钮底下
            className={query.length > 0 ? "pr-9" : undefined}
            trailing={
              query.length > 0 ? (
                <button
                  type="button"
                  // 按下时不让焦点离开输入框：鼠标点清除后可以接着打字
                  onMouseDown={(e) => e.preventDefault()}
                  onClick={() => {
                    setSearch("");
                    // 按钮会随输入清空而卸载，焦点必须显式交回输入框
                    requestAnimationFrame(() => {
                      document.getElementById(searchId)?.focus();
                    });
                  }}
                  aria-label={t("common.clearSearch")}
                  title={t("common.clearSearch")}
                  className="flex size-6 items-center justify-center rounded text-ink-faint transition-colors hover:bg-faint hover:text-ink"
                >
                  <X size={12} />
                </button>
              ) : undefined
            }
          />
        </div>
      </div>

      {/*
        表格骨架（第 9.8 节）。
        `results-body` 供样式层做 `position: relative`——窄窗口下详情面板
        变成覆盖层，需要一个定位上下文，否则会相对视口定位而错位。
        最窄档保留横向滚动：表格自身带 min-width，不挤压列宽。
      */}
      <div
        ref={bodyRef}
        className="results-body relative min-h-0 flex-1 overflow-auto"
      >
        <table className="table-flat w-full min-w-[720px] text-meta" aria-busy={scanning}>
            {/*
              ⚠ 表头**没有背景**（本轮去掉 `surface-chrome`）。
              原来每个 `<th>` 都带 chrome 底色，拼起来就是表头那一整条灰带——
              用户说的「表头背景」正是它。现在表头与内容同为实色面板，
              只用一条极细底边分隔。
            */}
            {/*
              ⚠ 表头**必须有实色底**，否则滚动时行内容会从表头数字之间穿过。
              原来写的是 `bg-[var(--bg-solid)]`——那是**主面板**的实色，
              在实色模式下没问题；但玻璃模式下主面板是半透明的，
              而卡片比面板亮一档，于是表头成了「比卡片更暗的一条带」，
              在滚动的行上压出一条突兀的深色横条。
              改用卡片自身的表面变量，表头与卡片同色，只靠一条发丝线分隔。
            */}
            <thead
              className="sticky top-0 z-10"
              style={{ background: "var(--card-tint)" }}
            >
              <tr className="border-b border-hairline text-left">
                <th className="w-9 px-1 py-2">
                  <span className="sr-only">{t("table.col.expand")}</span>
                </th>
                <th className="w-[34%] px-2 py-2">
                  {t("table.col.mod")}
                </th>
                <th className="w-[13%] px-2 py-2">
                  {t("table.col.verdict")}
                </th>
                {/* 加载器是低优先级列：窄窗口下藏起来，改从详情面板看 */}
                <th className="col-loader w-[9%] px-2 py-2">
                  {t("table.col.loader")}
                </th>
                <th className="px-2 py-2">
                  {t("table.col.reason")}
                </th>
                <th className="w-[11%] px-2 py-2">
                  {t("table.col.source")}
                </th>
              </tr>
            </thead>
            <tbody>
              {rows.length === 0 && (
                <tr>
                  <td colSpan={6} className="p-0">
                    {waitingFirstRows ? (
                      <div role="status" className="px-4 py-6 text-center text-meta text-ink-muted">{t("classify.preparing")}</div>
                    ) : source.length === 0 ? (
                      <EmptyState icon={<Search size={20} />} title={t("table.empty.title")} description={t("table.empty.desc")} compact />
                    ) : (
                      <NoMatchState query={query} filtered={filter !== "all" || attentionOnly} filterLabel={filterLabel} onClearSearch={() => setSearch("")} onViewAll={clearAll} />
                    )}
                  </td>
                </tr>
              )}
              {/* 上方占位：把可视区起点之前的行高「空」出来 */}
              {windowed && windowed.padTop > 0 && (
                <tr aria-hidden>
                  <td colSpan={6} style={{ height: windowed.padTop, padding: 0 }} />
                </tr>
              )}

              {(windowed ? windowed.slice : rows).map((p, index) => (
                <Row
                  key={p.id}
                  profile={p}
                  active={inspectingId === p.id}
                  onToggle={toggleInspect}
                  rowPy={rowPy}
                  rowIndex={windowed ? windowed.start + index : index}
                  measureRow={windowed?.measureRow}
                />
              ))}

              {/* 下方占位：把剩余行高「空」出来，滚动条长度才是对的 */}
              {windowed && windowed.padBottom > 0 && (
                <tr aria-hidden>
                  <td colSpan={6} style={{ height: windowed.padBottom, padding: 0 }} />
                </tr>
              )}
            </tbody>
        </table>
      </div>
    </div>
  );
}

/**
 * 虚拟滚动的阈值：行数超过它才只渲染可视区。
 *
 * 为什么不一上来就虚拟化：行数少时全部渲染更简单、也没有任何滚动抖动，
 * 而虚拟化本身要付「测量行高 + 上下占位行」的复杂度。120 行大约是
 * 1360×880 窗口下滚一屏半的量，在这个规模下全量渲染的 DOM 也就几十毫秒，
 * 用户感觉不到差别；超过它才值得动。
 *
 * ⚠ 这个数是**行数**不是像素。调大只会让更多列表走简单路径，
 * 调小只会让虚拟化更早介入，两边都不会改变结果正确性。
 */
const VIRTUAL_THRESHOLD = 120;

/** 上下各多渲染几行，滚动时不会看到「白边」 */
const VIRTUAL_OVERSCAN = 8;

/**
 * 估算行高（像素）。真实行高由密度与字号决定，这里给一个接近值，
 * 再由 `measureElement` 校准——所以即使估算偏了，滚动条也不会跳。
 *
 * 显示名与文件名占两行；初始值按当前字号和密度估算，挂载后测量真实行高。
 */
function estimateRowHeight(density: string): number {
  return density === "compact" ? 50 : 56;
}

type Windowed = {
  scrollToRow: (index: number) => void;
  measureRow: (element: HTMLTableRowElement | null) => void;
  /** 本窗口第一个可见行在 `rows` 里的下标 */
  start: number;
  /** 本窗口要渲染的那些行 */
  slice: ModProfile[];
  /** 上方占位高度 */
  padTop: number;
  /** 下方占位高度 */
  padBottom: number;
};

/**
 * 只渲染可视区附近的行。
 *
 * 返回 `null` 表示「不用虚拟化，全部渲染」——行数少、容器还没测量出高度、
 * 或运行环境没有 `ResizeObserver`（jsdom）时都走这条路。
 *
 * ── 为什么不用现成的 `<tbody>` 替换式虚拟列表 ──
 *
 * 本表格刻意保留原生 `<table>` 语义（见组件头注释：整行不加 `role="button"`，
 * 因为那会让屏幕阅读器丢失列结构）。把 tbody 换成绝对定位的 div 会直接
 * 破坏这一点。用「上下各垫一个占位 `<tr>`」的办法，DOM 结构仍是合法表格，
 * 列宽由 `<col>`/`th` 的百分比自然对齐，无障碍与视觉都不需要改。
 */
function useVirtualRows(
  scrollRef: React.RefObject<HTMLDivElement | null>,
  rows: ModProfile[],
  density: string,
): Windowed | null {
  const enabled = rows.length > VIRTUAL_THRESHOLD;
  const rowHeight = estimateRowHeight(density);

  const virtualizer = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => rowHeight,
    measureElement: (element) => element.getBoundingClientRect().height || rowHeight,
    overscan: VIRTUAL_OVERSCAN,
    // 关闭时 `count` 给 0，库就不会订阅任何滚动事件
    enabled,
  });

  // 密度切换会改变行高，必须让库重新按新行高估算，
  // 否则滚动位置会按旧行高算，滚动条长度对不上
  useLayoutEffect(() => {
    if (enabled) virtualizer.measure();
  }, [enabled, rowHeight, virtualizer]);

  if (!enabled) return null;

  const items = virtualizer.getVirtualItems();
  if (items.length === 0) {
    // 容器高度还没测出来（首帧）。先按「全部渲染」兜底，
    // 避免用户看到一张空表——下一帧测量完成后自然会切到窗口化。
    return null;
  }

  const start = items[0]!.index;
  const lastItem = items[items.length - 1]!;
  const end = lastItem.index + 1;

  return {
    scrollToRow: (index) => virtualizer.scrollToIndex(index, { align: "center" }),
    measureRow: virtualizer.measureElement,
    start,
    slice: rows.slice(start, end),
    padTop: items[0]!.start,
    padBottom: Math.max(0, virtualizer.getTotalSize() - lastItem.end),
  };
}

/**
 * 表格的键盘导航。
 *
 * 提供三件事（都在 `document` 上监听，所以焦点在哪都有效）：
 *
 * - **Ctrl/⌘ + F**：把焦点送进搜索框并选中已有文字。
 *   桌面工具的通用习惯；没有它，用户要先找到搜索框再用鼠标点。
 * - **↑ / ↓**：在当前可见列表里移动选中行，并在移动时把该行滚进视野。
 *   只移动「选中」而不展开详情——展开是 Enter / Space（行内按钮天然支持）。
 *   这样键盘用户能先浏览、再决定看哪一条。
 * - **Home / End**：跳到第一行 / 最后一行。
 *
 * ── 为什么不给 `<tr>` 加 tabIndex ──
 *
 * 见组件头注释：整行可聚焦会让行内按钮与行本身争夺 Enter 语义，且给整行
 * `role="button"` 会让表格失去 `row` 语义。所以导航走的是「应用级快捷键」，
 * 焦点仍在搜索框或行内按钮上，选中态由 store 的 `inspectingId` 表达。
 *
 * ── 什么时候不拦截 ──
 *
 * 焦点在输入框 / 文本域 / 可编辑区里时，↑↓ 属于文本编辑语义，不能抢。
 * Ctrl+F 例外：它在输入框里也该生效（用户想跳到搜索框重新输入）。
 */
function useTableKeyboard(
  rows: ModProfile[],
  searchId: string,
  scrollToRowRef: React.RefObject<(index: number) => void>,
  bodyRef: React.RefObject<HTMLDivElement | null>,
) {
  // 行列表会随扫描/筛选变化，用 ref 读最新值，避免把监听器频繁解绑重绑
  // （几百行的列表滚动时会很浪费）。
  //
  // ⚠ **选中项不能走这个 ref**。它是每次渲染才更新的快照，而连续按键
  // （键盘重复、或用户快速连按）时 React 可能还没重渲染，读到的就是旧值——
  // 表现为「按两下 ↓ 反而取消选中」。这个缺陷被测试抓到过。
  // 选中状态从 store 现取（`useApp.getState()`），它永远是当前值。
  const latestRows = useRef(rows);
  latestRows.current = rows;

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || !isAvailable(bodyRef.current)) return;
      if (Array.from(document.querySelectorAll<HTMLElement>('[aria-modal="true"]')).some(isAvailable)) return;
      const target = event.target;
      const inEditable =
        target instanceof HTMLElement &&
        (target.tagName === "INPUT" ||
          target.tagName === "TEXTAREA" ||
          target.isContentEditable);

      // ── Ctrl/⌘ + F：聚焦搜索框 ──
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "f") {
        // 不 preventDefault 的话 WebView 会弹出自己的查找栏（Tauri 里通常没有，
        // 但保持行为一致：我们自己的搜索才是这个界面的搜索）
        event.preventDefault();
        const input = document.getElementById(searchId);
        if (input instanceof HTMLInputElement) {
          input.focus();
          input.select();
        }
        return;
      }

      // 下面这些只在「不在输入框里」时生效
      if (inEditable) return;

      /*
       * ⚠ **详情模态打开时，↑↓ 不归这里管。**
       *
       * 详情面板里有一个「改判备注」输入框，而备注只在点改判时才落盘。
       * 面板开着、用户敲了半句备注、此时按 ↓：原来会直接切到下一条模组，
       * 面板整块重新挂载（`key={inspecting.id}`），备注**无声消失**——
       * 没有任何提示，也没地方能找回来。
       *
       * 模态是「当前操作的上下文」，方向键在它开着时的语义应当是
       * 「在面板内移动」（滚正文），而不是「换一条记录」。
       * 用 `aria-modal` 判断而不是 store 标志：面板自己声明了
       * `role="dialog" aria-modal="true"`，那是它对外承诺的契约，
       * 让键盘逻辑读同一个事实，比再维护一个状态位可靠。
       */

      const list = latestRows.current;
      if (list.length === 0) return;

      // 现取，不用快照
      const store = useApp.getState();
      const current = store.inspectingId;

      // 当前选中项在列表里的位置；没有选中就从「第一个」开始算
      const currentIndex = current === null ? -1 : list.findIndex((p) => p.id === current);

      const moveTo = (index: number) => {
        const clamped = Math.max(0, Math.min(list.length - 1, index));
        const target = list[clamped];
        if (!target) return;

        event.preventDefault();

        // ⚠ 这里必须用 `inspect(id)` 而不是 `toggleInspect(id)`。
        //
        // `toggleInspect` 的语义是「点同一行就收起」，那是**鼠标点击**该有的
        // 行为。键盘导航是「移动到某一行」——到末尾时再按 ↓ 应该停在原地，
        // 而不是把选中清空、下一按又从第一行开始（表现为「按 ↓ 会循环跳」）。
        // 这个缺陷被测试抓到过（连按 20 次 ↓ 停在 id-1 而不是 id-4）。
        store.inspect(target.id);

        /*
         * 先把目标行滚进视野。**按行号驱动，不查 DOM**：
         * 虚拟化之后窗口外的行不在文档里，查 DOM 会静默失败
         * （见上面 `scrollToRow` 的说明）。
         */
        scrollToRowRef.current(clamped);

        /*
         * 再补一次「若目标行恰好已渲染，用原生 scrollIntoView 微调」。
         * 两种方式不冲突：前者保证「滚到大致位置」，后者在行已存在时
         * 做到像素级贴合（`block: "nearest"` 不会把已在视野里的行顶到顶部）。
         *
         * ⚠ 这段在 `requestAnimationFrame` 里跑，**不在 React 的错误边界内**：
         * 一旦抛异常就是未捕获错误，界面不会提示、日志里只有一行 stderr。
         * 真实 WebView2 有这个 API，但 jsdom（测试）没有，
         * 而且滚动失败本身不该让「按 ↓ 选中下一行」这个主行为失败。
         */
        requestAnimationFrame(() => {
          const triggers = bodyRef.current?.querySelectorAll<HTMLElement>("[data-expand-for]") ?? [];
          for (const el of triggers) {
            if (el.dataset.expandFor === target.id && isAvailable(el)) {
              el.scrollIntoView?.({ block: "nearest" });
              return;
            }
          }
        });
      };

      switch (event.key) {
        case "ArrowDown":
          // 没选中时按一下选第一条；否则往下走一格
          moveTo(currentIndex < 0 ? 0 : currentIndex + 1);
          break;
        case "ArrowUp":
          // 没选中时按一下选最后一条（从底部往上浏览的手感）
          moveTo(currentIndex < 0 ? list.length - 1 : currentIndex - 1);
          break;
        case "Home":
          moveTo(0);
          break;
        case "End":
          moveTo(list.length - 1);
          break;
        default:
          break;
      }
    };

    document.addEventListener("keydown", onKeyDown);
    return () => document.removeEventListener("keydown", onKeyDown);
    // ⚠ 依赖只有 searchId：它是监听器的身份。滚动回调走 ref，
    // 不进依赖——多一个依赖就多一次 effect 重挂，也就多挂一个监听器，
    // 表现为「按一次 ↓ 选中项走两格」（键盘导航测试抓到过）。
  }, [searchId, scrollToRowRef, bodyRef]);
}

/** 常驻工作台隐藏后不再接收快捷键、抢焦点或充当活动模态。 */
function isAvailable(element: HTMLElement | null): boolean {
  if (!element?.isConnected) return false;
  for (let node: HTMLElement | null = element; node; node = node.parentElement) {
    if (node.hidden || node.hasAttribute("inert") || node.getAttribute("aria-hidden") === "true") return false;
    const style = getComputedStyle(node);
    if (style.display === "none" || style.visibility === "hidden") return false;
  }
  return true;
}

/**
 * 无结果时把条件回显给用户。
 *
 * 只说「没有匹配」等于让用户自己回忆「我是不是还开着筛选」——
 * 而条件正是他能改的东西，所以条件要写在文字里，按钮要直接可点。
 */
function NoMatchState({
  query,
  filtered,
  filterLabel,
  onClearSearch,
  onViewAll,
}: {
  query: string;
  filtered: boolean;
  filterLabel: string;
  onClearSearch: () => void;
  onViewAll: () => void;
}) {
  const description = query
    ? filtered
      ? t("results.noMatchDetail", { filter: filterLabel, query })
      : t("results.noMatchAll", { query })
    : t("table.noMatch.desc");

  return (
    <EmptyState
      icon={<Search size={20} />}
      title={t("table.noMatch.title")}
      description={description}
      compact
      action={
        <div className={`mt-1 flex items-center gap-2 ${query.length > 0 ? "button-group-surface" : ""}`}>
          {query.length > 0 && (
            <Button size="sm" variant="secondary" onClick={onClearSearch}>
              {t("common.clearSearch")}
            </Button>
          )}
          <Button size="sm" variant="ghost" onClick={onViewAll}>
            {t("common.viewAll")}
          </Button>
        </div>
      }
    />
  );
}

/** 排序：待确认优先（要处理），然后按名字 */
function byRequirementThenName(a: ModProfile, b: ModProfile): number {
  const rank = (r: SideRequirement) =>
    r === "unresolved" ? 0 : r === "both-sides" ? 1 : 2;

  const d = rank(a.verdict.requirement) - rank(b.verdict.requirement);
  if (d !== 0) return d;

  return NAME_COLLATOR.compare(a.display_name || a.file_name, b.display_name || b.file_name);
}

/** 分类 → 徽章语义色 */
function toneOf(requirement: SideRequirement): "keep" | "drop" | "unsure" {
  return requirement === "both-sides"
    ? "keep"
    : requirement === "display-only"
      ? "drop"
      : "unsure";
}

/**
 * 单行。
 *
 * 用 `memo` 包住：扫描中每推一条结果都会更新 `live`，若不 memo，
 * 几百行的表格会整体重渲染几百次。memo 能生效的前提是 props 稳定，
 * 所以 `onToggle` 必须是父组件固化过的同一个函数，不能在这里现造箭头函数。
 */
const Row = memo(function Row({
  profile,
  active,
  onToggle,
  rowPy,
  rowIndex,
  measureRow,
}: {
  profile: ModProfile;
  active: boolean;
  onToggle: (id: string) => void;
  rowPy: string;
  rowIndex: number;
  measureRow?: (element: HTMLTableRowElement | null) => void;
}) {
  const meta = SIDE_META[profile.verdict.requirement];
  const evidence = primaryEvidence(profile);
  const contested = profile.verdict.dissenting.length > 0;
  const dependencyWarning = profile.verdict.inconclusive?.some((e) => e.provider === "dependency-rescue") ?? false;
  const damaged = !profile.readable;
  const tone = toneOf(profile.verdict.requirement);

  // 判定依据默认单行截断，完整内容挂 title——悬停可读，且不改变行高
  const reason = damaged
    ? (profile.read_error ?? t("table.unreadable"))
    : (evidence?.rationale ?? (contested ? t("table.contestedTitle") : t("table.noConclusion")));

  return (
    <tr
      ref={measureRow}
      data-index={rowIndex}
      // 保留整行点击给鼠标用户；键盘用户走首列的展开按钮
      onClick={() => onToggle(profile.id)}
      // 当前行两种标记：aria-current 给屏幕阅读器，data-active 供样式选择
      aria-current={active ? "true" : undefined}
      data-active={active ? "true" : undefined}
      /*
       * ⚠ 行底边由 `.table-flat tbody tr` 统一给（发丝线），
       * 这里**不要再写 `border-b`**——两处都写会叠成两条线。
       *
       * 选中态：极淡主色底 + 左侧 2px 分类色条。
       * 原来用的是 `bg-brand/8` + 分类色 inset 阴影，同时带底色与色条；
       * 现在底色统一成主色 6%，色条仍按分类走——「这一行被选中」由底色说，
       * 「这一行是哪一类」由色条说，两件事分开表达。
       */
      className={clsx(
        "cursor-pointer transition-colors duration-100",
        active
          ? clsx(
              "bg-primary/8",
              tone === "keep" && "shadow-[inset_2px_0_0_var(--color-keep)]",
              tone === "drop" && "shadow-[inset_2px_0_0_var(--color-drop)]",
              tone === "unsure" && "shadow-[inset_2px_0_0_var(--color-unsure)]",
            )
          : undefined,
      )}
    >
      {/* 展开：独立按钮，`<button>` 天然支持 Enter / Space，且不抢整行的 Enter 语义 */}
      <td className="px-1">
        <button
          type="button"
          onClick={(event) => {
            // 必须挡住冒泡：否则按钮点一次、tr 再点一次，等于原地不动
            event.stopPropagation();
            onToggle(profile.id);
          }}
          data-expand-for={profile.id}
          aria-expanded={active}
          aria-label={active ? t("common.collapse") : t("common.expand")}
          title={active ? t("common.collapse") : t("common.expand")}
          // 热区 32×32，图标 12：图标可以小，能点的范围不能小
          className={clsx(
            "flex size-7 items-center justify-center rounded-md transition-colors duration-150",
            "text-ink-faint hover:bg-faint hover:text-ink",
          )}
        >
          <ChevronRight
            size={12}
            aria-hidden
            className={clsx(
              "transition-transform duration-200",
              active && "rotate-90 text-brand",
            )}
          />
        </button>
      </td>

      {/*
        模组名 + 文件名：**用字重区分层级**，不只靠颜色。
        显示名 13px / 600（`font-semibold`），文件名 11px / 400 等宽灰字。
        原来显示名是 `font-medium`(500)，与文件名的 400 只差一档，
        再叠上颜色差异，整列读起来像两行同等重要的文字。
      */}
      <td className={clsx("px-2", rowPy)}>
        <div className="flex items-center gap-1.5">
          <span className="truncate text-body font-semibold text-ink">
            {profile.display_name || profile.file_name}
          </span>
          {contested && (
            <AlertTriangle
              size={12}
              className="shrink-0 text-unsure"
              aria-label={t("table.contestedTitle")}
            />
          )}
          {dependencyWarning && (
            <AlertTriangle
              size={12}
              className="shrink-0 text-unsure"
              aria-label={t("table.dependencyWarning")}
            />
          )}
          {profile.overridden && (
            <span
              className="shrink-0 rounded-full bg-brand-soft px-1.5 text-micro text-brand"
              title={t("detail.overridden")}
            >
              {t("table.badge.manual")}
            </span>
          )}
        </div>
        <p className="truncate font-mono text-micro text-ink-faint">{profile.file_name}</p>
      </td>

      {/* 分类 */}
      <td className={clsx("px-2", rowPy)}>
        <Badge tone={tone} dot>
          {meta.label()}
        </Badge>
      </td>

      {/* 加载器（窄窗口隐藏） */}
      <td className={clsx("col-loader px-2 text-ink-muted", rowPy)}>
        {loaderLabel(profile.loader)}
      </td>

      {/* 依据 */}
      <td className={clsx("max-w-0 px-2", rowPy)}>
        <p className="truncate text-ink-muted" title={reason}>
          {reason}
        </p>
      </td>

      {/* 来源 */}
      <td className={clsx("px-2", rowPy)}>
        {evidence ? (
          <span className="flex items-center gap-1.5">
            <span className="truncate text-ink-muted">{evidence.provider_label}</span>
            <ConfidenceTag confidence={evidence.confidence} />
          </span>
        ) : (
          <span className="text-ink-faint">{t("common.dash")}</span>
        )}
      </td>
    </tr>
  );
});

/**
 * 详情面板。
 *
 * 展开后把证据链完整列出来：支撑的、反对的、查过没结果的。
 * 这是「可追溯」这个设计目标的落地点——用户能自己核对判断。
 *
 * ── 分节顺序（第 6.4 / 9.7.6 / 18.4 改动 4） ──
 *
 * 结论 → 改判（含备注）→ 快捷操作 → 证据 → 元数据 → 路径。
 * 旧实现把元数据放在改判前面，用户处理待确认条目时要往下滚才能看到证据，
 * 而证据才是他做决定的地方。
 *
 * ── 可访问性（第 10.1 节） ──
 *
 * `role="complementary"` + `aria-labelledby`；打开时焦点进入标题；
 * Escape 关闭；关闭后焦点回到触发行（靠 `data-expand-for` 找回）。
 */
export function DetailPanel({
  profile,
  onClose,
}: {
  profile: ModProfile;
  onClose: () => void;
}) {
  const setOverride = useApp((s) => s.setOverride);
  const clearOverride = useApp((s) => s.clearOverride);
  const revealPath = useApp((s) => s.revealPath);
  const copyFileName = useApp((s) => s.copyFileName);
  const config = useApp((s) => s.config);
  const notify = useApp((s) => s.notify);
  const reduce = useReducedMotion();

  const headingId = useId();
  const noteId = useId();
  const headingRef = useRef<HTMLHeadingElement>(null);
  const dialogRef = useRef<HTMLElement>(null);
  const returnFocusRef = useRef<HTMLElement | null>(null);
  const copiedTimer = useRef<number | null>(null);

  const meta = SIDE_META[profile.verdict.requirement];
  const tone = toneOf(profile.verdict.requirement);

  /**
   * 已有改判的备注。
   *
   * `ModProfile` 上**没有** note 字段（后端只把结论贴回档案），
   * 备注存在覆写表里，只能按 mod_id 去 `config.overrides` 查。
   */
  const savedNote = profile.mod_id
    ? (config?.overrides.find((o) => o.mod_id === profile.mod_id)?.note ?? "")
    : "";

  const [note, setNote] = useState(savedNote);
  const [copied, setCopied] = useState(false);

  // 换一条模组、或改判落盘后回来，输入框跟着已有备注走
  useEffect(() => {
    setNote(savedNote);
  }, [profile.id, savedNote]);

  // 打开时焦点进入标题：屏幕阅读器立刻读出「这是哪一条」
  useEffect(() => {
    if (!isAvailable(dialogRef.current)) return;
    returnFocusRef.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    headingRef.current?.focus();
  }, [profile.id]);

  // 卸载时清掉「已复制」的定时器，避免对已卸载组件 setState
  useEffect(
    () => () => {
      if (copiedTimer.current !== null) window.clearTimeout(copiedTimer.current);
    },
    [],
  );

  const close = useCallback(() => {
    const id = profile.id;
    onClose();
    // 面板关掉后焦点必须回到触发行，否则键盘用户会被扔回文档开头。
    // 放到下一帧再找：这一帧面板还没卸载，行上的按钮也可能还在重渲染。
    //
    // 刻意**不用** `querySelector('[data-expand-for="' + id + '"]')`：
    // 模组 id 来自后端（`mod_id` 可能是任意字符串），拼进选择器要么需要
    // `CSS.escape` 转义、要么在 id 含引号时直接抛 SyntaxError；而
    // `CSS.escape` 在部分运行环境（含测试用的 jsdom）里并不存在。
    // 遍历一遍属性比较最稳：没有选择器语法参与，任何字符都安全。
    requestAnimationFrame(() => {
      if (isAvailable(returnFocusRef.current)) {
        returnFocusRef.current?.focus();
        return;
      }
      const triggers = document.querySelectorAll<HTMLElement>("[data-expand-for]");
      for (const el of triggers) {
        if (el.dataset.expandFor === id && isAvailable(el)) {
          el.focus();
          return;
        }
      }
    });
  }, [onClose, profile.id]);

  // Escape 关闭。挂在 document 上而不是面板元素上：
  // 用户可能先点了表格再看面板，此时焦点不在面板里，挂在面板上会收不到。
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || !isAvailable(dialogRef.current)) return;
      if (Array.from(document.querySelectorAll<HTMLElement>('[aria-modal="true"]')).some((modal) => modal !== dialogRef.current && isAvailable(modal))) return;
      if (event.key === "Tab") {
        const focusable = Array.from(dialogRef.current!.querySelectorAll<HTMLElement>(
          'button:not([disabled]), input:not([disabled]), textarea:not([disabled]), a[href], [tabindex="0"]',
        )).filter(isAvailable);
        const first = focusable[0];
        const last = focusable[focusable.length - 1];
        const active = document.activeElement;
        if (event.shiftKey && (active === first || active === headingRef.current || !dialogRef.current!.contains(active))) {
          event.preventDefault();
          last?.focus();
        } else if (!event.shiftKey && (active === last || !dialogRef.current!.contains(active))) {
          event.preventDefault();
          first?.focus();
        }
        return;
      }
      if (event.key !== "Escape") return;

      // 正在备注框里打字时，第一次 Escape 只退出输入框、不关面板。
      // 直接关掉会把用户刚敲的备注连同面板一起丢掉，而备注是可选输入、
      // 没有地方能恢复它——这种「一键毁掉输入」比多按一次 Escape 更恼人。
      const target = event.target;
      if (
        target instanceof HTMLElement &&
        (target.tagName === "TEXTAREA" || target.tagName === "INPUT")
      ) {
        target.blur();
        return;
      }

      event.preventDefault();
      close();
    };
    document.addEventListener("keydown", onKeyDown);
    return () => document.removeEventListener("keydown", onKeyDown);
  }, [close]);

  function handleOverride(requirement: SideRequirement) {
    if (!profile.mod_id) return;

    // 点已经生效的那一档 = 撤销改判，恢复自动判定
    if (profile.verdict.requirement === requirement) {
      void clearOverride(profile.mod_id);
      return;
    }

    // 备注只在改判时写入；空备注就是没有备注
    void setOverride(profile.mod_id, requirement, note.trim()).catch((error: unknown) => {
      notify.error(t("error.saveFailed", { detail: api.formatUserError(error) }));
    });
  }

  async function handleCopyName() {
    // 走 store 的封装：它负责成功/失败通知，并**返回是否成功**。
    // 拿到成败才能决定按钮要不要变「已复制」——只返回 void 的话，
    // 失败时会出现「红色错误通知 + 按钮显示已复制」的矛盾画面。
    const ok = await copyFileName(profile.file_name);
    if (!ok) return;

    setCopied(true);
    if (copiedTimer.current !== null) window.clearTimeout(copiedTimer.current);
    copiedTimer.current = window.setTimeout(() => setCopied(false), 1500);
  }

  return (
    /*
     * ⚠⚠ 第二十五轮：详情从「右侧栏」改成「居中模态框」。 ⚠⚠
     *
     * ── 为什么必须换形态（用户原话：「换一种显示方式吧」）──
     *
     * 旧的右侧栏形态有三层缺陷，而且互相叠加：
     *
     * 1. **没有底色。** 它挂 `.surface-chrome`，而玻璃模式下那个类是
     *    `transparent`（见 styles.css：整屏只允许 `.app-shell` 一层膜）。
     *    于是面板内容直接压在表格文字与壁纸上——「看不清」的主因。
     * 2. **位置错乱。** <1100px 时它走 `absolute inset-y-0 right-0`，
     *    而父级 `.card-module` 是 `relative`，面板于是只覆盖表格卡片那一块；
     *    更窄时 `width: min(80%, 360px)` 又会让内容横向溢出。
     * 3. **内容被截断。** 它是 `flex-col` + `overflow-auto` 的窄条，
     *    336px 宽放不下「证据 + 来源 + 路径」这些长文本，
     *    断词后高度暴涨，滚动区里出现大片空白。
     *
     * ── 新形态 ──
     * 居中模态：固定覆盖整个窗口、自带不透明底、最宽 720px、
     * 正文两列自适应。内容多的时候**纵向滚动**，而不是横向挤压。
     *
     * ⚠ 为什么不用「更大的右侧栏」：
     * 右侧栏的宽度上限受表格可用宽度约束（表格本身要留列），
     * 336 → 420 仍然放不下长路径与证据文本，只是把溢出往后推一点。
     * 模态框不受表格宽度约束，是这类「一条记录的完整详情」的正确形态。
     *
     * ⚠ 底色**不取** `--chrome-tint` / `--card-tint`
     * （玻璃模式下它们都是 transparent），改用 `.surface-card` —
     * 它在玻璃模式下有 `max(0.86, card*1.35)` 的实底 + 模糊，
     * 是项目里**唯一**保证「能盖住下面内容」的表面类。
     */
    <motion.div
      className="detail-modal fixed inset-0 z-50 flex items-center justify-center p-6"
      role="presentation"
      // 点遮罩关闭。用 mousedown 而不是 click：从面板内拖选文字、
      // 松手时落在遮罩上，click 会把面板误关掉。
      onMouseDown={(event) => {
        if (event.target === event.currentTarget ||
            (event.target instanceof HTMLElement && event.target.classList.contains("detail-modal-scrim"))) close();
      }}
      /*
       * 遮罩淡入淡出。
       *
       * ⚠ **只做 opacity，不做位移或缩放。**
       * 这个应用是无边框透明窗口（见 styles.css：body 是 transparent，
       * 窗口圆角外就是桌面）。遮罩一旦跟着缩放，缩放过程中
       * 窗口四角会露出桌面，看起来像「一个黑方块从窗口里缩出去」。
       *
       * 退出时长比进入短：关闭是用户已经决定的事，让他等 180ms
       * 看一个正在消失的遮罩没有价值。
       */
      initial={{ opacity: 0 }}
      animate={{ opacity: 1 }}
      exit={{ opacity: 0 }}
      transition={{ duration: reduce ? 0 : 时长.base, ease: 缓动.标准 }}
    >
      {/* 遮罩：单独一层，避免上面那个容器的 padding 区域也被算作「点遮罩」 */}
      <div className="detail-modal-scrim absolute inset-0" aria-hidden />

      <motion.aside
        ref={dialogRef}
        role="dialog"
        aria-modal="true"
        aria-labelledby={headingId}
        className={clsx(
          "detail-modal-card surface-card relative z-10 flex max-h-full w-full max-w-[720px] flex-col overflow-hidden",
          "rounded-[var(--radius-card)] border border-line",
        )}
        /*
         * 本体缩放弹出：0.96 → 1。
         *
         * 旧实现挂在 `.anim-pop`（CSS `scale-in`）上，只有进入、没有退出，
         * 所以关闭时面板是**瞬间消失**的——在 720px 的白色大面板上，
         * 这一下非常突兀。
         *
         * 现在进入与退出成对：进入略慢（要让用户注意到它出现了），
         * 退出略快且只缩到 0.98（不做「飞回去」的戏剧化处理）。
         */
        initial={reduce ? { opacity: 0 } : { opacity: 0, scale: 0.96 }}
        animate={reduce ? { opacity: 1 } : { opacity: 1, scale: 1 }}
        exit={reduce ? { opacity: 0 } : { opacity: 0, scale: 0.98 }}
        transition={{ duration: reduce ? 0 : 时长.base, ease: 缓动.进入 }}
      >
        <div className="flex shrink-0 items-start gap-3 border-b border-hairline px-5 py-3.5">
          <div className="min-w-0 flex-1">
            <h2
              id={headingId}
              ref={headingRef}
              tabIndex={-1}
              className="truncate text-title font-semibold text-ink focus:outline-none"
            >
              {profile.display_name || profile.file_name}
            </h2>
            <p className="truncate font-mono text-micro text-ink-faint">
              {profile.file_name}
            </p>
          </div>
          <button
            type="button"
            onClick={close}
            aria-label={t("detail.close")}
            title={t("detail.close")}
            className="flex size-8 shrink-0 items-center justify-center rounded-md text-ink-faint transition-colors hover:bg-surface-hover hover:text-ink"
          >
            <X size={16} aria-hidden />
          </button>
        </div>

        {/*
         * 正文：两列。窄窗口（<760px）自动落成单列——
         * 用 CSS 多列而不是 JS 监听宽度，符合「不要用 JS 算布局」的约定。
         *
         * ⚠ `min-h-0` + `overflow-y-auto` 必须都在这一层：
         * 它是 flex 子项，少了 `min-h-0` 会被内容撑高、
         * 把 `max-h-full` 顶破，头部的关闭按钮被推出视口。
         */}
        <div className="detail-modal-body min-h-0 flex-1 overflow-y-auto px-5 py-4">
          <div className="detail-modal-grid">
            {/* ── 左列：结论 + 改判 + 操作 ── */}
            <div className="space-y-4">
              {/* 结论：不带分区标题，它就是正文开头 */}
              <section className="space-y-2">
                <div className="flex flex-wrap items-center gap-2">
                  <Badge tone={tone} dot>
                    {meta.label()}
                  </Badge>
                  {profile.overridden && (
                    <Badge tone="brand">{t("detail.overridden")}</Badge>
                  )}
                </div>
                <p className="text-meta leading-relaxed text-ink-muted">
                  {meta.advice()}
                </p>
              </section>

        {/* ── 2. 改判（含备注） ── */}
        {profile.mod_id && (
          <PanelSection icon={<Settings2 size={12} />} title={t("detail.override")}>
            <div className="button-group-surface flex w-fit max-w-full flex-wrap gap-1.5">
              {(
                ["both-sides", "display-only", "unresolved"] as SideRequirement[]
              ).map((req) => {
                const active = profile.verdict.requirement === req;
                return (
                  <button
                    key={req}
                    type="button"
                    onClick={() => handleOverride(req)}
                    aria-pressed={active}
                    className={clsx(
                      "inline-flex items-center gap-1 rounded-md border px-2 py-1",
                      "text-meta font-medium transition-all duration-150",
                      active
                        ? "border-brand bg-brand-soft text-brand"
                        : "border-line text-ink-muted hover:border-line-strong hover:text-ink",
                    )}
                  >
                    {active && <Check size={12} aria-hidden />}
                    {SIDE_META[req].label()}
                  </button>
                );
              })}
            </div>

            <p className="text-micro leading-relaxed text-ink-faint">
              {t("detail.overrideHint")}
            </p>

            {/* 备注：可选，只在点改判时随记录一起写入 */}
            <div className="space-y-1 pt-0.5">
              <div className="flex items-baseline justify-between gap-2">
                <label
                  htmlFor={noteId}
                  className="text-micro font-medium text-ink-muted"
                >
                  {t("detail.note.label")}
                </label>
                <span className="shrink-0 text-micro text-ink-faint">
                  {t("detail.note.save")}
                </span>
              </div>
              <Textarea
                id={noteId}
                rows={3}
                value={note}
                onChange={(e) => setNote(e.target.value)}
                placeholder={t("detail.note.placeholder")}
              />
              <p className="text-micro leading-relaxed text-ink-faint">
                {t("detail.note.hint")}
              </p>
              {savedNote && note.trim() !== savedNote && (
                <p className="selectable text-micro leading-relaxed text-ink-muted">
                  {t("detail.note.existing", { note: savedNote })}
                </p>
              )}
            </div>
          </PanelSection>
        )}

        {/* ── 3. 快捷操作 ── */}
        {IN_TAURI && (
          <PanelSection icon={<Hammer size={12} />} title={t("detail.section.actions")}>
            <div className="button-group-surface grid grid-cols-2 gap-1.5">
              <Button
                size="sm"
                variant="secondary"
                icon={<FolderOpen size={12} />}
                title={t("detail.revealHint")}
                // 失败必给原因与下一步：store 的封装内部会推通知
                onClick={() => void revealPath(profile.file_path)}
              >
                {t("detail.reveal")}
              </Button>
              <Button
                size="sm"
                variant="secondary"
                icon={<Copy size={12} />}
                onClick={() => void handleCopyName()}
              >
                {copied ? t("notice.copiedFileName") : t("common.copyFileName")}
              </Button>
            </div>
          </PanelSection>
        )}
            </div>
            {/* ── 左列结束 ── */}

        {/* ── 4. 证据 ──
            ⚠ 证据块归右列：它们是最长的文本，右列在 720px 宽度下
            有约 330px，比原来的 336px 窄条**反而更宽**（因为左列只放短控件）。
            这是两列布局相对单列窄条的核心收益。 */}
        {(profile.verdict.supporting.length > 0 ||
          profile.verdict.dissenting.length > 0 ||
          profile.verdict.inconclusive.length > 0) && (
          <div className="space-y-4">
            {profile.verdict.supporting.length > 0 && (
              <PanelSection
                icon={<Check size={12} />}
                title={t("detail.section.supporting")}
              >
                {profile.verdict.supporting.map((e, i) => (
                  <EvidenceItem key={i} evidence={e} tone="support" />
                ))}
              </PanelSection>
            )}

            {profile.verdict.dissenting.length > 0 && (
              <PanelSection
                icon={<AlertTriangle size={12} />}
                title={profile.verdict.requirement === "unresolved"
                  ? t("detail.section.conflicting")
                  : t("detail.section.dissenting")}
              >
                {profile.verdict.dissenting.map((e, i) => (
                  <EvidenceItem key={i} evidence={e} tone="dissent" />
                ))}
              </PanelSection>
            )}

            {profile.verdict.inconclusive.length > 0 && (
              <PanelSection
                icon={<Search size={12} />}
                title={t("detail.section.inconclusive")}
              >
                {profile.verdict.inconclusive.map((e, i) => (
                  <EvidenceItem key={i} evidence={e} tone="neutral" />
                ))}
              </PanelSection>
            )}
          </div>
        )}

        {/* ── 5. 元数据 ── */}
        <PanelSection icon={<FileText size={12} />} title={t("detail.section.meta")}>
          <KV label={t("detail.kv.loader")} value={loaderLabel(profile.loader)} />
          {/*
            ⚠ 这里必须用 `descriptor_read` 而不是 `metadata_origin` 判空。
            两者看似等价，但只有前者能回答「到底读到没有」：
            读不到描述符时 `mod_id`、`loader`、依赖列表会回退成同一组默认值，
            与「读到了但没声明」的数据一模一样。界面若只说「来自文件名推断」，
            用户仍不知道这个模组是**没有描述符**还是**描述符里没写这些字段**。
          */}
          <KV
            label={t("detail.kv.origin")}
            value={
              profile.descriptor_read
                ? (profile.metadata_origin ?? t("detail.originFromFilename"))
                : t("detail.originFromFilename")
            }
          />
          {profile.mod_id && (
            <KV label={t("detail.kv.modId")} value={profile.mod_id} mono />
          )}
          {profile.version && (
            <KV label={t("detail.kv.version")} value={profile.version} />
          )}
          {profile.declared_environment && (
            <KV
              label={t("detail.kv.environment")}
              value={profile.declared_environment}
            />
          )}
          {profile.entrypoints.length > 0 && (
            <KV
              label={t("detail.kv.entrypoints")}
              value={profile.entrypoints.join("、")}
              wrap
            />
          )}
          {profile.dependency_sides.length > 0 && (
            <KV
              label={t("detail.kv.depSides")}
              value={profile.dependency_sides.join("、")}
            />
          )}
          {profile.nested_jars > 0 && (
            <KV
              label={t("detail.kv.nestedJars")}
              value={t("detail.nestedJarsValue", { count: profile.nested_jars })}
              wrap
            />
          )}
          <KV label={t("detail.kv.size")} value={formatSize(profile.file_size)} />

          {/* 元数据读取过程中的问题。默认折叠成一整段，因为它通常是
              「为什么这一条被判得这么保守」的关键解释。 */}
          {profile.warnings.length > 0 && (
            <div className="col-span-full mt-1">
              <Callout tone="warning" icon={<AlertTriangle size={12} />}>
                <p className="text-micro font-medium">
                  {t("detail.metaWarnings")}
                </p>
                <ul className="mt-1 list-disc space-y-0.5 pl-4 text-micro leading-relaxed">
                  {profile.warnings.map((w, i) => (
                    <li key={i} className="break-all">
                      {w}
                    </li>
                  ))}
                </ul>
              </Callout>
            </div>
          )}
        </PanelSection>

        {/* ── 6. 路径 ──
            ⚠ 路径**跨满两列**：它是单行字符串，放进单列会被 `break-all`
            切成三四行，读起来很跳。 */}
        <PanelSection
          icon={<FolderOpen size={12} />}
          title={t("detail.section.path")}
        >
          <p className="selectable rounded-md bg-faint px-2.5 py-2 font-mono text-micro leading-relaxed break-all text-ink-muted">
            {profile.file_path}
          </p>
        </PanelSection>
          </div>
        </div>
      </motion.aside>
    </motion.div>
  );
}

/**
 * 面板里的一个分节。
 *
 * 统一规格（第 18.4 改动 4）：11px 分区标题（`ink-faint`，字重 600）
 * + 标题与内容 6px + 分节之间 12px（由父容器的 `space-y-3` 给）。
 * 标题前有小图标，但**文字必须存在**——图标不承担唯一识别职责。
 */
function PanelSection({
  icon,
  title,
  children,
}: {
  icon: React.ReactNode;
  title: string;
  children: React.ReactNode;
}) {
  return (
    <section className="space-y-1.5">
      <h3 className="flex items-center gap-1.5 text-micro font-semibold text-ink-faint">
        <span aria-hidden className="flex shrink-0 opacity-80">
          {icon}
        </span>
        {title}
      </h3>
      {children}
    </section>
  );
}

function EvidenceItem({
  evidence,
  tone,
}: {
  evidence: Evidence;
  tone: "support" | "dissent" | "neutral";
}) {
  const border = {
    support: "border-l-keep/40",
    dissent: "border-l-unsure/40",
    neutral: "border-l-line-strong",
  }[tone];

  return (
    // 左侧 2px 语义线 + 扁平底色，不加卡片阴影（第 9.7.6 节）
    // ⚠ 底色用 `bg-faint` 而不是 `bg-surface-raised`：后者在玻璃模式下
    // 与卡片同色，证据块会「融进」详情面板里，看不出是一条独立证据。
    <div
      className={clsx(
        "rounded-r-md border-l-2 bg-faint py-1.5 pr-2 pl-2.5",
        border,
      )}
    >
      <div className="flex items-center gap-1.5">
        <span className="text-meta font-medium text-ink">{evidence.provider_label}</span>
        <ConfidenceTag confidence={evidence.confidence} />
        {evidence.elapsed_ms > 0 && (
          <span className="ml-auto font-mono text-micro text-ink-faint tabular-nums">
            {evidence.elapsed_ms}ms
          </span>
        )}
      </div>
      <p className="selectable mt-0.5 text-meta leading-relaxed text-ink-muted">
        {evidence.rationale}
      </p>
      {evidence.reference && (
        <button
          type="button"
          // Tauri 的 WebView 不实现浏览器式的 target="_blank"：
          // 点链接会直接在当前 WebView 里导航、把 React 应用卸载掉，
          // 用户只看到一个网页且没有后退按钮——观感等同白屏。
          // 所以拦下来，交给系统默认浏览器；失败必须说出原因。
          onClick={(event) => {
            event.preventDefault();
            event.stopPropagation();
            const url = evidence.reference;
            if (!url || !IN_TAURI) return;
            void api.openPath(url).catch((error: unknown) => {
              useApp.getState().notify.error(
                t("detail.viewSourceFailed", { detail: api.formatUserError(error) }),
              );
            });
          }}
          className="mt-1 inline-flex items-center gap-1 text-micro text-brand hover:underline"
        >
          <ExternalLink size={12} aria-hidden />
          {t("detail.viewSource")}
        </button>
      )}
    </div>
  );
}
