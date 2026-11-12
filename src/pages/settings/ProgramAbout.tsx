/** 程序信息与按需更新检查。 */
import { useEffect, useRef, useState } from "react";
import { ExternalLink, RefreshCw } from "lucide-react";
import { Button, Callout, KV, Section } from "../../components/ui";
import { useApp } from "../../store/app";
import { checkForUpdates, formatUserError, IN_TAURI } from "../../lib/bridge";
import type { UpdateCheck } from "../../lib/types";
import { t } from "../../i18n";
import 字体许可 from "../../assets/fonts/OFL.txt?raw";

const REPOSITORY = "https://github.com/Guyugjn/mc-server-tool";
const RELEASES = `${REPOSITORY}/releases`;

export function ProgramAbout() {
  const info = useApp((s) => s.appInfo);
  const openPathSafe = useApp((s) => s.openPathSafe);
  const [checking, setChecking] = useState(false);
  const [result, setResult] = useState<UpdateCheck | null>(null);
  const [error, setError] = useState<string | null>(null);
  const active = useRef(true);
  const busy = useRef(false);
  useEffect(() => { active.current = true; return () => { active.current = false; }; }, []);

  async function check() {
    if (busy.current) return;
    busy.current = true;
    setChecking(true);
    setResult(null);
    setError(null);
    try {
      const report = await checkForUpdates();
      if (active.current) setResult(report);
    } catch (e) {
      if (active.current) setError(formatUserError(e));
    } finally {
      busy.current = false;
      if (active.current) setChecking(false);
    }
  }

  return <div className="module-stack">
    <Section title={t("program.title")} description={t("program.description")} panel>
      <div className="divide-y divide-hairline">
        <div className="px-4 py-3"><KV label={t("ap.version.app")} value={info ? `v${info.version}` : t("common.loading")} /></div>
        <div className="px-4 py-3"><KV label={t("ap.version.platform")} value={info?.platform ?? t("common.dash")} /></div>
        <div className="px-4 py-3"><KV label={t("program.author")} value="guyuGY" /></div>
        <div className="px-4 py-3"><KV label={t("ap.version.license")} value="MIT" /></div>
        <div className="flex flex-wrap items-center justify-between gap-3 px-4 py-3">
          <div className="min-w-0"><p className="text-meta font-medium">{t("program.repository")}</p><p className="mt-1 break-all font-mono text-micro text-ink-muted">{REPOSITORY}</p></div>
          <Button size="sm" icon={<ExternalLink size={13} />} disabled={!IN_TAURI} onClick={() => void openPathSafe(REPOSITORY)}>{t("program.openRepository")}</Button>
        </div>
      </div>
    </Section>
    <Section title={t("program.updates")} description={t("program.updateDescription")} panel>
      <div className="space-y-3 px-4 py-4">
        <div className="flex flex-wrap gap-2">
          <Button icon={<RefreshCw size={13} />} disabled={!IN_TAURI || checking} onClick={() => void check()}>{checking ? t("program.checking") : t("program.check")}</Button>
          <Button icon={<ExternalLink size={13} />} disabled={!IN_TAURI} onClick={() => void openPathSafe(RELEASES)}>{t("program.openReleases")}</Button>
        </div>
        <div aria-live="polite" aria-atomic="true">
          {!checking && !result && !error && <p className="text-meta text-ink-muted">{t("program.notChecked")}</p>}
          {checking && <p role="status" className="text-meta text-ink-muted">{t("program.checking")}</p>}
          {error && <Callout tone="warning">{error}</Callout>}
          {result && <Callout tone={result.has_update ? "info" : "success"}>{result.has_update ? t("program.available", { current: result.current_version, latest: result.latest_version }) : t("program.current", { current: result.current_version, latest: result.latest_version })}</Callout>}
        </div>
      </div>
    </Section>
    <Section title={t("program.fontLicense")} description={t("program.fontDescription")} panel>
      <details className="px-4 py-3">
        <summary className="cursor-pointer text-meta font-medium">{t("program.fontLicenseExpand")}</summary>
        <pre lang="en" className="selectable mt-3 max-h-64 overflow-auto whitespace-pre-wrap break-words font-mono text-micro leading-relaxed">{字体许可}</pre>
      </details>
    </Section>
  </div>;
}
