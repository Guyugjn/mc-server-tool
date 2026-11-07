/**
 * 多语言资源的类型基础。
 *
 * 设计要点是**编译期校验**：
 *
 * 字典用 `as const` 声明，键名由 `keyof` 推导出联合类型。
 * `t()` 只接受这个联合类型，所以写错一个 key 会直接编译报错，
 * 而不是在运行时把一串 key 名显示到界面上。
 *
 * 这是抽文案时最要紧的保障：几百条文案靠人眼核对遗漏是不可能的，
 * 但让编译器替人核对是可靠的。
 */

/** 字典结构：扁平键名 → 文案模板 */
export type Dict = Record<string, string>;

/** 从字典推导出的合法键名集合 */
export type KeyOf<T extends Dict> = keyof T & string;

/**
 * 提取模板里的占位符名字。
 *
 * `"扫描完成，共 {count} 个"` → `"count"`。
 * 用于在类型层面校验：传参缺了占位符也会报错。
 */
type Placeholders<S extends string> =
  S extends `${string}{${infer P}}${infer Rest}` ? P | Placeholders<Rest> : never;

/**
 * `t()` 的参数类型。
 *
 * 模板里没有占位符时，第二个参数必须省略；
 * 有占位符时，必须恰好提供这些占位符。
 * 这样 `t("x", {})` 这种多余传参也会被拦下来。
 */
export type ParamsFor<S extends string> =
  Placeholders<S> extends never
    ? [params?: never]
    : [params: Record<Placeholders<S>, string | number>];

/** 一个语言包的形状 */
export interface Locale {
  /** BCP 47 语言标记 */
  readonly id: string;
  /** 在界面上显示的名字 */
  readonly label: string;
  readonly messages: Dict;
}
