/** 服务端生成时的 JVM 与服务器属性配置。 */

import { MemoryStick } from "lucide-react";
import { useEffect, useId, useRef, useState, type ComponentProps } from "react";
import { Input, SwitchField } from "../../components/ui";
import { SettingGroup, SettingRow } from "./SettingGroup";
import { useApp } from "../../store/app";
import { t } from "../../i18n";
import jvmPolicy from "../../lib/jvm-policy.json";

const U16_MAX = 0xffff;
const U32_MAX = 0xffff_ffff;

export function ServerSettings() {
  const server = useApp((s) => s.config?.server);
  const patchConfig = useApp((s) => s.patchConfig);

  if (!server) {
    return (
      <div className="settings-group settings-block text-meta text-ink-muted" role="status">
        {t("common.loading")}
      </div>
    );
  }

  const jvm = server.jvm;
  const props = server.properties;

  return (
    <div className="settings-sections">
      <SettingGroup title={t("srv.download.title")} headingLevel={3}>
        <SwitchField label={t("srv.download.mirror")} hint={t("srv.download.hint")}
          checked={server.installer_mirror ?? true}
          onChange={(enabled) => void patchConfig((c) => { c.server.installer_mirror = enabled; })} last />
      </SettingGroup>

      <SettingGroup title={t("srv.jvm.title")} description={t("srv.jvm.desc")} headingLevel={3}>
        <FieldRow label={t("srv.jvm.xms")} value={jvm.xms} placeholder="4G" className="font-mono"
          onChange={(e) => void patchConfig((c) => { c.server.jvm.xms = e.target.value; })} />
        <FieldRow label={t("srv.jvm.xmx")} value={jvm.xmx} placeholder="8G" className="font-mono"
          onChange={(e) => void patchConfig((c) => { c.server.jvm.xmx = e.target.value; })} />
        <p className="settings-block text-meta leading-relaxed text-ink-muted">
          <MemoryStick size={12} className="me-1 inline align-[-1px]" aria-hidden />
          {t("srv.jvm.hint")}
        </p>
      </SettingGroup>

      <SettingGroup title={t("srv.gc.title")} description={t("srv.gc.desc")} headingLevel={3}>
        <SwitchField label={t("srv.gc.label")} hint={t("srv.gc.hint")} checked={jvm.use_preset}
          onChange={(v) => void patchConfig((c) => { c.server.jvm.use_preset = v; })} last />
        {jvm.use_preset && (
          <div className="settings-block flex flex-wrap gap-1">
            {jvmPolicy.g1gc_args.map((p) => (
            <code key={p} className="max-w-full wrap-anywhere rounded-[var(--radius-control)] bg-faint-strong px-1.5 py-0.5 font-mono text-meta text-ink-muted">
                {p}
              </code>
            ))}
          </div>
        )}
      </SettingGroup>

      <SettingGroup title={t("srv.extra.title")} description={t("srv.extra.desc")} headingLevel={3}>
        <div className="settings-block">
          <ExtraArgsField value={jvm.extra_args} label={t("srv.extra.title")}
            onChange={(next) => void patchConfig((c) => { c.server.jvm.extra_args = next; })} />
        </div>
      </SettingGroup>

      <SettingGroup title={t("srv.props.title")} description={t("srv.props.desc")} headingLevel={3}>
        <NumField label={t("srv.props.port")} value={props.port} max={U16_MAX} clampPort
          onChange={(v) => void patchConfig((c) => { c.server.properties.port = v; })} />
        <NumField label={t("srv.props.maxPlayers")} value={props.max_players} max={U32_MAX}
          onChange={(v) => void patchConfig((c) => { c.server.properties.max_players = v; })} />
        <NumField label={t("srv.props.viewDistance")} value={props.view_distance} max={U32_MAX}
          onChange={(v) => void patchConfig((c) => { c.server.properties.view_distance = v; })} />
        <NumField label={t("srv.props.simDistance")} value={props.simulation_distance} max={U32_MAX}
          onChange={(v) => void patchConfig((c) => { c.server.properties.simulation_distance = v; })} />
        <FieldRow label={t("srv.props.motd")} value={props.motd} placeholder={t("srv.props.motdPlaceholder")}
          onChange={(e) => void patchConfig((c) => { c.server.properties.motd = e.target.value; })} />
        <SwitchField label={t("srv.props.onlineMode")} hint={t("srv.props.onlineModeHint")} checked={props.online_mode}
          onChange={(v) => void patchConfig((c) => { c.server.properties.online_mode = v; })} last />
      </SettingGroup>
    </div>
  );
}

function FieldRow({ label, ...props }: { label: string } & ComponentProps<typeof Input>) {
  const id = useId();
  return <SettingRow title={<label htmlFor={id}>{label}</label>}
    controlClassName="settings-control-field" controls={<Input {...props} id={id} />} />;
}

/** 编辑草稿可为空；提交给 IPC 的值必须是对应范围内的无符号整数。 */
function NumField({
  label,
  value,
  max,
  clampPort = false,
  onChange,
}: {
  label: string;
  value: number;
  max: number;
  clampPort?: boolean;
  onChange: (v: number) => void;
}) {
  const [draft, setDraft] = useState(() => String(value));
  const lastPushed = useRef(value);

  // 外部值变化（恢复默认、重新读配置）时同步草稿。判据是「与我们上次推送的
  // 值不同」：否则自己刚写下去的值会在下一帧被判定为外部变化，把草稿冲掉。
  useEffect(() => {
    if (value !== lastPushed.current) {
      setDraft(String(value));
      lastPushed.current = value;
    }
  }, [value]);

  function parseDraft(text: string): number | undefined {
    if (text.trim() === "") return;
    const n = Number(text);
    if (!Number.isSafeInteger(n)) return;
    if (clampPort) return Math.max(1, Math.min(max, n));
    if (n >= 0 && n <= max) return n;
  }

  /** 回写一次夹取后的值；与当前配置相同就不重复落盘。 */
  function push(next: number) {
    if (next === value) return;
    lastPushed.current = next;
    onChange(next);
  }

  return <FieldRow label={label} type="number" value={draft} className="font-mono"
    onChange={(e) => {
      const text = e.target.value;
      setDraft(text);
      const next = parseDraft(text);
      if (next !== undefined) push(next);
    }}
    onBlur={(e) => {
      const next = parseDraft(draft) ?? (clampPort && draft.trim() === "" && !e.currentTarget.validity.badInput ? 1 : value);
      setDraft(String(next));
      push(next);
    }} />;
}

/**
 * 追加 JVM 参数的多行输入。
 *
 * ── 为什么不能直接 `value={list.join("\n")}` + 每次 onChange 就 split ──
 *
 * 那样写的话，用户在行尾按回车 → textarea 的 value 变成 `"-Da\n"` →
 * onChange 里 `split("\n").map(trim).filter(Boolean)` 把末尾空串**过滤掉** →
 * 存回配置是 `["-Da"]` → 组件重新渲染，value 又变回 `"-Da"`。
 * 换行被立刻吃掉，光标停在原行末尾，**第二行永远开不出来**。
 * 只有粘贴多行文本（一次性多个非空行）才能写进去。
 *
 * ── 修法 ──
 *
 * 用本地草稿串保存「用户实际打出来的文本」，包括空行与行尾换行。
 * 只有当草稿**去掉空行后**与配置里的参数列表真的不同时，才回写配置——
 * 于是「打了一半的空行」不会被当成一次配置变更，
 * 而「删掉某个参数」又确实会落盘。
 *
 * ⚠ 外部值变化（例如点了「恢复默认」）时同步草稿。判据是
 * 「规范化后不同」，不是「字符串不同」：否则我们刚写下去的值
 * 会在下一帧被判定为外部变化，把光标位置冲掉。
 */
function ExtraArgsField({
  label,
  value,
  onChange,
}: {
  label: string;
  value: string[];
  onChange: (next: string[]) => void;
}) {
  const [draft, setDraft] = useState(() => value.join("\n"));
  const lastPushed = useRef(value.join("\n"));

  useEffect(() => {
    const external = value.join("\n");
    // 只接受「确实来自外部」的变化（规范化后与上次推送的不同）
    if (normalizeArgs(external) !== normalizeArgs(lastPushed.current)) {
      setDraft(external);
      lastPushed.current = external;
    }
  }, [value]);

  return (
    <textarea
      aria-label={label}
      rows={3}
      value={draft}
      onChange={(e) => {
        const text = e.target.value;
        setDraft(text);
        const next = parseArgs(text);
        // 只在「有效参数真的变了」时落盘：见上面的说明
        if (normalizeArgs(text) !== normalizeArgs(value.join("\n"))) {
          lastPushed.current = next.join("\n");
          onChange(next);
        }
      }}
      placeholder={"-Dfile.encoding=UTF-8\n-Dminecraft.api.env=custom"}
      className="settings-args-field w-full rounded-[var(--radius-control)] bg-faint px-2.5 py-2 font-mono text-meta leading-relaxed text-ink shadow-[inset_0_0_0_1px_var(--color-hairline)] transition-colors placeholder:text-ink-faint hover:bg-faint-strong focus:bg-faint-strong"
    />
  );
}

/** 把多行文本切成参数列表：逐行 trim，丢掉空行 */
function parseArgs(text: string): string[] {
  return text
    .split("\n")
    .map((s) => s.trim())
    .filter(Boolean);
}

/** 用于「有没有实质变化」的比较：空白差异不算变化 */
function normalizeArgs(text: string): string {
  return parseArgs(text).join("\n");
}
