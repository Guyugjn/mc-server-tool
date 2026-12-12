/** 程序信息与按需更新检查。 */
import { useEffect, useRef, useState } from "react";
import { ExternalLink, RefreshCw } from "lucide-react";
import { Button, Callout } from "../../components/ui";
import { SettingGroup, SettingRow } from "./SettingGroup";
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

  return (
    <div className="settings-sections">
      <SettingGroup title={t("program.title")} description={t("program.description")}>
        <dl className="settings-block settings-about-facts">
          <div><dt>{t("ap.version.app")}</dt><dd className="font-mono">{info ? `v${info.version}` : t("common.dash")}</dd></div>
          <div><dt>{t("ap.version.platform")}</dt><dd>{info?.platform ?? t("common.dash")}</dd></div>
          <div><dt>{t("program.author")}</dt><dd>guyuGY</dd></div>
          <div><dt>{t("ap.version.license")}</dt><dd>MIT</dd></div>
        </dl>
        <SettingRow title={t("program.repository")} description={<span className="settings-path-text selectable font-mono">{REPOSITORY}</span>}
          controls={<Button size="sm" icon={<ExternalLink size={13} />} disabled={!IN_TAURI}
            onClick={() => void openPathSafe(REPOSITORY)}>{t("program.openRepository")}</Button>} />
      </SettingGroup>
      <SettingGroup title={t("program.updates")} description={t("program.updateDescription")} action={<>
        <Button size="sm" icon={<RefreshCw size={13} />} disabled={!IN_TAURI || checking} onClick={() => void check()}>
          {checking ? t("program.checking") : t("program.check")}
        </Button>
        <Button size="sm" variant="ghost" icon={<ExternalLink size={13} />} disabled={!IN_TAURI} onClick={() => void openPathSafe(RELEASES)}>
          {t("program.openReleases")}
        </Button>
      </>}>
        <div className="settings-block" aria-live="polite" aria-atomic="true">
          {!checking && !result && !error && <p className="text-meta text-ink-muted">{t("program.notChecked")}</p>}
          {checking && <p className="text-meta text-ink-muted">{t("program.checking")}</p>}
          {error && <Callout tone="warning">{t("program.checkFailed", { detail: error })}</Callout>}
          {result && <Callout tone={result.has_update ? "info" : "success"}>{result.has_update ? t("program.available", { current: result.current_version, latest: result.latest_version }) : t("program.current", { current: result.current_version, latest: result.latest_version })}</Callout>}
        </div>
      </SettingGroup>
      <SettingGroup title={t("program.fontLicense")} description={t("program.fontDescription")}>
        <details className="settings-disclosure">
          <summary>{t("program.fontLicenseExpand")}</summary>
          <pre lang="en" className="selectable mt-3 max-h-64 overflow-auto whitespace-pre-wrap break-words font-mono text-micro leading-relaxed">{字体许可}</pre>
        </details>
      </SettingGroup>
    </div>
  );
}
