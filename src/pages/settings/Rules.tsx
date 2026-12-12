/**
 * 判定规则（只读）。
 *
 * 这一页回答的是「程序凭什么本地就判成仅客户端」。
 * 规则表由后端 `default_rules` 直接产出，**前端不硬编码任何一条**：
 * 后端新增规则时这一页必须自动多出一行，否则用户看到的是过时的规则表。
 *
 * 只读是刻意的设计，不是没做完：规则顺序就是判定优先级，
 * 改它等于改判定语义，而这个工具的核心承诺是「每个结论都能追溯到依据」。
 * 所以这里没有开关、没有拖拽、也没有「恢复默认」——没有可改的东西。
 */

import { useEffect, useState } from "react";
import { AlertTriangle, ListOrdered, Info } from "lucide-react";
import { Badge, Button, Callout } from "../../components/ui";
import { defaultRules, IN_TAURI, formatUserError } from "../../lib/bridge";
import type { RuleSetView } from "../../lib/types";
import { SIDE_META } from "../../lib/ui-meta";
import { t } from "../../i18n";
import { SettingGroup } from "./SettingGroup";

export function RulesSettings() {
  const [view, setView] = useState<RuleSetView | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const [attempt, setAttempt] = useState(0);

  // 进页面读一次。放在 effect 里而不是渲染期：渲染期取数据会在
  // StrictMode 下请求两次，且 setState 会触发额外的重渲染。
  useEffect(() => {
    let alive = true;

    // 浏览器预览模式没有后端，直接给出可读原因，而不是让页面永远停在「加载中」
    if (!IN_TAURI) {
      setError(t("error.notInTauri"));
      setLoading(false);
      return;
    }

    void (async () => {
      try {
        const data = await defaultRules();
        // 组件已卸载就丢弃结果：切标签很快时这条请求可能后到，
        // 那时再 setState 是往一个已销毁的组件上写。
        if (alive) setView(data);
      } catch (e) {
        if (alive) setError(formatUserError(e));
      } finally {
        if (alive) setLoading(false);
      }
    })();

    return () => {
      alive = false;
    };
  }, [attempt]);

  if (error) {
    return (
        <SettingGroup
          title={t("rules.title")}
          description={t("rules.desc")}
          headingLevel={3}
          action={IN_TAURI && <Button size="sm" onClick={() => {
            setError(null);
            setLoading(true);
            setAttempt((value) => value + 1);
          }}>{t("common.retry")}</Button>}
        >
          <div className="settings-block" role="alert"><Callout tone="danger" icon={<AlertTriangle size={12} />}>
            {t("rules.loadFailed", { detail: error })}
          </Callout></div>
        </SettingGroup>
    );
  }

  if (loading || !view) {
    return (
      <div role="status" className="settings-group settings-block text-meta text-ink-muted">
        {t("common.loading")}
      </div>
    );
  }

  return (
      <SettingGroup
        title={t("rules.title")}
        description={t("rules.desc")}
        headingLevel={3}
        action={
          <span className="shrink-0 font-mono text-micro text-ink-faint tabular-nums">
            {t("rules.count", { count: view.rows.length })}
          </span>
        }
      >
        <div className="settings-block"><Callout tone="info" icon={<Info size={12} />}>
          {t("rules.readonly")}
        </Callout></div>

        <div className="settings-rule-table" tabIndex={0} role="region" aria-label={t("rules.title")}>
          <table className="table-flat w-full text-meta">
            <thead>
              <tr className="border-b border-hairline-strong text-left">
                <th scope="col" className="w-12 px-2 py-1.5">
                  {t("rules.col.order")}
                </th>
                <th scope="col" className="w-[26%] px-2 py-1.5">
                  {t("rules.col.id")}
                </th>
                <th scope="col" className="px-2 py-1.5">
                  {t("rules.col.condition")}
                </th>
                <th scope="col" className="w-24 px-2 py-1.5">
                  {t("rules.col.verdict")}
                </th>
              </tr>
            </thead>
            <tbody>
              {view.rows.map((row) => (
                <tr
                  key={`${row.order}-${row.id}`}
                  className="align-top"
                >
                  <td className="px-2 py-2 font-mono text-micro text-ink-faint tabular-nums">
                    {row.order}
                  </td>
                  <td className="px-2 py-2">
                    <span className="block font-mono text-micro break-all text-ink-muted">
                      {row.id}
                    </span>
                    {row.description && (
                      <span className="mt-0.5 block text-micro leading-relaxed text-ink-faint">
                        {row.description}
                      </span>
                    )}
                  </td>
                  <td className="px-2 py-2 leading-relaxed text-ink-muted">
                    {row.condition}
                  </td>
                  <td className="px-2 py-2">
                    <Badge tone={SIDE_META[row.requirement]?.badge ?? "neutral"} dot>
                      {row.verdict}
                    </Badge>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      <div className="divide-y divide-hairline">
        <div className="space-y-0.5 py-2.5">
          <p className="text-meta font-medium text-ink">{t("rules.why.main")}</p>
          <p className="text-micro leading-relaxed text-ink-muted">
            {t("rules.why.mainBody")}
          </p>
        </div>

        <div className="space-y-0.5 py-2.5">
          <p className="text-meta font-medium text-ink">
            {t("rules.why.fallback")}
          </p>
          <p className="text-micro leading-relaxed text-ink-muted">
            {t("rules.why.fallbackBody")}
          </p>
        </div>

        <div className="space-y-1 py-2.5">
          <p className="flex items-center gap-1.5 text-meta font-medium text-ink">
            <ListOrdered size={12} className="text-ink-faint" />
            {t("rules.hints.title")}
          </p>
          <p className="text-micro leading-relaxed text-ink-muted">
            {t("rules.hints.body")}
          </p>
          {view.client_entrypoint_hints.length > 0 ? (
            <div className="flex flex-wrap gap-1 pt-0.5">
              {view.client_entrypoint_hints.map((hint) => (
                <Badge key={hint} tone="neutral" mono>
                  {hint}
                </Badge>
              ))}
            </div>
          ) : (
            <p className="text-micro text-ink-faint">{t("rules.hints.empty")}</p>
          )}
        </div>
      </div>
      </SettingGroup>
  );
}
