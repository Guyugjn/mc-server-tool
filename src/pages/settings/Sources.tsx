/** 数据源开关、查询顺序与并发设置。 */

import { useEffect, useState } from "react";
import { AlertCircle, Check, Info, Lock, Server, ShieldAlert } from "lucide-react";
import clsx from "clsx";
import { Badge, Callout, Input, Switch } from "../../components/ui";
import { SettingGroup } from "./SettingGroup";
import { CurseForgeCredentials } from "../../components/CurseForgeCredentials";
import type { SourceView } from "../../lib/types";
import { useApp } from "../../store/app";
import { t } from "../../i18n";

const PRIORITY_LABELS = {
  hint: "src.priorityIdentity",
  curated: "src.priorityCurated",
  verified: "src.priorityVerified",
} as const satisfies Record<SourceView["verdict_priority"], string>;

function SourceConcurrency({ source }: { source: SourceView }) {
  const configured = useApp((s) => s.config?.sources.find((item) => item.id === source.id)?.concurrency);
  const patchConfig = useApp((s) => s.patchConfig);
  const { concurrency_min: min, concurrency_max: max } = source;
  const value = configured == null
    ? source.concurrency
    : Math.min(max, Math.max(min, configured));
  const [draft, setDraft] = useState(String(value));
  const [invalid, setInvalid] = useState(false);

  useEffect(() => {
    setDraft(String(value));
    setInvalid(false);
  }, [value, min, max]);

  function commit() {
    const next = Number(draft);
    if (!/^\d+$/.test(draft) || next < min || next > max) {
      setInvalid(true);
      return;
    }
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
          min={min}
          max={max}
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
      {invalid && <span id={errorId} role="alert" className="text-micro text-unsure">{t("src.concurrencyInvalid", { min, max })}</span>}
    </div>
  );
}

export function SourcesSettings() {
  const sources = useApp((s) => s.sources);
  const toggleSource = useApp((s) => s.toggleSource);
  const desiredSources = useApp((s) => s.config?.sources);
  const loading = useApp((s) => s.loadingConfig);
  const error = useApp((s) => s.configError);

  const enabled = sources.filter((s) => s.enabled);
  const saving = new Set(sources.filter((source) => {
    const desired = desiredSources?.find((item) => item.id === source.id);
    return desired && desired.enabled !== source.enabled;
  }).map((source) => source.id));

  return (
    <div className="settings-sections">
      {error && (
        <div role="alert">
          <Callout tone="warning" icon={<AlertCircle size={12} />}>
            {error}
          </Callout>
        </div>
      )}

      <SettingGroup title={t("src.title")} description={t("src.desc")}>
        {loading ? (
          <p className="settings-block text-meta text-ink-muted" role="status">{t("src.reading")}</p>
        ) : sources.map((s) => (
          <div
            key={s.id}
            className="settings-row"
          >
            {/* 整块可点：热区从 38×22 扩大到左半屏，与 SwitchField 的行为一致 */}
            <button
              type="button"
              onClick={() => void toggleSource(s.id, !s.enabled)}
              disabled={saving.has(s.id)}
              className="settings-copy text-start"
            >
              <span className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-0.5">
                <Server
                  size={14}
                  className={clsx(
                    "shrink-0",
                    s.enabled ? "text-brand-solid" : "text-ink-faint",
                  )}
                />
                <span className="settings-row-title">
                  {s.label}
                </span>
                <span title={t(s.verdict_priority === "hint" ? "src.priorityIdentityHint" : "src.priorityHint")}>
                  <Badge tone={s.enabled && s.verdict_priority !== "hint" ? "brand" : "neutral"}>
                    {t(PRIORITY_LABELS[s.verdict_priority])}
                  </Badge>
                </span>
                {s.local && <span className="text-micro text-ink-muted">{t("src.local")}</span>}
                <span className="shrink-0 text-micro text-ink-faint">
                  {s.default_enabled
                    ? t("src.defaultOn")
                    : t("src.defaultOff")}
                </span>
                {/* 只在「需要」时出现：否定的那两枚标记不改变任何操作 */}
                {s.proxy_may_be_needed && (
                  <Badge tone="unsure">
                    <Lock size={12} />
                    {t("src.needProxy")}
                  </Badge>
                )}
                {s.may_require_verification && (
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
              </span>
              <span className="settings-description block">{s.note}</span>
            </button>

            <div className="settings-controls sources-action">
              {!s.local && <SourceConcurrency source={s} />}
              <Switch
                checked={s.enabled}
                onChange={(v) => void toggleSource(s.id, v)}
                disabled={saving.has(s.id)}
                label={t("src.enableLabel", { name: s.label })}
              />
              {saving.has(s.id) && <span className="text-micro text-ink-muted" role="status">{t("close.saving")}</span>}
            </div>
          </div>
        ))}
        {!loading && <p className="settings-block text-meta leading-relaxed">{t("src.concurrencyHint")}</p>}
      </SettingGroup>

      {sources.some((source) => source.id === "curseforge") && <div className="settings-credentials"><CurseForgeCredentials /></div>}

      {enabled.length === 0 && (
        <Callout tone="warning">{t("src.noneEnabled")}</Callout>
      )}

      <Callout tone="info" icon={<Info size={12} />}>
        {t("src.safetyNotice")}
      </Callout>
    </div>
  );
}
