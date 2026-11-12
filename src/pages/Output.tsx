/**
 * 落地到目录页。
 *
 * 把分类结果变成实际的文件复制动作。设计上刻意做了「先预览再执行」：
 * 用户能看到每个 jar 会去哪、总共多大、有几个会覆盖，
 * 确认之后才动手。文件操作用户必须能预期结果。
 *
 * ── 反馈口径 ──
 * 复制是**批量**任务，最容易出的问题是「部分失败」：
 * 原来只有一枚「失败 N 个」徽章，用户得往下滚才知道是哪几个文件。
 * 现在失败清单默认展开前三条，其余折叠成「还有 N 条」，并给一个打开目标目录的按钮。
 * 成功时按钮短暂变「已复制」——用户会怀疑到底复制上没。
 */

import { useEffect, useRef, useState } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import {
  AlertCircle,
  AlertTriangle,
  Check,
  CheckCircle2,
  Copy,
  FolderOpen,
  RotateCcw,
  Square,
} from "lucide-react";
import {
  Badge,
  Button,
  Callout,
  EmptyState,
  Radio,
  Section,
  SwitchField,
  TaskBar,
} from "../components/ui";
import { 条件区块 } from "../components/motion";
import { useApp } from "../store/app";
import { formatUserError, IN_TAURI } from "../lib/bridge";
import { SIDE_META, type CopyItem } from "../lib/types";
import { t } from "../i18n";
import { formatSize } from "../lib/units";

/** 失败清单默认展开的条数。其余折叠成「还有 N 条」 */
const FAILED_PREVIEW = 3;

/** 「已复制」短暂提示的停留时长 */
const COPIED_FLASH_MS = 2200;

/** 保留原生表格语义；首帧和尚未量出高度时也只挂载有界窗口。 */
export function OutputPreviewTable({ items }: { items: CopyItem[] }) {
  const scrollRef = useRef<HTMLDivElement>(null);
  const rowHeight = 28;
  const headerHeight = 32;
  const virtualizer = useVirtualizer({
    count: items.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => rowHeight,
    overscan: 8,
    scrollMargin: headerHeight,
    initialRect: { width: 800, height: 256 },
  });
  const window = virtualizer.getVirtualItems();
  const start = window[0]?.index ?? 0;
  const end = window.length ? window[window.length - 1]!.index + 1 : Math.min(24, items.length);
  const top = start * rowHeight;
  const bottom = Math.max(0, (items.length - end) * rowHeight);

  useEffect(() => {
    if (scrollRef.current) scrollRef.current.scrollTop = 0;
    virtualizer.measure();
  }, [items, virtualizer]);

  return (
    <div
      ref={scrollRef}
      className="max-h-64 overflow-auto rounded-[var(--radius-control)] bg-faint"
      tabIndex={0}
      role="region"
      aria-label={t("output.preview")}
    >
      <table className="table-flat w-full table-fixed text-micro" aria-rowcount={items.length + 1}>
        <colgroup><col style={{ width: "40%" }} /><col /><col style={{ width: 80 }} /></colgroup>
        <thead className="surface-chrome sticky top-0 z-1">
          <tr className="border-b border-hairline-strong text-left" style={{ height: headerHeight }}>
            <th className="px-2.5 py-1.5">{t("output.col.file")}</th>
            <th className="px-2 py-1.5">{t("output.col.target")}</th>
            <th className="px-2 py-1.5">{t("output.col.size")}</th>
          </tr>
        </thead>
        <tbody>
          {top > 0 && <tr aria-hidden="true"><td colSpan={3} style={{ height: top, padding: 0, border: 0 }} /></tr>}
          {items.slice(start, end).map((it, offset) => (
            <tr key={`${start + offset}:${it.to}`} aria-rowindex={start + offset + 2} style={{ height: rowHeight }}>
              <td className="px-2.5 py-1 font-mono text-ink-muted">
                <span className="block truncate" title={it.file_name}>{it.file_name}</span>
              </td>
              <td className="px-2 py-1">
                <span className="block truncate font-mono text-micro text-ink-faint" title={it.to}>{it.to}</span>
              </td>
              <td className="px-2 py-1 font-mono text-ink-faint tabular-nums whitespace-nowrap">{formatSize(it.file_size)}</td>
            </tr>
          ))}
          {bottom > 0 && <tr aria-hidden="true"><td colSpan={3} style={{ height: bottom, padding: 0, border: 0 }} /></tr>}
        </tbody>
      </table>
    </div>
  );
}

export function Output() {
  const result = useApp((s) => s.result);
  const scanning = useApp((s) => s.scanning);
  const live = useApp((s) => s.live);
  const config = useApp((s) => s.config);
  const patchConfig = useApp((s) => s.patchConfig);
  const previewOutput = useApp((s) => s.previewOutput);
  const invalidateOutputPreview = useApp((s) => s.invalidateOutputPreview);
  const applyOutput = useApp((s) => s.applyOutput);
  const preview = useApp((s) => s.outputPreview);
  const report = useApp((s) => s.outputReport);
  const lastApplyTargets = useApp((s) => s.lastApplyTargets);
  const applyTask = useApp((s) => s.applyTask);
  const cancelApply = useApp((s) => s.cancelApply);
  const openPathSafe = useApp((s) => s.openPathSafe);

  const [overwrite, setOverwrite] = useState(false);
  const [previewing, setPreviewing] = useState(false);
  const previewingRef = useRef(false);
  const [showAllFailed, setShowAllFailed] = useState(false);
  /** 复制成功后按钮短暂显示「已复制」 */
  const [justCopied, setJustCopied] = useState(false);
  const flashTimer = useRef<ReturnType<typeof setTimeout> | null>(null);

  const profiles = scanning ? live.filter(Boolean) : result?.profiles ?? live.filter(Boolean);

  useEffect(() => {
    invalidateOutputPreview();
    return invalidateOutputPreview;
  }, [invalidateOutputPreview]);

  // 「已复制」闪一下就走。定时器必须在卸载时清掉，
  // 否则快速切页面后还会对一个已卸载组件 setState。
  useEffect(() => {
    if (!justCopied) return;
    if (flashTimer.current) clearTimeout(flashTimer.current);
    flashTimer.current = setTimeout(() => {
      setJustCopied(false);
      flashTimer.current = null;
    }, COPIED_FLASH_MS);

    return () => {
      if (flashTimer.current) {
        clearTimeout(flashTimer.current);
        flashTimer.current = null;
      }
    };
  }, [justCopied]);

  // 换了一批数据（重扫 / 改判后预览作废）就把「还有 N 条」收回去，
  // 新的一轮失败应该从头看
  useEffect(() => {
    setShowAllFailed(false);
  }, [report]);

  if (!config) {
    return (
      <EmptyState
        icon={<Copy size={20} />}
        title={t("common.loading")}
        description=""
      />
    );
  }

  if (profiles.length === 0) {
    return (
      <EmptyState
        icon={<Copy size={20} />}
        title={t("output.empty.title")}
        description={t("output.empty.desc")}
      />
    );
  }

  const counts = {
    both: profiles.filter((p) => p.verdict.requirement === "both-sides").length,
    client: profiles.filter((p) => p.verdict.requirement === "display-only").length,
    pending: profiles.filter((p) => p.verdict.requirement === "unresolved").length,
  };

  const busy =
    applyTask.status === "running" || applyTask.status === "cancelling";

  async function doPreview() {
    if (previewingRef.current || busy || scanning || !IN_TAURI) return;
    previewingRef.current = true;
    setPreviewing(true);
    try {
      await previewOutput(overwrite);
    } catch (error) {
      useApp.getState().notify.error(t("error.withNextStep", { detail: formatUserError(error) }));
    } finally {
      previewingRef.current = false;
      setPreviewing(false);
    }
  }

  async function doApply() {
    setJustCopied(false);
    // 用返回值判断成败。`applyOutput` 内部会 catch 掉异常并写进任务状态，
    // 所以 `await` 正常返回**不代表复制成功**——失败时还会返回 false。
    const ok = await applyOutput(overwrite);
    // 只有真成功才点亮：失败时按钮不该假装成功
    setJustCopied(ok);
  }

  const failedShown = showAllFailed
    ? report?.failed ?? []
    : (report?.failed ?? []).slice(0, FAILED_PREVIEW);
  const failedRest = (report?.failed.length ?? 0) - failedShown.length;

  /** 三个落地目录里是否有人手填过（手填的优先于模式推导） */
  const hasCustomOutDir = Boolean(
    config.paths.server_out_dir ||
      config.paths.client_out_dir ||
      config.paths.pending_out_dir,
  );

  return (
    <div className="min-h-0 flex-1 overflow-auto">
      <div className="page-pad module-stack pb-8">
        {/* 只读不改：这句话必须一直在，用户对文件操作天然警惕 */}
        <Callout tone="info" icon={<AlertCircle size={12} />}>
          {t("output.safetyNotice")}
        </Callout>

        {/* 任务状态条置顶：复制过程中用户不必往下找进度。
            ⚠ 外面套「条件区块」：它出现/消失会把下面的目录结构整块推下去。 */}
        <条件区块 show={applyTask.status !== "idle"}>
          <TaskBar
            task={applyTask}
            title={t("task.applyTitle")}
            onOpenDir={
              lastApplyTargets
                ? () => void openPathSafe(lastApplyTargets.server)
                : undefined
            }
          />
        </条件区块>

        {/* 目录结构 */}
        <Section
          title={t("output.section.where")}
          description={t("output.section.whereDesc")}
          panel={false}
        >
          {/*
            ⚠ 这里原来是**两张相邻的 card-module**（三行分类去向 + 两行模式切换），
            中间断开成两块，读起来像两节内容。它们属于同一节，所以合成一张卡，
            行与行之间一条发丝线（记忆库 11.11 四：一节只允许一张卡）。
            行高统一 `px-4 py-2.5`。
          */}
          <div className="card-module divide-y divide-hairline">
            {(
              [
                ["both-sides", counts.both, config.paths.server_out_dir],
                ["display-only", counts.client, config.paths.client_out_dir],
                ["unresolved", counts.pending, config.paths.pending_out_dir],
              ] as const
            ).map(([req, count, dir]) => {
              const meta = SIDE_META[req];
              const tone =
                req === "both-sides"
                  ? "keep"
                  : req === "display-only"
                    ? "drop"
                    : "unsure";
              return (
                <div key={req} className="flex items-center gap-3 px-4 py-2.5">
                  <Badge tone={tone} dot>
                    {meta.label()}
                  </Badge>
                  <span className="font-mono text-hero leading-none font-semibold text-ink tabular-nums">
                    {count}
                  </span>
                  <span className="text-micro text-ink-faint">
                    {t("common.unitCount")}
                  </span>
                  <div className="ml-auto min-w-0 max-w-[55%] text-right">
                    <p
                      className="truncate font-mono text-micro text-ink-muted"
                      title={dir ?? undefined}
                    >
                      {dir ?? t("output.unsetWillDerive")}
                    </p>
                  </div>
                </div>
              );
            })}

            {/* 模式切换：同一张卡的下两行。单选，用 Radio 而不是手写圆点。
                ⚠ **不再顺手清空三个自定义目录。**
                原来两个 onChange 里都写了 `*_out_dir = null`，于是用户在
                设置页填好的三个目录，回到这里切一次模式就被抹掉，
                没有提示也不能撤销——而他切模式可能只是想看看另一种排布。
                三个目录与模式本来就不冲突：后端拼路径时非空值优先，
                为空才按模式推导。所以这里只改模式本身。 */}
            <div className="px-4 py-2.5">
              <Radio
                checked={config.paths.output_mode === "subdir"}
                disabled={busy || previewing || scanning}
                onChange={() =>
                  void patchConfig((c) => {
                    c.paths.output_mode = "subdir";
                  })
                }
                label={t("output.mode.subdir")}
                hint={t("output.mode.subdirHint")}
              />
            </div>
            <div className="px-4 py-2.5">
              <Radio
                checked={config.paths.output_mode === "sibling"}
                disabled={busy || previewing || scanning}
                onChange={() =>
                  void patchConfig((c) => {
                    c.paths.output_mode = "sibling";
                  })
                }
                label={t("output.mode.sibling")}
                hint={t("output.mode.siblingHint")}
              />
            </div>

            {/*
              三个目录里有任意一个是手填的，模式就只管剩下那两个。
              不说明的话，用户切了模式发现路径没变，会以为切换失效了——
              而实际是「他手填的那个目录优先」，这是正确的行为。
            */}
            {hasCustomOutDir && (
              <p className="px-4 py-2.5 text-micro leading-relaxed text-ink-faint">
                {t("output.mode.overridden")}
              </p>
            )}
          </div>
        </Section>

        {/* 预览 / 执行
            ── 「执行选项」并进来了 ──
            原来它单独占一节：一个 Section 标题 + 一张只有一个开关的卡，
            三行内容撑出一整节的高度。它本来就是「执行时的一个选项」，
            放在这一节的卡片顶部、按钮之上，语义更顺，页面也少一节。
            现在页面只剩三节（复制到哪 / 预览与执行 / 执行结果）。 */}
        <Section title={t("output.section.run")} panel={false}>
          <div className="card-module divide-y divide-hairline">
            <div className="px-4">
              <SwitchField
                label={t("output.overwrite")}
                hint={t("output.overwriteHint")}
                checked={overwrite}
                disabled={busy || previewing || scanning}
                onChange={(value) => {
                  invalidateOutputPreview();
                  setOverwrite(value);
                }}
                last
              />
            </div>

            <div className="flex flex-wrap items-center gap-2 px-4 py-2.5">
              <Button
                icon={<Copy size={12} />}
                onClick={() => void doPreview()}
                loading={previewing}
                disabled={!IN_TAURI || busy || scanning}
                disabledReason={!IN_TAURI ? t("output.needDesktop") : t("task.running")}
              >
                {t("output.preview")}
              </Button>

              {busy ? (
                <Button
                  variant="danger"
                  icon={<Square size={12} />}
                  // 取消中不再可点：重复发取消没有意义，而且会让用户以为
                  // 「按了没反应」。真正的停止在后端复制的下一个文件边界。
                  disabled={applyTask.status === "cancelling"}
                  onClick={() => void cancelApply()}
                >
                  {applyTask.status === "cancelling"
                    ? t("task.cancelling")
                    : t("classify.stop")}
                </Button>
              ) : (
                <Button
                  variant="primary"
                  icon={
                    justCopied ? <Check size={12} /> : <CheckCircle2 size={12} />
                  }
                  onClick={() => void doApply()}
                  disabled={!IN_TAURI || !preview || previewing || scanning}
                  disabledReason={!IN_TAURI ? t("output.needDesktop") : scanning || previewing ? t("task.running") : t("output.applyNeedPreview")}
                >
                  {justCopied
                    ? t("output.copied", { count: report?.copied.length ?? 0 })
                    : t("output.apply")}
                </Button>
              )}

              {preview && (
                <span className="text-micro text-ink-faint tabular-nums">
                  {t("output.fileSummary", {
                    count: preview.items.length,
                    size: formatSize(preview.total_bytes),
                  })}
                  {preview.conflicts > 0 && (
                    <span className="ml-1.5 text-unsure">
                      {t("output.conflictCount", { count: preview.conflicts })}
                    </span>
                  )}
                </span>
              )}
            </div>

            {!IN_TAURI && (
              <div className="px-4 py-2.5">
                <Callout tone="warning">{t("output.needDesktop")}</Callout>
              </div>
            )}

            {/* 预览清单。
                表头 `sticky top-0` 之所以有效，是因为滚动发生在**这个**容器里
                （`overflow-auto` + `max-h-64`），而不是页面。 */}
            {preview && preview.items.length > 0 && (
              <div className="p-3">
                <OutputPreviewTable items={preview.items} />
              </div>
            )}
          </div>
        </Section>

        {/* 执行结果。同「一节一张卡」：`panel={false}` + 自己画一张卡，内容按行分 */}
        {report && (
          <Section title={t("output.section.result")} panel={false}>
            <div className="card-module divide-y divide-hairline">
              <div className="flex flex-wrap items-center gap-3 px-4 py-2.5">
                <Badge tone="keep">
                  {t("output.copied", { count: report.copied.length })}
                </Badge>
                {report.skipped.length > 0 && (
                  <Badge tone="unsure">
                    {t("output.skipped", { count: report.skipped.length })}
                  </Badge>
                )}
                {report.failed.length > 0 && (
                  <Badge tone="danger">
                    {t("output.failed", { count: report.failed.length })}
                  </Badge>
                )}
                <span className="text-micro text-ink-faint tabular-nums">
                  {t("output.totalSize", {
                    size: formatSize(report.total_bytes),
                  })}
                </span>
                {report.cancelled && (
                  <Badge tone="neutral">
                    <RotateCcw size={12} />
                    {t("output.interrupted")}
                  </Badge>
                )}
              </div>

              {/* 复制完最常做的两件事：去看结果、或者发现选错了目录要重来。
                  目标目录取自 `lastApplyTargets`——预览在复制成功后已被清空，
                  从 `preview` 取会让这两个按钮永远置灰。 */}
              {IN_TAURI && report.copied.length > 0 && (
                <div className="px-4 py-2.5">
                  <div className="button-group-surface flex w-fit max-w-full flex-wrap gap-1.5">
                  <Button
                    size="sm"
                    icon={<FolderOpen size={12} />}
                    onClick={() => {
                      const target = lastApplyTargets?.server;
                      if (target) void openPathSafe(target);
                    }}
                    disabled={!lastApplyTargets?.server}
                  >
                    {t("output.openServerDir")}
                  </Button>
                  <Button
                    size="sm"
                    variant="ghost"
                    icon={<FolderOpen size={12} />}
                    onClick={() => {
                      const target = lastApplyTargets?.pending;
                      if (target) void openPathSafe(target);
                    }}
                    disabled={!lastApplyTargets?.pending}
                  >
                    {t("output.openPendingDir")}
                  </Button>
                  </div>
                </div>
              )}

              {/* 失败清单：默认展开前三条，其余折叠 */}
              {report.failed.length > 0 && (
                <div className="space-y-1.5 px-4 py-2.5">
                  {failedShown.map((f) => (
                    <p
                      key={f.file_name}
                      className="flex items-start gap-1.5 text-micro leading-relaxed text-destructive"
                    >
                      <AlertTriangle size={12} className="mt-0.5 shrink-0" />
                      <span className="min-w-0">
                        {/* 文件名用等宽、单独断行 —— 失败原因里往往带着长路径，
                            和文件名挤在一行会两头都被截断 */}
                        <span className="block font-mono break-all">
                          {f.file_name}
                        </span>
                        <span className="block break-all text-destructive/85">
                          {f.reason}
                        </span>
                      </span>
                    </p>
                  ))}

                  {failedRest > 0 && (
                    <Button
                      size="sm"
                      variant="ghost"
                      onClick={() => setShowAllFailed(true)}
                    >
                      {t("common.more", { count: failedRest })}
                    </Button>
                  )}

                  {showAllFailed && report.failed.length > FAILED_PREVIEW && (
                    <Button
                      size="sm"
                      variant="ghost"
                      onClick={() => setShowAllFailed(false)}
                    >
                      {t("common.collapse")}
                    </Button>
                  )}
                </div>
              )}

              {report.skipped.length > 0 && (
                <p className="px-4 py-2.5 text-micro leading-relaxed text-ink-faint">
                  {t("output.skippedHint")}
                </p>
              )}
            </div>
          </Section>
        )}
      </div>
    </div>
  );
}
