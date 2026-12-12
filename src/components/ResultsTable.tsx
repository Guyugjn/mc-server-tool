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
import { LauncherEmptyState } from "./LauncherScene";
import { motion, useReducedMotion } from "motion/react";
import { useVirtualizer } from "@tanstack/react-virtual";
import {
  AlertTriangle,
  Check,
  ChevronRight,
  Copy,
  ExternalLink,
  FileText,
  FileSearch,
  FolderOpen,
  PenLine,
  RefreshCw,
  Search,
  X,
  Zap,
} from "lucide-react";
import {
  memo,
  useCallback,
  useContext,
  useDeferredValue,
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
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
import { SIDE_META, loaderLabel } from "../lib/ui-meta";
import {
  needsAttention,
  primaryEvidence,
  type Evidence,
  type ModProfile,
  type OverrideScope,
  type SideRequirement,
} from "../lib/types";
import { useApp, type SideFilter } from "../store/app";
import { filterProfilesByTerms, profileSearchTerms, tallyProfiles } from "../store/selectors";
import { useVisibleSelection } from "../store/visible-selection";
import * as api from "../lib/bridge";
import { IN_TAURI } from "../lib/bridge";
import { t } from "../i18n";
import { formatSize } from "../lib/units";
import { matchesOverride, overrideRecordKey, resolveOverride } from "../lib/override-scope";
import { 时长, 缓动 } from "../lib/motion";
import { WorkspaceActiveContext } from "./WorkspaceHost";

const EMPTY_PROFILES: ModProfile[] = [];
const NAME_COLLATOR = new Intl.Collator("zh-CN");
const MCMOD_SEARCH_URL = "https://search.mcmod.cn/s";

function modDisplayName(profile: ModProfile): string {
  const name = profile.display_name?.trim();
  if (!name) return profile.file_name;
  const placeholder = /^[\s?？]+$/u.test(name) && name.replace(/\s/gu, "").length >= 3;
  if (!name.includes("�") && !placeholder) return name;
  const id = profile.mod_id.trim();
  return id && !id.includes("�") && /[^\s?？]/u.test(id) ? id : profile.file_name;
}

function searchMcmod(name: string) {
  const url = new URL(MCMOD_SEARCH_URL);
  url.searchParams.set("key", name);
  return useApp.getState().openPathSafe(url.href);
}

const RESULT_COLUMNS = [
  ["expand", "table.col.expand"],
  ["mod", "table.col.mod"],
  ["verdict", "table.col.verdict"],
  ["reason", "table.col.reason"],
  ["source", "table.col.source"],
] as const;

const FILTERS: { id: SideFilter; label: string }[] = [
  { id: "all", label: t("table.filter.all") },
  { id: "both-sides", label: t("table.filter.both") },
  { id: "display-only", label: t("table.filter.client") },
  { id: "server-optional", label: t("side.optional") },
  { id: "unresolved", label: t("table.filter.unresolved") },
];

/**
 * 结果表。
 *
 * `attentionOnly`（只看需要检查）由结果页持有并传入：异常汇总条在页面上方、
 * 表格在下方，两处必须操作同一个开关。它**不是**另一种 `SideFilter`，
 * 而是叠加在筛选之上的本地视图（不改 store 的类型）。
 */
export function ResultsTable({
  attentionOnly = false,
  onAttentionOnlyChange,
  viewOnly = false,
  compactEmpty = false,
}: {
  attentionOnly?: boolean;
  onAttentionOnlyChange?: (value: boolean) => void;
  viewOnly?: boolean;
  compactEmpty?: boolean;
}) {
  const active = useContext(WorkspaceActiveContext);
  const result = useVisibleSelection(active, (s) => s.result, null);
  const live = useVisibleSelection(active, (s) => s.live, EMPTY_PROFILES);
  const scanning = useVisibleSelection(active, (s) => s.scanning, false);
  const clearingResult = useApp((s) => active && s.clearingResult);
  const filter = useVisibleSelection(active, (s) => s.filter, "all");
  const setFilter = useApp((s) => s.setFilter);
  const search = useVisibleSelection(active, (s) => s.search, "");
  const setSearch = useApp((s) => s.setSearch);
  const inspectingId = useVisibleSelection(active, (s) => s.inspectingId, null);
  const density = useVisibleSelection(active, (s) => s.config?.ui.density ?? "comfortable", "comfortable");
  const recheckPending = useApp((s) => s.recheckPending);

  const searchId = useId();
  const searchHintId = useId();
  const filtersId = useId();
  const panelId = useId();
  const filterButtons = useRef<Array<HTMLButtonElement | null>>([]);

  function navigateFilters(event: ReactKeyboardEvent<HTMLButtonElement>, index: number) {
    if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
    let next: number;
    switch (event.key) {
      case "Home": next = 0; break;
      case "End": next = FILTERS.length - 1; break;
      case "ArrowLeft": next = (index + FILTERS.length - 1) % FILTERS.length; break;
      case "ArrowRight": next = (index + 1) % FILTERS.length; break;
      default: return;
    }
    const item = FILTERS[next];
    if (!item) return;
    event.preventDefault();
    setFilter(item.id);
    filterButtons.current[next]?.focus();
  }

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
  // 实时档案批量发布后再重算；没有档案或筛选变化时复用结果。
  const completedProfiles = scanning ? undefined : result?.profiles;
  const sourceRows = completedProfiles ?? live;
  const source = useMemo(
    () => completedProfiles ?? sourceRows.filter(Boolean),
    [completedProfiles, sourceRows],
  );
  const orderedRows = useMemo(
    () => scanning ? source : [...source].sort(byRequirementThenName),
    [source, scanning],
  );
  const deferredSearch = useDeferredValue(search);
  const terms = useMemo(() => profileSearchTerms(deferredSearch), [deferredSearch]);
  const query = terms.length > 0 ? deferredSearch.trim() : "";
  const canClearSearch = search.length > 0;

  // 稳定过滤已排序结果；扫描中按原始索引，查询变化不触发重排。
  const rows = useMemo(() => {
    const list = filterProfilesByTerms(orderedRows, filter, terms);
    return attentionOnly ? list.filter(needsAttention) : list;
  }, [orderedRows, filter, terms, attentionOnly]);

  // 统计基于当前列表，而不是最终汇总——扫描中数字也要实时变
  const counts = useMemo(() => {
    const tally = tallyProfiles(source);
    return {
      all: tally.total,
      "both-sides": tally.bothSides,
      "display-only": tally.displayOnly,
      "server-optional": tally.serverOptional,
      unresolved: tally.unresolved,
    };
  }, [source]);

  /*
   * 行高：**压缩**。
   * 原来是 9px / 5px（comfortable / compact），一屏只能看到十来行；
   * 桌面工具的核心价值是「一屏尽量多看到几个模组」，所以整体再收一档：
   * comfortable 7px、compact 4px。字号不变，只改留白。
   */
  const rowPy = density === "compact" ? "py-1" : "py-[7px]";

  // 虚拟滚动。行数少时返回 null，表格走原路径。
  const windowed = useVirtualRows(bodyRef, rows, density);

  const scrollVirtualRowRef = useRef<Windowed["scrollToRow"] | null>(null);
  scrollVirtualRowRef.current = windowed?.scrollToRow ?? null;

  /** 当前按钮该用的筛选名（「只看需要检查」是叠加开关，优先显示） */
  const filterLabel = attentionOnly
    ? t("results.check.only")
    : (FILTERS.find((f) => f.id === filter)?.label ?? t("table.filter.all"));

  const pendingCount = counts.unresolved;

  function clearAll() {
    setSearch("");
    setFilter("all");
    onAttentionOnlyChange?.(false);
    document.getElementById(searchId)?.focus();
  }

  function clearSearch() {
    setSearch("");
    // 清空按钮可能随结果变化卸载，把焦点移到仍存在的搜索框。
    document.getElementById(searchId)?.focus();
  }

  // 扫描刚开始、还没有任何行时不显示「没有匹配」——那时确实什么都还没到
  const waitingFirstRows = scanning && source.length === 0;

  // 键盘导航：Ctrl+F 聚焦搜索、↑↓ 移动选中行、Home/End 跳首尾
  useTableKeyboard(rows, searchId, scrollVirtualRowRef, bodyRef);

  return (
    <div className="results-table flex min-h-0 min-w-0 flex-1 flex-col">
      {!scanning && result?.warnings && result.warnings.length > 0 && (
        <div className="classify-scan-warnings shrink-0 text-meta">
          <p role="status" className="break-words font-medium text-unsure">{result.warnings[0]}</p>
          {result.warnings.length > 1 && <details>
          <summary className="cursor-pointer font-medium text-unsure">{t("results.scanWarnings", { count: result.warnings.length - 1 })}</summary>
          <Callout tone="warning" icon={<AlertTriangle size={12} aria-hidden />}>
            <ul className="list-inside list-disc break-words">
              {result.warnings.slice(1).map((warning, index) => <li key={index}>{warning}</li>)}
            </ul>
          </Callout>
          </details>}
        </div>
      )}
      <div className="toolbar-row shrink-0 border-b border-hairline px-4 py-2">
        <div role="tablist" aria-label={t("table.filter.label")} className="button-group-surface flex shrink-0 gap-0.5">
          {FILTERS.map((f, index) => {
            const active = filter === f.id;
            return (
              <button
                key={f.id}
                type="button"
                role="tab"
                id={`${filtersId}-${f.id}`}
                aria-selected={active}
                aria-controls={panelId}
                tabIndex={active ? 0 : -1}
                ref={(node) => { filterButtons.current[index] = node; }}
                onKeyDown={(event) => navigateFilters(event, index)}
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
                <span
                  aria-hidden
                  className={clsx(
                    "results-filter-marker absolute inset-x-1 bottom-0 h-[2px] rounded-t-full bg-brand",
                    "transition-opacity duration-200",
                    active ? "opacity-100" : "opacity-0",
                  )}
                />
              </button>
            );
          })}
        </div>

        {!viewOnly && filter === "unresolved" && (
          <Button
            size="sm"
            variant="ghost"
            icon={<RefreshCw size={12} aria-hidden />}
            disabled={pendingCount === 0 || scanning || clearingResult}
            disabledReason={
              clearingResult ? t("task.running") : pendingCount === 0
                ? t("results.recheckPendingEmpty")
                : t("results.recheckPendingHint")
            }
            title={t("results.recheckPendingHint")}
            onClick={() => void recheckPending()}
          >
            {t("results.recheckPending", { count: pendingCount })}
          </Button>
        )}

        <div className={clsx("search-field ms-auto shrink-0", compactEmpty && "classify-table-search")}>
          {compactEmpty && <div className="flex flex-wrap items-baseline justify-between gap-x-2">
            <label htmlFor={searchId} className="text-meta font-medium text-ink">{t("table.searchLabel")}</label>
            <span className="text-meta text-ink-muted tabular-nums" role="status">
              {query && search === deferredSearch ? t("table.searchMatches", { count: rows.length }) : ""}
            </span>
          </div>}
          <Input
            id={searchId}
            dense
            ghost
            leading={<Search size={12} aria-hidden />}
            value={search}
            onChange={(e) => setSearch(e.target.value)}
            placeholder={t("table.searchPlaceholder")}
            title={t("table.searchHint")}
            aria-label={compactEmpty ? undefined : t("table.searchPlaceholder")}
            aria-describedby={compactEmpty ? searchHintId : undefined}
            autoComplete="off"
            onKeyDown={(event) => {
              if (event.key !== "Escape" || event.nativeEvent.isComposing || !canClearSearch) return;
              event.preventDefault();
              clearSearch();
            }}
            // 有清除按钮时把右侧内边距让出来，否则长文本会跑到按钮底下
            className={canClearSearch ? "pr-9" : undefined}
            trailing={
              canClearSearch ? (
                <button
                  type="button"
                  // 按下时不让焦点离开输入框：鼠标点清除后可以接着打字
                  onMouseDown={(e) => e.preventDefault()}
                  onClick={clearSearch}
                  aria-label={t("common.clearSearch")}
                  title={t("common.clearSearch")}
                  className="flex size-6 items-center justify-center rounded-[var(--radius-control)] text-ink-faint transition-colors hover:bg-faint hover:text-ink"
                >
                  <X size={12} aria-hidden />
                </button>
              ) : undefined
            }
          />
          {compactEmpty && <div id={searchHintId} className="sr-only">{t("table.searchHint")}</div>}
        </div>
      </div>

      <div
        ref={bodyRef}
        id={panelId}
        role="tabpanel"
        aria-labelledby={`${filtersId}-${filter}`}
        tabIndex={0}
        className="results-body min-h-0 flex-1 overflow-auto"
      >
        <table className="table-flat results-grid text-meta" aria-busy={scanning} aria-rowcount={rows.length + 1}>
          <colgroup>
            {RESULT_COLUMNS.map(([column]) => <col key={column} className={`results-col-${column}`} />)}
          </colgroup>
          <thead>
            <tr aria-rowindex={1}>
              {RESULT_COLUMNS.map(([column, label]) => (
                <th key={column} scope="col" className={`results-cell-${column}`}>
                  <span className={column === "expand" ? "sr-only" : undefined}>{t(label)}</span>
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {rows.length === 0 && (
              <tr>
                <td colSpan={RESULT_COLUMNS.length} className="p-0">
                  {waitingFirstRows ? (
                    <div role="status" className="px-4 py-6 text-center text-meta text-ink-muted">{t("classify.preparing")}</div>
                  ) : source.length === 0 ? (
                    compactEmpty ? (
                      <div className="classify-results-empty">
                        <span className="classify-empty-marker" aria-hidden="true"><FileSearch size={22} /></span>
                        <div>
                          <p className="text-title font-semibold">{t("table.empty.title")}</p>
                          {(!result || result.cancelled || result.summary.total !== 0) && <p className="mt-1 text-meta text-ink-muted">{t("table.empty.desc")}</p>}
                        </div>
                      </div>
                    ) : <LauncherEmptyState title={t("table.empty.title")} description={t("table.empty.desc")} />
                  ) : (
                    <NoMatchState query={query} filtered={filter !== "all" || attentionOnly} filterLabel={filterLabel} onClearSearch={clearSearch} onViewAll={clearAll} />
                  )}
                </td>
              </tr>
            )}
            {windowed && windowed.padTop > 0 && (
              <tr aria-hidden>
                <td colSpan={RESULT_COLUMNS.length} style={{ height: windowed.padTop, padding: 0 }} />
              </tr>
            )}
            {(windowed ? windowed.slice : rows).map((p, index) => (
              <Row
                key={p.id}
                profile={p}
                scanning={scanning}
                active={inspectingId === p.id}
                onToggle={toggleInspect}
                rowPy={rowPy}
                rowIndex={windowed ? windowed.start + index : index}
                measureRow={windowed?.measureRow}
                showShortcuts={!compactEmpty}
              />
            ))}
            {windowed && windowed.padBottom > 0 && (
              <tr aria-hidden>
                <td colSpan={RESULT_COLUMNS.length} style={{ height: windowed.padBottom, padding: 0 }} />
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
 * 返回 `null` 只表示行数少、不用虚拟化。尚未测量或隐藏的容器也保留有界窗口。
 *
 * ── 为什么不用现成的 `<tbody>` 替换式虚拟列表 ──
 *
 * 本表格刻意保留原生 `<table>` 语义（见组件头注释：整行不加 `role="button"`，
 * 因为那会让屏幕阅读器丢失列结构）。把 tbody 换成绝对定位的 div 会直接
 * 破坏这一点。用「上下各垫一个占位 `<tr>`」的办法，DOM 结构仍是合法表格，
 * 列宽由 `<col>` 统一分配，不随当前可见行的内容改变。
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
    initialRect: { width: 800, height: rowHeight * 16 },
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
    // 隐藏工作区和零高度首帧仍只挂载有限行，并保留滚动长度及导航入口。
    const start = Math.max(0, Math.min(rows.length - 1, Math.floor((scrollRef.current?.scrollTop ?? 0) / rowHeight)));
    const end = Math.min(rows.length, start + 24);
    return {
      scrollToRow: (index) => virtualizer.scrollToIndex(index, { align: "center" }),
      measureRow: virtualizer.measureElement,
      start,
      slice: rows.slice(start, end),
      padTop: start * rowHeight,
      padBottom: (rows.length - end) * rowHeight,
    };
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
 * Ctrl/⌘+F 在可见结果区查找。上下键和 Home/End 只由获得焦点的
 * 结果面板及其行内控件处理；筛选标签、编辑区及模态框保留自己的按键语义。
 */
function useTableKeyboard(
  rows: ModProfile[],
  searchId: string,
  scrollVirtualRowRef: React.RefObject<Windowed["scrollToRow"] | null>,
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
      const body = bodyRef.current;
      if (event.defaultPrevented || event.isComposing || !body) return;
      const searchShortcut = (event.ctrlKey || event.metaKey) && !event.altKey && event.key.toLowerCase() === "f";
      const rowShortcut = !event.altKey && !event.ctrlKey && !event.metaKey && !event.shiftKey
        && ["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key);
      if (!searchShortcut && !rowShortcut) return;
      const target = event.target;
      if (!searchShortcut && (
        !(target instanceof HTMLElement) || !body.contains(target)
        || target.isContentEditable || target.closest("input, textarea, select, [contenteditable='true']")
      )) return;
      if (!isAvailable(body) || Array.from(document.querySelectorAll<HTMLElement>('[aria-modal="true"]')).some(isAvailable)) return;

      // ── Ctrl/⌘ + F：聚焦搜索框 ──
      if (searchShortcut) {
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

        // 窗口外没有 DOM；虚拟列表先按索引定位，再用真实按钮避开粘性表头。
        const scrollVirtualRow = scrollVirtualRowRef.current;
        scrollVirtualRow?.(clamped);
        const reveal = () => {
          const row = bodyRef.current?.querySelector<HTMLTableRowElement>(`tr[data-index="${clamped}"]`);
          const button = row?.querySelector<HTMLElement>("[data-expand-for]");
          if (button?.dataset.expandFor === target.id && isAvailable(button)) {
            button.scrollIntoView?.({ block: "nearest", inline: "nearest" });
          }
        };
        if (scrollVirtualRow) requestAnimationFrame(reveal);
        else reveal();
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
  }, [searchId, scrollVirtualRowRef, bodyRef]);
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
      icon={<Search size={20} aria-hidden />}
      title={t("table.noMatch.title")}
      description={description}
      compact
      action={
        <div className={`mt-1 flex flex-wrap items-center justify-center gap-2 ${query.length > 0 ? "button-group-surface" : ""}`}>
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
    r === "unresolved" ? 0 : r === "both-sides" ? 1 : r === "server-optional" ? 2 : 3;

  const d = rank(a.verdict.requirement) - rank(b.verdict.requirement);
  if (d !== 0) return d;

  return NAME_COLLATOR.compare(modDisplayName(a), modDisplayName(b));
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
  scanning,
  active,
  onToggle,
  rowPy,
  rowIndex,
  measureRow,
  showShortcuts,
}: {
  profile: ModProfile;
  scanning: boolean;
  active: boolean;
  onToggle: (id: string) => void;
  rowPy: string;
  rowIndex: number;
  measureRow?: (element: HTMLTableRowElement | null) => void;
  showShortcuts: boolean;
}) {
  const meta = SIDE_META[profile.verdict.requirement];
  const evidence = primaryEvidence(profile);
  const contested = profile.verdict.dissenting.length > 0;
  const dependencyWarning = profile.verdict.inconclusive?.some((e) => e.provider === "dependency-rescue") ?? false;
  const damaged = !profile.readable;
  const tone = meta.badge;

  const name = modDisplayName(profile);
  const copyLabel = t("table.action.copyName", { name });
  const searchLabel = t("table.action.searchMcmod", { name });
  const loader = loaderLabel(profile.loader);
  const pending = pendingReasons(profile, scanning);
  const reason = pending[0] ?? (damaged
    ? (profile.read_error ?? t("table.unreadable"))
    : (evidence?.rationale ?? (contested ? t("table.contestedTitle") : t("table.noConclusion"))));

  return (
    <tr
      ref={measureRow}
      data-index={rowIndex}
      aria-rowindex={rowIndex + 2}
      // 保留整行点击给鼠标用户；键盘用户走首列的展开按钮
      onClick={() => onToggle(profile.id)}
      // 当前行两种标记：aria-current 给屏幕阅读器，data-active 供样式选择
      aria-current={active ? "true" : undefined}
      data-active={active ? "true" : undefined}
      className="results-data-row cursor-pointer"
    >
      {/* 展开：独立按钮，`<button>` 天然支持 Enter / Space，且不抢整行的 Enter 语义 */}
      <td className="results-expand-cell">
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
          className={clsx(
            "flex size-7 items-center justify-center rounded-[var(--radius-control)] transition-colors duration-150",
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

      <td className={rowPy}>
        <div className="flex min-w-0 items-center gap-2">
          <div className="min-w-0 flex-1">
            <div className="flex min-w-0 items-center gap-1.5">
              <span className="truncate text-body font-semibold text-ink" title={name}>{name}</span>
              {contested && (
                <AlertTriangle
                  size={12}
                  className="shrink-0 text-unsure"
                  role="img"
                  aria-label={t("table.contestedTitle")}
                />
              )}
              {dependencyWarning && (
                <AlertTriangle
                  size={12}
                  className="shrink-0 text-unsure"
                  role="img"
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
            <div className="flex min-w-0 items-center gap-2">
              <span className="truncate font-mono text-micro text-ink-faint" title={profile.file_name}>{profile.file_name}</span>
              <span className="results-loader shrink-0 whitespace-nowrap text-micro text-ink-muted" title={t("table.col.loader")}>
                <span className="sr-only">{t("table.col.loader")}：</span>{loader}
              </span>
            </div>
          </div>
          {showShortcuts && <div className="flex shrink-0 items-center gap-0.5" onClick={(event) => event.stopPropagation()}>
            <button
              type="button"
              disabled={!IN_TAURI}
              aria-label={copyLabel}
              title={IN_TAURI ? copyLabel : t("error.browserPreview")}
              className="results-row-action flex items-center justify-center rounded-[var(--radius-control)] text-ink-muted enabled:hover:bg-faint enabled:hover:text-ink disabled:opacity-50"
              onClick={() => void useApp.getState().copyText(name)}
            >
              <Copy size={14} aria-hidden />
            </button>
            <button
              type="button"
              disabled={!IN_TAURI}
              aria-label={searchLabel}
              title={IN_TAURI ? searchLabel : t("error.browserPreview")}
              className="results-row-action flex items-center justify-center rounded-[var(--radius-control)] text-ink-muted enabled:hover:bg-faint enabled:hover:text-ink disabled:opacity-50"
              onClick={() => void searchMcmod(name)}
            >
              <Search size={14} aria-hidden />
            </button>
          </div>}
        </div>
      </td>
      <td className={rowPy}>
        <Badge tone={tone} dot className="whitespace-nowrap">{meta.label()}</Badge>
      </td>
      <td className={`results-cell-reason ${rowPy}`}>
        <p className="truncate text-ink-muted" title={reason}>{reason}</p>
      </td>
      <td className={`results-cell-source ${rowPy}`}>
        {evidence ? (
          <span className="results-source flex min-w-0 items-center gap-1.5">
            <span className="truncate text-ink-muted" title={evidence.provider_label}>{evidence.provider_label}</span>
            <ConfidenceTag confidence={evidence.confidence} />
          </span>
        ) : (
          <span className="text-ink-faint">{t("common.dash")}</span>
        )}
      </td>
    </tr>
  );
});

/** 仅解释现有证据，不改变分类；列表取首项，详情保留同时存在的原因。 */
function pendingReasons(profile: ModProfile, scanning: boolean): string[] {
  const verdict = profile.verdict;
  if (verdict.requirement !== "unresolved") return [];
  if (profile.overridden) return [t("table.pending.manual")];
  if (!profile.readable) return [profile.read_error || t("table.unreadable")];
  if (scanning) return [t("table.pending.inProgress")];

  const reasons: string[] = [];
  if (verdict.dissenting.length > 0) reasons.push(t("table.contestedTitle"));
  if (verdict.inconclusive.some((item) => item.provider === "multi-mod-archive")) {
    reasons.push(t("table.pending.archive"));
  }
  if (verdict.inconclusive.some((item) => item.kind === "network-error" || item.kind === "rate-limited" || item.kind === "captcha")) {
    reasons.push(t("table.pending.source"));
  }
  if (!profile.descriptor_read) reasons.push(t("table.pending.metadata"));
  if (reasons.length === 0) reasons.push(t("table.pending.evidence"));
  return reasons;
}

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
const OVERRIDE_SCOPE_LABELS = {
  "version-loader": "ov.scope.versionLoader",
  file: "ov.scope.file",
  all: "ov.scope.all",
} as const satisfies Record<OverrideScope, string>;

export function DetailPanel({
  profile,
  onClose,
  active = true,
  viewOnly = false,
}: {
  profile: ModProfile;
  onClose: () => void;
  active?: boolean;
  viewOnly?: boolean;
}) {
  const setOverride = useApp((s) => s.setOverride);
  const clearOverride = useApp((s) => s.clearOverride);
  const revealPath = useApp((s) => s.revealPath);
  const copyFileName = useApp((s) => s.copyFileName);
  const config = useVisibleSelection(active, (s) => s.config, null);
  const notify = useApp((s) => s.notify);
  const scanning = useVisibleSelection(active, (s) => s.scanning, false);
  const reduce = useReducedMotion();

  const headingId = useId();
  const noteId = useId();
  const scopeId = useId();
  const headingRef = useRef<HTMLHeadingElement>(null);
  const dialogRef = useRef<HTMLElement>(null);
  const returnFocusRef = useRef<HTMLElement | null>(null);
  const copiedTimer = useRef<number | null>(null);

  const meta = SIDE_META[profile.verdict.requirement];
  const tone = meta.badge;
  const pending = pendingReasons(profile, scanning);

  const [scope, setScope] = useState<OverrideScope>("version-loader");
  const overrides = config?.overrides ?? [];
  const effectiveOverride = resolveOverride(overrides, profile);
  const effectiveScope = effectiveOverride ? (effectiveOverride.scope ?? "all") : null;
  const selectedOverride = overrides.find((record) =>
    (record.scope ?? "all") === scope && matchesOverride(record, profile));
  const savedNote = selectedOverride?.note ?? "";
  const [noteDraft, setNoteDraft] = useState<{ profileId: string; scope: OverrideScope; value: string } | null>(null);
  const note = noteDraft?.profileId === profile.id && noteDraft.scope === scope ? noteDraft.value : savedNote;
  const [maskedSave, setMaskedSave] = useState<{ profileId: string; scope: OverrideScope; effective: OverrideScope } | null>(null);
  const [overrideBusy, setOverrideBusy] = useState(false);
  const overrideBusyRef = useRef(false);
  const [copied, setCopied] = useState(false);

  useEffect(() => { setScope("version-loader"); }, [profile.id]);

  // 打开时焦点进入标题：屏幕阅读器立刻读出「这是哪一条」
  useEffect(() => {
    if (!active || !isAvailable(dialogRef.current)) return;
    returnFocusRef.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    headingRef.current?.focus();
  }, [active, profile.id]);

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
          'button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), a[href], [tabindex="0"]',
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

  async function runOverride(change: () => Promise<void>) {
    if (viewOnly || !profile.mod_id || overrideBusyRef.current) return;
    overrideBusyRef.current = true;
    setOverrideBusy(true);
    setMaskedSave(null);
    try {
      await change();
    } catch (error: unknown) {
      notify.error(t("error.saveFailed", { detail: api.formatUserError(error) }));
    } finally {
      overrideBusyRef.current = false;
      setOverrideBusy(false);
    }
  }

  function handleOverride(requirement: SideRequirement) {
    return runOverride(async () => {
      await setOverride(profile.mod_id, requirement, note.trim(), {
        scope,
        mod_version: profile.version,
        loader: profile.loader,
        file_sha256: profile.file_sha256 ?? null,
        profile_id: profile.id,
      });
      setNoteDraft(null);
      const effective = resolveOverride(useApp.getState().config?.overrides ?? [], profile);
      if (effective && (effective.scope ?? "all") !== scope) {
        setMaskedSave({ profileId: profile.id, scope, effective: effective.scope ?? "all" });
      }
    });
  }

  function revokeEffectiveOverride() {
    if (!effectiveOverride) return;
    return runOverride(async () => {
      const recordKey = overrideRecordKey(effectiveOverride);
      await clearOverride(profile.mod_id, recordKey);
      const remains = useApp.getState().config?.overrides.some((record) => overrideRecordKey(record) === recordKey);
      if (!remains && scope === effectiveScope) setNoteDraft(null);
      requestAnimationFrame(() => {
        if (document.activeElement === document.body && isAvailable(dialogRef.current)) {
          document.getElementById(scopeId)?.focus();
        }
      });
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
      className="detail-modal absolute inset-0 flex items-center justify-center p-6"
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
        <div className="classify-detail-header flex shrink-0 items-start gap-3 border-b border-hairline">
          <div className="min-w-0 flex-1">
            <h2
              id={headingId}
              ref={headingRef}
              tabIndex={-1}
              className="classify-detail-name text-title font-semibold text-ink focus:outline-none"
              title={modDisplayName(profile)}
            >
              {modDisplayName(profile)}
            </h2>
            <p className="truncate font-mono text-micro text-ink-faint" title={profile.file_name}>
              {profile.file_name}
            </p>
          </div>
          <button
            type="button"
            onClick={close}
            aria-label={t("detail.close")}
            title={t("detail.close")}
            className="flex size-8 shrink-0 items-center justify-center rounded-[var(--radius-control)] text-ink-faint transition-colors hover:bg-surface-hover hover:text-ink"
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
        <div className="detail-modal-body min-h-0 flex-1 overflow-y-auto">
          <div className="detail-modal-grid">
            {/* ── 左列：结论 + 改判 + 操作 ── */}
            <div className="space-y-4">
              {/* 结论：不带分区标题，它就是正文开头 */}
              <section className="classify-detail-decision space-y-2" data-verdict={profile.verdict.requirement}>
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
                {pending.length > 0 && (
                  <div className="space-y-1 text-meta text-ink-muted">
                    <h3 className="font-semibold text-ink">{t("detail.pendingReason")}</h3>
                    <ul className="list-disc space-y-1 pl-4">
                      {pending.map((reason) => <li key={reason}>{reason}</li>)}
                    </ul>
                  </div>
                )}
              </section>

        {/* ── 2. 改判（含备注） ── */}
        {!viewOnly && profile.mod_id && (
          <PanelSection icon={<PenLine size={12} />} title={t("detail.override")}>
            {effectiveScope && (
              <div className="flex flex-wrap items-center justify-between gap-x-2 gap-y-1">
                <p className="text-micro text-ink-muted">
                  {t("detail.overrideEffective", { scope: t(OVERRIDE_SCOPE_LABELS[effectiveScope]) })}
                </p>
                <Button size="sm" variant="ghost" disabled={overrideBusy} onClick={() => void revokeEffectiveOverride()}>
                  {t("detail.overrideRevoke", { scope: t(OVERRIDE_SCOPE_LABELS[effectiveScope]) })}
                </Button>
              </div>
            )}
            <div className="space-y-1.5">
              <label htmlFor={scopeId} className="text-meta text-ink-muted">{t("detail.overrideScope")}</label>
              <select
                id={scopeId}
                value={scope}
                disabled={overrideBusy}
                onChange={(event) => {
                  setScope(event.target.value as OverrideScope);
                  setNoteDraft(null);
                  setMaskedSave(null);
                }}
                className="min-h-8 w-full rounded-[var(--radius-control)] border border-line bg-surface px-2 text-meta text-ink"
              >
                <option value="version-loader">{t("ov.scope.versionLoader")}</option>
                <option value="file">{t("ov.scope.file")}</option>
                <option value="all">{t("ov.scope.all")}</option>
              </select>
              <p className="text-micro leading-relaxed text-ink-faint">{t("detail.overrideScopeHint")}</p>
            </div>
            <div className="classify-detail-override button-group-surface flex w-fit max-w-full flex-wrap gap-1.5">
              {(
                ["both-sides", "display-only", "server-optional", "unresolved"] as SideRequirement[]
              ).map((req) => {
                const active = profile.verdict.requirement === req;
                return (
                  <button
                    key={req}
                    type="button"
                    onClick={() => void handleOverride(req)}
                    disabled={overrideBusy}
                    aria-pressed={active}
                    className={clsx(
                      "inline-flex items-center gap-1 rounded-[var(--radius-control)] border px-2 py-1",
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
            {maskedSave?.profileId === profile.id && maskedSave.scope === scope && maskedSave.effective === effectiveScope && (
              <p role="status" className="text-micro leading-relaxed text-ink-muted">
                {t("detail.overrideShadowed", {
                  scope: t(OVERRIDE_SCOPE_LABELS[scope]),
                  effective: t(OVERRIDE_SCOPE_LABELS[maskedSave.effective]),
                })}
              </p>
            )}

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
                disabled={overrideBusy}
                onChange={(e) => setNoteDraft({ profileId: profile.id, scope, value: e.target.value })}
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
          <PanelSection icon={<Zap size={12} />} title={t("detail.section.actions")}>
            <div className="flex flex-wrap gap-1.5">
              <Button
                size="sm"
                variant="secondary"
                icon={<FolderOpen size={12} aria-hidden />}
                title={t("detail.revealHint")}
                // 失败必给原因与下一步：store 的封装内部会推通知
                onClick={() => void revealPath(profile.file_path)}
              >
                {t("detail.reveal")}
              </Button>
              <Button
                size="sm"
                variant="secondary"
                icon={<Copy size={12} aria-hidden />}
                onClick={() => void handleCopyName()}
              >
                {copied ? t("notice.copiedFileName") : t("common.copyFileName")}
              </Button>
              <Button size="sm" variant="ghost" icon={<Copy size={12} aria-hidden />}
                title={t("table.action.copyName", { name: modDisplayName(profile) })}
                onClick={() => void useApp.getState().copyText(modDisplayName(profile))}>
                {t("detail.copyModName")}
              </Button>
              <Button size="sm" variant="ghost" icon={<Search size={12} aria-hidden />}
                title={t("table.action.searchMcmod", { name: modDisplayName(profile) })}
                onClick={() => void searchMcmod(modDisplayName(profile))}>
                {t("detail.searchMcmod")}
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
          <div className="classify-detail-references space-y-4">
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
              <Callout tone="warning" icon={<AlertTriangle size={12} aria-hidden />}>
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
          </div>

        {/* ── 6. 路径 ──
            ⚠ 路径**跨满两列**：它是单行字符串，放进单列会被 `break-all`
            切成三四行，读起来很跳。 */}
        <PanelSection
          icon={<FolderOpen size={12} />}
          title={t("detail.section.path")}
        >
          <p className="selectable rounded-[var(--radius-control)] bg-faint px-2.5 py-2 font-mono text-micro leading-relaxed break-all text-ink-muted">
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
    <section className="classify-detail-section space-y-1.5">
      <h3 className="flex items-center gap-1.5 text-meta font-semibold text-ink">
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
        "classify-detail-evidence rounded-r-[var(--radius-control)] border-l-2 bg-faint py-1.5 pr-2 pl-2.5",
        border,
      )}
    >
      <div className="flex flex-wrap items-center gap-1.5">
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
