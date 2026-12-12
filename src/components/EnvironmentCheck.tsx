/** 手动环境检查；结果保留在应用状态中。 */
import clsx from "clsx";
import { CheckCircle2, RefreshCw, XCircle } from "lucide-react";
import { useRef, useState } from "react";
import { Button, Callout, Section } from "./ui";
import { useApp } from "../store/app";
import { t } from "../i18n";

export function EnvironmentCheck() {
  const selfCheck = useApp((s) => s.selfCheck);
  const runSelfCheck = useApp((s) => s.runSelfCheck);
  const inFlight = useRef(false);
  const [checking, setChecking] = useState(false);

  async function check() {
    if (inFlight.current) return;
    inFlight.current = true;
    setChecking(true);
    try {
      await runSelfCheck();
    } finally {
      inFlight.current = false;
      setChecking(false);
    }
  }

  return (
    <>
      <Section
        title={t("ap.check.title")}
        description={t("ap.check.desc")}
        action={
          <Button
            size="sm"
            variant="ghost"
            icon={<RefreshCw size={12} aria-hidden />}
            loading={checking}
            onClick={() => void check()}
          >
            {t("ap.check.rerun")}
          </Button>
        }
        panel
      >
        {checking && (
          <p role="status" className="px-4 py-2.5 text-meta text-ink-muted">
            {t(selfCheck ? "ap.check.waitPrevious" : "ap.check.wait")}
          </p>
        )}
        {selfCheck ? (
          <ul aria-label={t("ap.check.resultLabel")} aria-busy={checking} className="divide-y divide-hairline">
            {selfCheck.items.map((item) => (
              <li key={item.id} className="flex items-start gap-2.5 px-4 py-2.5">
                {item.ok ? (
                  <CheckCircle2 size={14} aria-hidden className="mt-px shrink-0 text-keep" />
                ) : (
                  <XCircle size={14} aria-hidden className="mt-px shrink-0 text-danger" />
                )}
                <div className="min-w-0 flex-1">
                  <p className="text-meta font-medium text-ink">{item.label}</p>
                  <p
                    className={clsx(
                      "mt-0.5 break-words text-micro leading-relaxed",
                      item.ok ? "text-ink-muted" : "text-danger",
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
              </li>
            ))}
          </ul>
        ) : (
          <div className="px-4 py-6 text-center">
            {!checking && <p className="text-meta text-ink-muted">{t("ap.check.never")}</p>}
            <Button
              size="sm"
              className="mt-2"
              loading={checking}
              onClick={() => void check()}
            >
              {t("ap.check.start")}
            </Button>
          </div>
        )}
      </Section>

      {selfCheck && !selfCheck.all_ok && (
        <Callout tone="warning">{t("ap.check.failedNotice")}</Callout>
      )}
    </>
  );
}
