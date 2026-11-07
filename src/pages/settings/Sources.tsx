/**
 * 数据源设置。
 *
 * 「可配置性更强」的主要落点：用户能自己决定查哪些站点、按什么顺序。
 *
 * ── 一个来源行只说三件事 ──
 * 叫什么、查询顺序第几、默认是开还是关。其余信息按「会不会改变用户的动作」取舍：
 *
 * 1. 开关本身就是「这次扫不扫它」的答案，所以**不再**写一句
 *    「本次扫描会访问此来源」——它与右侧 Switch 的状态逐字重复。
 * 2. 需要代理 / 可能过验证码这类**例外**才出标记；不需要的时候不写
 *    「通常不需要代理」——否定式说明在四个来源里会出现六次，
 *    却从不改变用户的操作，只把行撑高。
 * 3. 默认开关状态是用户的决策依据（要不要自己动手改），保留，但降为纯文字，
 *    不再占一枚标记的位置。
 *
 * 于是每行是「一行标题 + 一行说明」，高度从 102–125px 收到 56–64px，
 * 四个来源在 680px 高的窗口里一屏放得下。
 *
 * ── 关于那几个标记的取值 ──
 * `SourceView` 只给 id / label / enabled / order / prerequisite，没有
 * 「是否默认启用」「要不要代理」「会不会遇到验证码」这些字段。
 * 这几项**不是判定逻辑，是展示文案**：内容与 `src.note.*` 里已有的说明逐一对应
 * （mcmod 的说明写了验证码、curseforge 的写了代理、minekuai/modrinth 是公开接口）。
 * 所以这里做一张按 source id 映射的静态表，不向后端要数据、也不臆造来源。
 * 将来后端真的给了字段，换掉这张表即可，界面结构不用动。
 */

import { AlertCircle, Check, Info, Lock, Server, ShieldAlert } from "lucide-react";
import clsx from "clsx";
import { Badge, Callout, Section, Switch } from "../../components/ui";
import { useApp } from "../../store/app";
import { t } from "../../i18n";

/** 每个来源的补充说明，前端展示用 */
const SOURCE_NOTES: Record<string, string> = {
  minekuai: t("src.note.minekuai"),
  modrinth: t("src.note.modrinth"),
  mcmod: t("src.note.mcmod"),
  curseforge: t("src.note.curseforge"),
};

/**
 * 展示用元信息。
 *
 * 三项都与 `SOURCE_NOTES` 的正文一致，不引入任何新事实：
 * - `defaultOn`：必须与后端 `Config::default()` 的实际默认值逐条一致，
 *   否则界面说「默认关闭」而扫描其实在访问它——用户会以为自己关掉了
 * - `proxy` / `captcha`：直接取自各来源的说明文字
 *
 * ⚠ `mcmod` 的 `defaultOn` 是 `true`（2026-11-05 用户拍板改的）。
 * 理由见 `triage-config` 里 `Config::default()` 的注释：jar 元数据
 * **结构上**判不出「服务端能不能装」，MC百科的「运行环境」字段是唯一
 * 直接回答这个问题的来源。`captcha` 仍是 `true`——它确实可能要求
 * 人工验证，这两件事不矛盾：默认开，但撞上验证会如实报告并跳过。
 *
 * 表里没有的 id（后端将来新增来源）一律按「默认关闭、不需要代理、不会遇验证码」展示，
 * 这是最保守的假设——不会让用户误以为某个陌生站点是安全的默认开启项。
 */
interface SourceMeta {
  defaultOn: boolean;
  proxy: boolean;
  captcha: boolean;
}

const SOURCE_META: Record<string, SourceMeta> = {
  mcmod: { defaultOn: true, proxy: false, captcha: true },
  minekuai: { defaultOn: true, proxy: false, captcha: false },
  modrinth: { defaultOn: true, proxy: false, captcha: false },
  curseforge: { defaultOn: false, proxy: true, captcha: false },
};

const FALLBACK_META: SourceMeta = {
  defaultOn: false,
  proxy: false,
  captcha: false,
};

export function SourcesSettings() {
  const sources = useApp((s) => s.sources);
  const toggleSource = useApp((s) => s.toggleSource);
  const loading = useApp((s) => s.loadingConfig);
  const error = useApp((s) => s.configError);

  const enabled = sources.filter((s) => s.enabled);

  return (
    <div className="module-stack">
      {error && (
        <Callout tone="warning" icon={<AlertCircle size={12} />}>
          {error}
        </Callout>
      )}

      {/*
        ── 数据源：一张模块卡里的若干行 ──
        ⚠ `panel={false}`：内容自己就是那张卡。
        若把 `card-module` 塞进 `Section panel` 的卡片里，就是卡片里
        再画一张卡片——两层同色、双重圆角、双重内边距，
        正是用户说的「到处都是框」。
      */}
      <Section title={t("src.title")} description={t("src.desc")} panel={false}>
        {loading ? (
          <div className="card-module px-4 py-2.5 text-meta text-muted-foreground">
            {t("src.reading")}
          </div>
        ) : (
          <div className="card-module divide-y divide-hairline">
            {sources.map((s) => {
              const meta = SOURCE_META[s.id] ?? FALLBACK_META;
              const note = SOURCE_NOTES[s.id] ?? t("src.noNotes");
              /*
               * 前置要求（「需要人工过一次验证」这类）与说明正文是同一件事，
               * 正文里已经写过了。这里把它并进 tooltip，不再单独占一行——
               * 单独一行会让恰好需要提醒的那两个来源比其它来源高一倍。
               */
              const fullNote = s.prerequisite
                ? `${note} ${s.prerequisite}`
                : note;

              return (
                <div
                  key={s.id}
                  className={clsx(
                    "grid grid-cols-[1fr_auto] items-center gap-3 px-4 py-2.5 transition-colors",
                    // 关闭的来源压暗一点：一眼能看出「这一条这次不会被访问」
                    !s.enabled && "opacity-70",
                  )}
                >
                  {/* 整块可点：热区从 38×22 扩大到左半屏，与 SwitchField 的行为一致 */}
                  <button
                    type="button"
                    onClick={() => void toggleSource(s.id, !s.enabled)}
                    className="min-w-0 text-left"
                  >
                    <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-0.5">
                      <Server
                        size={14}
                        className={clsx(
                          "shrink-0",
                          s.enabled ? "text-primary" : "text-ink-faint",
                        )}
                      />
                      <span className="min-w-0 truncate text-body leading-tight font-medium text-ink">
                        {s.label}
                      </span>
                      <Badge tone={s.enabled ? "brand" : "neutral"} mono>
                        {t("src.priority", { order: s.order })}
                      </Badge>
                      <span className="shrink-0 text-micro text-ink-faint">
                        {meta.defaultOn
                          ? t("src.defaultOn")
                          : t("src.defaultOff")}
                      </span>
                      {/* 只在「需要」时出现：否定的那两枚标记不改变任何操作 */}
                      {meta.proxy && (
                        <Badge tone="unsure">
                          <Lock size={12} />
                          {t("src.needProxy")}
                        </Badge>
                      )}
                      {meta.captcha && (
                        <Badge tone="unsure">
                          <ShieldAlert size={12} />
                          {t("src.mayCaptcha")}
                        </Badge>
                      )}
                      {s.enabled && (
                        <span className="flex shrink-0 items-center gap-0.5 text-micro text-keep">
                          <Check size={12} />
                          {t("src.enabled")}
                        </span>
                      )}
                    </div>

                    <p
                      className="mt-0.5 truncate text-micro leading-snug text-muted-foreground"
                      title={fullNote}
                    >
                      {note}
                    </p>
                  </button>

                  <Switch
                    checked={s.enabled}
                    onChange={(v) => void toggleSource(s.id, v)}
                    label={t("src.enableLabel", { name: s.label })}
                  />
                </div>
              );
            })}
          </div>
        )}
      </Section>

      {enabled.length === 0 && (
        <Callout tone="warning">{t("src.noneEnabled")}</Callout>
      )}

      <Callout tone="info" icon={<Info size={12} />}>
        {t("src.safetyNotice")}
      </Callout>
    </div>
  );
}
