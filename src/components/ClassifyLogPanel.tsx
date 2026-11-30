/** 分类日志默认显示所有级别，最新在上；列表检索仅覆盖最近 500 条。 */

import { useId, useMemo, useRef, useState } from "react";
import { AlertTriangle, FileDown, FileText, FolderOpen, Info, Maximize2, Minimize2, Search } from "lucide-react";
import { Badge, Button, Callout, Checkbox, IconButton, Input, Section } from "./ui";
import { useApp } from "../store/app";
import type { ClassifyLogEntry, ClassifyLogLevel, ExportMode, ExportResult } from "../lib/bridge";
import { formatUserError, IN_TAURI } from "../lib/bridge";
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
  const openPathSafe = useApp((s) => s.openPathSafe);

  const [filter, setFilter] = useState<LevelFilter>("all");
  const [keyword, setKeyword] = useState("");
  const [exporting, setExporting] = useState(false);
  const [exported, setExported] = useState<ExportResult | null>(null);
  const [diagnostic, setDiagnostic] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [focused, setFocused] = useState(false);
  const scrollId = useId();
  const focusButton = useRef<HTMLButtonElement>(null);

  // 缓冲区按序号升序发布；只反转尾部窗口，不修改原始日志顺序。
  const recent = useMemo(() => log.slice(-RENDER_LIMIT).reverse(), [log]);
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
    const mode: ExportMode = diagnostic ? "diagnostic" : "share";
    const runId = log.at(-1)?.run_id ?? undefined;
    setDiagnostic(false);
    setExporting(true);
    setError(null);
    setExported(null);
    try {
      const batch = await exportLog(mode, runId);
      setExported(batch);
      if (batch.failures.length === 0) {
        notify.success(t("log.exported", { count: batch.files.length }));
      } else if (batch.files.length > 0) {
        notify.warning(t("export.partial", { count: batch.files.length, failed: batch.failures.length }));
      } else {
        notify.error(t("export.failed"));
      }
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
      className={standalone ? "classify-log-panel classify-log-panel-fill" : "classify-log-panel"}
      action={standalone && <IconButton
        ref={focusButton}
        type="button"
        className="classify-log-focus"
        label={t("log.focus")}
        icon={focused ? <Minimize2 size={14} aria-hidden /> : <Maximize2 size={14} aria-hidden />}
        active={focused}
        aria-controls={scrollId}
        onClick={() => setFocused(!focused)}
        onKeyDown={(event) => {
          if (!focused || event.key !== "Escape") return;
          event.preventDefault();
          event.stopPropagation();
          setFocused(false);
        }}
      />}
    >
      <div className="classify-log-card" data-log-focused={focused || undefined}
        onKeyDown={(event) => {
          if (!focused || event.defaultPrevented || event.key !== "Escape") return;
          event.preventDefault();
          event.stopPropagation();
          setFocused(false);
          focusButton.current?.focus();
        }}
      >
        <div className="classify-log-toolbar">
          <div className="classify-log-filters">
            <Button
              variant="ghost"
              aria-pressed={filter === "all"}
              aria-controls={scrollId}
              size="sm"
              onClick={() => setFilter("all")}
            >
              <FileText size={12} aria-hidden />
              {t("log.filter.all", { count: log.length })}
            </Button>
            <Button
              variant="ghost"
              aria-pressed={filter === "problems"}
              aria-controls={scrollId}
              size="sm"
              onClick={() => setFilter("problems")}
            >
              <AlertTriangle size={12} aria-hidden />
              {t("log.filter.problems", { count: problems })}
            </Button>
          </div>

          <div className="classify-log-actions">
            <Input
              dense
              ghost
              aria-controls={scrollId}
              value={keyword}
              onChange={(e) => setKeyword(e.target.value)}
              placeholder={t("log.searchPlaceholder")}
              aria-label={t("log.searchPlaceholder")}
              leading={<Search size={12} aria-hidden />}
              wrapperClassName="search-field min-w-0 max-w-full basis-44"
            />
            <Button size="sm" variant="ghost" icon={<FileDown size={12} aria-hidden />} loading={exporting}
              onClick={() => void doExport()} disabled={log.length === 0 || !IN_TAURI} disabledReason={!IN_TAURI ? t("results.exportNeedDesktop") : undefined}>
              {t("log.export")}
            </Button>
          </div>
        </div>

        {IN_TAURI && <div className="classify-log-diagnostic">
          <Checkbox checked={diagnostic} disabled={exporting || log.length === 0} onChange={setDiagnostic}
            label={t("log.exportDiagnostic")} hint={t("log.exportDiagnosticHint")} />
          <p className="text-micro text-ink-muted">{t("log.exportShareHint")}</p>
        </div>}

        {log.length > RENDER_LIMIT && (
          <p className="classify-log-window-hint text-micro text-ink-faint">
            {t("log.windowHint", { shown: recent.length, total: log.length })}
          </p>
        )}

        <div id={scrollId} role="region" aria-label={t("log.entries")} tabIndex={0} className="classify-log-scroll selectable">
          {shown.length === 0 ? (
            <p className="classify-log-empty text-meta text-ink-muted">{t(log.length === 0 ? "log.empty" : "log.noMatch")}</p>
          ) : (
            <ul className="divide-y divide-hairline">
              {shown.map((e) => (
                <li key={e.seq} className="classify-log-entry">
                  <span className="font-mono text-micro text-ink-faint tabular-nums">
                    {(e.elapsed_ms / 1000).toFixed(1)}s
                  </span>
                  <Badge tone={levelTone(e.level)} mono>
                    {levelLabel(e.level)}
                  </Badge>
                  <span className="classify-log-entry-text text-meta text-ink-muted">
                    {entryText(e)}
                  </span>
                </li>
              ))}
            </ul>
          )}
        </div>

        {/* 说明与结果：丢弃条数必须如实告知，否则用户会以为日志是完整的 */}
        <div className="classify-log-footer">
          <p className="flex items-start gap-1.5 text-micro text-ink-faint">
            <Info size={12} className="mt-0.5 shrink-0" aria-hidden />
            {droppedAtLeast
              ? t("log.droppedAtLeastHint", { count: dropped })
              : dropped > 0 ? t("log.droppedHint", { count: dropped }) : t("log.keepHint")}
          </p>
          {exported && (
            <div className="space-y-1 text-micro">
              {exported.failures.length > 0 && <div role="alert" className="text-danger">
                <p>{exported.files.length ? t("export.partial", { count: exported.files.length, failed: exported.failures.length }) : t("export.failed")}</p>
                <ul>{exported.failures.map(({ format, reason }) => (
                  <li key={format} className="break-words">{t("export.failedFormat", { format: format === "text" ? "TXT" : "JSONL", reason })}</li>
                ))}</ul>
              </div>}
              {exported.directory && <Button size="sm" variant="secondary" icon={<FolderOpen size={12} aria-hidden />}
                onClick={() => { if (exported.directory) void openPathSafe(exported.directory); }}>{t("export.openFolder")}</Button>}
              {exported.files.length > 0 && <ul>{exported.files.map((path) => (
                <li key={path} className="flex min-w-0 items-center gap-1">
                  <span title={path} className="break-all">{t("log.exportedTo", { path })}</span>
                  <Button size="sm" variant="ghost" onClick={() => void openPathSafe(path)}>{t("export.openFile")}</Button>
                </li>
              ))}</ul>}
            </div>
          )}
          {error && <Callout tone="warning">{error}</Callout>}
        </div>
      </div>
    </Section>
  );
}
