import { EnvironmentCheck } from "../../components/EnvironmentCheck";
import { useRef, useState, type ReactNode } from "react";
import { AlertTriangle, FolderOpen, Info, RotateCcw, Trash2 } from "lucide-react";
import { Button, Callout } from "../../components/ui";
import { SettingGroup, SettingRow } from "./SettingGroup";
import { useApp } from "../../store/app";
import { IN_TAURI, formatUserError, openOutputRoot, openPath, resetAllData } from "../../lib/bridge";
import { t } from "../../i18n";
import { useInlineConfirmation } from "./useInlineConfirmation";
import { useSettingsTarget } from "./useSettingsTarget";

export function PathsSettings() {
  const config = useApp((s) => s.config);
  const patchConfig = useApp((s) => s.patchConfig);
  const appInfo = useApp((s) => s.appInfo);
  const environment = useSettingsTarget<HTMLElement>("environment", Boolean(config));
  const logs = useSettingsTarget<HTMLDivElement>("logs", Boolean(config));

  if (!config) {
    return (
       <div className="settings-group settings-block text-meta text-ink-muted" role="status">
        {t("common.loading")}
      </div>
    );
  }

  const p = config.paths;
  const dataDir = appInfo?.data_dir;
  const logDir = dataDir ? `${dataDir}/logs` : undefined;

  return (
    <div className="settings-sections">
      <section ref={environment} className="settings-card-frame settings-target" tabIndex={-1} aria-label={t("ap.check.title")}>
        <EnvironmentCheck />
      </section>
      <SettingGroup title={t("paths.remembered.title")} description={t("paths.remembered.desc")}>
        <PathRow label={t("paths.modsDir")} value={p.last_mods_dir}
          onClear={() => void patchConfig((c) => { c.paths.last_mods_dir = null; })} />
        <PathRow label={t("paths.clientRoot")} value={p.last_client_root}
          onClear={() => void patchConfig((c) => { c.paths.last_client_root = null; })} />
      </SettingGroup>
      <div className="settings-directory-grid">
        <DirectoryGroup title={t("paths.output.title")} description={t("paths.output.desc")}
         path={`${dataDir ?? "data"}/输出`} label={t("paths.openOutputRoot")} open={openOutputRoot} />
        <DirectoryGroup title={t("paths.data.title")} description={t("paths.data.desc")}
        path={dataDir} label={t("paths.openFolder")} open={dataDir ? () => openPath(dataDir) : undefined}>
        <details className="settings-disclosure">
          <summary>{t("paths.files.details")}</summary>
          <div className="settings-block space-y-1 text-meta text-ink-muted">
            <p><code className="font-mono text-ink">config.json</code>{t("paths.fileConfig")}</p>
            <p><code className="font-mono text-ink">last-result.json</code>{t("paths.fileResult")}</p>
            <p><code className="font-mono text-ink">cache/</code>{t("paths.fileCache")}</p>
          </div>
          <Callout tone="info" icon={<Info size={12} />}>{t("paths.warn")}</Callout>
        </details>
        </DirectoryGroup>
        <div ref={logs} className="settings-target" tabIndex={-1} aria-label={t("paths.logs.title")} role="group">
          <DirectoryGroup title={t("paths.logs.title")} path={logDir}
            label={t("paths.logs.open")} open={logDir ? () => openPath(logDir) : undefined} />
        </div>
      </div>

      <ResetPanel />
    </div>
  );
}

function DirectoryGroup({ title, description, path, label, open, children }: {
  title: string;
  description?: string;
  path?: string;
  label: string;
  open?: () => Promise<void>;
  children?: ReactNode;
}) {
  const [opening, setOpening] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const inFlight = useRef(false);
  const notify = useApp((s) => s.notify);

  async function handleOpen() {
    if (!IN_TAURI || !open || inFlight.current) return;
    inFlight.current = true;
    setOpening(true);
    setError(null);
    try {
      await open();
    } catch (reason) {
      const message = t("notice.openFailed", { detail: formatUserError(reason) });
      setError(message);
      notify.error(message);
    } finally {
      inFlight.current = false;
      setOpening(false);
    }
  }

  return (
    <SettingGroup title={title} description={description} action={(
      <Button size="sm" icon={<FolderOpen size={12} aria-hidden />} loading={opening}
        disabled={!IN_TAURI || !open} disabledReason={!IN_TAURI ? t("error.browserPreview") : !open ? t("paths.unknownDir") : undefined}
        onClick={() => void handleOpen()}>{label}</Button>
    )}>
      <p className="settings-block settings-path-text selectable font-mono text-meta text-ink-muted">{path ?? t("paths.unknownDir")}</p>
      {error && <div className="settings-block" role="alert"><Callout tone="danger">{error}</Callout></div>}
      {children}
    </SettingGroup>
  );
}

function ResetPanel() {
  const confirmation = useInlineConfirmation();
  const [running, setRunning] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const inFlight = useRef(false);
  const notify = useApp((s) => s.notify);

  function cancelReset() {
    if (inFlight.current) return;
    setError(null);
    confirmation.close();
  }

  async function doReset() {
    if (!confirmation.confirming || !IN_TAURI || inFlight.current) return;
    inFlight.current = true;
    setRunning(true);
    setError(null);
    try {
      await resetAllData();
      notify.success(t("reset.done"));
      // 让提示有机会被看到一帧，再重载
      setTimeout(() => window.location.reload(), 400);
    } catch (e) {
      const detail = formatUserError(e);
      setError(detail);
      notify.error(t("reset.failed", { detail }));
      inFlight.current = false;
      setRunning(false);
    }
  }

  return (
    <SettingGroup title={t("reset.title")} description={t("reset.desc")}
      action={!confirmation.confirming && (
        <Button size="sm" variant="danger" icon={<Trash2 size={12} />}
          disabled={!IN_TAURI} disabledReason={t("error.browserPreview")}
          ref={confirmation.trigger} onClick={confirmation.open}>
          {t("reset.button")}
        </Button>
      )}>
      {confirmation.confirming && (
        <div onKeyDown={(event) => {
          if (event.key === "Escape" && !event.nativeEvent.isComposing && !running) {
            event.preventDefault();
            cancelReset();
          }
        }}>
          <SettingRow title={<span className="flex items-center gap-1.5 text-danger">
            <AlertTriangle size={12} className="shrink-0" aria-hidden />{t("reset.confirmTitle")}
          </span>} description={t("reset.confirmBody")} controls={<>
            <Button size="sm" variant="ghost" ref={confirmation.cancel} disabled={running} onClick={cancelReset}>
              {t("common.cancel")}
            </Button>
            <Button size="sm" variant="danger" loading={running} onClick={() => void doReset()}>
              {running ? t("reset.running") : t("reset.confirmYes")}
            </Button>
          </>} />
        </div>
      )}
      {error && (
        <div className="settings-block" role="alert">
          <Callout tone="danger" icon={<AlertTriangle size={12} />}>{t("reset.failed", { detail: error })}</Callout>
        </div>
      )}
    </SettingGroup>
  );
}

function PathRow({
  label,
  value,
  onClear,
}: {
  label: string;
  value: string | null;
  onClear: () => void;
}) {
  return (
    <SettingRow title={label}
      description={<span className="settings-path-text selectable font-mono">{value || t("paths.neverUsed")}</span>}
      controls={value && (
        <button type="button" onClick={onClear}
          title={t("paths.clearOne")} aria-label={t("paths.clearOne")}
          className="inline-grid size-8 place-items-center rounded-[var(--radius-control)] text-ink-muted hover:bg-faint hover:text-ink">
          <RotateCcw size={12} aria-hidden />
        </button>
      )} />
  );
}
