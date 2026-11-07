/**
 * 多语言运行时。
 *
 * 只做三件事：取当前语言包、按 key 取文案、替换占位符。
 * 不引第三方库——需求只要中文，引入 i18next 这类框架
 * 是给将来可能的英文准备的，但当前收益为零、维护面积不小。
 *
 * **类型安全是怎么做到的**
 *
 * `t` 的签名绑定了中文包的键名联合类型。写错一个 key：
 *
 * ```ts
 * t("results.stat.totl")   // ← 编译错误，不是运行时空白
 * ```
 *
 * 占位符同样校验：
 *
 * ```ts
 * t("results.stat.elapsed")              // ← 错误：缺 seconds
 * t("results.stat.elapsed", { seconds: 3 })  // ← 正确
 * ```
 *
 * 这是抽文案时唯一可靠的保障。靠人工核对 500 多条不可能不漏。
 */

import type { Dict, ParamsFor } from "./types";
import { zhCN, type ZhKey } from "./zh-CN";

/** 支持的语言。新增语言在这里加一项即可 */
export const LOCALES = {
  "zh-CN": { label: "简体中文", messages: zhCN },
} as const;

export type LocaleId = keyof typeof LOCALES;

/** 当前语言。只有一种语言时它就是常量 */
export const DEFAULT_LOCALE: LocaleId = "zh-CN";

/** 取某个 key 对应的模板 */
export function template(key: ZhKey): string {
  return (LOCALES[DEFAULT_LOCALE].messages as Dict)[key] ?? key;
}

/**
 * 替换占位符。
 *
 * 没用 `String.replace` 的 `$1` 之类：文案里的占位符可能是
 * 数字、可能是中文，用正则替换成函数最直接，
 * 也不会因为参数值里含 `$` 而炸掉。
 */
function format(expr: string, params?: Record<string, string | number>): string {
  if (!params) return expr;

  return expr.replace(/\{(\w+)\}/g, (whole, name: string) => {
    const v = params[name];
    return v === undefined ? whole : String(v);
  });
}

/**
 * 取一条文案。
 *
 * 返回类型故意是 `string` 而不是字面量类型：
 * 文案会参与字符串拼接、作为 JSX 子节点、被 trim 后比较，
 * 保持 `string` 最省心。
 */
export function t<K extends ZhKey>(
  key: K,
  ...args: ParamsFor<(typeof zhCN)[K]>
): string {
  const raw = template(key);
  return format(raw, args[0] as Record<string, string | number> | undefined);
}

/**
 * 检查语言包完整性。
 *
 * 新增语言时用它与中文包对比，缺哪条一眼能看到。
 * 当前只有中文，这个函数是为了将来加英文时不用重新发明。
 */
export function missingKeys(
  messages: Dict,
  reference: Dict = zhCN as unknown as Dict,
): string[] {
  return Object.keys(reference).filter((k) => !(k in messages));
}

export type { ZhKey };
