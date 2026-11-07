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
import { Badge, Callout, Section } from "../../components/ui";
import { defaultRules, IN_TAURI, formatUserError } from "../../lib/bridge";
import type { RuleSetView, SideRequirement } from "../../lib/types";
import { t } from "../../i18n";

/** 结论 → 徽章色调。与结果页的三分类配色保持一致，不另起一套 */
const TONE: Record<SideRequirement, "keep" | "drop" | "unsure" | "neutral"> = {
  "both-sides": "keep",
  "display-only": "drop",
  unresolved: "unsure",
};

export function RulesSettings() {
  const [view, setView] = useState<RuleSetView | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);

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
  }, []);

  if (error) {
    return (
      <div className="module-stack">
        {/* `panel={false}`：内容就是一个 Callout，它自带内边距。
            套上卡片会让提示语紧贴卡片边缘，多出一层用不上的框。 */}
        <Section
          title={t("rules.title")}
          description={t("rules.desc")}
          panel={false}
        >
          <Callout tone="danger" icon={<AlertTriangle size={12} />}>
            {t("rules.loadFailed", { detail: error })}
          </Callout>
        </Section>
      </div>
    );
  }

  if (loading || !view) {
    return (
      <div className="card-module px-4 py-2.5 text-meta text-muted-foreground">
        {t("common.loading")}
      </div>
    );
  }

  return (
    <div className="module-stack">
      <Section
        title={t("rules.title")}
        description={t("rules.desc")}
        action={
          <span className="shrink-0 font-mono text-micro text-ink-faint tabular-nums">
            {t("rules.count", { count: view.rows.length })}
          </span>
        }
        panel={false}
      >
        {/* ── 只读说明：贴在标题下方，不占卡片 ──
            它是「这一页不能改」的前提说明，属于节的元信息。 */}
        <Callout tone="info" icon={<Info size={12} />}>
          {t("rules.readonly")}
        </Callout>

        {/* ── 规则表：模块卡 + 扁平表格 ──
            外框是这一节唯一的卡片（`Section panel={false}` + 这里自己画）。 */}
        <div className="card-module overflow-hidden">
          <table className="table-flat w-full text-meta">
            <thead>
              <tr className="border-b border-hairline-strong text-left">
                <th className="w-12 px-3 py-1.5">
                  {t("rules.col.order")}
                </th>
                <th className="w-[150px] px-2 py-1.5">
                  {t("rules.col.id")}
                </th>
                <th className="px-2 py-1.5">
                  {t("rules.col.condition")}
                </th>
                <th className="w-24 px-3 py-1.5">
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
                  <td className="px-3 py-2 font-mono text-micro text-ink-faint tabular-nums">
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
                  <td className="px-3 py-2">
                    <Badge tone={TONE[row.requirement] ?? "neutral"} dot>
                      {row.verdict}
                    </Badge>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </Section>

      {/* 三块说明：表格本身看不出「为什么」，缺了它们用户会误以为程序判错了。
          不套 Section —— 那会多出一个和卡片标题重复的标题。
          ⚠ 这一版三块说明**不再各套一张卡**：改成一张模块卡里三条，
          用发丝线分隔。三张独立卡片在窄窗口下会显得特别碎。
          行内 `px-4 py-2.5`：与全站行式列表同一套内边距，不再用 `p-4`
          ——四个方向各 16px 会让三条说明比上面的表格还占高度。 */}
      <div className="card-module divide-y divide-hairline">
        <div className="space-y-0.5 px-4 py-2.5">
          <p className="text-meta font-medium text-ink">{t("rules.why.main")}</p>
          <p className="text-micro leading-relaxed text-muted-foreground">
            {t("rules.why.mainBody")}
          </p>
        </div>

        <div className="space-y-0.5 px-4 py-2.5">
          <p className="text-meta font-medium text-ink">
            {t("rules.why.fallback")}
          </p>
          <p className="text-micro leading-relaxed text-muted-foreground">
            {t("rules.why.fallbackBody")}
          </p>
        </div>

        <div className="space-y-1 px-4 py-2.5">
          <p className="flex items-center gap-1.5 text-meta font-medium text-ink">
            <ListOrdered size={12} className="text-ink-faint" />
            {t("rules.hints.title")}
          </p>
          <p className="text-micro leading-relaxed text-muted-foreground">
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
    </div>
  );
}
