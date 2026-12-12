/**
 * 判定说明页。
 *
 * 比「关于」更重要的是**自我解释**：用户需要知道程序是怎么下结论的，
 * 才能判断结论可不可信。所以这页的主体是判定流程与各分类的含义，
 * 而不是版本号与许可。
 */

import { RulesSettings } from "./settings/Rules";
import { Badge } from "../components/ui";
import { SettingGroup } from "./settings/SettingGroup";
import { SIDE_META } from "../lib/ui-meta";
import { t } from "../i18n";

const STEPS = [
  {
    title: t("about.flow.1.title"),
    desc: t("about.flow.1.desc"),
  },
  {
    title: t("about.flow.2.title"),
    desc: t("about.flow.2.desc"),
  },
  {
    title: t("about.flow.3.title"),
    desc: t("about.flow.3.desc"),
  },
  {
    title: t("about.flow.4.title"),
    desc: t("about.flow.4.desc"),
  },
  {
    title: t("about.flow.5.title"),
    desc: t("about.flow.5.desc"),
  },
];

export function About() {
  return (
    <div className="settings-sections settings-guide-content">
      <SettingGroup title={t("about.flow.title")} description={t("about.description")} headingLevel={3}>
        <ol className="divide-y divide-hairline">
          {STEPS.map((s, i) => (
            <li key={s.title} className="flex gap-2 py-2">
              <span aria-hidden className="settings-order-number">
                {i + 1}
              </span>
              <div className="min-w-0">
                <p className="text-body font-medium text-ink">{s.title}</p>
                <p className="mt-0.5 text-meta leading-relaxed text-ink-muted">
                  {s.desc}
                </p>
              </div>
            </li>
          ))}
        </ol>
      </SettingGroup>

      {/* 各分类的含义 */}
      <SettingGroup title={t("about.classes.title")} headingLevel={3}>
        <div className="settings-block space-y-2">
          <p className="text-body leading-relaxed text-ink-muted">
            {t("about.classes.p1")}
          </p>
          <p className="text-body leading-relaxed text-ink-muted">
            {t("about.classes.p2")}
          </p>
          {/* 分类处置建议 */}
          <div className="space-y-2 border-t border-hairline pt-3">
            {(["both-sides", "display-only", "server-optional", "unresolved"] as const).map((k) => {
              const m = SIDE_META[k];
              return (
              <div key={k} className="flex flex-wrap items-baseline gap-x-3 gap-y-1">
                  <Badge tone={m.badge} dot>
                    {m.label()}
                  </Badge>
                  <span className="min-w-0 flex-1 basis-48 text-meta leading-relaxed text-ink-muted">
                    {m.advice()}
                  </span>
                </div>
              );
            })}
          </div>
        </div>
      </SettingGroup>

      <RulesSettings />

    </div>
  );
}
