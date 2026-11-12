/**
 * 顶部栏。
 *
 * 三段式结构：
 * 第一层是**页面级标题 + 副标题 + 主操作**——回答「这是哪一屏、要做什么」；
 * 第二层是**当前模块的工具条**——选目录、扫描、进度；
 * 第三层是**二级标签**——同一模块内的不同视角。
 *
 * 标题行高度是**固定**的（标题 18px 行高 + 副标题 12px 行高），
 * 副标题随状态换文字但不换行数——切模块、切状态时整块不会上下跳。
 * 这一点是刻意的：布局跳动比少两行表格更让人分心（第 18.4 改动 3）。
 */

import clsx from "clsx";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { motion, useReducedMotion } from "motion/react";
import { FileText, FolderOpen, Play, Settings2, Square, X } from "lucide-react";
import { open } from "@tauri-apps/plugin-dialog";
import { Button, IconButton } from "./ui";
import {
  useApp,
  type ClassifyTab,
} from "../store/app";
import { formatUserError, IN_TAURI, NOT_IN_TAURI_HINT } from "../lib/bridge";
import { checkPath, invalidatePathCheck } from "../lib/path-check";
import { loaderLabel } from "../lib/types";
import { t } from "../i18n";
import { 导航过渡 } from "../lib/motion";
import { indicatorGeometry } from "../lib/indicator-geometry";
import { formatWhen } from "../lib/units";

const CLASSIFY_TABS: { id: ClassifyTab; label: string }[] = [
  { id: "results", label: t("classify.tab.results") },
  { id: "logs", label: t("classify.tab.logs") },
  { id: "output", label: t("classify.tab.output") },
  { id: "about", label: t("classify.tab.about") },
];

export function TopBar() {
  const module = useApp((s) => s.module);

  return (
    /*
     * ⚠ 本轮去掉 `border-b border-line`。
     * 顶栏与内容区之间原来有一条横贯全屏的分割线，与侧栏的竖线一起
     * 把窗口切成「上一条、左一条」的硬边矩形。现在只保留 `surface-chrome`
     * 的半透明底色，与内容区靠底色差与留白区分。
     *
     * 顶栏的 padding 也不再写在这里——各 Bar 用 `.page-pad` 的左右对齐，
     * 这样标题、统计卡、表格的左边缘在同一条竖线上。
     */
    <header className="app-page-header surface-chrome shrink-0">
      {module === "classify" && <ClassifyBar />}
      {module === "build" && <BuildBar />}
      {module === "settings" && <SettingsBar />}
    </header>
  );
}

/* ───────────────────────── 页面级标题 ───────────────────────── */

/**
 * 标题行（第 18.2 节第 4 点 / 第 18.4 改动 3）。
 *
 * 结构就是文档给的那个：
 *
 * ```text
 * 分类结果                              ← 18px / 600
 * 判断每个模组该装在哪边 · 本次扫描 128 个   ← 12px / ink-muted
 *                         [浏览…] [开始分类] ← 右侧操作，与标题同一行
 * ```
 *
 * 两条容易做错的约束，都在这里显式处理：
 *
 * 1. **标题必须在 DOM 与视觉的第一位**。操作若排在标题之前，
 *    窄窗口下会先看到按钮、再看到「这是哪一屏」，阅读顺序是反的。
 *    所以左边列先渲染，右边列用 `justify-between` 推到右侧。
 *
 * 2. **右侧操作与标题区域顶部对齐**。
 *    操作区保留按钮的真实高度，不压缩到标题行高；
 *    空间不足时整体换行，不让按钮覆盖副标题或目录选择器。
 *
 * 副标题单独占一个固定 16px（`h-4`/`leading-4`）的槽位：
 * 换文案、甚至短暂为空时，标题行总高都不变（`h-6 + mt-0.5 + h-4`）。
 */
function PageHeading({
  title,
  subtitle,
  actions,
}: {
  title: string;
  subtitle: React.ReactNode;
  actions?: React.ReactNode;
}) {
  return (
    <div className="page-heading mb-2 flex flex-wrap items-start justify-between gap-3">
      {/* 左：标题 + 副标题（DOM 顺序在前，阅读顺序才对） */}
      <div className="min-w-0 flex-1">
        {/*
          页面标题前加一条 2px 的主色竖条。
          它不是装饰：原来标题与副标题都是灰白，整块和下面的工具条
          视觉权重几乎一样，用户扫视时找不到「这一屏从哪开始」。
          一条短竖线就能把标题行从背景里拎出来，而且比加大字号更省空间
          （页面标题已经 18px，再大就和区块标题拉不开层级了）。
        */}
        <div className="flex items-center gap-2">
          <span aria-hidden className="title-accent" />
          <h1 className="truncate text-page leading-6 font-semibold text-ink">
            {title}
          </h1>
        </div>
        <div
          className="mt-0.5 h-4 truncate text-meta leading-4 text-ink-muted"
          title={typeof subtitle === "string" ? subtitle : undefined}
        >
          {subtitle}
        </div>
      </div>
      {/* 右：主操作按自身高度布局，窄窗口允许整体换行。 */}
      {actions && (
        <div className="page-heading-actions flex shrink-0 items-center gap-2">{actions}</div>
      )}
    </div>
  );
}

/* ───────────────────────── 分类模块 ───────────────────────── */

function ClassifyBar() {
  const selectedDir = useApp((s) => s.selectedDir);
  const setSelectedDir = useApp((s) => s.setSelectedDir);
  const scanning = useApp((s) => s.scanning);
  const runScan = useApp((s) => s.runScan);
  const cancel = useApp((s) => s.cancel);
  const scanTask = useApp((s) => s.scanTask);
  const result = useApp((s) => s.result);
  const clearResult = useApp((s) => s.clearResult);
  const restored = useApp((s) => s.restored);
  const tab = useApp((s) => s.classifyTab);
  const setTab = useApp((s) => s.setClassifyTab);
  const setModule = useApp((s) => s.setModule);

  const pickRevision = useRef(0);
  const [picking, setPicking] = useState(false);
  useEffect(() => () => {
    pickRevision.current++;
    invalidatePathCheck("mods-choice");
  }, []);

  async function pickDirectory() {
    if (!IN_TAURI || picking || useApp.getState().scanning) return;
    const revision = ++pickRevision.current;
    const previous = useApp.getState().selectedDir;
    setPicking(true);
    try {
      const picked = await open({ directory: true, multiple: false });
      if (typeof picked !== "string" || revision !== pickRevision.current) return;
      const accepted = await checkPath(picked, "mods", { scope: "mods-choice" });
      const current = useApp.getState();
      if (accepted && revision === pickRevision.current && current.selectedDir === previous && !current.scanning) {
        setSelectedDir(picked);
      }
    } catch (error) {
      if (revision === pickRevision.current) {
        useApp.getState().notify.error(t("error.withNextStep", { detail: formatUserError(error) }));
      }
    } finally {
      if (revision === pickRevision.current) setPicking(false);
    }
  }

  const canScan = Boolean(selectedDir) && !scanning && IN_TAURI;

  const failed = scanTask.status === "failed";
  const statusText = (() => {
    if (scanTask.status === "cancelling") return t("task.cancelling");
    if (scanning) {
      const progress = t("classify.subtitle.scanning", { done: scanTask.done, total: scanTask.total });
      return scanTask.stage ? `${progress} · ${scanTask.stage}` : progress;
    }
    if (failed) return scanTask.error || t("task.failed", { title: t("task.scanTitle") });
    if (restored && result) return t("classify.restoredHint", { when: formatWhen(result.finished_at) });
    return t("classify.subtitle.idle");
  })();
  const subtitle = (
    <span className="classify-task-line block truncate" role="status" aria-live={failed ? "assertive" : "polite"} aria-atomic="true" data-status={scanTask.status} title={statusText}>
      {statusText}
    </span>
  );

  return (
    <>
      {/*
        ⚠⚠ 第十九轮：纵向内边距 `py-3` → `py-2.5`，`PageHeading` 的下边距
        `mb-2.5` → `mb-2`。顶栏实测 175px，其中标题行 + 目录行 + 恢复提示 +
        标签行四层各自的间隙叠起来占了近 30px，而这一屏要留给表格。
      */}
      <div className="page-pad-x py-2.5">
        <PageHeading
          title={t("classify.title")}
          subtitle={subtitle}
          /*
           * 右侧**只留一个 primary 动作**（第 9.7.1 节：每屏一个 primary）。
           *
           * 「选择目录」这类输入动作用下面那条目录选择器承载（它自己带「浏览…」），
           * 顶部再放一个「浏览…」就是两个功能重复的按钮，
           * 而且会让用户以为它们不一样。文档 5.4 的三层结构正是
           * 「标题 / 主操作 / 二级标签」——扫描才是主动作。
           */
          actions={
            <div className="flex items-center gap-2">
              {failed && scanTask.logPath && (
                <IconButton icon={<FileText size={14} />} label={t("task.viewLog")} onClick={() => openLog(scanTask.logPath!)} />
              )}
              {failed && selectedDir && (
                <IconButton icon={<FolderOpen size={14} />} label={t("task.openDir")} onClick={() => openFolder(selectedDir)} />
              )}
              <Button
                variant={scanning || scanTask.status === "cancelling" ? "danger" : "primary"}
                icon={scanning || scanTask.status === "cancelling" ? <Square size={14} /> : <Play size={14} />}
                disabled={scanTask.status === "cancelling" || (!scanning && !canScan)}
                disabledReason={scanTask.status === "cancelling" ? t("task.cancelling") : !IN_TAURI ? t("error.browserPreview") : !selectedDir ? t("classify.dirPlaceholder") : undefined}
                onClick={() => scanning || scanTask.status === "cancelling" ? void cancel() : void runScan()}
              >
                {scanTask.status === "cancelling" ? t("classify.stopping") : scanning ? t("classify.stop") : failed && scanTask.retryable ? t("task.retry") : t("classify.startScan")}
              </Button>
            </div>
          }
        />

        {/*
          目录选择器：本轮**去掉描边**，改成一层极淡底色。
          原来它是 `border border-line bg-surface-raised/80`，
          与旁边的按钮、下面的统计卡一起，构成「满屏小方框」的观感。
          现在它像一条「可点击的路径行」，悬浮才亮一档。
        */}
        <div className="classify-path-row flex items-center gap-2">
          <button
            type="button"
            onClick={() => void pickDirectory()}
            disabled={scanning || picking || !IN_TAURI}
            title={!IN_TAURI ? NOT_IN_TAURI_HINT : selectedDir || t("classify.dirPlaceholder")}
            className={clsx(
              "group flex h-9 min-w-0 flex-1 items-center gap-2 rounded-[var(--radius-control)]",
              "bg-faint px-2.5 text-left",
              "transition-colors duration-150 hover:bg-faint-strong",
              "disabled:cursor-not-allowed disabled:opacity-50",
            )}
          >
            <FolderOpen size={14} className="shrink-0 text-ink-faint" />
            <span
              className={clsx(
                "min-w-0 flex-1 truncate font-mono text-meta",
                selectedDir ? "text-ink" : "text-ink-faint",
              )}
            >
              {selectedDir || t("classify.dirPlaceholder")}
            </span>
            <span className="shrink-0 text-micro text-ink-faint group-hover:text-ink-muted">
              {t("common.browse")}
            </span>
          </button>

          <IconButton
            icon={<X size={14} />}
            label={t("classify.clearResult")}
            disabled={!result || scanning}
            onClick={() => void clearResult()}
          />
        </div>

      </div>

      <TabRow
        tabs={CLASSIFY_TABS}
        value={tab}
        onChange={setTab}
        right={
          <IconButton
            icon={<Settings2 size={14} />}
            label={t("classify.goSettings")}
            size="sm"
            onClick={() => setModule("settings")}
          />
        }
      />
    </>
  );
}

/* ───────────────────────── 生成服务端模块 ───────────────────────── */

function BuildBar() {
  const clientInstance = useApp((s) => s.clientInstance);
  const building = useApp((s) => s.building);
  const buildResult = useApp((s) => s.buildResult);

  /**
   * 副标题：始终一行。
   * 用已有的 `build.*` 语义拼，不新增文案键。
   */
  const subtitle = (() => {
    if (building) return t("build.building");
    if (buildResult) {
      // 完成后最想知道的是「装到哪了」，所以直接给输出目录
      return `${t("build.doneTitle")} · ${buildResult.out_dir}`;
    }
    if (clientInstance) {
      return t("build.summary.instance", {
        loader: loaderLabel(clientInstance.loader),
        version: clientInstance.game_version ?? t("build.gameVersionUnknown"),
        mods: clientInstance.mods_count,
      });
    }
    return t("build.section.pickDesc");
  })();

  return (
    <div className="page-pad-x py-3">
      <PageHeading title={t("sidebar.nav.build")} subtitle={subtitle} />
    </div>
  );
}

/* ───────────────────────── 设置模块 ───────────────────────── */

function SettingsBar() {
  const tab = useApp((s) => s.settingsTab);

  /**
   * 设置页的副标题按当前分组给一句「这一组做什么」。
   * 分组标题本身由 Settings.tsx 渲染（那边管各子页的排布），
   * 这里只负责把**当前在哪一组**说清楚，避免两处都画一遍分组头。
   */
  const hint = (() => {
    switch (tab) {
      case "paths":
        return t("settings.desc.paths");
      case "appearance":
        return t("settings.groupHint.ui");
      case "about":
        return t("settings.desc.about");
      default:
        return t("settings.groupHint.scan");
    }
  })();

  /*
   * ── 这里**不再有标签行** ──
   * 设置分区导航已经搬到左侧栏（见 Sidebar 的 SettingsNav），
   * 顶部只剩标题行。原来这里渲染七个标签，占掉 36px 的纵向空间，
   * 而它做的事只是把「你在哪一页」再说一遍——侧栏已经在说这件事了。
   *
   * ⚠ 不要再把 `TabRow` 加回来。`TabRow` 仍然保留给分类模块
   * （结果 / 分类落地 / 关于），那是**同一模块内的视角切换**，
   * 与「设置分区」不是一回事：前者切换的是同一份数据的呈现方式，
   * 后者切换的是完全不同的表单集合。
   */
  return (
    <div className="page-pad-x py-3">
      <PageHeading title={t("settings.title")} subtitle={hint} />
    </div>
  );
}

/* ───────────────────────── 二级标签行 ───────────────────────── */

/**
 * 二级标签行。
 *
 * ── 这一版：Tabs 样式，取消背景块 ──
 * 选中项**只用主色下划线 + 文字变亮**表达，不再给背景块。
 * 原来选中项是 `bg-surface-hover` 的实色块，一行三个标签里有一个被涂成
 * 灰块，看起来像「一个被按下的按钮」，而不是「当前在哪一页」。
 *
 * ⚠ 顶部的 `border-t` 也去掉了：它与 TopBar 底部的 `border-b` 曾经是
 * 两条平行线（一条在顶栏底、一条在标签行顶），视觉上叠成双线。
 */
function TabRow<T extends string>({
  tabs,
  value,
  onChange,
  right,
}: {
  tabs: { id: T; label: string }[];
  value: T;
  onChange: (v: T) => void;
  right?: React.ReactNode;
}) {
  const reduce = useReducedMotion();
  const 容器 = useRef<HTMLDivElement | null>(null);
  /*
   * 下划线的位置要跟着**标签实际宽度**走。
   *
   * 为什么必须测量而不是用 CSS：三个标签的文字宽度不同
   * （「分类结果」4 字、「落地到目录」5 字、「判定说明」4 字），
   * 用 `left-2 right-2` 会让下划线等宽于标签，而标签本身不等宽——
   * 视觉上下划线与文字的左边缘对齐了，右边缘却参差。
   *
   * ⚠ 只在 `value` 变化与窗口尺寸变化时量，不在每帧量。
   * 每帧 `getBoundingClientRect` 会强制同步布局，长列表滚动时掉帧。
   */
  const [线, setLine] = useState<{ left: number; width: number } | null>(null);

  useLayoutEffect(() => {
    const 量 = () => {
      const root = 容器.current;
      if (!root) return;
      const 活动 = root.querySelector<HTMLElement>('[data-tab-active="true"]');
      if (!活动) {
        setLine(null);
        return;
      }
      const bounds = indicatorGeometry(root, 活动);
      setLine({
        left: bounds.left + 8,
        width: Math.max(0, bounds.width - 16),
      });
    };

    量();

    /*
     * ⚠ `ResizeObserver` 在 jsdom 里不存在（测试环境）。
     * 少了这个判断，任何渲染 TopBar 的测试都会在挂载时抛
     * `ResizeObserver is not defined` —— 而那与本组件要测的东西无关，
     * 只会让测试失败得莫名其妙。
     *
     * 生产环境一定有它（WebView 完整实现），所以这里跳过不影响功能：
     * 没有 ResizeObserver 时下划线仍会在 `value` 变化后重新测量，
     * 只是不会跟随窗口缩放自动更新。
     */
    if (typeof ResizeObserver === "undefined") return;

    // 字体加载完成与窗口缩放都会改变标签宽度
    const ro = new ResizeObserver(量);
    if (容器.current) {
      ro.observe(容器.current);
      const group = 容器.current.querySelector(".button-group-surface");
      if (group) ro.observe(group);
    }
    return () => ro.disconnect();
  }, [value, tabs]);

  return (
    <div
      role="tablist"
      ref={容器}
      /*
       * ⚠ 用 `.page-pad-x` 而不是写死的 `px-5`。
       *
       * 原来这里是 `px-5`（20px），而标题行、统计卡、表格全都用
       * `.page-pad-x`（24px / 20px / 16px 三档）。两者在同一屏里
       * **差 4px**，于是「分类结果 / 落地到目录 / 判定说明」三个标签的
       * 左边缘比上面的页面标题、下面的表格左边缘各错开 4px。
       *
       * 4px 肉眼几乎看不出「错位」，但会让人觉得「这块没对齐」——
       * 而这是顶栏里唯一一条应当与内容共线的元素。
       */
      className="page-pad-x relative flex items-center gap-1 border-b border-hairline"
    >
      <div className="button-group-surface flex items-center gap-1">
      {tabs.map((item) => {
        const active = value === item.id;
        return (
          <button
            key={item.id}
            type="button"
            role="tab"
            aria-selected={active}
            onClick={() => onChange(item.id)}
            /* 供上面那条测量逻辑定位当前选中的标签 */
            data-tab-active={active ? "true" : undefined}
            className={clsx(
              // ⚠ 第十九轮：h-9(36) → h-8(32)。标签行实测 38px，
              // 而它只是「同一模块内的视角切换」，不该和主按钮一样高。
              "relative h-8 px-2.5 text-meta font-medium transition-colors duration-150",
              active ? "text-ink" : "text-ink-muted hover:text-ink",
            )}
          >
            {item.label}
          </button>
        );
      })}
      </div>

      {/*
        下划线：**整行一条**，不是每个标签各一条。

        ── 为什么改成这样 ──
        旧实现是每个按钮内部一条 `left-2 right-2` 的下划线，靠
        `opacity` 切换。切换标签时是「上一条瞬间消失、下一条瞬间出现」，
        而它们宽度还不一样——看起来像下划线跳了一下。

        现在只有一条，位置与宽度由上面量出来，用 motion 插值。
        于是切换时下划线是**滑过去并同时伸缩**的，这是标签栏
        最被期待的动效（几乎所有成熟产品的 Tab 都这么做）。

        ⚠ `layoutId` 不必用：这里是同一个元素在动，不是新旧元素交接，
        直接给 `animate` 就能过渡。用 layoutId 反而要多一层测量。
        ⚠ 首次渲染时 `线` 为 null，下划线不渲染——这是对的，
        没有它就没有「从 0 宽度长出来」那种多余的第一帧动画。
      */}
      {线 && (
        <motion.span
          aria-hidden
          className="pointer-events-none absolute bottom-0 h-[2px] rounded-t-full bg-brand"
          initial={false}
          animate={{ left: 线.left, width: 线.width }}
          transition={
            reduce
              ? { duration: 0 }
              : 导航过渡
          }
        />
      )}
      <div className="ml-auto">{right}</div>
    </div>
  );
}

/* ───────────────────────── 系统动作 ───────────────────────── */

/**
 * 打开日志文件 / 打开目录。
 *
 * 都只走 store 的 `openPathSafe`：它内部会 catch、把原因格式化成一句人话、
 * 再推一条通知。这里**绝不能**写成 `.catch(() => {})`——
 * 那正是第 10.4 节点名的空 catch，用户点了没反应而代码里毫无痕迹。
 *
 * 两个函数保留不同名字而不是合并成一个：日志文件与目录的语义不同，
 * 将来给其中一种加「定位到文件」时不需要再拆开。
 */
function openLog(path: string) {
  void useApp.getState().openPathSafe(path);
}

function openFolder(path: string) {
  void useApp.getState().openPathSafe(path);
}
