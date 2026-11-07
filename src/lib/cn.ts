/**
 * 类名合并。
 *
 * 两个职责，缺一不可：
 * 1. `clsx` 负责条件拼接（对象、数组、假值过滤）；
 * 2. `tailwind-merge` 负责解决 Tailwind 类名冲突——同一个属性出现两次时，
 *    后者胜出。没有它，组件默认的 `px-3` 和调用方传入的 `px-5` 会同时
 *    留在 class 里，最终哪个生效取决于样式表中的书写顺序，不可控。
 *
 * 这是 shadcn/ui 约定的 `cn()`，命名与签名保持一致，
 * 便于后续从上游直接复制组件代码而不必改写 import。
 */

import { clsx, type ClassValue } from "clsx";
import { extendTailwindMerge } from "tailwind-merge";

/**
 * ⚠ 这里必须用 extendTailwindMerge 构造实例，不能用 tailwind-merge 的默认实例。
 *
 * 原因：默认实例的字体大小刻度里**没有**本项目 `@theme` 新增的那 5 档
 * （micro / meta / body / title / hero）。而 `text-*` 在 Tailwind 里同时
 * 承载「字号」与「文字颜色」两类工具类，tailwind-merge 只能靠内置刻度区分。
 * 认不出来的名字会被**当作文字颜色**处理，于是：
 *
 *   twMerge("text-meta text-ink")  →  "text-ink"
 *
 * `text-meta` 被判成颜色类、与 `text-ink` 同族冲突，直接被删掉。后果不是报错，
 * 而是字号凭空消失——且**只在"字号 + 颜色"同时出现在同一个 cn() 调用里才发生**
 * （单独写 text-meta 反而正常）。这类「静默失效 + 依赖组合」的问题最难归因，
 * 所以在这里一次性解决，而不是让每个调用点都小心翼翼。
 *
 * 把 5 个名字注册进 text 的 theme 刻度之后（实测结果）：
 *   twMerge("text-meta text-ink")   →  "text-meta text-ink"   两者都留
 *   twMerge("text-meta text-title") →  "text-title"           同族覆盖正常
 *   twMerge("text-ink text-brand")  →  "text-brand"           颜色族不受影响
 *   twMerge("text-ink-faint")       →  "text-ink-faint"       多段颜色名不误判
 *
 * 执行时机：`extendTailwindMerge` 返回一个**新实例**，不会原地修改默认实例，
 * 所以必须在模块加载期跑一次、并让全部合并走这个实例。
 *
 * 将来 `@theme` 若再加字号档位（例如 --text-display），**这里必须同步加**，
 * 漏加就是一次静默的字号丢失。
 */
const twMerge = extendTailwindMerge({
  extend: {
    theme: {
      // ⚠ 这份名单必须与 `@theme` 里的 `--text-*` 档位**逐字同步**。
      // 2026-10-31 新增 `page`（18px，页面级标题），漏加就会重演
      // `text-page text-ink` 被删成 `text-ink` 的字号丢失。
      // 2026-11-01 新增 `stat`（30px，统计卡超大数字），同理。
      text: ["micro", "meta", "body", "title", "page", "hero", "stat"],
    },
  },
});

/*
 * ⚠ 本轮新增的 `--radius-panel` / `--shadow-card*` **刻意不注册到这里**。
 *
 * 它们定义在 `:root` 而不是 `@theme`（理由见 styles.css 里那一段注释：
 * `@theme` 的变量会被 Tailwind 4 tree-shake，而它们只被手写 CSS 的
 * `var()` 引用、不生成工具类，有整条声明静默失效的风险）。
 *
 * 既然不生成 `rounded-panel` / `shadow-card` 这两个工具类，
 * 组件里就用任意值写法 `rounded-[var(--radius-panel)]`（项目既有惯例，
 * 与 `rounded-[var(--radius-card)]` 同一套），twMerge 对任意值本身
 * 就能正确归族，不需要额外注册。
 *
 * 注册一个并不存在的档位只会误导下一个读这份文件的人。
 */

export function cn(...inputs: ClassValue[]): string {
  return twMerge(clsx(inputs));
}
