import { EnvironmentCheck } from "../../components/EnvironmentCheck";
import { useState } from "react";
import { AlertTriangle, FolderOpen, Info, RotateCcw, Trash2 } from "lucide-react";
import { Button, Callout } from "../../components/ui";
import { SettingGroup, SettingRow } from "./SettingGroup";
import { useApp } from "../../store/app";
import { IN_TAURI, formatUserError, openOutputRoot, resetAllData } from "../../lib/bridge";
import { t } from "../../i18n";

export function PathsSettings() {
  const config = useApp((s) => s.config);
  const patchConfig = useApp((s) => s.patchConfig);
  const appInfo = useApp((s) => s.appInfo);
  const openPathSafe = useApp((s) => s.openPathSafe);
  const notify = useApp((s) => s.notify);

  if (!config) {
    return (
      <div className="card-module px-4 py-2.5 text-meta text-ink-muted">
        {t("common.loading")}
      </div>
    );
  }

  const p = config.paths;

  return (
    <div className="settings-sections">
      <EnvironmentCheck />
      <SettingGroup title={t("paths.remembered.title")} description={t("paths.remembered.desc")}>
        <PathRow label={t("paths.modsDir")} value={p.last_mods_dir}
          onClear={() => void patchConfig((c) => { c.paths.last_mods_dir = null; })} />
        <PathRow label={t("paths.clientRoot")} value={p.last_client_root}
          onClear={() => void patchConfig((c) => { c.paths.last_client_root = null; })} />
      </SettingGroup>
      <SettingGroup title={t("paths.output.title")} description={t("paths.output.desc")}
        action={(
          <Button size="sm" variant="secondary" icon={<FolderOpen size={12} />} disabled={!IN_TAURI}
            onClick={() => void openOutputRoot().catch((error) => notify.error(formatUserError(error)))}>
            {t("paths.openOutputRoot")}
          </Button>
        )}>
        <p className="settings-block selectable wrap-anywhere font-mono text-meta text-ink-muted">{appInfo?.data_dir ?? "data"}/输出</p>
      </SettingGroup>
      <SettingGroup title={t("paths.data.title")} description={t("paths.data.desc")}
        action={(
          <Button size="sm" icon={<FolderOpen size={12} />} disabled={!IN_TAURI || !appInfo?.data_dir}
            onClick={() => { if (appInfo?.data_dir) void openPathSafe(appInfo.data_dir); }}>
            {t("paths.openFolder")}
          </Button>
        )}>
        <p className="settings-block selectable wrap-anywhere font-mono text-meta text-ink-muted">
          {appInfo?.data_dir ?? t("paths.unknownDir")}
        </p>
        <div className="settings-block space-y-1 text-meta text-ink-muted">
          <p><code className="font-mono text-ink">config.json</code>{t("paths.fileConfig")}</p>
          <p><code className="font-mono text-ink">last-result.json</code>{t("paths.fileResult")}</p>
          <p><code className="font-mono text-ink">cache/</code>{t("paths.fileCache")}</p>
        </div>
      </SettingGroup>

      <Callout tone="info" icon={<Info size={12} />}>
        {t("paths.warn")}
      </Callout>

      <ResetPanel />
    </div>
  );
}

/**
 * 恢复出厂设置。
 *
 * ⚠ **必须二次确认**：这个操作不可撤销，而且删的是用户积累了很久的
 * 改判记录与设置。一次误点就全没了，没有任何补救手段。
 *
 * ⚠ 清空成功后**整页重载**（`location.reload()`），而不是只刷新 store：
 * 配置、扫描结果、背景图、窗口位置全都变了，逐个同步既容易漏，
 * 也会留下一堆「已删除但还挂在内存里」的中间态。
 * 重载是最短路径，也保证用户看到的是真正的初始状态。
 */
function ResetPanel() {
  const [confirming, setConfirming] = useState(false);
  const [running, setRunning] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const notify = useApp((s) => s.notify);

  async function doReset() {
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
      setRunning(false);
    }
  }

  return (
    <SettingGroup title={t("reset.title")} description={t("reset.desc")}
      action={!confirming && (
        <Button size="sm" variant="danger" icon={<Trash2 size={12} />}
          disabled={!IN_TAURI} disabledReason={t("error.browserPreview")}
          onClick={() => setConfirming(true)}>
          {t("reset.button")}
        </Button>
      )}>
      {confirming && (
        <SettingRow title={<span className="flex items-center gap-1.5 text-danger">
          <AlertTriangle size={12} className="shrink-0" aria-hidden />{t("reset.confirmTitle")}
        </span>} description={t("reset.confirmBody")} controls={<>
          <Button size="sm" variant="ghost" disabled={running} onClick={() => setConfirming(false)}>
            {t("common.cancel")}
          </Button>
          <Button size="sm" variant="danger" loading={running} onClick={() => void doReset()}>
            {running ? t("reset.running") : t("reset.confirmYes")}
          </Button>
        </>} />
      )}
      {error && (
        <div className="settings-block">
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
      description={<span className="selectable font-mono">{value || t("paths.neverUsed")}</span>}
      controls={value && (
        <button type="button" onClick={onClear}
          title={t("paths.clearOne")} aria-label={t("paths.clearOne")}
          className="inline-grid size-8 place-items-center rounded-[var(--radius-control)] text-ink-muted hover:bg-faint hover:text-ink">
          <RotateCcw size={12} aria-hidden />
        </button>
      )} />
  );
}
