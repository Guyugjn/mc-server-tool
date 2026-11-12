/**
 * 扫描行为设置。
 *
 * 包含重试、缓存和扫描行为设置。
 *
 * ── 为什么复筛与拖放目录合成一张卡 ──
 * 两者各自只有一个开关，单独成节时「标题 + 一句话说明 + 一张卡」占掉的高度
 * 比开关本身还多，两节叠起来接近半屏。合成一张卡、两行发丝线之后，
 * 它们仍然是两个独立的开关，但纵向只花两行。
 *
 * 缓存这一块原来只有一行只读文字「保留 X 天」，改不了也清不掉：
 * 用户想清缓存只能自己去数据目录删文件夹，而那正是「功能缺口」而不是功能。
 * 现在占用、条目数、目录、清空都接上了后端已有能力。
 */

import { useCallback, useEffect, useState } from "react";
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
  Section,
  SwitchField,
} from "../../components/ui";
import { useApp } from "../../store/app";
import * as api from "../../lib/bridge";
import { IN_TAURI, formatUserError } from "../../lib/bridge";
import type { CacheInfo, ClientListStatus } from "../../lib/types";
import { t } from "../../i18n";
import { formatSize } from "../../lib/units";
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
  const setRecheck = useApp((s) => s.setRecheck);
  const patchConfig = useApp((s) => s.patchConfig);
  const notify = useApp((s) => s.notify);
  const openPathSafe = useApp((s) => s.openPathSafe);
  const scanTask = useApp((s) => s.scanTask);

  const [cache, setCache] = useState<CacheInfo | null>(null);
  const [cacheError, setCacheError] = useState<string | null>(null);
  const [clearing, setClearing] = useState(false);
  const [confirmClear, setConfirmClear] = useState(false);
  // 内置客户端名单的状态。三态：还没读到 / 读到了 / 读失败。
  //
  // ⚠ 用三态而不是「null = 没读到」的两态：两态下「读失败」与「正在读」
  // 共用同一句话，于是失败时界面永久显示「正在读取名单…」，用户以为卡住。
  // 而失败其实已经发生了，没有任何提示。项目里同类问题踩过一次
  // （见 memory.md「返回 None 的正常路径必须有日志」那一条）。
  const [listStatus, setListStatus] = useState<ClientListStatus | null>(null);
  const [listError, setListError] = useState<string | null>(null);

  // 扫描期间后端会拒绝清空。这里只做体验层禁用，真正的拦截在后端。
  const scanBusy =
    scanTask.status === "running" || scanTask.status === "cancelling";

  const readCache = useCallback(async () => {
    if (!IN_TAURI) return;
    try {
      const info = await api.cacheInfo();
      setCache(info);
      setCacheError(null);
    } catch (e) {
      setCacheError(formatUserError(e));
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
      <div className="card-module px-4 py-2.5 text-meta text-muted-foreground">
        {t("common.loading")}
      </div>
    );
  }

  const retries = config.scan.retries;
  const ttlValue = TTL_CHOICES.find((id) => toDays(id) * 86400 === config.cache_ttl_secs) ?? "custom";
  const ttlOptions: { id: TtlId | "custom"; label: string }[] = TTL_CHOICES.map((id) => ({
    id,
    label: t("scan.cache.days", { count: toDays(id) }),
  }));
  if (ttlValue === "custom") {
    ttlOptions.push({ id: "custom", label: t("scan.cache.custom", { seconds: config.cache_ttl_secs }) });
  }

  /**
   * 复筛额外来源。
   *
   * 只有真的配过才拼进说明——默认是空数组，而空的时候原来会补一句「（无）」，
   * 读起来是「不会去访问你关掉的站点。（无）」，纯粹是噪音。
   */
  const extraSources = config.recheck.extra_sources;

  async function changeTtl(id: TtlId) {
    const days = toDays(id);
    try {
      const secs = await api.setCacheTtl(days);
      // 后端返回落盘后的真实秒数。同步进前端 config：
      // 配置是整份覆盖写盘的，不同步的话下一次 patchConfig 会把它改回旧值。
      await patchConfig((c) => {
        c.cache_ttl_secs = secs;
      });
      notify.success(t("notice.configSaved"));
    } catch (e) {
      notify.error(t("error.saveFailed", { detail: formatUserError(e) }));
    }
  }

  async function doClear() {
    setClearing(true);
    setCacheError(null);
    try {
      const report = await api.clearQueryCache();
      setConfirmClear(false);
      notify.success(t("scan.cache.clearedReport", {
        entries: report.memory_entries,
        files: report.disk_files,
        size: formatSize(report.disk_bytes),
      }));
      // 清完立刻重读，用户能马上看到条目归零——否则会怀疑到底删没删
      await readCache();
    } catch (e) {
      const detail = formatUserError(e);
      setCacheError(detail);
      notify.error(t("error.withNextStep", { detail }));
    } finally {
      setClearing(false);
    }
  }

  return (
    <div className="module-stack">
      {/* ── 重试 ── */}
      <Section
        title={t("scan.retries.title")}
        description={t("scan.retries.desc")}
        panel
      >
        <div className="space-y-2 px-4 py-2.5">
          <div className="scan-controls-row">
            <div className="scan-retries-summary">
              <RotateCw size={14} aria-hidden="true" />
              <span>{t("scan.retries.count", { count: retries })}</span>
              {retries === 2 && (
                <span className="scan-controls-recommended">{t("common.recommended")}</span>
              )}
            </div>
            <div className="scan-choice-group" role="group" aria-label={t("scan.retries.title")}>
              {RETRY_CHOICES.map((count) => {
                const label = t("scan.retries.count", { count });
                const selected = retries === count;
                return (
                  <button
                    key={count}
                    type="button"
                    className="scan-choice"
                    aria-label={label}
                    aria-pressed={selected}
                    onClick={() => void patchConfig((c) => { c.scan.retries = count; })}
                  >
                    <span className="scan-choice-label">{label}</span>
                    <span className="scan-choice-status" aria-hidden="true">
                      {selected && <><Check size={12} /><span>{t("scan.controls.selected")}</span></>}
                    </span>
                  </button>
                );
              })}
            </div>
          </div>
          <p className="text-micro leading-relaxed text-ink-faint">
            {t("scan.retries.hint")}
          </p>
        </div>
      </Section>

      {/* ── 缓存 ── */}
      <Section
        title={t("scan.cache.title")}
        description={t("scan.cache.desc")}
        panel
      >
        <div className="divide-y divide-hairline">
          {/* 保留时长 */}
          <div className="space-y-1.5 px-4 py-2.5">
            <div className="scan-controls-row">
              <span className="scan-cache-heading">
                <Database size={12} aria-hidden="true" />
                {t("scan.cache.ttl")}
                {ttlValue === "3" && (
                  <span className="scan-controls-recommended">{t("common.recommended")}</span>
                )}
              </span>
              <div className="scan-choice-group" role="group" aria-label={t("scan.cache.ttl")}>
                {ttlOptions.map(({ id, label }) => {
                  const selected = ttlValue === id;
                  return (
                    <button
                      key={id}
                      type="button"
                      className={`scan-choice${id === "custom" ? " scan-choice-custom" : ""}`}
                      aria-label={label}
                      aria-pressed={selected}
                      onClick={() => { if (id !== "custom") void changeTtl(id); }}
                    >
                      <span className="scan-choice-label">{label}</span>
                      <span className="scan-choice-status" aria-hidden="true">
                        {selected && <><Check size={12} /><span>{t("scan.controls.selected")}</span></>}
                      </span>
                    </button>
                  );
                })}
              </div>
            </div>
            <p className="text-micro leading-relaxed text-ink-faint">
              {t("scan.cache.hint")}
            </p>
          </div>

          {/* 占用与位置 */}
          <div className="space-y-1 px-4 py-2.5">
            <div className="flex items-baseline justify-between gap-3">
              <span className="text-meta text-muted-foreground">
                {t("scan.cache.usage")}
              </span>
              <span className="shrink-0 font-mono text-micro text-ink-muted tabular-nums">
                {cache
                  ? cache.entries === 0
                    ? t("scan.cache.empty")
                    : t("scan.cache.usageValue", {
                        entries: cache.entries,
                        size: formatSize(cache.bytes),
                      })
                  : t("common.dash")}
              </span>
            </div>

            <div className="flex items-center gap-2">
              <span className="shrink-0 text-meta text-muted-foreground">
                {t("scan.cache.location")}
              </span>
              <span
                className="min-w-0 flex-1 truncate font-mono text-micro text-ink-faint"
                title={cache?.dir}
              >
                {cache?.dir ?? t("common.dash")}
              </span>
              <Button
                size="sm"
                variant="ghost"
                icon={<FolderOpen size={12} />}
                disabled={!IN_TAURI || !cache?.dir}
                onClick={() => {
                  if (cache?.dir) void openPathSafe(cache.dir);
                }}
              >
                {t("scan.cache.openDir")}
              </Button>
            </div>
          </div>

          {cacheError && (
            <div className="px-4 py-2.5">
              <Callout tone="danger" icon={<AlertTriangle size={12} />}>
                {cacheError}
              </Callout>
            </div>
          )}

          {/* 清空：破坏性操作，二次确认 + 说明后果 */}
          <div className="px-4 py-2.5">
            {confirmClear ? (
              <div className="anim-page space-y-2 rounded-[var(--radius-control)] bg-destructive/10 p-3">
                <p className="text-meta font-medium text-destructive">
                  {t("scan.cache.clearConfirmTitle")}
                </p>
                <p className="text-micro leading-relaxed text-destructive/90">
                  {t("scan.cache.clearConfirmBody")}
                </p>
                <div className="flex justify-end gap-1.5">
                  <Button
                    size="sm"
                    variant="ghost"
                    onClick={() => setConfirmClear(false)}
                    disabled={clearing}
                  >
                    {t("common.cancel")}
                  </Button>
                  <Button
                    size="sm"
                    variant="danger"
                    loading={clearing}
                    onClick={() => void doClear()}
                  >
                    {t("scan.cache.clearConfirmYes")}
                  </Button>
                </div>
              </div>
            ) : (
              <div className="flex justify-end">
                <Button
                  size="sm"
                  variant="danger"
                  icon={<Trash2 size={12} />}
                  disabled={
                    !IN_TAURI || scanBusy || clearing
                  }
                  // 扫描中禁用时用 title 说明原因，否则用户只看到一个灰按钮
                  title={scanBusy ? t("scan.cache.busy") : undefined}
                  onClick={() => setConfirmClear(true)}
                >
                  {clearing ? t("scan.cache.clearing") : t("scan.cache.clear")}
                </Button>
              </div>
            )}
          </div>
        </div>
      </Section>

      {/*
        ── 两个独立开关：复筛 / 拖放目录 ──
        各自只有一个布尔项，分开成节时「标题 + 一句话说明 + 一张卡」比开关本身还高，
        两节叠起来接近半屏。合成一张卡后仍是两个独立开关，纵向只花两行。

        不套 `Section`：这两项没有共同的分组语义（一个是扫描策略，一个是交互方式），
        硬起一个标题只会多一行字。行自己的标签已经说清了在开关什么。
        同一页里 `Rules.tsx` 的说明卡也是这个形态。
      */}
      <div className="card-module px-4">
        <SwitchField
          label={t("scan.recheck.label")}
          hint={
            extraSources.length > 0
              ? `${t("scan.recheck.hint")} ${extraSources.join("、")}`
              : t("scan.recheck.hint")
          }
          checked={config.recheck.enabled}
          onChange={(v) => void setRecheck(v)}
        />
        <SwitchField
          label={t("scan.dropzone.label")}
          hint={t("scan.dropzone.hint")}
          checked={config.ui.allow_drag_drop}
          onChange={(v) =>
            void patchConfig((c) => {
              c.ui.allow_drag_drop = v;
            })
          }
          last
        />
      </div>

      {/*
        内置客户端名单：只产 Hint 证据，不替用户下结论。
        所以这里给的说明必须让用户明白「它只是个提示，不是判定」——
        否则用户会以为关掉它就能改变分类结果。
      */}
      <div className="card-module px-4">
        <SwitchField
          label={t("scan.clientList.label")}
          hint={t("scan.clientList.hint")}
          checked={config.client_list.enabled}
          onChange={(v) =>
            void patchConfig((c) => {
              c.client_list.enabled = v;
            })
          }
          last
        />
        <div className="flex flex-wrap items-center gap-2 py-2.5">
          <p className="min-w-0 flex-1 text-micro leading-relaxed text-muted-foreground">
            {listStatus
              ? t("scan.clientList.stats", {
                  active: listStatus.active,
                  excepted: listStatus.excepted,
                })
              : listError
                ? t("scan.clientList.unavailable", { detail: listError })
                : t("scan.clientList.loading")}
          </p>
          <Button
            size="sm"
            variant="ghost"
            icon={<RotateCcw size={12} />}
            onClick={() => void onResetList()}
          >
            {t("scan.clientList.reset")}
          </Button>
        </div>
      </div>
    </div>
  );
}
