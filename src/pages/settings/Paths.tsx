/**
 * 路径设置。
 *
 * 所有路径都能手填也能浏览选择。留空表示「按模式自动推导」，
 * 这样用户不需要理解推导规则也能用，想精细控制时又能精确指定。
 *
 * ── 对齐线 ──
 * 这一页有两类行：`PathRow`（左侧固定宽标签 + 只读路径）与 `DirField`
 * （标签 + 输入框 + 浏览按钮）。两者的标签列宽度必须相同，
 * 否则同一页里会同时存在两条竖线。现在统一 80px。
 */

import { EnvironmentCheck } from "../../components/EnvironmentCheck";
import { useEffect, useRef, useState } from "react";
import { checkPath, confirmPathAction, invalidatePathCheck } from "../../lib/path-check";
import { AlertTriangle, FolderOpen, Info, RotateCcw, Trash2 } from "lucide-react";
import { open } from "@tauri-apps/plugin-dialog";
import { Button, Callout, Input, Section } from "../../components/ui";
import { useApp } from "../../store/app";
import { IN_TAURI, formatUserError, resetAllData } from "../../lib/bridge";
import { t } from "../../i18n";
import { normalizeDirPathFolded } from "../../lib/paths";

async function pickDir(): Promise<string | null> {
  if (!IN_TAURI) return null;
  const picked = await open({ directory: true, multiple: false });
  return typeof picked === "string" ? picked : null;
}

export function PathsSettings() {
  const config = useApp((s) => s.config);
  const patchConfig = useApp((s) => s.patchConfig);
  const appInfo = useApp((s) => s.appInfo);
  const openPathSafe = useApp((s) => s.openPathSafe);
  const [resetVersion, setResetVersion] = useState(0);

  if (!config) {
    return (
      <div className="card-module px-4 py-2.5 text-meta text-ink-muted">
        {t("common.loading")}
      </div>
    );
  }

  const p = config.paths;

  return (
    <div className="module-stack">
      <EnvironmentCheck />
      <Section
        title={t("paths.remembered.title")}
        description={t("paths.remembered.desc")}
        panel={false}
      >
        <div className="card-module divide-y divide-hairline">
          <PathRow
            label={t("paths.modsDir")}
            value={p.last_mods_dir}
            onClear={() =>
              void patchConfig((c) => {
                c.paths.last_mods_dir = null;
              })
            }
          />
          <PathRow
            label={t("paths.clientRoot")}
            value={p.last_client_root}
            onClear={() =>
              void patchConfig((c) => {
                c.paths.last_client_root = null;
              })
            }
          />
          <PathRow
            label={t("paths.exportDir")}
            value={p.last_export_dir}
            onClear={() =>
              void patchConfig((c) => {
                c.paths.last_export_dir = null;
              })
            }
          />
          <PathRow
            label={t("paths.buildDir")}
            value={p.last_build_dir}
            onClear={() =>
              void patchConfig((c) => {
                c.paths.last_build_dir = null;
              })
            }
          />
        </div>
      </Section>

      <Section
        title={t("paths.output.title")}
        description={t("paths.output.desc")}
        panel={false}
        action={
          <Button
            size="sm"
            variant="ghost"
            icon={<RotateCcw size={12} />}
            onClick={() => {
              for (const scope of ["settings-output-server", "settings-output-client", "settings-output-pending"]) invalidatePathCheck(scope);
              setResetVersion((v) => v + 1);
              void patchConfig((c) => {
                c.paths.server_out_dir = null;
                c.paths.client_out_dir = null;
                c.paths.pending_out_dir = null;
              });
            }}
          >
            {t("paths.restoreDefault")}
          </Button>
        }
      >
        {/*
          三项输出目录 + 末尾的「当前模式」并进同一张卡：
          后者是这一节的元信息，单独铺在卡外面时看起来像一句无主的旁白。
          `divide-y` 让它们共用同一条发丝线，行内 `px-4 py-2.5`。
        */}
        <div className="card-module divide-y divide-hairline">
          <div className="px-4">
            <DirField
              label={t("paths.server")}
              key={`server-${resetVersion}`}
              scope="settings-output-server"
              value={p.server_out_dir}
              placeholder={t("paths.serverPlaceholder")}
              onChange={(v) =>
                void patchConfig((c) => {
                  c.paths.server_out_dir = v;
                })
              }
            />
          </div>
          <div className="px-4">
            <DirField
              label={t("paths.client")}
              key={`client-${resetVersion}`}
              scope="settings-output-client"
              value={p.client_out_dir}
              placeholder={t("paths.clientPlaceholder")}
              onChange={(v) =>
                void patchConfig((c) => {
                  c.paths.client_out_dir = v;
                })
              }
            />
          </div>
          <div className="px-4">
            <DirField
              label={t("paths.pending")}
              key={`pending-${resetVersion}`}
              scope="settings-output-pending"
              value={p.pending_out_dir}
              placeholder={t("paths.pendingPlaceholder")}
              onChange={(v) =>
                void patchConfig((c) => {
                  c.paths.pending_out_dir = v;
                })
              }
            />
          </div>

          <p className="px-4 py-2 text-micro leading-relaxed text-ink-faint">
            {t("paths.currentMode", {
              mode:
                config.paths.output_mode === "subdir"
                  ? t("paths.modeSubdir")
                  : t("paths.modeSibling"),
            })}
          </p>
        </div>
      </Section>

      <Section title={t("paths.data.title")} description={t("paths.data.desc")} panel>
        <div className="divide-y divide-hairline">
          <div className="flex items-center gap-2 px-4 py-2.5">
            <p
              className="min-w-0 flex-1 truncate font-mono text-micro text-ink-muted"
              title={appInfo?.data_dir ?? undefined}
            >
              {appInfo?.data_dir ?? t("paths.unknownDir")}
            </p>
            <Button
              size="sm"
              icon={<FolderOpen size={12} />}
              disabled={!IN_TAURI || !appInfo?.data_dir}
              onClick={() => {
                // 走 openPathSafe：失败时会有原因通知，而不是静默什么都不发生
                if (appInfo?.data_dir) void openPathSafe(appInfo.data_dir);
              }}
            >
              {t("paths.openFolder")}
            </Button>
          </div>

          {/* 三个文件名各占一行：它们是「删哪个会怎样」的索引，挤成一段会读不清 */}
          <div className="space-y-0.5 px-4 py-2.5 text-micro text-ink-faint">
            <p>
              <code className="font-mono text-ink-muted">config.json</code>
              {t("paths.fileConfig")}
            </p>
            <p>
              <code className="font-mono text-ink-muted">last-result.json</code>
              {t("paths.fileResult")}
            </p>
            <p>
              <code className="font-mono text-ink-muted">cache/</code>
              {t("paths.fileCache")}
            </p>
          </div>
        </div>
      </Section>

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
    <Section
      title={t("reset.title")}
      description={t("reset.desc")}
      panel={false}
    >
      <div className="card-module divide-y divide-hairline">
        {confirming ? (
          <div className="space-y-2 bg-destructive/10 px-4 py-2.5">
            <p className="flex items-center gap-1.5 text-meta font-medium text-destructive">
              <AlertTriangle size={12} className="shrink-0" />
              {t("reset.confirmTitle")}
            </p>
            <p className="text-micro leading-relaxed text-destructive/90">
              {t("reset.confirmBody")}
            </p>
            <div className="flex justify-end gap-1.5">
              <Button
                size="sm"
                variant="ghost"
                disabled={running}
                onClick={() => setConfirming(false)}
              >
                {t("common.cancel")}
              </Button>
              <Button
                size="sm"
                variant="danger"
                loading={running}
                onClick={() => void doReset()}
              >
                {running ? t("reset.running") : t("reset.confirmYes")}
              </Button>
            </div>
          </div>
        ) : (
          <div className="flex items-center justify-between gap-3 px-4 py-2.5">
            <span className="text-meta text-ink-muted">
              {t("reset.desc")}
            </span>
            <Button
              size="sm"
              variant="danger"
              icon={<Trash2 size={12} />}
              disabled={!IN_TAURI}
              disabledReason={t("error.browserPreview")}
              onClick={() => setConfirming(true)}
            >
              {t("reset.button")}
            </Button>
          </div>
        )}

        {error && (
          <div className="px-4 py-2.5">
            <Callout tone="danger" icon={<AlertTriangle size={12} />}>
              {t("reset.failed", { detail: error })}
            </Callout>
          </div>
        )}
      </div>
    </Section>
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
    <div className="flex items-center gap-2 px-4 py-2.5">
      <span className="w-20 shrink-0 text-meta text-ink-faint">{label}</span>
      <span
        className={`min-w-0 flex-1 truncate font-mono text-micro ${
          value ? "text-ink-muted" : "text-ink-faint"
        }`}
        title={value ?? undefined}
      >
        {value || t("paths.neverUsed")}
      </span>
      {value && (
        <button
          onClick={onClear}
          title={t("paths.clearOne")}
          className="shrink-0 rounded p-1 text-ink-faint transition-colors hover:bg-faint hover:text-ink"
        >
          <RotateCcw size={12} />
        </button>
      )}
    </div>
  );
}

function DirField({
  label,
  scope,
  value,
  placeholder,
  onChange,
}: {
  label: string;
  scope: string;
  value: string | null;
  placeholder: string;
  onChange: (v: string | null) => void;
}) {
  const selectedDir = useApp((s) => s.selectedDir);
  const [draft, setDraft] = useState(value ?? "");
  const draftRef = useRef(draft);
  const revision = useRef(0);
  const focused = useRef(false);
  useEffect(() => {
    if (!focused.current) {
      draftRef.current = value ?? "";
      setDraft(value ?? "");
      revision.current++;
      invalidatePathCheck(scope);
    }
  }, [value, scope]);
  useEffect(() => () => { revision.current++; invalidatePathCheck(scope); }, [scope]);

  async function commit(raw: string, ticket: number) {
    const path = raw.trim();
    if (!path) {
      if (ticket === revision.current) onChange(null);
      return;
    }
    const accepted = await checkPath(path, "output", { scope, sourcePath: selectedDir || undefined });
    if (!accepted || ticket !== revision.current || draftRef.current !== raw) return;
    const otherPathsFor = () => {
      const paths = useApp.getState().config?.paths;
      return [
        ["settings-output-server", paths?.server_out_dir],
        ["settings-output-client", paths?.client_out_dir],
        ["settings-output-pending", paths?.pending_out_dir],
      ];
    };
    const otherPaths = otherPathsFor();
    const otherSnapshot = JSON.stringify(otherPaths);
    const candidate = normalizeDirPathFolded(path);
    const overlaps = otherPaths.some(([key, other]) => {
      if (key === scope || !other) return false;
      const target = normalizeDirPathFolded(other);
      return candidate === target || candidate.startsWith(`${target}/`) || target.startsWith(`${candidate}/`);
    });
    if (overlaps && !(await confirmPathAction(path, "此目录与其他分类输出目录相同或相互包含，实际输出可能被阻止。请调整目录或确认继续。", scope))) return;
    if (ticket === revision.current && draftRef.current === raw &&
        selectedDir === useApp.getState().selectedDir && otherSnapshot === JSON.stringify(otherPathsFor())) onChange(path);
  }
  /*
   * 左右对齐：左侧固定宽标签，右侧控件占满剩余。
   * 标签列 80px，与 `PathRow` 完全一致——整页只有一条对齐线。
   */
  return (
    <div className="grid grid-cols-[80px_1fr_auto] items-center gap-2 py-2.5">
      <span className="text-meta text-ink-muted">{label}</span>
      <Input
        aria-label={label}
        value={draft}
        onFocus={() => { focused.current = true; }}
        onChange={(e) => {
          revision.current++;
          invalidatePathCheck(scope);
          draftRef.current = e.target.value;
          setDraft(e.target.value);
        }}
        onBlur={() => { focused.current = false; void commit(draftRef.current, ++revision.current); }}
        placeholder={placeholder}
        className="font-mono text-micro"
      />
      <Button
        size="sm"
        variant="ghost"
        icon={<FolderOpen size={12} />}
        disabled={!IN_TAURI}
        onClick={async () => {
          const ticket = ++revision.current;
          invalidatePathCheck(scope);
          const dir = await pickDir();
          if (!dir || ticket !== revision.current) return;
          draftRef.current = dir;
          setDraft(dir);
          await commit(dir, ticket);
        }}
      >
        {t("common.browse")}
      </Button>
    </div>
  );
}
