/**
 * 改判记录。
 *
 * 用户手动改过的每一条都在这里。可以单独删，也可以一次清空。
 * 删除后下次扫描会重新按自动判定跑，而不是直接恢复原结论——
 * 所以这里要明确告知这件事。
 *
 * 这一页的价值不只是「能删」：改判是按模组 ID 记的，用户往往记不住
 * 自己当时改过什么，需要能搜、能看时间、能一键跳回结果里那一条。
 */

import { useId, useMemo, useState } from "react";
import { Eraser, Search, Trash2 } from "lucide-react";
import {
  Badge,
  Button,
  Callout,
  EmptyState,
  Input,
} from "../../components/ui";
import { SettingGroup } from "./SettingGroup";
import { useApp } from "../../store/app";
import { SIDE_META } from "../../lib/ui-meta";
import type { OverrideEntry } from "../../lib/types";

import { matchesOverride, overrideRecordKey } from "../../lib/override-scope";

function scopeLabel(entry: OverrideEntry): string {
  if (entry.scope === "file") return t("ov.scope.file");
  if (entry.scope === "version-loader") return t("ov.scope.versionLoader");
  return t("ov.scope.all");
}
import { t } from "../../i18n";
import { formatWhen } from "../../lib/units";
import { useInlineConfirmation } from "./useInlineConfirmation";

export function OverridesSettings() {
  const config = useApp((s) => s.config);
  const clearOverride = useApp((s) => s.clearOverride);
  const clearAllOverrides = useApp((s) => s.clearAllOverrides);
  const notify = useApp((s) => s.notify);
  const setModule = useApp((s) => s.setModule);
  const setClassifyTab = useApp((s) => s.setClassifyTab);
  const setFilter = useApp((s) => s.setFilter);
  const setSearch = useApp((s) => s.setSearch);
  const inspect = useApp((s) => s.inspect);
  const live = useApp((s) => s.live);
  const result = useApp((s) => s.result);

  const confirmAll = useInlineConfirmation();
  const clearImpact = useId();
  const [query, setQuery] = useState("");

  const entries = config?.overrides ?? [];

  // 搜索覆盖模组 ID 与备注：用户在设置页想找的是「我为什么改过 JEI」，
  // 而理由写在备注里。
  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return entries;
    return entries.filter((e) =>
      `${e.mod_id} ${e.note} ${scopeLabel(e)} ${e.mod_version ?? ""} ${e.loader ?? ""} ${e.file_sha256 ?? ""}`.toLowerCase().includes(q),
    );
  }, [entries, query]);

  if (entries.length === 0) {
    return (
      <div className="settings-card-frame settings-block">
        <EmptyState
          icon={<Eraser size={20} />}
          title={t("ov.empty.title")}
          description={t("ov.empty.desc")}
        />
      </div>
    );
  }

  /**
   * 跳到结果页并展开这一条。
   *
   * 结果里找不到时不能静默——用户点了没反应会以为按钮坏了。
   * 找不到的常见原因是：那次扫描之后这个 jar 被删了，或结果已清空。
   */
  function gotoResult(entry: OverrideEntry) {
    const profiles = (result?.profiles ?? live).filter(Boolean);
    const target = profiles.find((profile) => matchesOverride(entry, profile));

    if (!target) {
      notify.warning(t("ov.locateFailed"));
      return;
    }

    // 先清筛选与搜索词：它们可能是上次留下的，会让目标行被过滤掉，
    // 结果就是「定位过去了但屏幕上是空的」。
    setFilter("all");
    setSearch("");
    inspect(target.id);
    setClassifyTab("results");
    setModule("classify");
  }

  async function removeOne(entry: OverrideEntry) {
    try {
      await clearOverride(entry.mod_id, overrideRecordKey(entry));
      notify.success(t("ov.deleted"));
    } catch (e) {
      notify.error(
        t("error.withNextStep", {
          detail: e instanceof Error ? e.message : String(e),
        }),
      );
    }
  }

  return (
    <div className="settings-sections">
      <SettingGroup
        title={t("ov.count", { count: entries.length })}
        description={t("ov.desc")}
        action={
          confirmAll.confirming ? (
            <div className="flex flex-wrap gap-1.5" onKeyDown={(event) => {
              if (event.key === "Escape" && !event.nativeEvent.isComposing) {
                event.preventDefault();
                confirmAll.close();
              }
            }}>
              <Button
                size="sm"
                variant="ghost"
                ref={confirmAll.cancel}
                onClick={() => confirmAll.close()}
              >
                {t("common.cancel")}
              </Button>
              <Button
                size="sm"
                variant="danger"
                aria-describedby={clearImpact}
                onClick={() => {
                  void clearAllOverrides();
                  confirmAll.close();
                }}
              >
                {t("ov.confirmClear")}
              </Button>
            </div>
          ) : (
            <Button
              size="sm"
              variant="ghost"
              icon={<Trash2 size={12} />}
              ref={confirmAll.trigger}
              onClick={confirmAll.open}
            >
              {t("ov.clearAll")}
            </Button>
          )
        }
      >
        {/* 清空前的确认条要把影响范围说清楚：
            「会删掉全部 N 条」比一个光秃秃的「确认清空」有用得多。 */}
        {confirmAll.confirming && (
          <div className="settings-block" id={clearImpact}>
            <Callout tone="danger">{t("ov.confirmClearScope", { count: entries.length })}</Callout>
          </div>
        )}

        <div className="settings-block">
          <Input value={query} onChange={(e) => setQuery(e.target.value)}
            placeholder={t("ov.search")} aria-label={t("ov.search")} dense leading={<Search size={12} />} />
        </div>

        {filtered.length > 0 ? (
          <ul className="settings-override-list" aria-label={t("ov.col.mod")}>
            {filtered.map((e) => {
              const meta = SIDE_META[e.requirement];
              return (
                <li key={overrideRecordKey(e)} className="settings-override-record">
                  <div className="settings-override-copy">
                    <p className="font-mono text-body font-semibold">{e.mod_id}</p>
                    <p className="mt-0.5 text-meta" title={e.scope === "file" ? e.file_sha256 ?? undefined : undefined}>
                      {scopeLabel(e)}
                      {e.scope === "version-loader" && t("ov.scope.context", { version: e.mod_version ?? t("common.dash"), loader: e.loader ?? t("common.dash") })}
                      {e.scope === "file" && t("ov.scope.hash", { hash: e.file_sha256?.slice(0, 12) ?? t("common.dash") })}
                    </p>
                    {e.note && <p className="mt-0.5 text-meta text-ink-muted">{e.note}</p>}
                  </div>

                  <dl className="settings-override-facts text-micro">
                    <div><dt className="sr-only">{t("ov.col.verdict")}</dt><dd><Badge tone={meta.badge} dot>{meta.label()}</Badge></dd></div>
                    <div><dt>{t("ov.col.created")}</dt><dd title={e.created_at}>{e.created_at.slice(0, 10)}</dd></div>
                    <div><dt>{t("ov.col.lastUsed")}</dt><dd title={e.last_used_at ?? undefined}>{e.last_used_at ? formatWhen(e.last_used_at) : t("ov.neverUsed")}</dd></div>
                  </dl>

                  <div className="settings-override-actions">
                    <button
                      type="button"
                      onClick={() => gotoResult(e)}
                      title={t("ov.gotoResult")}
                      aria-label={t("ov.gotoResult")}
                      className="rounded-[var(--radius-control)] p-2 hover:bg-brand-solid/12"
                    >
                      <Search size={12} />
                    </button>
                    <button
                      type="button"
                      onClick={() => void removeOne(e)}
                      title={t("ov.deleteOne")}
                      aria-label={t("ov.deleteOne")}
                      className="rounded-[var(--radius-control)] p-2 hover:bg-danger/12"
                    >
                      <Trash2 size={12} />
                    </button>
                  </div>
                </li>
              );
            })}

          </ul>
        ) : <p className="py-4 text-center text-meta text-ink-muted">{t("table.noMatch.title")}</p>}
      </SettingGroup>

      <Callout tone="info">{t("ov.hint")}</Callout>
      {entries.some((entry) => !entry.scope || entry.scope === "all") && (
        <Callout tone="info">{t("ov.scope.legacyHint")}</Callout>
      )}
    </div>
  );
}
