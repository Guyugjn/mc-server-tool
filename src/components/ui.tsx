/**
 * 基础 UI 组件。
 *
 * 集中在这里而不是散落各处，是为了让视觉语言保持一致：
 * 圆角、间距、边框、hover 行为都只有一套定义。
 *
 * 所有组件都不直接写颜色值，只用语义名（ink / surface / keep / primary ...），
 * 因此深浅主题切换不需要改任何组件。
 *
 * ── 实现来源 ──
 * 交互型控件的内部换成 Radix 原语（Switch / Checkbox / Slider），
 * 键盘、焦点管理与屏幕阅读器语义交给原语；纯展示型组件用 cva 描述变体。
 *
 * **对外的导出名与 props 签名保持不变**，本文件之外的调用方无需改动。
 */

import { cva } from "class-variance-authority";
import { AnimatePresence, motion, useReducedMotion } from "motion/react";
import {
  AlertTriangle,
  Check,
  CheckCircle2,
  ChevronRight,
  FileText,
  FolderOpen,
  RotateCcw,
  Square,
  X,
  XCircle,
} from "lucide-react";
import {
  Checkbox as CheckboxPrimitive,
  Slider as SliderPrimitive,
  Switch as SwitchPrimitive,
} from "radix-ui";
import { useId, useLayoutEffect, useRef, useState } from "react";
import type {
  ReactNode,
  ButtonHTMLAttributes,
  InputHTMLAttributes,
  TextareaHTMLAttributes,
} from "react";
import { cn } from "../lib/cn";
import { 滑入提示 } from "../lib/motion";
import { 数字跳动 } from "./motion";
import { t } from "../i18n";
import { CONFIDENCE_META } from "../lib/types";
import type { Confidence, Notice, TaskState } from "../lib/types";
import { formatUserError } from "../lib/bridge";
import { useApp } from "../store/app";

/* ───────────────────────── 按钮 ───────────────────────── */

type ButtonVariant = "primary" | "secondary" | "ghost" | "danger" | "soft";

interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: ButtonVariant;
  size?: "sm" | "md" | "lg";
  icon?: ReactNode;
  /** 图标放右边 */
  trailing?: ReactNode;
  loading?: boolean;
  full?: boolean;
  /**
   * 禁用原因。
   *
   * 只有一个 `disabled` 而不说为什么，用户会反复点、反复没反应，
   * 最后归因成「这个软件坏了」。有值时会同时写进 `title`
   * 并用一段 `sr-only` 文字挂到 `aria-describedby` 上——
   * 屏幕阅读器读得到，鼠标悬停也看得到。
   */
  disabledReason?: string;
}

const buttonVariants = cva(
  [
    "inline-flex items-center justify-center rounded-[var(--radius-control)]",
    "font-medium transition-[background-color,color,box-shadow,transform] duration-120 select-none whitespace-nowrap",
    "disabled:cursor-not-allowed disabled:opacity-45 disabled:active:scale-100",
  ],
  {
    variants: {
      variant: {
        /*
         * 主按钮：微圆角、无描边、悬浮提亮一档。
         * 底色是 `--color-brand-solid`（白字 6.20:1），不是更亮的 brand。
         */
        primary:
          "bg-primary text-primary-foreground hover:bg-brand-hover active:scale-[0.98] shadow-[0_1px_2px_rgb(0_0_0/0.25)]",
        /*
         * 次要按钮：**去掉 1px 描边**，只留一层极淡底色，悬浮再亮一档。
         * 原来它带 `border border-border` + 实色底，与卡片叠在一起时
         * 每条按钮都自带一圈方框，工具栏里并排四个就是四个小方块。
         */
        secondary:
          "bg-faint text-ink hover:bg-faint-strong active:scale-[0.98]",
        soft: "bg-brand-soft text-primary hover:bg-primary/20 active:scale-[0.98]",
        /*
         * Ghost：无底无框，悬浮才出现极淡底色。
         * 用于「取消」「更多」这类不该抢注意力的动作。
         */
        ghost: "text-muted-foreground hover:text-ink hover:bg-faint",
        /*
         * 危险按钮同样去描边：危险感由**文字色 + 低透明底色**表达，
         * 不需要再加一圈红框——红框在深色底上像报错标签，而不像一个按钮。
         */
        danger:
          "bg-destructive/12 text-destructive hover:bg-destructive/20 active:scale-[0.98]",
      },
      size: {
        sm: "h-7 px-2.5 text-meta gap-1.5",
        md: "h-9 px-3.5 text-body gap-2",
        lg: "h-10 px-5 text-body gap-2",
      },
    },
    defaultVariants: {
      variant: "secondary",
      size: "md",
    },
  },
);

export function Button({
  variant = "secondary",
  size = "md",
  icon,
  trailing,
  loading,
  full,
  children,
  className,
  disabled,
  disabledReason,
  title,
  ...rest
}: ButtonProps) {
  const reasonId = useId();
  const isDisabled = Boolean(disabled || loading);

  /**
   * 禁用原因只挂在**真的禁用**的时候。
   * 按钮可用却带着一句「为什么不能点」，读起来自相矛盾。
   */
  const showReason = isDisabled && Boolean(disabledReason);

  return (
    <button
      {...rest}
      disabled={isDisabled}
      title={showReason ? disabledReason : title}
      aria-describedby={showReason ? reasonId : rest["aria-describedby"]}
      className={cn(buttonVariants({ variant, size }), full && "w-full", className)}
    >
      {/*
        加载态**不能改变按钮宽度**。
        做法是把原图标留在布局里（透明）再用绝对定位把 spinner 叠上去：
        占位宽度由图标本身决定，spinner 不参与排版。
        若本来就没有图标，则退化为一个固定 14px 的 spinner。
      */}
      {loading ? (
        icon ? (
          <span className="relative inline-flex shrink-0 items-center justify-center">
            <span aria-hidden className="invisible">
              {icon}
            </span>
            <span className="anim-spin absolute size-3.5 rounded-full border-[1.5px] border-current border-t-transparent" />
          </span>
        ) : (
          <span className="anim-spin size-3.5 shrink-0 rounded-full border-[1.5px] border-current border-t-transparent" />
        )
      ) : (
        icon
      )}
      {children}
      {trailing}
      {showReason && (
        <span id={reasonId} className="sr-only">
          {disabledReason}
        </span>
      )}
    </button>
  );
}

/* ───────────────────────── 图标按钮 ───────────────────────── */

/**
 * 纯图标按钮。
 *
 * ⚠ 热区**永远不小于 32×32**（第 10.2 节）。`sm` 曾经是 `size-7`=28，
 * 鼠标要瞄一下才点得中；现在两档热区都是 32，差别只体现在调用方传进来的
 * 视觉图标大小（`sm` 常用 12，`md` 常用 14）与圆角视觉上。
 * 把「热区」和「图标」分开看，是这个组件唯一的职责。
 */
export function IconButton({
  icon,
  label,
  active,
  size = "md",
  className,
  ...rest
}: ButtonHTMLAttributes<HTMLButtonElement> & {
  icon: ReactNode;
  label: string;
  active?: boolean;
  size?: "sm" | "md";
}) {
  return (
    <button
      {...rest}
      aria-label={label}
      title={label}
      /*
       * 两档热区统一 32×32；`size` 只作为语义标记保留（sm 用于工具栏、
       * md 用于面板头部），视觉图标的粗细大小由调用方传的 icon 决定。
       * 这样「热区不小于 32」这条约束只有一处定义，不会再漂回去。
       */
      data-size={size}
      className={cn(
        "inline-flex size-8 shrink-0 items-center justify-center rounded-[var(--radius-control)]",
        "transition-colors duration-150 disabled:cursor-not-allowed disabled:opacity-40",
        /*
         * ⚠ 悬停底色改用 `bg-faint` 而不是 `bg-surface-hover`。
         * `--color-surface-hover` 是一档**实色**（#232326 / #eef1f6），
         * 压在半透明卡片上会形成一块突兀的深色方块；
         * `faint` 是白色低透明度，在任何表面色上都是「亮一档」，
         * 与图标按钮的轻量语义一致。
         */
        active
          ? "bg-primary/15 text-primary"
          : "text-ink-faint hover:bg-faint-strong hover:text-ink",
        className,
      )}
    >
      {icon}
    </button>
  );
}

/* ───────────────────────── 输入框 ───────────────────────── */

interface InputProps extends InputHTMLAttributes<HTMLInputElement> {
  leading?: ReactNode;
  trailing?: ReactNode;
  /** 紧凑高度，用于工具栏 */
  dense?: boolean;
  /**
   * 幽灵样式：**无底色、无整框描边，只有一条底边线**。
   *
   * 用于工具栏里的搜索框——它旁边就是表格内容，一个带框的输入框
   * 会在无框排版里显得很重（用户要求「极简幽灵样式」）。
   *
   * ⚠ 只给搜索框用。设置页的表单输入框仍然需要完整描边：
   * 那些是「要填的东西」，边界必须清楚；搜索是「随手筛一下」，
   * 两者在视觉权重上本来就该不同。
   */
  ghost?: boolean;
  /**
   * 给**外层包装盒**的类名。
   *
   * ── 为什么需要它 ──
   *
   * `Input` 渲染的是「包装盒 + input」两层。`className` 一直作用于
   * `<input>`，而宽度约束必须写在包装盒上——写在内层只会让 input
   * 在盒子内溢出或被裁，盒子仍是 flex 算出来的宽度。
   *
   * 默认包装盒是 `flex-1 min-w-0`（撑满可用宽度，见下面的注释）。
   * 需要固定宽度的场景（如「版本号」那一格）用这个属性覆盖：
   * `wrapperClassName="w-40 shrink-0"`。
   */
  wrapperClassName?: string;
}

export function Input({
  leading,
  trailing,
  dense,
  ghost,
  className,
  wrapperClassName,
  ...rest
}: InputProps) {
  return (
    /*
     * ⚠⚠ 外层**必须是 `flex-1 min-w-0`**，不能只写 `relative flex`。 ⚠⚠
     *
     * 这个包装 div 是 `Input` 对外的布局盒。而它原来没有任何宽度约束，
     * 在 `flex items-center gap-2` 行里（全项目几乎所有输入框都是这个形态）
     * flex 项的默认 `flex-basis: auto` + `flex-shrink: 1` 会让它缩到
     * 内容宽度——而 `<input>` 的固有宽度是浏览器默认的约 173px。
     *
     * 后果：**placeholder 被裁掉**。截图实测：
     *   「选择 .mrpack / .zip，或一…」  原文是「…或一个已解压的客户端目录」
     *   「整合包名称，例如 Fabuł…」      原文是「…例如 Fabulously Optimized」
     * 用户看到的是半句话，而且不知道被裁掉了什么。
     *
     * `min-w-0` 是必须的：没有它，flex 子项的最小尺寸是内容宽度，
     * 过长的 value/placeholder 会把整行撑破而不是自己省略。
     *
     * ⚠ 需要固定宽度的调用点仍然写 `className="w-24"`——`className` 是
     * 拼在 `<input>` 上的，与这里的 `flex-1` 作用于**不同元素**，
     * 不冲突；而想要限制包装盒宽度的调用点要用 `wrapperClassName`。
     */
    <div
      className={cn(
        "relative flex min-w-0 flex-1 items-center",
        wrapperClassName,
      )}
    >
      {leading && (
        <span
          className={cn(
            "pointer-events-none absolute flex text-ink-faint",
            ghost ? "left-0" : "left-2.5",
          )}
        >
          {leading}
        </span>
      )}
      <input
        {...rest}
        className={cn(
          "w-full text-ink placeholder:text-ink-faint",
          "transition-colors duration-150",
          ghost
            ? // 幽灵：无底色、无圆角、只有底边线；聚焦时底边变主色
              cn(
                "border-0 border-b border-hairline bg-transparent",
                "hover:border-line-strong focus:border-primary",
                "rounded-none",
              )
            : cn(
                /*
                 * 普通输入框：**不写死底色**。
                 *
                 * ⚠ 原来写的是 `bg-surface-raised`。在玻璃模式下，
                 * 自适应配色注入的 `--color-surface-raised` 与主面板
                 * 的 `--surface-tint` 恰好同值，于是输入框与它所在的
                 * 卡片完全同色——只剩一圈 1px 描边，看起来像
                 * 「一个画在卡片上的框」，而不是一个可输入的控件。
                 *
                 * 改用「极淡白底 + 内描边」：白底在任何表面色上都
                 * 表现为「亮一档」，输入区因此始终比周围更亮，
                 * 这是输入框能被一眼认出的通用信号。
                 */
                "rounded-[var(--radius-control)]",
                "bg-faint shadow-[inset_0_0_0_1px_var(--color-line)]",
                "hover:bg-faint-strong",
                "focus:bg-faint-strong focus:shadow-[inset_0_0_0_1px_var(--color-primary)]",
              ),
          dense ? "h-7 text-meta" : "h-9 text-body",
          leading
            ? ghost
              ? dense
                ? "pl-5"
                : "pl-6"
              : dense
                ? "pl-7"
                : "pl-8"
            : "pl-2.5",
          trailing ? (dense ? "pr-7" : "pr-8") : ghost ? "pr-0" : "pr-2.5",
          className,
        )}
      />
      {trailing && (
        <span className="absolute right-2.5 flex text-ink-faint">{trailing}</span>
      )}
    </div>
  );
}

/* ───────────────────────── 文本域 ───────────────────────── */

export function Textarea({
  className,
  rows = 3,
  ...rest
}: TextareaHTMLAttributes<HTMLTextAreaElement> & { rows?: number }) {
  return (
    <textarea
      {...rest}
      rows={rows}
      className={cn(
        // 与 `Input` 同一套表面语言：极淡白底 + 内描边，任何表面色上都亮一档
        "w-full resize-none rounded-[var(--radius-control)] bg-faint",
        "px-2.5 py-2 text-body leading-relaxed text-ink",
        "shadow-[inset_0_0_0_1px_var(--color-line)]",
        "placeholder:text-ink-faint transition-colors duration-150",
        "hover:bg-faint-strong",
        "focus:bg-faint-strong focus:shadow-[inset_0_0_0_1px_var(--color-primary)]",
        className,
      )}
    />
  );
}

/* ───────────────────────── 开关 ───────────────────────── */

/**
 * 开关。
 *
 * 内部是 Radix Switch：空格/回车切换、Tab 可达、role="switch" 与
 * aria-checked 由原语维护，不需要手工对齐。视觉用 `data-[state=checked]` 驱动。
 *
 * ── 这一版的形态 ──
 * - 轨道**无描边**（原来带 `border border-line-strong`，在深色底上是一圈灰框）；
 * - OFF 态用极淡底色（`bg-faint-strong`）而不是实心灰，避免在设置页里
 *   一列开关看起来像一排小方块；
 * - ON 态用主色实心，Thumb 纯白 + 一点投影——两种状态的亮度差足够一眼分辨。
 *
 * ⚠ 热区仍是 38×22 的视觉尺寸，但外层由 `SwitchField` 负责「整行可点」，
 * 不要把这里放大去凑热区（那会让设置页的行高失控）。
 */
export function Switch({
  checked,
  onChange,
  disabled,
  label,
}: {
  checked: boolean;
  onChange: (v: boolean) => void;
  disabled?: boolean;
  label?: string;
}) {
  return (
    <SwitchPrimitive.Root
      checked={checked}
      onCheckedChange={onChange}
      disabled={disabled}
      aria-label={label}
      className={cn(
        "relative h-[22px] w-[38px] shrink-0 rounded-full transition-colors duration-200",
        "bg-faint-strong",
        "disabled:cursor-not-allowed disabled:opacity-45",
        "data-[state=checked]:bg-primary",
      )}
    >
      <SwitchPrimitive.Thumb
        className={cn(
          "absolute top-1/2 left-[3px] size-[16px] -translate-y-1/2 rounded-full bg-white",
          "shadow-[0_1px_2px_rgb(0_0_0/0.35)]",
          "transition-transform duration-200 ease-out",
          "data-[state=checked]:translate-x-[16px]",
        )}
      />
    </SwitchPrimitive.Root>
  );
}

/* ───────────────────────── 复选 ───────────────────────── */

/**
 * 复选。
 *
 * 之前是"原生 input + sr-only + 手绘方框"，能工作，但焦点环、勾选动画
 * 都要自己盯着。现在方框本身由 Radix Checkbox 承担：它渲染
 * `<button role="checkbox">`，键盘、aria-checked 与配套的隐藏 input
 * 都由原语处理。
 *
 * 文字区负责扩大点击范围；通过 aria-labelledby / aria-describedby
 * 把可见标题与说明关联到原语控件，供键盘和屏幕阅读器识别。
 */
export function Checkbox({
  checked,
  onChange,
  label,
  disabled,
  hint,
}: {
  checked: boolean;
  onChange: (v: boolean) => void;
  label: ReactNode;
  disabled?: boolean;
  hint?: string;
}) {
  const labelId = useId();
  const hintId = useId();
  return (
    <div
      className={cn(
        "flex items-start gap-2.5 select-none",
        disabled && "opacity-50",
      )}
    >
      <CheckboxPrimitive.Root
        aria-labelledby={labelId}
        aria-describedby={hint ? hintId : undefined}
        checked={checked}
        onCheckedChange={(v) => onChange(v === true)}
        disabled={disabled}
        className={cn(
          "mt-0.5 flex size-[15px] shrink-0 items-center justify-center rounded-[4px]",
          "border transition-all duration-150",
          "focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-primary/40 focus-visible:ring-offset-1",
          "disabled:cursor-not-allowed",
          "data-[state=checked]:border-primary data-[state=checked]:bg-primary data-[state=checked]:text-primary-foreground",
          // 未选中：极淡白底 + 描边。⚠ 不要用 `bg-surface-raised`——
          // 它在玻璃模式下与卡片同色，勾选框会「陷进」卡片里看不见。
          "data-[state=unchecked]:border-line-strong data-[state=unchecked]:bg-faint",
        )}
      >
        <CheckboxPrimitive.Indicator>
          <Check className="size-2.5" strokeWidth={3.2} />
        </CheckboxPrimitive.Indicator>
      </CheckboxPrimitive.Root>
      <label
        className={cn("min-w-0", disabled ? "cursor-not-allowed" : "cursor-pointer")}
        onClick={() => {
          if (!disabled) onChange(!checked);
        }}
      >
        <span id={labelId} className="block text-meta leading-tight text-ink">{label}</span>
        {hint && (
          <span id={hintId} className="mt-0.5 block text-micro leading-relaxed text-ink-faint">
            {hint}
          </span>
        )}
      </label>
    </div>
  );
}

/* ───────────────────────── 单选 ───────────────────────── */

/**
 * 单选。
 *
 * ⚠ 刻意**没有**迁移到 Radix RadioGroup，理由如下（改动前请先读完）：
 *
 * Radix 没有独立的 Radio 原语，只有 `RadioGroup.Root` + `RadioGroup.Item`，
 * 单选项必须处在一个分组容器里。而本组件的对外 API 是**单个受控 Radio**
 * （`checked` + `onChange`，无 value、无分组），消费方会并列渲染多个
 * 互不相干、各自提交配置的 Radio。
 *
 * 强行套用只有两条路，都比现状差：
 * 1. 每个 Radio 内部各建一个 RadioGroup → 屏幕阅读器读作"单选组 1/1"，
 *    方向键行为也不成立，语义比现在**更差**；
 * 2. 用 Checkbox + 圆形外观冒充 → role="checkbox" 假装单选，语义倒退。
 *
 * 而现有的 `<input type="radio">` 本身已经是**正确语义**：可 Tab、可空格、
 * 屏幕阅读器读作单选按钮。所以这里保留原生实现，只把颜色换成语义令牌、
 * 字号收敛到刻度。
 */
export function Radio({
  checked,
  onChange,
  label,
  hint,
  disabled,
}: {
  checked: boolean;
  onChange: () => void;
  label: ReactNode;
  hint?: string;
  disabled?: boolean;
}) {
  return (
    <label
      className={cn(
        "flex cursor-pointer items-start gap-2.5 select-none",
        disabled && "cursor-not-allowed opacity-50",
      )}
    >
      {/* 原生 input 承载焦点、键盘与无障碍语义 */}
      <input
        type="radio"
        className="peer sr-only"
        checked={checked}
        disabled={disabled}
        onChange={() => onChange()}
      />
      <span
        aria-hidden
        className={cn(
          "mt-[3px] flex size-[15px] shrink-0 items-center justify-center rounded-full",
          "border transition-all duration-150",
          "peer-focus-visible:ring-2 peer-focus-visible:ring-primary/40 peer-focus-visible:ring-offset-1",
          checked ? "border-primary" : "border-line-strong",
        )}
      >
        {/* 内圈用动画放大，点下去有反馈 */}
        <span
          className={cn(
            "size-[7px] rounded-full bg-primary transition-transform duration-150",
            checked ? "scale-100" : "scale-0",
          )}
        />
      </span>
      <span className="min-w-0">
        <span className="block text-meta leading-tight text-ink">{label}</span>
        {hint && (
          <span className="mt-0.5 block text-micro leading-relaxed text-ink-faint">
            {hint}
          </span>
        )}
      </span>
    </label>
  );
}

/* ───────────────────────── 卡片 ───────────────────────── */

/**
 * 卡片表面（**小卡片**）。
 *
 * 底色、模糊、投影全部来自 CSS 变量，所以切换「玻璃 / 精致」风格时这里一行不用改。
 *
 * ── 这一版的形态 ──
 * - 圆角 12px（`--radius-card`），**默认不带描边**；
 * - 投影只走 `--surface-shadow` 一档；
 * - 需要一圈发丝线时显式传 `hairline`。
 *
 * ⚠ 原来默认带 `border border-border`（white/10）。连续排五个卡片就是五条
 * 白线，视觉上像表格框。现在边框默认没有，由 `hairline` 显式开启。
 *
 * ⚠ **模块级容器不要用这个组件**，用 `<div className="card-module">`：
 * 它自带 16px 圆角 + 发丝线 + 更沉的投影，与这里的小卡片拉开一档层级。
 * 两条路刻意分开——同一件事只留一种写法，不然下一个人会不知道该用哪个。
 */
const cardVariants = cva("rounded-[var(--radius-card)]", {
  variants: {
    surface: {
      raised: "surface-data",
      flat: "bg-surface",
    },
  },
  defaultVariants: {
    surface: "raised",
  },
});

export function Card({
  children,
  className,
  flat,
  hairline,
}: {
  children: ReactNode;
  className?: string;
  flat?: boolean;
  /** 显式要一圈发丝线（默认没有） */
  hairline?: boolean;
}) {
  return (
    <div
      className={cn(
        cardVariants({ surface: flat ? "flat" : "raised" }),
        hairline && "border border-hairline",
        className,
      )}
    >
      {children}
    </div>
  );
}

/**
 * 带标题的分组区块。
 *
 * ── 这一版的形态：**去容器化** ──
 * 原来每个 Section 外面套一张 `Card`，一张卡里再套控件，
 * 一屏设置页就是「大框套小框」，而且每张卡都自带一圈描边。
 *
 * 现在 Section **本身不画任何框**：它只是「一个标题 + 一段内容」，
 * 分组靠标题与上方留白表达。需要承载内容时由调用方决定：
 * - 表单类（设置页）：直接放控件，每一项之间用 `border-b border-hairline` 分隔；
 * - 面板类（结果表格壳）：显式传 `panel` 得到一个模块卡片。
 *
 * ── 字号层级 ──
 * 标题 `text-title`(14) + 600 字重 + `tracking-tight`；说明 `text-micro`(11)
 * + `ink-faint` + 400 字重。用字重与色阶拉开层级，而不是加字号——
 * 项目 6 档字号里 14 → 18 是 4px 的跳变，加一档要同步改 `cn.ts` 与
 * `check-contrast` 的档位断言，属于「为了 1px 引入一整套新约束」。
 */
export function Section({
  title,
  description,
  children,
  action,
  className,
  panel = true,
  inset = false,
}: {
  title: string;
  description?: string;
  children: ReactNode;
  action?: ReactNode;
  className?: string;
  /**
   * 内容区是否包成模块卡片。
   *
   * ⚠ **默认已改为 `true`**（原来是 `false`）。
   * 改默认值的原因：设置页的每一节现在都是「一张卡片里若干行」
   * （行用 `SettingRow` / `SwitchField`，行间发丝线）。
   * 若内容区不套卡片，一页七八节就是七八块裸内容直接铺在背景上，
   * 分组全靠间距，反而更难扫视。
   *
   * 需要「节内容自带容器」的调用点（比如外观页里已经有内层卡片的
   * 背景预览区）可以显式传 `panel={false}`，避免卡片套卡片。
   */
  panel?: boolean;
  /**
   * 卡片是否自带横向内边距与纵向微调。
   *
   * `false`（默认）：**不给内边距**，由内容自己决定。
   * 页面里绝大多数节的内容是「自带 `px-4 py-3` 的行」或「自带 `p-4` 的块」，
   * 卡片再给一层就是双重缩进——行比卡片标题更往里缩，
   * 左边缘线参差不齐。
   *
   * `true`：给「裸控件」用——内容里直接放 `SwitchField` / `SettingRow`
   * 这类行自身只有 `py-3`、横向留白要靠外层的场合。
   */
  inset?: boolean;
}) {
  return (
    <section className={cn("space-y-2.5", className)}>
      <div className="flex items-start justify-between gap-3">
        <div className="min-w-0">
          <div className="flex items-center gap-1.5">
            <h2 className="text-title font-semibold tracking-tight text-ink">
              {title}
            </h2>
            {description && <HelpHint text={description} />}
          </div>
          {/* 说明文字：-1px + 次级色 + 400 字重。
              超过两行的说明由 HelpHint 收进 tooltip，这里只显示短版 */}
          {description && description.length <= 68 && (
            <p className="mt-1 text-micro leading-relaxed font-normal text-ink-faint">
              {description}
            </p>
          )}
        </div>
        {action}
      </div>
      {panel ? (
        /*
         * 卡片内边距：横向 16、纵向只给 1。
         * 上下都写 16 的话，卡片顶部会多出一截空白，
         * 而每行自己已经有 `py-3`，两者叠加就是 28px 的空洞。
         *
         * ⚠ 第十三轮：`inset` 的默认语义**反转了**。
         *
         * 原来默认 `inset=true` 给 `px-4 py-1`，但页面里绝大多数内容
         * 是「自带 `px-4 py-3` 的行」或「自带 `p-4` 的块」——
         * 于是出现双重内边距：行比卡片标题更往里缩 16px，
         * 左边缘线参差不齐（11.10 记过，当时靠调用点逐个传 `inset={false}` 修，
         * 但漏掉了 8 个页面）。
         *
         * 现在改成**默认不给内边距**，由内容自己决定；
         * 需要统一内边距的调用点显式传 `inset`。
         * 「默认正确、例外才声明」比「默认错误、到处补丁」可靠得多。
         */
        <div className={cn("card-module", inset ? "px-4 py-1" : "py-0")}>
          {children}
        </div>
      ) : (
        children
      )}
    </section>
  );
}

/* ───────────────────────── 徽标 ───────────────────────── */

type Tone = "keep" | "drop" | "unsure" | "danger" | "neutral" | "brand";

/**
 * 徽标。
 *
 * ── 形态（第十一轮重做）：圆点 + 纯色文字，**无底色、无描边** ──
 *
 * 历史：
 * 1. 最早是「带 1px 描边的小方块」——一屏十几个时边框连成一片小格子；
 * 2. 后来改成「低透明底色 + 亮色文字」的胶囊——底色块本身仍是一个小色块，
 *    在无框排版里显得零碎（用户本轮明确要求「不要生硬带边框的方块」）；
 * 3. 现在：**只有一个小圆点 + 状态色文字**，不占任何背景面积。
 *
 * ⚠ 颜色不再是唯一线索——还有圆点位置与文字本身，色盲用户同样能分辨。
 * ⚠ 不要再用 `bg-*` 给底色。需要强调时靠圆点大小/实心，不要加块。
 */
const badgeVariants = cva(
  ["inline-flex items-center gap-1.5 text-meta font-medium"],
  {
    variants: {
      tone: {
        keep: "text-keep",
        drop: "text-drop",
        unsure: "text-unsure",
        danger: "text-destructive",
        brand: "text-primary",
        neutral: "text-muted-foreground",
      },
      mono: {
        true: "font-mono",
        false: "",
      },
    },
    defaultVariants: { tone: "neutral", mono: false },
  },
);

/** 圆点颜色。与文字同色，但必须是 `bg-*`（圆点没有文字可染色） */
const BADGE_DOT: Record<Tone, string> = {
  keep: "bg-keep",
  drop: "bg-drop",
  unsure: "bg-unsure",
  danger: "bg-destructive",
  brand: "bg-primary",
  neutral: "bg-ink-faint",
};

export function Badge({
  children,
  tone = "neutral",
  dot,
  className,
  mono,
}: {
  children: ReactNode;
  tone?: Tone;
  dot?: boolean;
  className?: string;
  mono?: boolean;
}) {
  return (
    <span className={cn(badgeVariants({ tone, mono: Boolean(mono) }), className)}>
      {/*
        圆点用 `BADGE_DOT[tone]` 的 `bg-*` 而不是 `currentColor`：
        本轮文字与圆点需要**同色系但不同浓度**（文字是状态亮色，
        圆点也是），用映射表比 `currentColor` 更直观，
        也不会因为父级改了 `text-*` 而让圆点跟着变色。
      */}
      {dot && (
        <span
          aria-hidden
          className={cn("size-1.5 shrink-0 rounded-full", BADGE_DOT[tone ?? "neutral"])}
        />
      )}
      {children}
    </span>
  );
}

/* ───────────────────────── 空状态 ───────────────────────── */

/**
 * 空状态。
 *
 * 三件东西缺一不可（第 10.5 节）：
 * 1. **为什么空**（`description` 前半句）；
 * 2. **下一步做什么**（`description` 后半句，或单独的 `nextStep`）；
 * 3. **一个能点的按钮**（`action`）。
 *
 * 少了第 1 项，用户以为是加载失败；少了第 2、3 项，用户知道原因但不知道
 * 往哪走——空状态就成了死胡同。图标尺寸取 20（引导档），由调用方传入。
 */
export function EmptyState({
  icon,
  title,
  description,
  nextStep,
  action,
  compact,
}: {
  icon: ReactNode;
  title: string;
  /** 当前没有数据的原因 */
  description: string;
  /** 可选的下一步说明。与 description 分开写时更容易扫读 */
  nextStep?: string;
  action?: ReactNode;
  compact?: boolean;
}) {
  return (
    <div
      className={cn(
        "anim-page flex flex-col items-center justify-center text-center",
        compact ? "gap-2 px-4 py-8" : "gap-3 px-6 py-16",
      )}
    >
      <div
        className={cn(
          "flex items-center justify-center rounded-2xl bg-faint text-ink-faint",
          compact ? "size-9" : "size-12",
        )}
      >
        {icon}
      </div>
      <div className="space-y-1">
        <p className="text-title font-medium text-ink">{title}</p>
        <p className="max-w-sm text-meta leading-relaxed text-muted-foreground">
          {description}
        </p>
        {nextStep && (
          <p className="max-w-sm text-meta leading-relaxed text-ink-faint">
            {nextStep}
          </p>
        )}
      </div>
      {action}
    </div>
  );
}

/* ───────────────────────── 提示条 ───────────────────────── */

/**
 * 提示条。
 *
 * ── 形态（第十一轮重做）：行内提示，几乎无容器 ──
 *
 * 历史：
 * 1. 最早是「1px 描边 + 底色」的方块；
 * 2. 后来改成「低透明底色 + 左侧 2px 色条」；
 * 3. 现在：**没有底色、没有色条、没有圆角**，只有语义色图标 + 文字。
 *
 * 用户要求「去掉大块黄色背景，只保留黄色 Icon 和文字，
 * 或者使用极其微弱的背景底色」。这里选**前者 + 极弱底色**：
 * `bg-*\/8` 只有 8% 浓度，在实色面板上几乎看不出是一块背景，
 * 但又能让「这是一条提示」与正文区分开。
 *
 * ⚠ 不写 `border-l-*`：左侧色条在无框排版里是一条突兀的竖线。
 * ⚠ 不写 `rounded-*`：没有底色的块不需要圆角。
 */
const calloutVariants = cva(
  ["flex items-start gap-2 px-2 py-1.5 text-body leading-relaxed"],
  {
    variants: {
      tone: {
        info: "text-ink-muted",
        warning: "bg-unsure/8 text-unsure",
        danger: "bg-destructive/8 text-destructive",
        success: "bg-keep/8 text-keep",
      },
    },
    defaultVariants: { tone: "info" },
  },
);

export function Callout({
  tone = "info",
  children,
  className,
  icon,
}: {
  tone?: "info" | "warning" | "danger" | "success";
  children: ReactNode;
  className?: string;
  icon?: ReactNode;
}) {
  return (
    <div className={cn(calloutVariants({ tone }), className)}>
      {icon && <span className="mt-px shrink-0">{icon}</span>}
      <div className="min-w-0 flex-1">{children}</div>
    </div>
  );
}

/* ───────────────────────── 进度条 ───────────────────────── */

/**
 * 进度条。
 *
 * 语义（role="progressbar" + aria-valuenow/min/max/valuetext）在这里**手写**，
 * 没有用 Radix Progress——这是量过之后的取舍，不是漏做：
 *
 * Radix Progress 的全部行为就是给一个 div 挂上这几个 aria 属性
 * （见其源码，判断逻辑不超过 10 行）。而它的代价实测是
 * **+7441 B raw / +2863 B gzip**，因为它把 context、Primitive、
 * forwardRef 一整套都带了进来。为了 5 个属性付近 3 kB gzip 不划算，
 * 所以这里直接写清楚——效果等价，且少一层间接。
 *
 * `height` 是调用方给的具体像素（默认 4），属于运行时数值而非设计令牌，
 * 所以走内联 style。
 */
export function ProgressBar({
  value,
  active,
  tone = "brand",
  height = 4,
}: {
  value: number;
  /** 进行中：加流动条纹，明确表示还没停 */
  active?: boolean;
  tone?: "brand" | "keep" | "unsure";
  height?: number;
}) {
  const clamped = Math.max(0, Math.min(100, value));
  const barTone = {
    brand: "bg-primary",
    keep: "bg-keep",
    unsure: "bg-unsure",
  }[tone];

  return (
    <div
      role="progressbar"
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={clamped}
      aria-valuetext={`${Math.round(clamped)}%`}
      className="w-full overflow-hidden rounded-full bg-surface-active"
      style={{ height }}
    >
      {/*
        ── 宽度过渡 ──
        进度值是**一条条推上来的**（扫描时每个模组完成就推一次），
        所以这个过渡的作用不是「好看」，而是把离散的跳变连成连续的增长。
        没有它，进度条是「一格一格跳」，看起来像卡顿；
        有了它，同一个数据读起来就是「在推进」。

        ⚠ 时长 500ms 是刻意的，比全局基准（180ms）长。
        进度条是唯一允许慢的动效：它的更新频率可能低于 2Hz，
        用 180ms 会让每次跳变都来不及过渡完就跳到下一个位置，
        反而显得抖。500ms 能把相邻两次更新平滑地串起来。

        ⚠ `transition-[width]` 而不是 `transition-all`：
        后者会连 `background-color` 一起过渡，导致「失败变红」时
        颜色也在慢慢渐变——危险信号应该立刻可见。
      */}
      <div
        className={cn(
          "h-full rounded-full transition-[width] duration-500 ease-out",
          barTone,
          active && "progress-active",
        )}
        style={{ width: `${clamped}%` }}
      />
    </div>
  );
}


/* ───────────────────────── 指标卡 ───────────────────────── */

/**
 * 指标卡。
 *
 * 结果页最重要的四个数字就在这里。
 *
 * ── 这一版重做：从「长条砖块」变成有主次层级的独立模块 ──
 *
 * 旧形态：`h-24`（96px 固定高）的横向砖块，内部三行挤在 96px 里，
 * 数字 22px、标签 11px，四张卡铺满整行——看起来像后台的 KPI 长条。
 *
 * 新形态（纵向三段，主次分明）：
 *   ┌──────────────────┐
 *   │ 总模组数          │  11px / 低透明度标签
 *   │ 128              │  30px / 700 超大数字
 *   │ 用时 12.4 秒       │  11px / 辅助信息
 *   └──────────────────┘
 * 高度不再写死 96px，由内容 + `p-4` 撑开；四张卡在 grid 里等高（`h-full`），
 * 所以「数字位数变化导致卡片高低不齐」这件事由 grid 的 `items-stretch` 兜住，
 * 不再需要「透明占位符」那套补丁。
 *
 * 左侧 2px 状态色条：用 `::before`（`.stat-accent`）而不是 `border-left`——
 * border 会改变内容盒宽度，四张卡里有一张被选中时数字会挪 2px。
 *
 * 强调色的使用边界：**只作用于色条与图标**，不染数字、不染底色。
 * 数字被染色后对比度掉一档，而「读数字」才是这里唯一重要的任务。
 *
 * 可点击时必须是 `<button>`：Enter / Space、焦点环、屏幕阅读器语义都是
 * 原生给的，`div + onClick` 要自己补且总会漏。
 */
export function Stat({
  label,
  value,
  hint,
  tone,
  onClick,
  active,
  icon,
}: {
  label: string;
  value: string | number;
  hint?: string;
  tone?: Tone;
  onClick?: () => void;
  active?: boolean;
  /** 可选的左上角图标。只表达分类，不承担唯一识别职责 */
  icon?: ReactNode;
}) {
  const toneKey = tone ?? "neutral";

  // 图标色：分类色的低透明度版本，够认出类别又不抢数字
  const iconTone = {
    keep: "text-keep/70",
    drop: "text-drop/70",
    unsure: "text-unsure/70",
    danger: "text-destructive/70",
    brand: "text-primary/70",
    neutral: "text-ink-faint",
  }[toneKey];

  /*
   * 选中态：**只让圆点变实、标签变白**，不加底色块。
   *
   * 旧实现是「整块提亮 + 左侧色条加粗」，在无框排版里会变成一块
   * 突兀的灰方块。现在用「圆点实心 / 空心」表达选中——
   * 这是无框设计里最轻、也最不容易误读的方式。
   */
  const dotTone = {
    keep: "bg-keep",
    drop: "bg-drop",
    unsure: "bg-unsure",
    danger: "bg-destructive",
    brand: "bg-primary",
    neutral: "bg-ink-faint",
  }[toneKey];

  /*
   * 选中态：**整张卡提亮 + 左侧色条**。
   *
   * ⚠ 第十三轮把「无底色纯排版」改回「有底色的卡片」。
   * 上一版把统计卡的底色、边框、圆角全部去掉，理由是「去容器化」。
   * 但那是**在纯色面板上**看起来还行；一旦面板半透明、下面有壁纸，
   * 四组数字就直接浮在照片上——没有边界就没有「一组指标」的读法。
   *
   * ── 第十七轮：再收一档，目标是「一行放得下四个」 ──
   * 用户第一次说「太大了」，我把数字 30→22、内边距 14/12→12/8，
   * 卡高约 100px→70px。他接着说「还是太大了，完全可以一行就放下这 4 个」——
   * 那句话的真正含义是**排布变成了 2×2**（`.stats-grid` 在 1280 以下
   * 强制 2 列），不是卡片本身还想再小。
   *
   * 所以这一轮做了两件事：
   * 1. `.stats-grid` 默认 4 列（见 styles.css），这是主因；
   * 2. 卡片再从 70px 收到约 60px，让四列并排时更紧凑。
   *
   * ⚠ 三行结构**一行都不删**：标签行给出「这是什么」，
   * 数字给出「多少」，辅助行给出「耗时/口径」。少一行就不是指标卡了。
   */
  const shared = cn(
    "group relative flex h-full w-full min-w-0 flex-col overflow-hidden rounded-[var(--radius-card)] px-2.5 py-1.5",
    "bg-faint transition-colors duration-150",
    "shadow-[inset_0_0_0_1px_var(--color-hairline)]",
    onClick && "hover:bg-faint-strong",
    active && "bg-faint-strong",
  );

  const body = (
    <>
      {/*
        第一行：状态圆点 + 标签。
        圆点与左侧色条并存：圆点标识「这一卡是哪一类」，色条标识「当前选中」。
        ⚠ 色条用 `.stat-accent` 的绝对定位方式（::before 的等价物），
        不占布局，切换筛选时数字不会横向跳动。
      */}
      <span
        aria-hidden
        className={cn(
          "stat-accent transition-opacity duration-150",
          dotTone,
          active ? "opacity-100" : "opacity-0",
        )}
      />
      <span className="flex items-center gap-1.5">
        <span
          aria-hidden
          className={cn(
            "size-1.5 shrink-0 rounded-full transition-opacity duration-150",
            dotTone,
            active ? "opacity-100" : "opacity-60",
          )}
        />
        <span className="truncate text-micro leading-none font-medium text-ink-faint">
          {label}
        </span>
        {icon && <span className={cn("ml-auto flex shrink-0", iconTone)}>{icon}</span>}
      </span>

      {/*
        第二行：数字。等宽 + 固定行高，位数变化不推动任何东西。

        ── 数字更新时给一点反馈 ──
        扫描/筛选过程中这些数字会变（选中某个分类时尤其频繁）。
        原来它只是「文字变了」，用户扫一眼卡片时很难注意到
        「这个数字刚才是 35，现在是 128」。

        现在变化时做一个 2px 的上浮落定（`key` 换成数值即重新播放）。
        ⚠ 幅度刻意只有 2px、时长 120ms：这是「提示值更新了」，
        不是「让数字跳动起来」——后者在数据工具里会被读成「还在变」。
        ⚠ 不做 0→目标值的计数动画，理由同上：那会让人误读数据。
      */}
      <span className="mt-1 font-mono text-stat leading-none font-bold tracking-tight text-ink tabular-nums">
        <数字跳动 value={value}>{value}</数字跳动>
      </span>

      {/*
        第三行：辅助信息。**永远渲染**。
        缺省时放一个不可见占位符而不是直接不渲染——少一行就是 11px 的高度差。
        虽然 grid 会等高，但卡片内部的内容基线会跳，四张卡读起来不齐。
      */}
      <span className="mt-auto truncate pt-1 text-micro leading-none text-ink-faint">
        {hint ?? "\u00A0"}
      </span>
    </>
  );

  if (onClick) {
    return (
      <button
        type="button"
        onClick={onClick}
        aria-pressed={Boolean(active)}
        className={shared}
      >
        {body}
      </button>
    );
  }

  return <div className={shared}>{body}</div>;
}

/* ───────────────────────── 任务状态条 ───────────────────────── */

/** 任务的展示口径：状态 → 颜色 / 点动画 / 文案来源 */
const TASK_LOOK: Record<
  TaskState["status"],
  { dot: string; breathe: boolean; bar: "brand" | "keep" | "unsure" }
> = {
  idle: { dot: "bg-ink-faint", breathe: false, bar: "brand" },
  running: { dot: "bg-primary", breathe: true, bar: "brand" },
  cancelling: { dot: "bg-unsure", breathe: true, bar: "unsure" },
  success: { dot: "bg-keep", breathe: false, bar: "keep" },
  cancelled: { dot: "bg-ink-faint", breathe: false, bar: "unsure" },
  failed: { dot: "bg-destructive", breathe: false, bar: "brand" },
};

/**
 * 任务状态条。
 *
 * 扫描、构建、落地三种长任务共用。之前各自是「一条进度条 + 一行文字」，
 * 缺了三件东西：**做到哪了**（done/total）、**当前在做什么**（stage/current）、
 * **失败了怎么办**（重试 / 日志 / 目录）。
 *
 * 状态与颜色（第 9.7.4 节）：
 * - 运行中 `brand`，状态点缓慢呼吸；
 * - 取消中 `unsure`，且**按钮不可再点**——重复发取消指令会让后端收到多次，
 *   而用户看到的是「按了没反应，再按一下」，很容易连点；
 * - 成功 `keep`；已取消 `ink-faint`；失败 `danger`。
 *
 * 失败时必须紧跟一个可点操作。只写「失败」而不给下一步，
 * 用户只能猜——而这里恰好是最需要指引的地方。
 */
export function TaskBar({
  task,
  title,
  onCancel,
  onRetry,
  onViewLog,
  onOpenDir,
  className,
}: {
  task: TaskState;
  /** 标题，如「扫描」 */
  title: string;
  onCancel?: () => void;
  onRetry?: () => void;
  onViewLog?: () => void;
  onOpenDir?: () => void;
  className?: string;
}) {
  const look = TASK_LOOK[task.status];
  const { status, stage, percent, current, error, done, total } = task;

  /* ── 主标题文案：按状态换同一行，不新增行高 ── */
  let headline: string;
  switch (status) {
    case "running":
      headline = total > 0 ? t("task.scanning", { done, total }) : title;
      break;
    case "cancelling":
      headline = t("task.cancelling");
      break;
    case "success":
      headline = stage || title;
      break;
    case "cancelled":
      headline = t("task.cancelled", { count: done });
      break;
    case "failed":
      headline = error ?? t("task.failed", { title });
      break;
    default:
      headline = title;
  }

  /* 第二行：阶段 / 当前对象。运行中才显示，其余状态合并进主标题 */
  const subline = status === "running" ? current ?? stage : null;

  /* 进度：null 表示当前阶段无法估算，此时只留一条静态轨道占位 */
  const showBar = status === "running" || status === "cancelling";
  const barValue = percent ?? 0;

  /* 失败后的操作。顺序是「重试 → 日志 → 目录」，语义从轻到重 */
  const failed = status === "failed";
  const canRetry = failed && task.retryable && Boolean(onRetry);
  const canLog = failed && Boolean(task.logPath) && Boolean(onViewLog);
  const canOpenDir = Boolean(onOpenDir) && (failed || status === "success");

  return (
    <div
      role="status"
      // 失败与取消是「需要用户知道并可能行动」的，礼貌播报会被后续朗读淹没
      aria-live={failed ? "assertive" : "polite"}
      aria-atomic="true"
      className={cn(
        "rounded-[var(--radius-card)] px-3.5 py-3",
        "surface-card",
        // 失败态不再用红色描边：用左侧色条 + 稍深的底色表达，
        // 一圈红框在深色底上像报错标签，而不像一个状态区
        failed ? "border-l-2 border-l-destructive bg-destructive/8" : "",
        className,
      )}
    >
      {/* 第一行：状态点 + 主文案 + 右侧行内操作 */}
      <div className="flex items-center gap-2">
        <span
          aria-hidden
          className={cn(
            "size-1.5 shrink-0 rounded-full",
            look.dot,
            look.breathe && "anim-pulse",
          )}
        />
        <p
          className={cn(
            "min-w-0 flex-1 truncate text-meta font-medium",
            failed ? "text-destructive" : "text-ink",
          )}
          title={headline}
        >
          {headline}
        </p>

        {/*
          取消中：按钮**留在原位但禁用**。
          直接把它换成一行灰字会让右侧内容跳动；留成禁用态既能保持布局稳定，
          又能让用户看到「你刚才那下点到了，正在处理」。
        */}
        {onCancel && (status === "running" || status === "cancelling") && (
          <Button
            size="sm"
            variant="danger"
            icon={<Square size={12} />}
            disabled={status === "cancelling"}
            disabledReason={t("task.cancelling")}
            onClick={onCancel}
          >
            {status === "cancelling" ? t("classify.stopping") : t("classify.stop")}
          </Button>
        )}
      </div>

      {/* 第二行：阶段说明。固定高度，避免出现/消失时整条跳动 */}
      <p className="mt-1 h-4 truncate text-micro leading-4 text-ink-muted">
        {subline ?? "\u00A0"}
      </p>

      {showBar && (
        <div className="mt-1.5 flex items-center gap-2.5">
          <div className="min-w-0 flex-1">
            <ProgressBar value={barValue} tone={look.bar} active={status === "running"} />
          </div>
          <span className="w-9 shrink-0 text-right font-mono text-micro text-ink-faint tabular-nums">
            {percent === null ? t("common.dash") : t("task.percentValue", { percent: Math.round(percent) })}
          </span>
        </div>
      )}

      {/* 失败时的操作区：不允许出现「只有一句失败」 */}      {failed && (
        <div className="mt-2 flex flex-wrap items-center gap-1.5">
          {canRetry && (
            <Button
              size="sm"
              variant="secondary"
              icon={<RotateCcw size={14} />}
              onClick={onRetry}
            >
              {t("task.retry")}
            </Button>
          )}
          {canLog && (
            <Button size="sm" variant="ghost" icon={<FileText size={14} />} onClick={onViewLog}>
              {t("task.viewLog")}
            </Button>
          )}
          {canOpenDir && (
            <Button size="sm" variant="ghost" icon={<FolderOpen size={14} />} onClick={onOpenDir}>
              {t("task.openDir")}
            </Button>
          )}
        </div>
      )}

      {/* 成功后给「打开目录」这类收尾动作留一个位置 */}
      {status === "success" && onOpenDir && (
        <div className="mt-2 flex flex-wrap items-center gap-1.5">
          <Button size="sm" variant="ghost" icon={<FolderOpen size={14} />} onClick={onOpenDir}>
            {t("task.openDir")}
          </Button>
        </div>
      )}
    </div>
  );
}

/* ───────────────────────── 通知栈 ───────────────────────── */

/** 通知的配色与图标。三级只在「要不要自动消失」与颜色上不同 */
const NOTICE_LOOK: Record<
  Notice["level"],
  { icon: ReactNode; wrap: string; text: string }
> = {
  success: {
    icon: <CheckCircle2 size={14} />,
    wrap: "border-l-keep bg-keep/12",
    text: "text-keep",
  },
  warning: {
    icon: <AlertTriangle size={14} />,
    wrap: "border-l-unsure bg-unsure/12",
    text: "text-unsure",
  },
  error: {
    icon: <XCircle size={14} />,
    wrap: "border-l-destructive bg-destructive/12",
    text: "text-destructive",
  },
};

/**
 * 全局通知栈。
 *
 * 位置固定在右下角，距边缘 16，最大宽度 360。**最多 3 条**——
 * 超出的由 store 挤掉最旧的（`NOTICE_LIMIT`），所以这里只负责渲染，
 * 不再自己裁剪一次：两处都裁剪会让「上限」出现两个事实来源。
 *
 * 自动消失的时机也在 store 里（成功 3 秒、错误不消失）。组件是纯展示的：
 * 它不知道、也不该知道某条通知该活多久——那样同一条规则就有两份实现。
 *
 * 无障碍：
 * - 容器 `role="status"` + `aria-live`，错误用 `assertive`：
 *   成功可以不打断用户，失败必须立刻被听见；
 * - 关闭按钮有 `aria-label`，热区 32×32（`IconButton` 已保证）。
 */
export function NoticeStack({ className }: { className?: string }) {
  const notices = useApp((s) => s.notices);
  const dismissNotice = useApp((s) => s.dismissNotice);

  /*
   * ⚠ 这里**不再提前 `return null`**。
   *
   * 原来写的是 `if (notices.length === 0) return null`。它让「最后一条通知
   * 被关掉」的那一帧直接卸载整个容器，AnimatePresence 拿不到机会播放退出动画。
   *
   * 改成：容器常驻（它是 `pointer-events-none` 的 fixed 空层，不占布局、
   * 不接收事件，常驻没有成本），由 AnimatePresence 根据 notices 增删。
   */
  return (
    /*
     * 外层只负责定位，**不带 aria-live**。
     *
     * 把 `aria-live` 放在容器上会让整条栈共用一个播报策略：
     * 只要有一条错误，后面进来的成功提示也会跟着变成 assertive——
     * 用户正在听失败原因，却被一句「已复制」打断。
     *
     * 所以每一张通知各自是一个 live region（见下面的 role="status"），
     * 级别不同的提示互不干扰。
     */
    <div
      className={cn(
        "pointer-events-none fixed right-4 bottom-4 z-50",
        "flex w-[360px] max-w-[calc(100vw-32px)] flex-col gap-2",
        className,
      )}
    >
      {/*
        ── 这一版的两个动效收益 ──
        1. **退出**：原来通知消失是瞬间的，用户正在读一条错误信息时它突然没了。
           现在它滑出去，用户至少知道「它是自己走的」，不是界面出问题。
        2. **重排**：关掉中间一条时，下面的几条会平滑上移（`layout`），
           而不是「啪」地跳上去。

        ⚠ `mode="popLayout"` 是必须的：默认模式下退出中的元素仍占着布局位，
        下面的通知会等它退完才上移，看起来像卡了一下。popLayout 让退出的
        元素脱离文档流，其余元素立刻开始重排。
      */}
      <AnimatePresence mode="popLayout" initial={false}>
        {notices.map((n) => {
          const look = NOTICE_LOOK[n.level];
          return (
            <motion.div
              key={n.id}
              layout
              initial={滑入提示.initial}
              animate={滑入提示.animate}
              exit={滑入提示.exit}
              transition={滑入提示.transition}
              /*
               * 每条通知一个 `role="status"`。
               * 错误用 assertive：失败原因必须立刻被听见；
               * 成功与警告用 polite：不打断用户当前的阅读。
               */
              role="status"
              aria-live={n.level === "error" ? "assertive" : "polite"}
              aria-atomic="true"
              className={cn(
                "pointer-events-auto flex items-start gap-2 rounded-[var(--radius-control)]",
                "border-l-2 px-3 py-2.5 shadow-lg backdrop-blur-sm",
                "surface-card",
                look.wrap,
              )}
            >
              <span aria-hidden className={cn("mt-px shrink-0", look.text)}>
                {look.icon}
              </span>

              <p className="min-w-0 flex-1 text-meta leading-relaxed break-words text-ink">
                {n.message}
              </p>

              {n.action && (
                <button
                  type="button"
                  onClick={() => {
                    /*
                     * 行动按钮是用户明确点的，失败必须有反馈。
                     *
                     * `run` 的签名是同步的，但实际实现几乎都是 async 函数
                     * （打开目录、重试请求）。只有 try/catch 接不住异步拒绝，
                     * 会变成 unhandledrejection —— 所以先同步兜一层，
                     * 再用 Promise.resolve 接住异步那一层。
                     */
                    const fail = (e: unknown) => {
                      useApp.getState().notify.error(
                        t("notice.openFailed", { detail: formatUserError(e) }),
                      );
                    };
                    try {
                      const outcome: unknown = n.action?.run();
                      void Promise.resolve(outcome).catch(fail);
                    } catch (e) {
                      fail(e);
                    }
                  }}
                  className={cn(
                    "shrink-0 rounded-[6px] px-1.5 py-0.5 text-micro font-medium",
                    "text-ink underline-offset-2 transition-colors hover:underline",
                    "hover:bg-surface-hover",
                  )}
                >
                  {n.action.label}
                </button>
              )}

              <IconButton
                icon={<X size={14} />}
                label={t("notice.close")}
                size="sm"
                className="-my-1 -mr-1"
                onClick={() => dismissNotice(n.id)}
              />
            </motion.div>
          );
        })}
      </AnimatePresence>
    </div>
  );
}

/* ───────────────────────── 置信度标签 ───────────────────────── */

/**
 * 置信度标签。
 *
 * `certain / probable / hint` 这三个词对用户不是自明的。表格和详情面板里
 * 都只放一个小标签，没有空间解释——所以把解释放进 `title`，
 * 悬停可读，且不占布局（第 20.4.3 节）。
 *
 * `label` 与 `tone` 取自 `CONFIDENCE_META`（那里是函数，必须调用），
 * 提示文案单独来自三个 `*Hint` 键，两者都走 i18n，不在这里写死中文。
 */
export function ConfidenceTag({ confidence }: { confidence: Confidence }) {
  const meta = CONFIDENCE_META[confidence];
  const hint = {
    certain: t("conf.certainHint"),
    probable: t("conf.probableHint"),
    hint: t("conf.hintHint"),
  }[confidence];

  /*
   * 底色与描边逐档写死，不用 `bg-current/8`。
   * `current/8` 依赖浏览器把 currentColor 与透明度做 color-mix，
   * 在 WebView 上表现不一致；而且它让「这个标签是什么颜色」
   * 只能靠推断——写死三档一眼就能对上 CONFIDENCE_META 的 tone。
   *
   * ⚠ 这一版取消描边，改为胶囊 + 低透明底色，与 Badge 同一套语言。
   */
  const skin = {
    certain: "bg-keep/15",
    probable: "bg-unsure/15",
    hint: "bg-faint",
  }[confidence];

  return (
    <span
      title={hint}
      className={cn(
        "inline-flex cursor-help items-center rounded-full px-1.5 py-px",
        "text-micro font-medium whitespace-nowrap",
        skin,
        meta.tone,
      )}
    >
      {meta.label()}
    </span>
  );
}

/* ───────────────────────── 分段控件 ───────────────────────── */

/**
 * 分段控件。
 *
 * ── 这一版的形态：无外框 ──
 * 原来外面套一个 `border border-border bg-surface-raised` 的容器，
 * 里面再给选中项加实色块——两层底 + 一层框，是最典型的「大框套小框」。
 *
 * 现在：**没有外框、没有外底色**，选中项用一层极淡底色 + 主色文字，
 * 未选中项纯文字、悬浮才出现极淡底色。整组看起来是「几个并排的可选项」，
 * 而不是一个装着按钮的盒子。
 */
export function Segmented<T extends string>({
  value,
  options,
  onChange,
  size = "md",
}: {
  value: T;
  options: { id: T; label: string; icon?: ReactNode }[];
  onChange: (v: T) => void;
  size?: "sm" | "md";
}) {
  const reduce = useReducedMotion();
  const 容器 = useRef<HTMLDivElement | null>(null);
  /*
   * 选中块的几何位置。
   *
   * ── 为什么要测量 ──
   * 分段控件的各个选项宽度**不相等**（「玻璃」2 字 vs「精致」2 字，
   * 但带图标的和纯文字的差一截；主题那三项是「深色 / 浅色 / 跟随系统」）。
   * 用百分比推算只能得到等宽分格，选中块会与文字对不齐。
   *
   * ⚠ 与 TabRow 一样：只在 `value` / `options` 变化时量，不每帧量。
   */
  const [块, set块] = useState<{ left: number; width: number } | null>(null);

  useLayoutEffect(() => {
    const 量 = () => {
      const root = 容器.current;
      if (!root) return;
      const 活动 = root.querySelector<HTMLElement>('[data-seg-active="true"]');
      if (!活动) {
        set块(null);
        return;
      }
      set块({ left: 活动.offsetLeft, width: 活动.offsetWidth });
    };

    量();

    if (typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(量);
    if (容器.current) ro.observe(容器.current);
    return () => ro.disconnect();
  }, [value, options]);

  return (
    <div
      role="group"
      ref={容器}
      className="relative inline-flex items-center gap-0.5 rounded-[var(--radius-control)] bg-faint p-0.5"
    >
      {/*
        选中背景块：**独立一层，在按钮之下**，整组只有一个。

        ⚠ 它必须在按钮**之前**渲染（DOM 顺序 + `absolute` 定位），
        否则会盖住按钮文字。这里不做 z-index 折腾：靠 DOM 顺序让按钮
        自然压在它上面即可。
        ⚠ 旧做法是每个按钮各自 `bg-faint-strong`——切换时上块瞬间消失、
        下块瞬间出现，且因为宽度不等，看起来像「色块闪了一下」。
      */}
      {块 && (
        <motion.span
          aria-hidden
          className="pointer-events-none absolute top-0.5 bottom-0.5 rounded-[6px] bg-faint-strong"
          initial={false}
          animate={{ left: 块.left, width: 块.width }}
          transition={
            reduce
              ? { duration: 0 }
              : { type: "spring", stiffness: 560, damping: 42, mass: 0.55 }
          }
        />
      )}

      {options.map((o) => {
        const active = value === o.id;
        return (
          <button
            key={o.id}
            type="button"
            aria-pressed={active}
            data-seg-active={active ? "true" : undefined}
            onClick={() => onChange(o.id)}
            className={cn(
              "relative inline-flex items-center gap-1.5 rounded-[6px] font-medium",
              "transition-colors duration-150",
              size === "sm" ? "h-6 px-2 text-micro" : "h-7 px-2.5 text-meta",
              /*
               * ⚠ 选中态**不再给底色**——底色由上层的滑动块负责。
               * 这里保留 `text-ink`，只改文字色。
               * 若这里再加 `bg-faint-strong`，滑动块与按钮底色会叠成两层，
               * 表现为「选中的那块比其它块更亮一档」，切换时明显闪。
               */
              active ? "text-ink" : "text-muted-foreground hover:text-ink",
            )}
          >
            {o.icon}
            {o.label}
          </button>
        );
      })}
    </div>
  );
}

/* ───────────────────────── 滑块 ───────────────────────── */

/**
 * 带标题与数值的滑块。
 *
 * 用于背景压暗、磨砂这类连续参数：数值必须实时可见，
 * 否则用户不知道自己调到了哪一档。
 */
export function SliderField({
  label,
  hint,
  value,
  min,
  max,
  step,
  onChange,
  format,
  disabled,
  marks,
}: {
  label: string;
  hint?: string;
  value: number;
  min: number;
  max: number;
  step?: number;
  onChange: (v: number) => void;
  /** 把原始数值转成展示文本，如百分比 */
  format?: (v: number) => string;
  disabled?: boolean;
  /**
   * 推荐区间刻度，取值是 0–1 的相对位置。
   * 例：`[0.2, 0.5]` 表示 20%–50% 是推荐区间。
   */
  marks?: [number, number];
}) {
  const pct = (v: number) => `${Math.max(0, Math.min(1, v)) * 100}%`;

  return (
    <div className={cn("space-y-1.5", disabled && "opacity-60")}>
      <div className="flex items-baseline justify-between gap-3">
        <span className="text-meta font-medium text-ink">{label}</span>
      </div>

      {/* 滑块与数值同一行：手在轨道上时，眼睛不用横跨半屏找数字 */}
      <div className="flex items-center gap-2.5">
        <div className="relative min-w-0 flex-1">
          {/* 推荐区间底色。画在轨道下方（z 轴在滑块之下），不接收指针事件 */}
          {marks && (
            <span
              aria-hidden
              className="pointer-events-none absolute top-1/2 h-1.5 -translate-y-1/2 rounded-full bg-brand/25"
              style={{
                left: pct(marks[0]),
                width: pct(marks[1] - marks[0]),
              }}
            />
          )}
          <Slider
            value={value}
            min={min}
            max={max}
            step={step}
            onChange={onChange}
            disabled={disabled}
          />
        </div>
        {/* 数值：固定宽度 + 等宽数字，拖动时不左右抖动 */}
        <span className="w-10 shrink-0 text-right font-mono text-micro text-muted-foreground tabular-nums">
          {format ? format(value) : value}
        </span>
      </div>

      {hint && <p className="text-micro leading-relaxed text-ink-faint">{hint}</p>}
    </div>
  );
}

/**
 * 布尔项：左侧「标签 + 说明」，右侧开关。
 *
 * ── 这一版的两个要点 ──
 *
 * 1. **左右对齐布局**：`grid grid-cols-[1fr_auto] items-center`。
 *    标签与说明在左，开关贴右边——这是桌面应用设置页的标准排法，
 *    扫视时左列是「改什么」、右列是「改成什么」，两条竖线一眼看得清。
 *    旧实现是 `justify-between` 的 flex，文字长一点时开关会被推得左右横跳。
 *
 * 2. **每条一行极淡底线**，最外层不套框。
 *    设置页十几项，每项画一个框就是十几个方框；改成「每项一条 `border-b`，
 *    最后一项没有」——分组由线的**连续性**表达，比一个个框轻得多。
 *
 * 为什么不是 Checkbox：
 * 设置页里的布尔项都是「开 / 关」的即时生效开关（拖放、复筛、显示高级项），
 * 不是「选中若干个里的某几个」。Switch 的形态直接表达「当前状态」，
 * 而 Checkbox 表达的是「要不要加入一个集合」——后者在设置页里会让人
 * 下意识去找「保存」按钮。
 *
 * ⚠ 整行可点（点标签也切换），热区从 38×22 扩大到整行，视觉尺寸不变。
 * ⚠ 行高不写死：说明可能折两行，写死 `h-*` 会让长说明压到下一行去。
 */
export function SwitchField({
  label,
  hint,
  checked,
  onChange,
  disabled,
  last,
}: {
  label: string;
  hint?: string;
  checked: boolean;
  onChange: (v: boolean) => void;
  disabled?: boolean;
  /** 最后一项：不画底线 */
  last?: boolean;
}) {
  return (
    <div
      className={cn(
        "grid grid-cols-[1fr_auto] items-center gap-4 py-3",
        !last && "border-b border-hairline",
        disabled && "opacity-60",
      )}
    >
      <button
        type="button"
        disabled={disabled}
        onClick={() => onChange(!checked)}
        className="min-w-0 text-left disabled:cursor-not-allowed"
      >
        <p className="text-meta font-medium text-ink">{label}</p>
        {hint && (
          <p className="mt-0.5 text-micro leading-relaxed text-ink-faint">
            {hint}
          </p>
        )}
      </button>
      <Switch
        checked={checked}
        onChange={onChange}
        disabled={disabled}
        label={label}
      />
    </div>
  );
}

/**
 * 通用设置行：左侧「标签 + 说明」，右侧控件，行间发丝线。
 *
 * ── 为什么需要它 ──
 *
 * 设置页原来是「一个设置项一个卡片」：每项自带圆角、描边、投影。
 * 一屏七八项就是七八个方框，正是用户说的「到处都是框」。
 *
 * 现在改成桌面应用设置页的通行做法：**一张卡片里若干行**，
 * 行与行之间一条发丝线。分组由线的连续性表达，比一个个框轻得多。
 *
 * `SwitchField` 早就是这个形态了；这里把同一套排版抽出来，
 * 让滑块、分段控件、下拉也能用，避免每个控件各写一套对齐。
 *
 * ⚠ `controlWidth` 用来给右侧控件一个统一宽度。
 * 不给时右侧按内容自适应——那会让「开关（38px）」与「分段控件（约 180px）」
 * 在同一列里左右跳动，扫视时右边界参差不齐。
 * 同一页里应当传同一个值。
 */
export function SettingRow({
  label,
  hint,
  children,
  last,
  disabled,
  controlWidth,
}: {
  label: string;
  hint?: string;
  /** 右侧控件 */
  children: ReactNode;
  /** 最后一项：不画底线 */
  last?: boolean;
  disabled?: boolean;
  /** 右侧控件容器宽度，如 `"w-48"`。同一页里应保持一致 */
  controlWidth?: string;
}) {
  return (
    <div
      className={cn(
        "grid grid-cols-[1fr_auto] items-center gap-4 py-3",
        !last && "border-b border-hairline",
        disabled && "opacity-60",
      )}
    >
      <div className="min-w-0">
        <p className="text-meta font-medium text-ink">{label}</p>
        {hint && (
          <p className="mt-0.5 text-micro leading-relaxed text-ink-faint">
            {hint}
          </p>
        )}
      </div>
      <div className={cn("shrink-0", controlWidth)}>{children}</div>
    </div>
  );
}

/**
 * 说明文字超过两行时收纳到 `?` 图标后的 tooltip。
 *
 * ⚠ 为什么用 `title` 而不是自绘 tooltip：
 * 自绘 tooltip 需要处理定位、遮挡、Esc 关闭、焦点管理，成本远高于收益；
 * 而 `title` 的原生 tooltip 在 Windows 上是系统级行为，用户熟悉。
 * 代价是样式不可控、移动端不可用——这是个桌面应用，两个代价都可接受。
 *
 * 判定「超过两行」用的是**字符数**而不是真实行数：
 * 真实行数要 `getBoundingClientRect`，在窗口 resize 时会失效，
 * 而且首帧拿不到（元素还没布局）。中文按每行约 34 字、两行约 68 字估。
 */
export function HelpHint({ text }: { text: string }) {
  if (text.length <= 68) return null;
  return (
    <span
      title={text}
      aria-label={text}
      role="img"
      className={cn(
        "inline-flex size-3.5 shrink-0 cursor-help items-center justify-center",
        "rounded-full border border-line text-micro leading-none text-ink-faint",
        "transition-colors duration-150 hover:border-line-strong hover:text-ink-muted",
      )}
    >
      ?
    </span>
  );
}

/**
 * 滑块。
 *
 * 原来是 `<input type="range">`。它的问题不是不好看，而是**几乎没有
 * 可样式化的部位**：只有 accent-color，滑块本体的尺寸、轨道高度、
 * 拖拽时的焦点表现都插不上手，1.5px 高的轨道里画焦点环等于看不见。
 *
 * 换成 Radix Slider 之后轨道 / 已填充区间 / 滑块是三个独立元素，
 * 可以各自给样式；键盘（方向键 / Home / End / PageUp）与拖拽期间的
 * aria-valuenow 实时更新都由原语处理。
 *
 * 对外仍是受控单值：value / min / max / step / onChange。
 */
export function Slider({
  value,
  min,
  max,
  step = 1,
  onChange,
  disabled,
}: {
  value: number;
  min: number;
  max: number;
  step?: number;
  onChange: (v: number) => void;
  disabled?: boolean;
}) {
  return (
    <SliderPrimitive.Root
      value={[value]}
      min={min}
      max={max}
      step={step}
      disabled={disabled}
      onValueChange={(next) => {
        const first = next[0];
        // noUncheckedIndexedAccess：first 可能是 undefined，必须挡住
        if (typeof first === "number") onChange(first);
      }}
      className={cn(
        "relative flex h-5 w-full touch-none items-center select-none",
        "data-[disabled]:cursor-not-allowed data-[disabled]:opacity-50",
      )}
    >
      {/*
        轨道：**加粗到 6px**。
        原来 1.5px（h-1.5）在深色半透明卡片上细得像一条发丝，
        鼠标要瞄一下才知道往哪拖；加粗之后轨道本身就是一个明确的可操作区。
      */}
      <SliderPrimitive.Track className="relative h-1.5 w-full grow overflow-hidden rounded-full bg-faint-strong">
        <SliderPrimitive.Range className="absolute h-full rounded-full bg-primary" />
      </SliderPrimitive.Track>
      {/*
        Thumb：带白边的小圆点。
        原来是 14px 实心紫块 + 2px 紫描边——在紫色轨道上几乎融成一体。
        现在：14px 白色圆点 + 2px 主题色描边，深色底上像一颗亮着的小灯，
        拖到哪一眼可见。
      */}
      <SliderPrimitive.Thumb
        className={cn(
          "block size-3.5 rounded-full border-2 border-primary bg-white",
          "shadow-[0_1px_3px_rgb(0_0_0/0.4)]",
          "transition-transform duration-150 hover:scale-110",
          "focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-primary/50 focus-visible:ring-offset-1",
          "disabled:pointer-events-none",
        )}
      />
    </SliderPrimitive.Root>
  );
}

/* ───────────────────────── 键值行 ───────────────────────── */

export function KV({
  label,
  value,
  mono,
  wrap,
}: {
  label: string;
  value: ReactNode;
  mono?: boolean;
  wrap?: boolean;
}) {
  return (
    <div className="flex gap-2 text-meta">
      <span className="w-[72px] shrink-0 text-ink-faint">{label}</span>
      <span
        className={cn(
          "selectable min-w-0 text-muted-foreground",
          mono && "font-mono text-micro",
          wrap ? "break-all" : "truncate",
        )}
      >
        {value}
      </span>
    </div>
  );
}

/* ───────────────────────── 折叠区 ───────────────────────── */

/**
 * 折叠区。
 *
 * 展开箭头用 `ChevronRight size={12}`：行内文字旁的图标统一 12 档。
 * 原先是一个手写的 `<svg className="size-2.5">`（10px），
 * 既不在三档尺寸内，也与全站 lucide 图标的线宽对不上。
 */
export function Collapse({
  title,
  children,
  defaultOpen,
  badge,
}: {
  title: string;
  children: ReactNode;
  defaultOpen?: boolean;
  badge?: ReactNode;
}) {
  /*
   * ⚠ 保持原生 `<details>`，**不换成受控组件 + motion 的 height 动画**。
   *
   * 理由：`<details>` 的展开/收起是浏览器的原生行为，它自带
   * 键盘可达（Enter / Space）、自带 `open` 语义、自带「Ctrl+F 能找到
   * 折叠里的内容」——换成受控 div 之后这三样都要自己补，且总会漏一样。
   *
   * 这里只增强**箭头**：它现在会随展开平滑旋转 90°（CSS transition，
   * 已有）。内容本身的展开仍然是瞬时的——这是有意的取舍：
   * 折叠区里放的是「补充信息」，用户点开就是要立刻看，
   * 让他等 180ms 看一段高度增长反而更慢。
   */
  return (
    <details open={defaultOpen} className="group">
      <summary
        className={cn(
          "flex cursor-pointer list-none items-center gap-1.5 py-1.5",
          "text-meta font-medium text-muted-foreground transition-colors hover:text-ink",
        )}
      >
        <ChevronRight
          size={12}
          className="shrink-0 transition-transform duration-200 group-open:rotate-90"
        />
        {title}
        {badge}
      </summary>
      <div className="anim-page mt-1.5">{children}</div>
    </details>
  );
}
