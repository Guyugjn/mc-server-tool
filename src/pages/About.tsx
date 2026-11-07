/**
 * 判定说明页。
 *
 * 比「关于」更重要的是**自我解释**：用户需要知道程序是怎么下结论的，
 * 才能判断结论可不可信。所以这页的主体是判定流程与三分类的理由，
 * 而不是版本号与许可。
 */

import { Boxes, GitBranch, Layers, Wifi } from "lucide-react";
import { Badge, KV, Section } from "../components/ui";
import { useApp } from "../store/app";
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
  const appInfo = useApp((s) => s.appInfo);
  const config = useApp((s) => s.config);

  return (
    <div className="min-h-0 flex-1 overflow-auto">
      <div className="page-pad module-stack pb-8">
        {/* 头部 */}
        <div className="flex items-center gap-3">
          <div className="flex size-11 items-center justify-center rounded-xl bg-brand text-white shadow-sm shadow-brand/25">
            <Boxes size={20} strokeWidth={2} />
          </div>
          <div>
            <h1 className="text-title font-semibold text-ink">{t("sidebar.appName")}</h1>
            <p className="text-meta text-ink-muted">
              {appInfo ? t("sidebar.version", { version: appInfo.version }) : t("common.loading")}
            </p>
          </div>
        </div>

        <div className="card-inset p-4">
          <p className="text-body leading-relaxed text-ink-muted">
            {t("about.description")}
          </p>
        </div>

        {/* 判定流程 */}
        <Section title={t("about.flow.title")} panel={false}>
          <div className="card-module divide-y divide-hairline">
            {STEPS.map((s, i) => (
              <div key={s.title} className="flex gap-3 px-4 py-3">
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

        {/* 三分类的理由 */}
        <Section title={t("about.threeClasses.title")} panel={false}>
          <div className="card-module space-y-3 px-4 py-3.5">
            <p className="text-body leading-relaxed text-ink-muted">
              {t("about.threeClasses.p1")}
            </p>
            <p className="text-body leading-relaxed text-ink-muted">
              {t("about.threeClasses.p2")}
            </p>
            {/* 三类的对照：一张小表比三行散句更好扫读 */}
            <div className="space-y-2 border-t border-hairline pt-3">
              {(["both-sides", "display-only", "unresolved"] as const).map((k) => {
                const m = SIDE_META[k];
                const tone =
                  k === "both-sides"
                    ? "keep"
                    : k === "display-only"
                      ? "drop"
                      : "unsure";
                return (
                  <div key={k} className="grid grid-cols-[88px_1fr] items-baseline gap-2">
                    <Badge tone={tone} dot>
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

        {/* 当前生效的配置 */}
        <Section title={t("about.config.title")} panel={false}>
          <div className="card-module divide-y divide-hairline">
            <div className="px-4 py-2.5">
              <KV
                label={t("about.config.sources")}
                value={
                  config
                    ? config.sources
                        .filter((s) => s.enabled)
                        .map((s) => s.id)
                        .join(" → ") || t("about.config.noSource")
                    : t("common.loading")
                }
              />
            </div>
            <div className="px-4 py-2.5">
              <KV
                label={t("about.config.concurrency")}
                value={config ? t("about.config.concurrencyValue", { count: config.scan.concurrency }) : t("common.dash")}
              />
            </div>
            <div className="px-4 py-2.5">
              <KV
                label={t("about.config.retries")}
                value={config ? t("about.config.retriesValue", { count: config.scan.retries }) : t("common.dash")}
              />
            </div>
            <div className="px-4 py-2.5">
              <KV
                label={t("about.config.recheck")}
                value={config?.recheck.enabled ? t("about.config.on") : t("about.config.off")}
              />
            </div>
            <div className="px-4 py-2.5">
              <KV
                label={t("about.config.overrides")}
                value={config ? t("about.config.overridesValue", { count: config.overrides.length }) : t("common.dash")}
              />
            </div>
            <div className="px-4 py-2.5">
              <KV
                label={t("about.config.cache")}
                value={t("about.config.cacheValue")}
              />
            </div>
          </div>
        </Section>

        {/* 数据来源与许可：两张短卡合成一张，避免页尾摊出两个小方框 */}
        <Section title={t("about.data.title")} panel={false}>
          <div className="card-module divide-y divide-hairline">
            <div className="space-y-2 px-4 py-3">
              <p className="text-meta leading-relaxed text-ink-muted">
                <Wifi size={12} className="mr-1 inline align-[-1px]" />
                {t("about.data.network")}
              </p>
              <p className="text-meta leading-relaxed text-ink-muted">
                <Layers size={12} className="mr-1 inline align-[-1px]" />
                {t("about.data.cache")}
              </p>
            </div>

            <div className="px-4 py-3">
              <p className="mb-1 text-micro font-medium text-ink-faint">
                {t("about.license.title")}
              </p>
              <p className="text-meta leading-relaxed text-ink-muted">
                <GitBranch size={12} className="mr-1 inline align-[-1px]" />
                {t("about.license.desc")}
              </p>
            </div>
          </div>
        </Section>

        <div className="pb-4" />
      </div>
    </div>
  );
}

/** 供外部复用的图标集合，避免各页面重复 import */
