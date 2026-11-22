import { clsx, type ClassValue } from "clsx";
import { extendTailwindMerge } from "tailwind-merge";

/** 项目工具类刻度；字号与文字颜色分别归组，不能互相覆盖。 */
export const 类名刻度 = {
  字号: ["micro", "meta", "body", "title", "page", "hero", "stat"],
  颜色: [
    "canvas", "surface", "surface-raised", "surface-hover", "surface-active",
    "ink", "ink-muted", "ink-faint", "brand", "brand-solid", "brand-ink",
    "brand-hover", "brand-dim", "brand-soft", "keep", "drop", "unsure", "danger",
    "line", "line-strong", "hairline", "hairline-strong", "sunken", "faint", "faint-strong",
  ],
  间距: ["card", "section", "gutter"],
} as const;

const 归并工具类 = extendTailwindMerge({
  extend: {
    theme: {
      color: [...类名刻度.颜色],
      spacing: [...类名刻度.间距],
    },
    classGroups: {
      "font-size": [{ text: [...类名刻度.字号] }],
    },
  },
});

/**
 * 将条件对象、嵌套数组与字符串收敛为按输入顺序排列的类名。
 * 空白不影响结果；相同类名只保留最后一次，未注册的业务类不互相排斥。
 */
function 整理输入(输入: ClassValue[]): string {
  const 类名 = clsx(输入).trim().split(/\s+/);
  const 已见 = new Set<string>();
  const 保留: string[] = [];
  for (let 索引 = 类名.length - 1; 索引 >= 0; 索引 -= 1) {
    const 名称 = 类名[索引]!;
    if (!名称 || 已见.has(名称)) continue;
    已见.add(名称);
    保留.push(名称);
  }
  return 保留.reverse().join(" ");
}

/**
 * 组件默认值在前、调用方在后；同变体内冲突工具类采用最后声明。
 * 不同变体、重要性及独立属性并存；padding 按全量/轴/单边覆盖关系归并。
 * 标准工具类与任意值的语法、冲突关系由 tailwind-merge 处理。
 */
export function cn(...输入: ClassValue[]): string {
  return 归并工具类(整理输入(输入));
}
