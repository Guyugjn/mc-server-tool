/**
 * 分类结果页。
 *
 * 把概览指标、异常汇总、表格与详情面板组合在一起。
 * 指标卡可以点击筛选，详情面板只在选中时出现，不占常态空间。
 *
 * ── 统计口径（第 11 节 P2「扫描中统计口径可能不一致」）──
 *
 * 扫描中所有数字由**实时列表**算，扫描结束后才切到后端最终汇总。
 * 旧实现是「总数取 live、耗时与部分汇总取 result.summary」——
 * 扫描中 result 还是上一轮的，于是总数在涨、分歧数与耗时不动，
 * 两处数字互相矛盾。现在统一在 `stats` 这一处出数。
 */

import {
  AlertTriangle,
  CheckCircle2,
  Copy,
  Download,
  FolderOpen,
  Hammer,
  ListFilter,
  X,
} from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { checkPath, invalidatePathCheck, wasPathWarningAccepted } from "../lib/path-check";
import { open } from "@tauri-apps/plugin-dialog";
import {
  Button,
  Callout,
  Card,
  Checkbox,
  EmptyState,
  Stat,
} from "../components/ui";
import { DetailPanel, ResultsTable } from "../components/ResultsTable";
import { ClassifyLogPanel } from "../components/ClassifyLogPanel";
import { useApp, summaryStats } from "../store/app";
import { IN_TAURI } from "../lib/bridge";
import * as api from "../lib/bridge";
import { needsAttention } from "../lib/types";
import type { OutputConfig as ExportFormats } from "../lib/types";
import { t } from "../i18n";

export function Results({ embedded = false }: { embedded?: boolean } = {}) {
  const inspectingId = useApp((s) => s.inspectingId);
  const inspect = useApp((s) => s.inspect);
  const live = useApp((s) => s.live);
  const result = useApp((s) => s.result);
  const scanning = useApp((s) => s.scanning);
  const filter = useApp((s) => s.filter);
  const setFilter = useApp((s) => s.setFilter);
  const config = useApp((s) => s.config);
  const patchConfig = useApp((s) => s.patchConfig);
  const setModule = useApp((s) => s.setModule);
  const probeClient = useApp((s) => s.probeClient);
  const copySummary = useApp((s) => s.copySummary);
  const openPathSafe = useApp((s) => s.openPathSafe);
  const notify = useApp((s) => s.notify);
  /**
   * 结果是否来自上次会话。
   *
   * 恢复出来的结果**不显示完成状态**：那句「分类完成」意思是「刚刚跑完了」，
   * 对上次会话的旧结果说这句话是误导。上次结果的说明由顶栏的
   * `classify.restoredHint` 承担。
   */
  const restored = useApp((s) => s.restored);

  const [exporting, setExporting] = useState(false);
  const [exported, setExported] = useState<string[] | null>(null);
  const [exportDir, setExportDir] = useState<string | null>(null);
  const [exportError, setExportError] = useState<string | null>(null);
  const [showExport, setShowExport] = useState(false);
  const exportRevision = useRef(0);
  const buildRevision = useRef(0);
  useEffect(() => () => {
    exportRevision.current++;
    buildRevision.current++;
    invalidatePathCheck("results-report-output");
    invalidatePathCheck("results-client");
  }, []);
  /**
   * 导出格式的**草稿**。
   *
   * ⚠ 勾选不能直接写配置。原来每个 Checkbox 都立刻 `patchConfig`，
   * 于是「勾上 HTML → 点取消」之后，HTML 已经进了配置，下次导出
   * 会多出一个用户以为被取消掉的文件——按钮叫「取消」，
   * 实际行为是「关闭」，这是文案在撒谎。
   *
   * 现在面板打开时把当前配置拷一份草稿，只有真的点「选择目录并导出」
   * 才一次性落盘；「取消」直接丢弃草稿。
   */
  const [draftFormats, setDraftFormats] = useState<ExportFormats | null>(null);

  /**
   * 「只看需要检查」。
   *
   * 刻意放在页面 state 而不是 store：它不是第四种 `SideFilter`，
   * 而是**叠加在筛选之上**的一个本地视图（文档 20.6 已定口径：
   * 不改 store 的筛选类型）。异常汇总条在页面上方、表格在下方，
   * 两处必须操作同一个开关，所以状态提在这里、受控传给表格。
   */
  const [attentionOnly, setAttentionOnly] = useState(false);
  /** 完成提示被用户收起过。新一轮扫描（`result` 变化）时自动重新出现 */
  const [dismissedFinish, setDismissedFinish] = useState<string | null>(null);

  // 与 ResultsTable 保持完全一致的兜底策略。
  //
  // 曾经这里是 `result?.profiles ?? []`，而表格那边是 `?? live.filter(Boolean)`。
  // 两边不一致时会出现「结果页说 0 个、表格里却有行」这种自相矛盾的画面。
  // 统一成：扫描中看 live，否则优先看 result，最后才回落到 live。
  const profiles = useMemo(
    () => (scanning ? live.filter(Boolean) : (result?.profiles ?? live.filter(Boolean))),
    [scanning, live, result],
  );

  /**
   * 统一出数（P2「扫描中统计口径可能不一致」）。
   *
   * - 扫描中：全部由实时列表算，耗时无处可取（还没有最终时长），显示 `—`；
   * - 扫描结束：用后端最终汇总，耗时与各类计数一次到位。
   * 两种来源的形状一致，调用点不需要知道当前是哪一种。
   */
  const stats = useMemo(() => {
    if (scanning || !result) {
      let both = 0;
      let client = 0;
      let unresolved = 0;
      let contested = 0;
      let damaged = 0;
      for (const p of profiles) {
        if (!p.readable) damaged += 1;
        if (p.verdict.dissenting.length > 0) contested += 1;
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
      return {
        total: profiles.length,
        bothSides: both,
        displayOnly: client,
        unresolved,
        contested,
        damaged,
        seconds: null as string | null,
        live: true,
      };
    }

    const final = summaryStats(result.summary);
    return {
      total: final?.total ?? profiles.length,
      bothSides: final?.bothSides ?? 0,
      displayOnly: final?.displayOnly ?? 0,
      unresolved: final?.unresolved ?? 0,
      contested: final?.contested ?? 0,
      damaged: final?.damaged ?? 0,
      seconds: final?.seconds ?? null,
      live: false,
    };
  }, [scanning, result, profiles]);

  const inspecting = profiles.find((p) => p.id === inspectingId) ?? null;

  /** 需要检查的条目：待确认 / 来源有分歧 / 读不出。与异常汇总条同口径 */
  const attentionCount = useMemo(
    () => profiles.filter(needsAttention).length,
    [profiles],
  );

  const hasUsableResult =
    !scanning && result !== null && stats.bothSides + stats.displayOnly > 0;

  /**
   * 打开导出面板时把当前配置**拷一份草稿**。
   *
   * 每次打开都重新拷，而不是只在首次：用户可能在设置页改过默认格式，
   * 再次打开面板时应当看到最新的默认值。
   */
  function openExportPanel() {
    if (!config) return;
    setDraftFormats({ ...config.output });
    setShowExport(true);
  }

  function toggleExportPanel() {
    if (showExport) {
      exportRevision.current++;
      invalidatePathCheck("results-report-output");
      setShowExport(false);
      setDraftFormats(null);
    } else {
      openExportPanel();
    }
  }

  async function handleExport() {
    if (!result) return;

    if (!IN_TAURI) {
      setExportError(t("results.exportNeedDesktop"));
      return;
    }

    // 打开面板时用的是草稿，真正导出时先把草稿一次落盘，
    // 之后导出的就是用户看到的那五个勾选状态。
    const formats = draftFormats ?? config?.output;
    if (!formats) return;

    const revision = ++exportRevision.current;
    invalidatePathCheck("results-report-output");
    const dir = await open({ directory: true, multiple: false });
    if (typeof dir !== "string" || revision !== exportRevision.current) return;
    const accepted = await checkPath(dir, "output", { scope: "results-report-output", sourcePath: result.directory });
    if (!accepted || revision !== exportRevision.current || useApp.getState().result !== result) return;

    setExporting(true);
    setExportError(null);
    setExported(null);
    setExportDir(null);

    try {
      const files = await api.exportReport({
        directory: dir,
        profiles: result.profiles,
        summary: result.summary,
        formats: {
          csv: formats.write_csv,
          json: formats.write_json,
          summary: formats.write_summary,
          html: formats.write_html,
          markdown: formats.write_markdown,
        },
      });
      setExported(files);
      setExportDir(dir);
      setShowExport(false);
      setDraftFormats(null);
      notify.success(t("notice.exported", { count: files.length }));
      await patchConfig((c) => {
        c.paths.last_export_dir = dir;
        // 勾选状态在这里才落盘：「取消」不该改变任何已保存的设置
        c.output = { ...formats };
      });
    } catch (e) {
      // 导出失败必须留在页面上而不是一闪而过的通知：
      // 用户要去目录里找问题，原因得能反复看
      setExportError(api.formatUserError(e));
      notify.error(t("error.withNextStep", { detail: api.formatUserError(e) }));
    } finally {
      setExporting(false);
    }
  }

  /**
   * 从结果页去「生成服务端」，并把当前整合包根目录带过去。
   *
   * `selectedDir` 是 **mods 目录本身**，而 `probeClient` 要的是整合包根目录
   * （后端 `probe` 检查的是 `root/mods`、`root/versions`、`root/options.txt`），
   * 所以必须取父目录。
   *
   * 父目录**只用规则推，不猜**：末级名是 `mods` 才取父级。推不出来时
   * 什么都不做，只把「该选哪个目录」讲清楚——自动填一个错的目录会
   * 让用户看到「这个目录看起来不是 Minecraft 客户端实例」，
   * 那比让他在构建页自己点一次更费解。
   */
  async function takeToBuild() {
    const revision = ++buildRevision.current;
    invalidatePathCheck("results-client");
    const modsDir = selectedDirForBuild();
    const scan = result;
    const root = modsDir ? parentOfModsDir(modsDir) : null;

    if (!root) {
      setModule("build");
      notify.warning(t("build.section.pickDesc"));
      return;
    }

    const accepted = await checkPath(root, "client", { scope: "results-client" });
    const current = useApp.getState();
    if (!accepted || revision !== buildRevision.current || current.result !== scan ||
        (current.result?.directory || current.selectedDir || "") !== modsDir) return;
    const allowUnrecognized = wasPathWarningAccepted("results-client", root, "client");
    setModule("build");
    await probeClient(root, allowUnrecognized);
  }

  /** 扫描目录：优先用上次结果里的目录（它就是本次扫描的真实目标） */
  function selectedDirForBuild(): string {
    return result?.directory || useApp.getState().selectedDir || "";
  }

  if (profiles.length === 0 && !scanning) {
    return (
      <EmptyState
        icon={<FolderOpen size={20} />}
        title={t("results.empty.title")}
        description={t("results.empty.desc")}
      />
    );
  }

  const pendingCount = stats.unresolved;
  const finishKey = result ? `${result.run_id}:${result.finished_at}` : "";
  /**
   * 完成状态的显示条件。
   *
   * 必须是**本次会话刚跑完**：恢复上次结果（`restored`）时 `result` 也在，
   * 但那是几分钟甚至几天前的结论，说「分类完成」+ 用时若干秒会让人
   * 以为刚发生。被用户收起过（`dismissedFinish`）也不再出现；
   * 新一轮扫描产生新的 `finishKey` 后自动恢复。
   */
  const showFinish =
    !scanning && result !== null && !result.cancelled && !restored && dismissedFinish !== finishKey;

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      {/*
        ── 顶部工具区 ──
        `.results-toolbar` 已退化为透明容器（见 styles.css）。
        这里改成 `.page-pad` 的左右对齐 + 纵向模块间距，于是：
        完成提示、统计卡、异常提示、导出面板各自是独立模块，
        靠间距分组，而不是被一个大容器包起来。

        ⚠⚠ 第十九轮：纵向内边距 `pt-5 pb-3` → `pt-3 pb-2.5`。
        实测这块在 1024×738 下占 290px（内容区 528px 的 55%），
        其中约 28px 是它自己的上下内边距 —— 与下面每层的 py 叠加后，
        一屏出现六层纵向间隙。间距该表达「分组」，不该表达「每层都留一手」。
      */}
      <div className="results-toolbar page-pad-x shrink-0 pt-3 pb-2.5">
        {/* ── 完成提示：紧凑卡片（与统计卡同宽），不再横跨全屏 ──
            扫描结束后保留一段可读的完成态，而不是只改按钮文字。
            三个下一步动作按「最可能要做的」排：看问题 → 存档 → 开服。
            ⚠ 按钮改成 ghost / soft（文字按钮风格），紧贴说明文字下方，
            不再是一排带底色的 secondary 按钮。 */}
        {showFinish && (
          <div className="anim-page finish-banner mb-4 flex items-start gap-3 rounded-[var(--radius-card)] bg-keep/10 px-4 py-3">
            <CheckCircle2 size={20} className="mt-0.5 shrink-0 text-keep" aria-hidden />
            <div className="min-w-0 flex-1">
              <p className="text-title font-semibold text-ink">
                {t("results.complete.title")}
              </p>
              <p className="mt-0.5 text-meta leading-relaxed text-ink-muted">
                {pendingCount > 0
                  ? t("results.complete.detail", {
                      total: stats.total,
                      seconds: secondsText(stats.seconds),
                      unresolved: pendingCount,
                    })
                  : t("results.complete.allClear", {
                      total: stats.total,
                      seconds: secondsText(stats.seconds),
                    })}
              </p>
              <div className={`mt-1.5 flex w-fit max-w-full flex-wrap items-center gap-1 ${pendingCount > 0 || (hasUsableResult && !embedded) ? "button-group-surface" : ""}`}>
                {pendingCount > 0 && (
                  <Button
                    size="sm"
                    variant="ghost"
                    icon={<ListFilter size={12} />}
                    onClick={() => {
                      setFilter("unresolved");
                      setAttentionOnly(false);
                    }}
                  >
                    {t("results.complete.viewUnresolved")}
                  </Button>
                )}
                <Button
                  size="sm"
                  variant="ghost"
                  icon={<Download size={12} />}
                  onClick={openExportPanel}
                >
                  {t("results.complete.export")}
                </Button>
                {/* 只有存在可用分类结果时才给「生成服务端」 */}
                {hasUsableResult && !embedded && (
                  <Button
                    size="sm"
                    variant="soft"
                    icon={<Hammer size={12} />}
                    onClick={() => void takeToBuild()}
                  >
                    {t("results.complete.gotoBuild")}
                  </Button>
                )}
              </div>
            </div>
            <button
              type="button"
              onClick={() => setDismissedFinish(finishKey)}
              aria-label={t("results.complete.dismiss")}
              title={t("results.complete.dismiss")}
              className="flex size-8 shrink-0 items-center justify-center rounded-md text-ink-faint transition-colors hover:bg-faint hover:text-ink"
            >
              <X size={14} aria-hidden />
            </button>
          </div>
        )}

        {/*
          ── 统计卡区：4 列均分（宽屏）/ 2×2（中窄档）──
          宽度策略交给 CSS 的 `.stats-grid`（第 9.8 节三档）。
          ⚠ 不要再在这里加 `grid-cols-*` 工具类：宽度决定权归断点。

          右侧那两个按钮（导出 / 复制摘要）从「竖排贴在统计卡右边」
          改成**一行放在统计卡下方右侧**——原来它们挤在卡片右边，
          把四张卡的可视宽度压掉 90px，而且竖排两个按钮与卡片的
          96px 高度对不齐，看起来像一块多余的东西。

          ⚠ 第十六轮：`gap-3`(12px) 收到 `gap-2`(8px)。
          卡片本身已经从 100px 压到 72px，间距还留 12px 会显得「散」——
          一排指标的卡间距应当明显小于它们与下方表格的间距，
          否则读起来像四个互不相关的块。
        */}
        <div className="stats-grid button-group-surface grid gap-2">
          <Stat
            label={t("results.stat.total")}
            value={stats.total}
            hint={
              stats.seconds
                ? t("results.stat.elapsed", { seconds: stats.seconds })
                : undefined
            }
            onClick={() => {
              setFilter("all");
              setAttentionOnly(false);
            }}
            active={filter === "all" && !attentionOnly}
          />
          <Stat
            label={t("results.stat.both")}
            value={stats.bothSides}
            tone="keep"
            onClick={() => {
              setFilter("both-sides");
              setAttentionOnly(false);
            }}
            active={filter === "both-sides" && !attentionOnly}
          />
          <Stat
            label={t("results.stat.client")}
            value={stats.displayOnly}
            tone="drop"
            onClick={() => {
              setFilter("display-only");
              setAttentionOnly(false);
            }}
            active={filter === "display-only" && !attentionOnly}
          />
          <Stat
            label={t("results.stat.unresolved")}
            value={stats.unresolved}
            tone="unsure"
            onClick={() => {
              setFilter("unresolved");
              setAttentionOnly(false);
            }}
            active={filter === "unresolved" && !attentionOnly}
          />
        </div>
        {/*
          ── 辅助动作：与异常提示同处一行 ──
          ⚠ 第十九轮：这两个按钮原来独占一整行（`mt-2` + 36px 高），
          而它上面那排统计卡右侧还空着约 400px——纯属浪费纵向空间。
          现在改为与下面的「需要检查」提示**同一行的右端**：
          有提示时两者同行（左提示右按钮），没提示时按钮自己靠右。
          纵向因此省下一整行（实测 36px），表格可视高度直接受益。
        */}
        <div className="mt-2 flex flex-wrap items-center gap-2">
          {/* ── 异常提示：**行内紧凑块**，宽度自适应内容 ──
              原来它是横跨全屏的黄色长条（`w-full` + 边框 + 大段文字 + 右侧按钮），
              整屏最显眼的东西是一条「有 12 个待确认」的提示——比表格本身还抢眼。
              现在：`w-max` 自适应、极低透明度黄底、右侧文字按钮紧贴文字。 */}
          {attentionCount > 0 && (
            <div className="inline-flex max-w-full flex-wrap items-center gap-2 rounded-full bg-unsure/10 py-1 pr-1 pl-3">
              <AlertTriangle size={12} className="shrink-0 text-unsure" aria-hidden />
              <p className="min-w-0 text-meta leading-relaxed text-unsure">
                {t("results.check.title", { parts: checkParts(stats) })}
              </p>
              <Button
                size="sm"
                variant="ghost"
                icon={attentionOnly ? <X size={12} /> : <ListFilter size={12} />}
                aria-pressed={attentionOnly}
                onClick={() => setAttentionOnly((v) => !v)}
              >
                {attentionOnly ? t("results.check.clear") : t("results.check.only")}
              </Button>
            </div>
          )}

          <div className="button-group-surface ml-auto flex items-center gap-1">
            <Button
              size="sm"
              variant="ghost"
              icon={<Download size={12} />}
              onClick={toggleExportPanel}
              disabled={!result || scanning}
              disabledReason={
                scanning ? t("task.running") : t("results.empty.desc")
              }
            >
              {t("results.export")}
            </Button>
            <Button
              size="sm"
              variant="ghost"
              icon={<Copy size={12} />}
              onClick={() => void copySummary()}
              disabled={profiles.length === 0}
              disabledReason={t("results.empty.desc")}
            >
              {t("results.copySummary")}
            </Button>
          </div>
        </div>

        {/* 导出格式选择 */}
        {showExport && config && draftFormats && (
          <Card className="anim-pop mt-3 p-3" hairline>
            <p className="mb-2 text-meta font-medium text-ink">
              {t("results.exportTitle")}
            </p>
            <div className="grid grid-cols-3 gap-x-4 gap-y-1.5">
              <Checkbox
                checked={draftFormats.write_csv}
                onChange={(v) =>
                  setDraftFormats((d) => (d ? { ...d, write_csv: v } : d))
                }
                label="CSV"
                hint={t("results.exportCsvHint")}
              />
              <Checkbox
                checked={draftFormats.write_json}
                onChange={(v) =>
                  setDraftFormats((d) => (d ? { ...d, write_json: v } : d))
                }
                label="JSON"
                hint={t("results.exportJsonHint")}
              />
              <Checkbox
                checked={draftFormats.write_summary}
                onChange={(v) =>
                  setDraftFormats((d) => (d ? { ...d, write_summary: v } : d))
                }
                label={t("results.exportSummary")}
                hint={t("results.exportSummaryHint")}
              />
              <Checkbox
                checked={draftFormats.write_html}
                onChange={(v) =>
                  setDraftFormats((d) => (d ? { ...d, write_html: v } : d))
                }
                label="HTML"
                hint={t("results.exportHtmlHint")}
              />
              <Checkbox
                checked={draftFormats.write_markdown}
                onChange={(v) =>
                  setDraftFormats((d) => (d ? { ...d, write_markdown: v } : d))
                }
                label="Markdown"
                hint={t("results.exportMarkdownHint")}
              />
            </div>
            <div className="mt-2.5 flex justify-end">
              <div className="button-group-surface flex items-center gap-2">
              <Button
                size="sm"
                variant="ghost"
                onClick={() => {
                  // 「取消」= 丢弃草稿，不改任何已保存的设置
                  exportRevision.current++;
                  invalidatePathCheck("results-report-output");
                  setShowExport(false);
                  setDraftFormats(null);
                }}
              >
                {t("common.cancel")}
              </Button>
              <Button
                size="sm"
                variant="primary"
                loading={exporting}
                onClick={() => void handleExport()}
              >
                {t("results.exportPickDir")}
              </Button>
              </div>
            </div>
          </Card>
        )}

        {exportError && (
          <div className="mt-3">
            <Callout tone="danger">{exportError}</Callout>
          </div>
        )}

        {/* 导出完成：列文件名 + 直接打开导出目录（P2「导出完成后找不到目录」） */}
        {exported && exported.length > 0 && (
          <div className="mt-3">
            <Callout tone="success" icon={<FolderOpen size={12} />}>
              <div className="flex flex-wrap items-center gap-2">
                <span className="min-w-0">
                  {t("results.exported", { count: exported.length })}
                  <span className="selectable ml-1 font-mono text-micro">
                    {exported.map((f) => f.split(/[\\/]/).pop()).join("、")}
                  </span>
                </span>
                {exportDir && IN_TAURI && (
                  <Button
                    size="sm"
                    variant="ghost"
                    icon={<FolderOpen size={12} />}
                    onClick={() => void openPathSafe(exportDir)}
                  >
                    {t("common.openFolder")}
                  </Button>
                )}
              </div>
            </Callout>
          </div>
        )}

        {/*
          没有异常时**不加任何提示**。
          原来这里有一句「有 0 个需要你看一眼」式的兜底文案——数字为 0
          还提醒，只会让用户以为自己漏看了什么。
          三类都清零就说明没什么要检查的，安静本来就是这个状态该有的样子。
        */}

        {/* 分类日志：排查「明明站上有、这里却判待确认」的第一入口。
            放在工具区末尾，表格仍占满剩余高度；嵌入模式（生成流程里的
            分类阶段）不显示，那里空间要给结果表。 */}
        {!embedded && (
          <div className="mt-3">
            <ClassifyLogPanel />
          </div>
        )}
      </div>

      {/* 主体：表格 + 详情。
          `relative` 是覆盖层的定位上下文（第 13.4 风险四的补偿）：
          窄窗口下 `.detail-panel` 走 `position: absolute`，父级没有定位
          上下文时会相对视口定位而错位。CSS 落地后由 `.detail-panel` 的
          媒体查询接管宽度，这里只保证上下文存在。

          ⚠ 表格是「模块卡片」：外面套一层 `card-module`（16px 圆角 +
          发丝线 + 投影），让表格浮在背景上，而不是直接在画布上画线。

          ⚠ 高度链必须完整：外层 `flex min-h-0 flex-1 flex-col` →
          卡片 `flex-1 min-h-0` → 表格内部 `overflow-auto`。
          任何一层漏掉 `flex-1` / `min-h-0`，表格都会塌成内容高度、
          表头不再 sticky、滚动条跑到整个内容区上。
          这是加了留白包裹层之后最容易踩的一处。 */}
      <div className="page-pad-x flex min-h-0 flex-1 flex-col pt-2.5 pb-3">
        <div className="card-module relative flex min-h-0 flex-1">
          <ResultsTable            attentionOnly={attentionOnly}
            onAttentionOnlyChange={setAttentionOnly}
          />
          {inspecting && (
            <DetailPanel
              key={inspecting.id}
              profile={inspecting}
              onClose={() => inspect(null)}
            />
          )}
        </div>
      </div>
    </div>
  );
}

/**
 * 汇总条里的分句。
 *
 * 只把**非零**的项拼进去：写成「0 个来源有分歧」会让用户以为
 * 「有分歧」这件事本身还是待办，而它一个都没有。
 */
function checkParts(stats: {
  unresolved: number;
  contested: number;
  damaged: number;
}): string {
  const parts: string[] = [];
  if (stats.unresolved > 0) {
    parts.push(t("results.check.partUnresolved", { count: stats.unresolved }));
  }
  if (stats.contested > 0) {
    parts.push(t("results.check.partContested", { count: stats.contested }));
  }
  if (stats.damaged > 0) {
    parts.push(t("results.check.partDamaged", { count: stats.damaged }));
  }
  return parts.join(" · ");
}

/** 耗时展示。扫描中还没有最终时长，用 `—` 占位而不是 0 秒 */
function secondsText(seconds: string | null): string {
  return seconds ?? t("common.dash");
}

/**
 * 从 mods 目录推出整合包根目录。
 *
 * `probeClient` 要的是整合包根（含 `mods/`、`config/`、`versions/`…），
 * 而结果页手里只有 `mods` 目录本身。不猜：只有末级名为 `mods`
 * （大小写不敏感、允许尾随分隔符）时才取父目录，其余返回 null，
 * 让用户在构建页自己选。
 */
function parentOfModsDir(path: string): string | null {
  const trimmed = path.replace(/[\\/]+$/, "");
  const sep = Math.max(trimmed.lastIndexOf("\\"), trimmed.lastIndexOf("/"));
  if (sep <= 0) return null;

  const last = trimmed.slice(sep + 1).toLowerCase();
  if (last !== "mods") return null;

  const parent = trimmed.slice(0, sep);
  return parent.length > 0 ? parent : null;
}
