/** 数据源开关、查询顺序与并发设置。 */

import { useEffect, useState } from "react";
import { AlertCircle, Check, Info, Lock, Server, ShieldAlert } from "lucide-react";
import clsx from "clsx";
import { Badge, Callout, Input, Section, Switch } from "../../components/ui";
import type { SourceView } from "../../lib/types";
import { useApp } from "../../store/app";
import { t } from "../../i18n";

/** 每个来源的补充说明，前端展示用 */
const SOURCE_NOTES: Record<string, string> = {
  minekuai: t("src.note.minekuai"),
  modrinth: t("src.note.modrinth"),
  mcmod: t("src.note.mcmod"),
  curseforge: t("src.note.curseforge"),
};

/**
 * 展示用元信息。
 *
 * 三项都与 `SOURCE_NOTES` 的正文一致，不引入任何新事实：
 * - `defaultOn`：必须与后端 `Config::default()` 的实际默认值逐条一致，
 *   否则界面说「默认关闭」而扫描其实在访问它——用户会以为自己关掉了
 * - `proxy` / `captcha`：直接取自各来源的说明文字
 *
 * ⚠ `mcmod` 的 `defaultOn` 是 `true`（2026-11-05 用户拍板改的）。
 * 理由见 `triage-config` 里 `Config::default()` 的注释：jar 元数据
 * **结构上**判不出「服务端能不能装」，MC百科的「运行环境」字段是唯一
 * 直接回答这个问题的来源。`captcha` 仍是 `true`——它确实可能要求
 * 人工验证，这两件事不矛盾：默认开，但撞上验证会如实报告并跳过。
 *
 * 表里没有的 id（后端将来新增来源）一律按「默认关闭、不需要代理、不会遇验证码」展示，
 * 这是最保守的假设——不会让用户误以为某个陌生站点是安全的默认开启项。
 */
interface SourceMeta {
  defaultOn: boolean;
  proxy: boolean;
  captcha: boolean;
}

const SOURCE_META: Record<string, SourceMeta> = {
  mcmod: { defaultOn: true, proxy: false, captcha: true },
  minekuai: { defaultOn: true, proxy: false, captcha: false },
  modrinth: { defaultOn: true, proxy: false, captcha: false },
  curseforge: { defaultOn: false, proxy: true, captcha: false },
};

const FALLBACK_META: SourceMeta = {
  defaultOn: false,
  proxy: false,
  captcha: false,
};

function SourceConcurrency({ source }: { source: SourceView }) {
  const configured = useApp((s) => s.config?.sources.find((item) => item.id === source.id)?.concurrency);
  const patchConfig = useApp((s) => s.patchConfig);
  const value = configured == null ? source.concurrency : Math.min(12, Math.max(1, configured));
  const [draft, setDraft] = useState(String(value));
  const [invalid, setInvalid] = useState(false);

  useEffect(() => {
    setDraft(String(value));
    setInvalid(false);
  }, [value]);

  function commit() {
    if (!/^\d+$/.test(draft) || Number(draft) < 1 || Number(draft) > 12) {
      setInvalid(true);
      return;
    }
    const next = Number(draft);
    setInvalid(false);
    setDraft(String(next));
    if (next === value) return;
    void patchConfig((config) => {
      const entry = config.sources.find((item) => item.id === source.id);
      if (entry) entry.concurrency = next;
      else config.sources.push({ id: source.id, enabled: source.enabled, order: source.order, concurrency: next });
    });
  }

  const errorId = `source-concurrency-${source.id}-error`;
  return (
    <div className="flex flex-col items-end gap-1">
      <div className="flex items-center gap-1.5">
        <span className="text-micro text-ink-faint">{t("src.concurrencyShort")}</span>
        <Input
          type="number"
          inputMode="numeric"
          min={1}
          max={12}
          step={1}
          dense
          wrapperClassName="w-16 flex-none"
          aria-label={t("src.concurrency", { name: source.label })}
          aria-invalid={invalid}
          aria-describedby={invalid ? errorId : undefined}
          value={draft}
          onChange={(event) => { setDraft(event.target.value); setInvalid(false); }}
          onBlur={commit}
          onKeyDown={(event) => {
            if (event.key === "Enter") {
              event.preventDefault();
              event.currentTarget.blur();
            }
          }}
        />
      </div>
      {invalid && <span id={errorId} role="alert" className="text-micro text-unsure">{t("src.concurrencyInvalid")}</span>}
    </div>
  );
}

export function SourcesSettings() {
  const sources = useApp((s) => s.sources);
  const toggleSource = useApp((s) => s.toggleSource);
  const loading = useApp((s) => s.loadingConfig);
  const error = useApp((s) => s.configError);

  const enabled = sources.filter((s) => s.enabled);

  return (
    <div className="module-stack">
      {error && (
        <Callout tone="warning" icon={<AlertCircle size={12} />}>
          {error}
        </Callout>
      )}

      {/*
        ── 数据源：一张模块卡里的若干行 ──
        ⚠ `panel={false}`：内容自己就是那张卡。
        若把 `card-module` 塞进 `Section panel` 的卡片里，就是卡片里
        再画一张卡片——两层同色、双重圆角、双重内边距，
        正是用户说的「到处都是框」。
      */}
      <Section title={t("src.title")} description={t("src.desc")} panel={false}>
        {loading ? (
          <div className="card-module px-4 py-2.5 text-meta text-muted-foreground">
            {t("src.reading")}
          </div>
        ) : (
          <div className="card-module divide-y divide-hairline">
            {sources.map((s) => {
              const meta = SOURCE_META[s.id] ?? FALLBACK_META;
              const note = SOURCE_NOTES[s.id] ?? t("src.noNotes");
              /*
               * 前置要求（「需要人工过一次验证」这类）与说明正文是同一件事，
               * 正文里已经写过了。这里把它并进 tooltip，不再单独占一行——
               * 单独一行会让恰好需要提醒的那两个来源比其它来源高一倍。
               */
              const fullNote = s.prerequisite
                ? `${note} ${s.prerequisite}`
                : note;

              return (
                <div
                  key={s.id}
                  className={clsx(
                    "grid grid-cols-[1fr_auto] items-center gap-3 px-4 py-2.5 transition-colors",
                    // 关闭的来源压暗一点：一眼能看出「这一条这次不会被访问」
                    !s.enabled && "opacity-70",
                  )}
                >
                  {/* 整块可点：热区从 38×22 扩大到左半屏，与 SwitchField 的行为一致 */}
                  <button
                    type="button"
                    onClick={() => void toggleSource(s.id, !s.enabled)}
                    className="min-w-0 text-left"
                  >
                    <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-0.5">
                      <Server
                        size={14}
                        className={clsx(
                          "shrink-0",
                          s.enabled ? "text-primary" : "text-ink-faint",
                        )}
                      />
                      <span className="min-w-0 truncate text-body leading-tight font-medium text-ink">
                        {s.label}
                      </span>
                      <Badge tone={s.enabled ? "brand" : "neutral"} mono>
                        {t("src.priority", { order: s.order })}
                      </Badge>
                      <span className="shrink-0 text-micro text-ink-faint">
                        {meta.defaultOn
                          ? t("src.defaultOn")
                          : t("src.defaultOff")}
                      </span>
                      {/* 只在「需要」时出现：否定的那两枚标记不改变任何操作 */}
                      {meta.proxy && (
                        <Badge tone="unsure">
                          <Lock size={12} />
                          {t("src.needProxy")}
                        </Badge>
                      )}
                      {meta.captcha && (
                        <Badge tone="unsure">
                          <ShieldAlert size={12} />
                          {t("src.mayCaptcha")}
                        </Badge>
                      )}
                      {s.enabled && (
                        <span className="flex shrink-0 items-center gap-0.5 text-micro text-keep">
                          <Check size={12} />
                          {t("src.enabled")}
                        </span>
                      )}
                    </div>

                    <p
                      className="mt-0.5 truncate text-micro leading-snug text-muted-foreground"
                      title={fullNote}
                    >
                      {note}
                    </p>
                  </button>

                  <div className="flex flex-wrap items-center justify-end gap-3">
                    <SourceConcurrency source={s} />
                    <Switch
                      checked={s.enabled}
                      onChange={(v) => void toggleSource(s.id, v)}
                      label={t("src.enableLabel", { name: s.label })}
                    />
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </Section>

      <p className="text-micro leading-relaxed text-ink-faint">{t("src.concurrencyHint")}</p>

      {enabled.length === 0 && (
        <Callout tone="warning">{t("src.noneEnabled")}</Callout>
      )}

      <Callout tone="info" icon={<Info size={12} />}>
        {t("src.safetyNotice")}
      </Callout>
    </div>
  );
}
