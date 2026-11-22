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
        <SettingRow title={t("ap.version.app")} controls={<span className="font-mono text-meta">{info ? `v${info.version}` : t("common.loading")}</span>} />
        <SettingRow title={t("ap.version.platform")} controls={<span className="text-meta">{info?.platform ?? t("common.dash")}</span>} />
        <SettingRow title={t("program.author")} controls={<span className="text-meta">guyuGY</span>} />
        <SettingRow title={t("ap.version.license")} controls={<span className="text-meta">MIT</span>} />
        <SettingRow title={t("program.repository")} description={<span className="selectable font-mono">{REPOSITORY}</span>}
          controls={<Button size="sm" icon={<ExternalLink size={13} />} disabled={!IN_TAURI}
            onClick={() => void openPathSafe(REPOSITORY)}>{t("program.openRepository")}</Button>} />
      </SettingGroup>
      <SettingGroup title={t("program.updates")} description={t("program.updateDescription")} action={<>
        <Button icon={<RefreshCw size={13} />} disabled={!IN_TAURI || checking} onClick={() => void check()}>
          {checking ? t("program.checking") : t("program.check")}
        </Button>
        <Button icon={<ExternalLink size={13} />} disabled={!IN_TAURI} onClick={() => void openPathSafe(RELEASES)}>
          {t("program.openReleases")}
        </Button>
      </>}>
        <div className="settings-block" aria-live="polite" aria-atomic="true">
          {!checking && !result && !error && <p className="text-meta text-ink-muted">{t("program.notChecked")}</p>}
          {checking && <p role="status" className="text-meta text-ink-muted">{t("program.checking")}</p>}
          {error && <Callout tone="warning">{error}</Callout>}
          {result && <Callout tone={result.has_update ? "info" : "success"}>{result.has_update ? t("program.available", { current: result.current_version, latest: result.latest_version }) : t("program.current", { current: result.current_version, latest: result.latest_version })}</Callout>}
        </div>
      </SettingGroup>
      <SettingGroup title={t("program.fontLicense")} description={t("program.fontDescription")}>
        <details className="settings-block">
          <summary className="cursor-pointer text-meta font-medium">{t("program.fontLicenseExpand")}</summary>
          <pre lang="en" className="selectable mt-3 max-h-64 overflow-auto whitespace-pre-wrap break-words font-mono text-micro leading-relaxed">{字体许可}</pre>
        </details>
      </SettingGroup>
    </div>
  );
}
