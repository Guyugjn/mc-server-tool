/** 手动环境检查；结果保留在应用状态中。 */
import clsx from "clsx";
import { CheckCircle2, RefreshCw, XCircle } from "lucide-react";
import { Button, Callout, Section } from "./ui";
import { useApp } from "../store/app";
import { t } from "../i18n";
export function EnvironmentCheck() {
 const selfCheck = useApp((s) => s.selfCheck);
 const runSelfCheck = useApp((s) => s.runSelfCheck);
 return <>
      {/* 环境自检 */}
      <Section
        title={t("ap.check.title")}
        description={t("ap.check.desc")}
        action={
          <Button
            size="sm"
            variant="ghost"
            icon={<RefreshCw size={12} />}
            onClick={() => void runSelfCheck()}
          >
            {t("ap.check.rerun")}
          </Button>
        }
        panel
      >
        <div className="divide-y divide-hairline">
          {(selfCheck?.items ?? []).map((item) => (
            <div key={item.id} className="flex items-start gap-2.5 px-4 py-2.5">
              {item.ok ? (
                <CheckCircle2 size={14} className="mt-px shrink-0 text-keep" />
              ) : (
                <XCircle size={14} className="mt-px shrink-0 text-destructive" />
              )}
              <div className="min-w-0 flex-1">
                {/* label 由后端按实际启用的来源动态生成，前端不拼站点名 */}
                <p className="text-meta font-medium text-ink">{item.label}</p>
                <p
                  className={clsx(
                    "mt-0.5 text-micro leading-relaxed",
                    item.ok ? "text-muted-foreground" : "text-destructive",
                  )}
                >
                  {item.detail}
                </p>
                {item.advice && (
                  <p className="mt-1 text-micro leading-relaxed text-unsure">
                    {item.advice}
                  </p>
                )}
              </div>
            </div>
          ))}

          {!selfCheck && (
            <div className="px-4 py-6 text-center">
              <p className="text-meta text-muted-foreground">
                {t("ap.check.never")}
              </p>
              <Button
                size="sm"
                className="mt-2"
                onClick={() => void runSelfCheck()}
              >
                {t("ap.check.start")}
              </Button>
            </div>
          )}
        </div>
      </Section>

      {selfCheck && !selfCheck.all_ok && (
        <Callout tone="warning">{t("ap.check.failedNotice")}</Callout>
      )}


 </>;
}
