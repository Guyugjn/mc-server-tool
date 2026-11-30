/** 服务端生成时的 JVM 与服务器属性配置。 */

import { MemoryStick } from "lucide-react";
import { useEffect, useId, useRef, useState, type ComponentProps } from "react";
import { Input, SwitchField } from "../../components/ui";
import { SettingGroup, SettingRow } from "./SettingGroup";
import { useApp } from "../../store/app";
import { t } from "../../i18n";
import jvmPolicy from "../../lib/jvm-policy.json";

export function ServerSettings() {
  const config = useApp((s) => s.config);
  const patchConfig = useApp((s) => s.patchConfig);

  if (!config) {
    return (
      <div className="card-module px-4 py-2.5 text-meta text-ink-muted">
        {t("common.loading")}
      </div>
    );
  }

  const server = config.server;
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
              <code key={p} className="rounded-[var(--radius-control)] bg-faint-strong px-1.5 py-0.5 font-mono text-meta text-ink-muted">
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
        <NumField label={t("srv.props.port")} value={props.port} min={1} max={65535}
          onChange={(v) => void patchConfig((c) => { c.server.properties.port = v; })} />
        <NumField label={t("srv.props.maxPlayers")} value={props.max_players}
          onChange={(v) => void patchConfig((c) => { c.server.properties.max_players = v; })} />
        <NumField label={t("srv.props.viewDistance")} value={props.view_distance}
          onChange={(v) => void patchConfig((c) => { c.server.properties.view_distance = v; })} />
        <NumField label={t("srv.props.simDistance")} value={props.simulation_distance}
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

/**
 * 数字输入。
 *
 * ── 为什么不能写成 `onChange={(e) => onChange(Number(e.target.value) || 0)}` ──
 *
 * 清空输入框时 `e.target.value` 是空串，`Number("")` 得到 0，`|| 0` 仍是 0，
 * 于是「清空准备重输」这个中间态会先把 0 写进配置。对端口来说这不是小事：
 * 生成的 server.properties 会得到 `server-port=0`，Minecraft 绑到操作系统
 * 分配的随机端口——启动验证照样通过，用户和朋友却永远连不上 25565。
 *
 * 所以这里分两步：
 *
 * 1. **输入过程**：草稿存在本地状态里，可以暂时是空的；只有能解析成数字时
 *    才回写配置，空串与非数字一律保留原值（0 不会再被顺手写进去）。
 * 2. **越界与定稿**：给了 `[min, max]` 的字段在回写前就夹进去（配置里不会
 *    出现越界值）；失焦时再定稿一次——空值按 `min` 处理，没给区间的非法
 *    草稿直接还原成当前值。
 *
 * ⚠ 草稿状态是必要的，受控输入直接把空串弹回原值会让「全选 + 删除」失效：
 * 光标跳回末尾，接着输入的数字拼在原值后面（`25565` → `255652`）。
 */
function NumField({
  label,
  value,
  min,
  max,
  onChange,
}: {
  label: string;
  value: number;
  /** 失焦时把输入夹进这个区间；省略表示不做区间约束。 */
  min?: number;
  max?: number;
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

  /** 把数值夹进取值区间；没给区间就原样返回。 */
  function clampToRange(n: number): number {
    if (min !== undefined && n < min) return min;
    if (max !== undefined && n > max) return max;
    return n;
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
      const trimmed = text.trim();
      // 空串与非数字是输入中间态：不落盘，配置保持原值。
      if (trimmed === "") return;
      const parsed = Number(trimmed);
      if (Number.isFinite(parsed)) push(clampToRange(parsed));
    }}
    onBlur={() => {
      const trimmed = draft.trim();
      const empty = trimmed === "";
      const parsed = empty ? Number.NaN : Number(trimmed);
      // 失焦时把输入定稿：非法草稿还原成当前值，空值按区间下界处理。
      const next = Number.isFinite(parsed)
        ? clampToRange(parsed)
        : empty && min !== undefined
          ? min
          : value;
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
      className="w-full resize-none rounded-[var(--radius-control)] bg-faint px-2.5 py-2 font-mono text-meta leading-relaxed text-ink shadow-[inset_0_0_0_1px_var(--color-hairline)] transition-colors placeholder:text-ink-faint hover:bg-faint-strong focus:bg-faint-strong"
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
