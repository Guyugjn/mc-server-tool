/** 扫描顺序、重试、查询缓存与复筛偏好。 */

import { useCallback, useEffect, useRef, useState } from "react";
import {
  AlertTriangle,
  Check,
  Database,
  FolderOpen,
  RotateCw,
  RotateCcw,
  Trash2,
} from "lucide-react";
import {
  Button,
  Callout,
  SwitchField,
} from "../../components/ui";
import { SettingGroup, SettingRow } from "./SettingGroup";
import { useApp } from "../../store/app";
import * as api from "../../lib/bridge";
import { IN_TAURI, formatUserError } from "../../lib/bridge";
import type { CacheInfo, ClientListStatus } from "../../lib/types";
import { t } from "../../i18n";
import { formatSize } from "../../lib/units";
import { useInlineConfirmation } from "./useInlineConfirmation";
import "./scan-controls.css";

const RETRY_CHOICES = [0, 1, 2, 3, 4, 5] as const;

/** 缓存保留时长的预设档位。不提供「永久」，自定义秒数保持原值展示。 */
const TTL_CHOICES = ["3", "7", "30", "90"] as const;
type TtlId = (typeof TTL_CHOICES)[number];

/** 档位 → 天数 */
function toDays(id: TtlId): number {
  return Number(id);
}

export function ScanSettings() {
  const config = useApp((s) => s.config);
  const sources = useApp((s) => s.sources);
  const configError = useApp((s) => s.configError);
  const setRecheck = useApp((s) => s.setRecheck);
  const patchConfig = useApp((s) => s.patchConfig);
  const notify = useApp((s) => s.notify);
  const openPathSafe = useApp((s) => s.openPathSafe);
  const scanBusy = useApp((s) => s.scanTask.status === "running" || s.scanTask.status === "cancelling");

  const [cache, setCache] = useState<CacheInfo | null>(null);
  const [cacheError, setCacheError] = useState<string | null>(null);
  const [cacheReading, setCacheReading] = useState(false);
  const cacheReadInFlight = useRef(false);
  const cacheClearInFlight = useRef(false);
  const [clearing, setClearing] = useState(false);
  const [clearError, setClearError] = useState<string | null>(null);
  const clearConfirmation = useInlineConfirmation();
  // 内置客户端名单的状态。三态：还没读到 / 读到了 / 读失败。
  //
  // ⚠ 用三态而不是「null = 没读到」的两态：两态下「读失败」与「正在读」
  // 共用同一句话，于是失败时界面永久显示「正在读取名单…」，用户以为卡住。
  // 读取失败必须有独立错误状态，不能继续展示加载提示。
  const [listStatus, setListStatus] = useState<ClientListStatus | null>(null);
  const [listError, setListError] = useState<string | null>(null);

  const readCache = useCallback(async () => {
    if (!IN_TAURI || cacheReadInFlight.current) return;
    cacheReadInFlight.current = true;
    setCacheReading(true);
    try {
      const info = await api.cacheInfo();
      setCache(info);
      setCacheError(null);
    } catch (e) {
      setCacheError(formatUserError(e));
    } finally {
      cacheReadInFlight.current = false;
      setCacheReading(false);
    }
  }, []);

  // 进页面读一次占用。放 effect 里：渲染期取数据会重复请求并且触发额外重渲染。
  useEffect(() => {
    void readCache();
  }, [readCache]);

  // 读名单状态。与缓存分开：一个是体积统计，一个是条目计数，
  // 失败时也不该互相影响。
  const readListStatus = useCallback(async () => {
    if (!IN_TAURI) return;
    try {
      setListStatus(await api.clientListStatus());
      setListError(null);
    } catch (e) {
      // 读不到就如实说「读不到」，而不是让界面一直转圈。
      // 开关本身仍然可用——名单读不出来不该连带把功能禁掉。
      setListStatus(null);
      setListError(formatUserError(e));
    }
  }, []);

  useEffect(() => {
    void readListStatus();
  }, [readListStatus]);

  /** 恢复内置名单：清掉学习记录与例外。 */
  const onResetList = useCallback(async () => {
    try {
      await api.resetClientList();
      await readListStatus();
      notify.success(t("scan.clientList.resetDone"));
    } catch (e) {
      notify.error(formatUserError(e));
    }
  }, [notify, readListStatus]);

  if (!config) {
    return (
      <div className="settings-group settings-block text-meta text-ink-muted" role="status">
        {t("common.loading")}
      </div>
    );
  }

  const retries = config.scan.retries;
  const remoteLabels = sources
    .filter((source) => !source.local && source.scan_order != null)
    .sort((a, b) => a.scan_order! - b.scan_order!)
    .map((source) => source.label);
  const ttlValue = TTL_CHOICES.find((id) => toDays(id) * 86400 === config.cache_ttl_secs) ?? "custom";
  const ttlOptions: { id: TtlId | "custom"; label: string }[] = TTL_CHOICES.map((id) => ({
    id,
    label: t("scan.cache.days", { count: toDays(id) }),
  }));
  if (ttlValue === "custom") {
    ttlOptions.push({ id: "custom", label: t("scan.cache.custom", { seconds: config.cache_ttl_secs }) });
  }

  async function doClear() {
    if (!clearConfirmation.confirming || !IN_TAURI || scanBusy || cacheReadInFlight.current || cacheClearInFlight.current) return;
    cacheClearInFlight.current = true;
    setClearing(true);
    setClearError(null);
    try {
      const report = await api.clearQueryCache();
      notify.success(t("scan.cache.clearedReport", {
        entries: report.memory_entries,
        files: report.disk_files,
        diskEntries: report.disk_entries,
        size: formatSize(report.disk_bytes),
      }));
      // 清理后重读物理占用；空数据库文件仍可用于后续查询。
      await readCache();
      clearConfirmation.close(!scanBusy && document.activeElement === document.body);
    } catch (e) {
      const detail = formatUserError(e);
      setClearError(detail);
      notify.error(detail);
    } finally {
      cacheClearInFlight.current = false;
      setClearing(false);
    }
  }

  function cancelClear() {
    if (cacheClearInFlight.current) return;
    setClearError(null);
    clearConfirmation.close(!scanBusy && !cacheReading);
  }

  return (
    <div className="settings-sections">
      <SettingGroup title={t("scan.mode.title")} description={t("scan.mode.hint")}>
        <p className="settings-block text-body font-medium text-ink">
          {remoteLabels.length > 0
            ? [t("scan.mode.local"), ...remoteLabels].join(" → ")
            : t("scan.mode.orderUnavailable")}
        </p>
      </SettingGroup>

      <SettingGroup title={t("scan.retries.title")} description={t("scan.retries.desc")}>
        <SettingRow title={<span className="scan-retries-summary">
          <RotateCw size={14} aria-hidden />
          <span>{t("scan.retries.count", { count: retries })}</span>
          {retries === 2 && <span className="scan-controls-recommended">{t("common.recommended")}</span>}
        </span>} description={t("scan.retries.hint")} controls={
          <div className="scan-choice-group" role="group" aria-label={t("scan.retries.title")}>
            {RETRY_CHOICES.map((count) => (
              <ScanChoice key={count} label={t("scan.retries.count", { count })} selected={retries === count}
                onClick={() => void patchConfig((c) => { c.scan.retries = count; })} />
            ))}
          </div>
        } />
      </SettingGroup>

      <div className="settings-group settings-switches">
        <SwitchField label={t("scan.recheck.label")} hint={t("scan.recheck.hint")}
          checked={config.recheck.enabled} onChange={(v) => void setRecheck(v)} />
        <SwitchField label={t("scan.dropzone.label")} hint={t("scan.dropzone.hint")}
          checked={config.ui.allow_drag_drop}
          onChange={(v) => void patchConfig((c) => { c.ui.allow_drag_drop = v; })} last />
      </div>

      <SettingGroup title={t("scan.cache.title")} description={t("scan.cache.desc")}
        action={<Button size="sm" variant="ghost" icon={<RotateCw size={12} />} loading={cacheReading}
          disabled={!IN_TAURI || clearing} onClick={() => void readCache()}>
          {t("scan.cache.refresh")}
        </Button>}>
        {configError && (
          <div className="settings-block" role="alert">
            <Callout tone="warning" icon={<AlertTriangle size={12} />}>{t("error.saveFailed", { detail: configError })}</Callout>
          </div>
        )}
        <SettingRow title={<span className="scan-cache-heading">
          <Database size={12} aria-hidden />
          {t("scan.cache.ttl")}
          {ttlValue === "3" && <span className="scan-controls-recommended">{t("common.recommended")}</span>}
        </span>} description={t("scan.cache.hint")} controls={
          <div className="scan-choice-group" role="group" aria-label={t("scan.cache.ttl")}>
            {ttlOptions.map(({ id, label }) => (
              <ScanChoice key={id} label={label} selected={ttlValue === id} custom={id === "custom"}
                onClick={() => {
                  if (id !== "custom") void patchConfig((c) => { c.cache_ttl_secs = toDays(id) * 86400; });
                }} />
            ))}
          </div>
        } />

        <SettingRow title={t("scan.cache.usage")} controls={
          <span className="font-mono text-meta text-ink-muted tabular-nums">
            {cache && !cacheError && !cache.disk_usage_error
              ? cache.entries === 0
                ? t("scan.cache.empty")
                : t("scan.cache.usageValue", { entries: cache.entries, size: formatSize(cache.bytes) })
              : t("common.dash")}
          </span>
        } />
        {cache?.cache_warning && (
          <div className="settings-block" role="status">
            <Callout tone="warning" icon={<AlertTriangle size={12} />}>{cache.cache_warning.detail}</Callout>
          </div>
        )}
        {/*
          内存缓存读不到时把原因说出来。

          ⚠ 不能把这种情况显示成「0 条」：那会让人以为缓存是空的（甚至以为
          清缓存生效了），而真实原因（HTTP 客户端没建起来）只在启动横幅里出现过。
          这个字段由后端在网络组件初始化失败时给出；旧后端没有该字段时不显示。
        */}
        {cache?.memory_error && (
          <div className="settings-block">
            <Callout tone="warning" icon={<AlertTriangle size={12} />}>{cache.memory_error}</Callout>
          </div>
        )}
        <SettingRow title={t("scan.cache.location")} description={<span className="settings-path-text selectable font-mono">{cache?.dir ?? t("common.dash")}</span>}
          controls={<Button size="sm" variant="ghost" icon={<FolderOpen size={12} />} disabled={!IN_TAURI || !cache?.dir}
            onClick={() => { if (cache?.dir) void openPathSafe(cache.dir); }}>
            {t("scan.cache.openDir")}
          </Button>} />

        {(cacheError || cache?.disk_usage_error) && (
          <div className="settings-block">
            <Callout tone="warning" icon={<AlertTriangle size={12} />}>
              <div className="flex flex-wrap items-center gap-2">
                <span role="alert">{cacheError ?? cache?.disk_usage_error}</span>
                <Button size="sm" variant="ghost" loading={cacheReading} disabled={clearing} onClick={() => void readCache()}>
                  {t("common.retry")}
                </Button>
              </div>
            </Callout>
          </div>
        )}
        {clearConfirmation.confirming ? (
          <div onKeyDown={(event) => {
            if (event.key === "Escape" && !event.nativeEvent.isComposing && !clearing) {
              event.preventDefault();
              cancelClear();
            }
          }}>
            <SettingRow title={<span className="text-danger">{t("scan.cache.clearConfirmTitle")}</span>}
              description={t("scan.cache.clearConfirmBody")} controls={<>
                <Button size="sm" variant="ghost" ref={clearConfirmation.cancel} onClick={cancelClear} disabled={clearing}>
                  {t("common.cancel")}
                </Button>
                <Button size="sm" variant="danger" disabled={scanBusy || cacheReading} loading={clearing}
                  disabledReason={scanBusy ? t("scan.cache.busy") : undefined} onClick={() => void doClear()}>
                  {clearing ? t("scan.cache.clearing") : t("scan.cache.clearConfirmYes")}
                </Button>
              </>} />
            {scanBusy && <p className="settings-block text-meta text-ink-muted" role="status">{t("scan.cache.busy")}</p>}
            {clearError && <div className="settings-block" role="alert"><Callout tone="danger">{clearError}</Callout></div>}
          </div>
        ) : (
          <div className="settings-block settings-controls">
            <Button size="sm" variant="danger" icon={<Trash2 size={12} />}
              ref={clearConfirmation.trigger} disabled={!IN_TAURI || scanBusy || cacheReading}
              disabledReason={scanBusy ? t("scan.cache.busy") : !IN_TAURI ? t("error.browserPreview") : undefined}
              onClick={clearConfirmation.open}>
              {t("scan.cache.clear")}
            </Button>
          </div>
        )}
      </SettingGroup>

      <SettingGroup title={t("scan.clientList.label")} description={t("scan.clientList.hint")}
        action={<Button size="sm" variant="ghost" icon={<RotateCcw size={12} />} onClick={() => void onResetList()}>
          {t("scan.clientList.reset")}
        </Button>}>
        <div className="settings-block space-y-1 text-meta text-ink-muted">
          <p>{listStatus
            ? t("scan.clientList.stats", { active: listStatus.active, excepted: listStatus.excepted })
            : listError
              ? t("scan.clientList.unavailable", { detail: listError })
              : t("scan.clientList.loading")}</p>
          {listStatus && <p>{listStatus.source === "custom" ? t("scan.clientList.custom") : t("scan.clientList.builtin")}</p>}
          {listStatus?.warning && <p role="status">{listStatus.warning}</p>}
        </div>
      </SettingGroup>
    </div>
  );
}

function ScanChoice({ label, selected, custom, onClick }: {
  label: string;
  selected: boolean;
  custom?: boolean;
  onClick: () => void;
}) {
  return (
    <button type="button" className={custom ? "scan-choice scan-choice-custom" : "scan-choice"}
      aria-label={label} aria-pressed={selected} onClick={onClick}>
      <span className="scan-choice-label">{label}</span>
      <span className="scan-choice-status" aria-hidden="true">
        {selected && <><Check size={12} /><span>{t("scan.controls.selected")}</span></>}
      </span>
    </button>
  );
}
