/**
 * 分类过程日志面板。
 *
 * 解决的问题：用户看到某个模组被判成「待确认」，却不知道为什么——
 * 是没读到描述符、查询词没发对、还是站点说没收录？这些信息原先只存在于
 * 运行日志里，而运行日志混着启动打点与 HTTP 重试，几百行里翻不出答案。
 *
 * 这里把「每个模组发生过什么」按模组聚合展示，并支持一键导出。
 *
 * ── 三个取舍 ──
 *
 * 1. **默认只显示警告与错误**。一次正常扫描会产生上万条 info，
 *    全展开等于把有用的那几十条淹掉；用户想看细节时再切「全部」。
 * 2. **列表有渲染上限**。日志最多两万条，全量渲染会让界面卡死；
 *    这里只渲染最近的若干条，并明确告诉用户被截断了——导出不受影响。
 * 3. **导出走目录选择**。与报告导出一致，不偷偷写文件。
 */

import { useMemo, useState } from "react";
import { AlertTriangle, Download, FileText, Info, Loader2, Search } from "lucide-react";
import { Badge, Button, Callout, Input, Section } from "../components/ui";
import { useApp } from "../store/app";
import type { ClassifyLogEntry, ClassifyLogLevel } from "../lib/bridge";
import { formatUserError, IN_TAURI } from "../lib/bridge";
import { open } from "@tauri-apps/plugin-dialog";
import { t } from "../i18n";

/** 一次最多渲染多少条。超出的部分只提示、不渲染。 */
const RENDER_LIMIT = 500;

type LevelFilter = "problems" | "all";

/** 级别对应的视觉语气。info 用中性色，避免整屏都是红黄。 */
function levelTone(level: ClassifyLogLevel): "neutral" | "unsure" | "drop" {
  if (level === "error") return "drop";
  if (level === "warn") return "unsure";
  return "neutral";
}

function levelLabel(level: ClassifyLogLevel): string {
  if (level === "error") return t("log.level.error");
  if (level === "warn") return t("log.level.warn");
  return t("log.level.info");
}

/** 把一条日志压成一行可读文本：时间 + 主体 + 说明。 */
function entryText(e: ClassifyLogEntry): string {
  const parts: string[] = [];
  if (e.mod_id) parts.push(e.mod_id);
  if (e.source) parts.push(`<${e.source}>`);
  const head = parts.length > 0 ? `${parts.join(" ")}：` : "";
  return `${head}${e.message}`;
}

export function ClassifyLogPanel({ standalone = false }: { standalone?: boolean } = {}) {
  const log = useApp((s) => s.classifyLog);
  const dropped = useApp((s) => s.classifyLogDropped);
  const droppedAtLeast = useApp((s) => s.classifyLogDroppedAtLeast);
  const exportLog = useApp((s) => s.exportClassifyLog);
  const notify = useApp((s) => s.notify);

  const [filter, setFilter] = useState<LevelFilter>("problems");
  const [keyword, setKeyword] = useState("");
  const [exporting, setExporting] = useState(false);
  const [exported, setExported] = useState<string[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  // 搜索与级别过滤只检查尾部窗口，不在每次输入时遍历全部两万条日志。
  const recent = useMemo(() => log.slice(-RENDER_LIMIT), [log]);
  const shown = useMemo(() => {
    const needle = keyword.trim().toLowerCase();
    return recent.filter((e) => {
      if (filter === "problems" && e.level === "info") return false;
      if (!needle) return true;
      return (
        (e.mod_id ?? "").toLowerCase().includes(needle) ||
        (e.file_name ?? "").toLowerCase().includes(needle) ||
        e.message.toLowerCase().includes(needle)
      );
    });
  }, [recent, filter, keyword]);

  const problems = useMemo(() => log.filter((e) => e.level !== "info").length, [log]);

  async function doExport() {
    if (exporting || log.length === 0 || !IN_TAURI) return;
    setExporting(true);
    setError(null);
    setExported(null);
    try {
      const dir = await open({ directory: true, multiple: false, title: t("log.pickDir") });
      if (typeof dir !== "string") {
        setExporting(false);
        return;
      }
      const files = await exportLog(dir);
      setExported(files);
      notify.success(t("log.exported", { count: files.length }));
    } catch (e) {
      const detail = formatUserError(e);
      setError(detail);
      notify.error(t("error.withNextStep", { detail }));
    } finally {
      setExporting(false);
    }
  }

  return (
    <Section
      title={t("log.title")}
      description={t("log.desc")}
      panel={false}
      className={standalone ? "flex min-h-0 flex-1 flex-col" : undefined}
    >
      <div className={standalone ? "card-module flex min-h-0 flex-1 flex-col divide-y divide-hairline" : "card-module divide-y divide-hairline"}>
        {/* 工具条：筛选 + 搜索 + 导出 */}
        <div className="flex shrink-0 flex-wrap items-center gap-2 px-4 py-2.5">
          <div className="flex items-center gap-1">
            <Button
              variant={filter === "problems" ? "primary" : "ghost"}
              size="sm"
              onClick={() => setFilter("problems")}
            >
              <AlertTriangle size={12} />
              {t("log.filter.problems", { count: problems })}
            </Button>
            <Button
              variant={filter === "all" ? "primary" : "ghost"}
              size="sm"
              onClick={() => setFilter("all")}
            >
              <FileText size={12} />
              {t("log.filter.all", { count: log.length })}
            </Button>
          </div>

          <div className="ms-auto flex min-w-0 max-w-full flex-wrap items-center gap-2">
            <Input
              dense
              value={keyword}
              onChange={(e) => setKeyword(e.target.value)}
              placeholder={t("log.searchPlaceholder")}
              aria-label={t("log.searchPlaceholder")}
              leading={<Search size={12} />}
              wrapperClassName="min-w-0 max-w-full flex-1 basis-44"
            />
            <Button size="sm" onClick={() => void doExport()} disabled={exporting || log.length === 0 || !IN_TAURI} disabledReason={!IN_TAURI ? t("results.exportNeedDesktop") : undefined}>
              {exporting ? <Loader2 size={12} className="animate-spin" /> : <Download size={12} />}
              {t("log.export")}
            </Button>
          </div>
        </div>

        {log.length > RENDER_LIMIT && (
          <p className="shrink-0 px-4 py-1.5 text-micro text-ink-faint">
            {t("log.windowHint", { shown: recent.length, total: log.length })}
          </p>
        )}

        {/* 空状态：区分「还没扫描」与「筛选后为空」 */}
        {log.length === 0 ? (
          <div className={standalone ? "min-h-0 flex-1 overflow-auto px-4 py-6 text-center text-meta text-muted-foreground" : "px-4 py-6 text-center text-meta text-muted-foreground"}>
            {t("log.empty")}
          </div>
        ) : shown.length === 0 ? (
          <div className={standalone ? "min-h-0 flex-1 overflow-auto px-4 py-6 text-center text-meta text-muted-foreground" : "px-4 py-6 text-center text-meta text-muted-foreground"}>
            {t("log.noMatch")}
          </div>
        ) : (
          <div className={standalone ? "classify-log-scroll min-h-0 flex-1 overflow-auto" : "max-h-80 overflow-auto"}>
            <ul className="divide-y divide-hairline">
              {shown.map((e) => (
                <li key={e.seq} className="flex items-start gap-2 px-4 py-1.5">
                  <span className="shrink-0 font-mono text-micro text-ink-faint tabular-nums">
                    {(e.elapsed_ms / 1000).toFixed(1)}s
                  </span>
                  <Badge tone={levelTone(e.level)} mono>
                    {levelLabel(e.level)}
                  </Badge>
                  <span className="min-w-0 flex-1 text-meta leading-snug text-ink-muted break-words">
                    {entryText(e)}
                  </span>
                </li>
              ))}
            </ul>
          </div>
        )}

        {/* 说明与结果：丢弃条数必须如实告知，否则用户会以为日志是完整的 */}
        <div className="shrink-0 space-y-1.5 px-4 py-2.5">
          <p className="flex items-start gap-1.5 text-micro leading-relaxed text-ink-faint">
            <Info size={12} className="mt-0.5 shrink-0" />
            {droppedAtLeast
              ? t("log.droppedAtLeastHint", { count: dropped })
              : dropped > 0 ? t("log.droppedHint", { count: dropped }) : t("log.keepHint")}
          </p>
          {exported && (
            <p className="text-micro text-ink-faint">
              {t("log.exportedTo", { path: exported[0] ?? "" })}
            </p>
          )}
          {error && <Callout tone="warning">{error}</Callout>}
        </div>
      </div>
    </Section>
  );
}
