/**
 * 判定说明页。
 *
 * 比「关于」更重要的是**自我解释**：用户需要知道程序是怎么下结论的，
 * 才能判断结论可不可信。所以这页的主体是判定流程与各分类的含义，
 * 而不是版本号与许可。
 */

import { RulesSettings } from "./settings/Rules";
import { Badge, Section } from "../components/ui";
import { SIDE_META } from "../lib/types";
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
    <div className="module-stack pb-3">
      <p className="text-meta text-ink-muted">{t("about.description")}</p>
      <Section title={t("about.flow.title")} panel={false}>
        <div className="card-module divide-y divide-hairline">
          {STEPS.map((s, i) => (
            <div key={s.title} className="flex gap-2 px-3 py-2">
              {/* 序号：与「生成服务端」页的步骤轴同一套语言——圆点而非方框 */}
              <span className="mt-0.5 flex size-5 shrink-0 items-center justify-center rounded-full bg-faint-strong font-mono text-micro font-semibold text-ink-muted">
                {i + 1}
              </span>
              <div className="min-w-0">
                <p className="text-body font-medium text-ink">{s.title}</p>
                <p className="mt-0.5 text-meta leading-relaxed text-ink-muted">
                  {s.desc}
                </p>
              </div>
            </div>
          ))}
        </div>
      </Section>

      {/* 各分类的含义 */}
      <Section title={t("about.classes.title")} panel={false}>
        <div className="card-module space-y-2 px-3 py-2">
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
                <div key={k} className="grid grid-cols-[88px_1fr] items-baseline gap-2">
                  <Badge tone={m.badge} dot>
                    {m.label()}
                  </Badge>
                  <span className="text-meta leading-relaxed text-ink-muted">
                    {m.advice()}
                  </span>
                </div>
              );
            })}
          </div>
        </div>
      </Section>

      <RulesSettings />

    </div>
  );
}
