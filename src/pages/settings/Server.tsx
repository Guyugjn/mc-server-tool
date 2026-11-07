/**
 * 服务端默认值设置。
 *
 * 这些值会预填到生成服务端的表单里，用户每次不必重输。
 * JVM 参数是重点：给一套验证过的 G1GC 配置，用户不用自己查资料，
 * 但也允许完全关掉或追加自己的参数。
 *
 * ── 这一版的统一口径 ──
 * 一节只放一张卡。要么 `Section panel` 且内容不再写 `card-module`，
 * 要么 `Section panel={false}` 且内容自己就是那张卡——两者不能同时出现，
 * 否则就是「卡片里再画一张卡片」，两层同色、双重圆角、双重内边距。
 * 行式内容统一 `divide-y divide-hairline` + 行内 `px-4 py-2.5`。
 */

import { Info, MemoryStick } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import {
  Callout,
  Checkbox,
  Input,
  Section,
  SwitchField,
} from "../../components/ui";
import { useApp } from "../../store/app";
import { t } from "../../i18n";

/** 与后端 JvmConfig::PRESET 保持一致，用于展示 */
const PRESET_PREVIEW = [
  "-XX:+UseG1GC",
  "-XX:+ParallelRefProcEnabled",
  "-XX:MaxGCPauseMillis=150",
  "-XX:+AlwaysPreTouch",
  "-XX:G1NewSizePercent=30",
  "-XX:G1HeapRegionSize=8M",
  "-XX:ReservePercent=15",
  "-XX:+UseStringDeduplication",
  t("srv.gc.previewTail"),
];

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
    <div className="module-stack">
      {/* JVM 内存 */}
      <Section title={t("srv.jvm.title")} description={t("srv.jvm.desc")} panel>
        <div className="divide-y divide-hairline">
          <div className="px-4 py-2.5">
            <div className="grid grid-cols-2 gap-3">
              <div>
                <label className="mb-1 block text-meta text-ink-muted">
                  {t("srv.jvm.xms")}
                </label>
                <Input
                  value={jvm.xms}
                  onChange={(e) =>
                    void patchConfig((c) => {
                      c.server.jvm.xms = e.target.value;
                    })
                  }
                  placeholder="4G"
                  className="font-mono"
                />
              </div>
              <div>
                <label className="mb-1 block text-meta text-ink-muted">
                  {t("srv.jvm.xmx")}
                </label>
                <Input
                  value={jvm.xmx}
                  onChange={(e) =>
                    void patchConfig((c) => {
                      c.server.jvm.xmx = e.target.value;
                    })
                  }
                  placeholder="8G"
                  className="font-mono"
                />
              </div>
            </div>
          </div>

          <p className="px-4 py-2.5 text-micro leading-relaxed text-ink-faint">
            <MemoryStick size={12} className="mr-1 inline align-[-1px]" />
            {t("srv.jvm.hint")}
          </p>
        </div>
      </Section>

      {/* G1GC 预设 */}
      <Section title={t("srv.gc.title")} description={t("srv.gc.desc")} panel>
        <div className="divide-y divide-hairline">
          <div className="px-4">
            <SwitchField
              label={t("srv.gc.label")}
              hint={t("srv.gc.hint")}
              checked={jvm.use_preset}
              onChange={(v) =>
                void patchConfig((c) => {
                  c.server.jvm.use_preset = v;
                })
              }
              last
            />
          </div>

          {/* 预设参数清单：只在开关打开时出现，属于这张卡里的一行 */}
          {jvm.use_preset && (
            <div className="anim-page px-4 py-2.5">
              <div className="flex flex-wrap gap-1">
                {PRESET_PREVIEW.map((p) => (
                  <code
                    key={p}
                    className="rounded bg-faint-strong px-1.5 py-0.5 font-mono text-micro text-ink-muted"
                  >
                    {p}
                  </code>
                ))}
              </div>
            </div>
          )}
        </div>
      </Section>

      {/* 追加参数 */}
      <Section
        title={t("srv.extra.title")}
        description={t("srv.extra.desc")}
        panel
      >
        <div className="px-4 py-2.5">
          <ExtraArgsField
            value={jvm.extra_args}
            onChange={(next) =>
              void patchConfig((c) => {
                c.server.jvm.extra_args = next;
              })
            }
          />
        </div>
      </Section>

      {/* server.properties */}
      <Section
        title={t("srv.props.title")}
        description={t("srv.props.desc")}
        panel
      >
        <div className="divide-y divide-hairline">
          <div className="px-4 py-2.5">
            <div className="grid grid-cols-3 gap-3">
              <NumField
                label={t("srv.props.port")}
                value={props.port}
                onChange={(v) =>
                  void patchConfig((c) => {
                    c.server.properties.port = v;
                  })
                }
              />
              <NumField
                label={t("srv.props.maxPlayers")}
                value={props.max_players}
                onChange={(v) =>
                  void patchConfig((c) => {
                    c.server.properties.max_players = v;
                  })
                }
              />
              <NumField
                label={t("srv.props.viewDistance")}
                value={props.view_distance}
                onChange={(v) =>
                  void patchConfig((c) => {
                    c.server.properties.view_distance = v;
                  })
                }
              />
            </div>
          </div>

          <div className="px-4 py-2.5">
            <div className="grid grid-cols-2 gap-3">
              <NumField
                label={t("srv.props.simDistance")}
                value={props.simulation_distance}
                onChange={(v) =>
                  void patchConfig((c) => {
                    c.server.properties.simulation_distance = v;
                  })
                }
              />
              <div>
                <label className="mb-1 block text-meta text-ink-muted">
                  {t("srv.props.motd")}
                </label>
                <Input
                  value={props.motd}
                  onChange={(e) =>
                    void patchConfig((c) => {
                      c.server.properties.motd = e.target.value;
                    })
                  }
                  placeholder={t("srv.props.motdPlaceholder")}
                />
              </div>
            </div>
          </div>

          {/* 单一布尔项：与其它开关同一套形态（左标签右开关） */}
          <div className="px-4">
            <SwitchField
              label={t("srv.props.onlineMode")}
              hint={t("srv.props.onlineModeHint")}
              checked={props.online_mode}
              onChange={(v) =>
                void patchConfig((c) => {
                  c.server.properties.online_mode = v;
                })
              }
              last
            />
          </div>
        </div>
      </Section>

      {/* 默认复制目录 */}
      <Section title={t("srv.dirs.title")} description={t("srv.dirs.desc")} panel>
        {/*
          ⚠ `Checkbox` 自身没有横向内边距（只有 `mt-0.5`），
          必须靠行内的 `px-4` 让它与卡片标题左对齐。
        */}
        <div className="divide-y divide-hairline">
          {["config", "defaultconfigs", "kubejs", "scripts", "datapacks"].map(
            (name) => {
              const checked = server.copy_dirs.includes(name);
              return (
                <div key={name} className="px-4 py-2.5">
                  <Checkbox
                    checked={checked}
                    onChange={(v) =>
                      void patchConfig((c) => {
                        const list = c.server.copy_dirs;
                        if (v && !list.includes(name)) list.push(name);
                        if (!v) c.server.copy_dirs = list.filter((x) => x !== name);
                      })
                    }
                    label={<span className="font-mono">{name}</span>}
                  />
                </div>
              );
            },
          )}
        </div>
      </Section>

      {/* 启动验证 / 压缩 —— 两个同类开关，合并进一张卡里 */}
      <Section title={t("srv.verify.title")} panel={false}>
        <div className="card-module divide-y divide-hairline px-4">
          <SwitchField
            label={t("srv.verify.label")}
            hint={t("srv.verify.hint")}
            checked={server.verify_launch}
            onChange={(v) =>
              void patchConfig((c) => {
                c.server.verify_launch = v;
              })
            }
          />
          <SwitchField
            label={t("srv.zip.label")}
            hint={t("srv.zip.hint")}
            checked={server.zip_after}
            onChange={(v) =>
              void patchConfig((c) => {
                c.server.zip_after = v;
              })
            }
            last
          />
        </div>
      </Section>

      <Callout tone="info" icon={<Info size={12} />}>
        {t("srv.defaultsNotice")}
      </Callout>
    </div>
  );
}

function NumField({
  label,
  value,
  onChange,
}: {
  label: string;
  value: number;
  onChange: (v: number) => void;
}) {
  return (
    <div>
      <label className="mb-1 block text-meta text-ink-muted">{label}</label>
      <Input
        type="number"
        value={value}
        onChange={(e) => onChange(Number(e.target.value) || 0)}
        className="font-mono"
      />
    </div>
  );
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
  value,
  onChange,
}: {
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
