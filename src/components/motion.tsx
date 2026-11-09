/**
 * 动效包装组件。
 *
 * 这里放的是「一次实现、多处复用」的动效结构：
 * 组件本身只负责套 motion 的进出场，**不做任何业务判断**。
 *
 * ⚠ 组件全部尊重系统的「减少动效」偏好：
 * `useReducedMotion()` 为 true 时，位移与缩放一律去掉，只保留淡入。
 * 这不是可选项（WCAG 2.3.3 / 前庭功能障碍用户的真实需求），
 * 也不能靠 CSS 的 `@media (prefers-reduced-motion)` 兜底——
 * 那条只能砍 CSS 动画，砍不到 motion 的行内 transform。
 */

import { AnimatePresence, motion, useReducedMotion } from "motion/react";
import type { ReactNode } from "react";
import { 时长, 缓动 } from "../lib/motion";

/* ───────────────────────── 任务状态条 ───────────────────────── */

/**
 * 「条件出现的一条区块」的通用包装。
 *
 * 用途：任务状态条、失败提示、进度区——这类元素**插在页面流中间**，
 * 出现或消失会把下面的内容整块推下去/收上来。
 *
 * ── 为什么需要它 ──
 * 原来这些地方都是 `{cond && <X />}`：出现是瞬间的，下面是「啪」地跳一下。
 * 在扫描页尤其明显——点「开始扫描」，整个表格被瞬间推下去约 90px。
 *
 * ── 做法 ──
 * 用 `height: auto` 的过渡把「占位」也做成动画：
 *   · 进入：height 0 → auto，同时淡入；
 *   · 退出：height auto → 0，同时淡出。
 *
 * ⚠ `overflow: hidden` 必须挂，否则内容会在 height 还很小的时候
 * 溢出到下面的内容上，表现为「文字炸出来」。
 *
 * ⚠ `mode="popLayout"` 配合 height 动画会打架（popLayout 让元素脱离文档流，
 * 下面的内容会瞬间上移，等于没做 height 动画）。所以这里用默认模式。
 */
export function 条件区块({
  show,
  children,
  className,
}: {
  show: boolean;
  children: ReactNode;
  className?: string;
}) {
  const reduce = useReducedMotion();

  return (
    <AnimatePresence initial={false}>
      {show && (
        <motion.div
          className={`overflow-hidden ${className ?? ""}`}
          initial={reduce ? { opacity: 0 } : { height: 0, opacity: 0 }}
          animate={reduce ? { opacity: 1 } : { height: "auto", opacity: 1 }}
          exit={reduce ? { opacity: 0 } : { height: 0, opacity: 0 }}
          transition={{ duration: 时长.base, ease: 缓动.标准 }}
        >
          {children}
        </motion.div>
      )}
    </AnimatePresence>
  );
}

/* ───────────────────────── 数字滚动 ───────────────────────── */

/**
 * 数字变化时的平滑过渡。
 *
 * ⚠ 这里**不是**把数字从 0 滚到目标值（那种「计数动画」在数据工具里
 * 会让人误读成「数字还在变」）。它只做一件事：
 * 数字**变了**的时候，容器轻微上浮 2px 再落回，提示「这个值更新了」。
 *
 * 之所以不用 `animate({ y: ... })` 的来回，是因为那需要两次动画串联，
 * 在快速连续更新（扫描时）会打架。改用 key 变化 + 一次淡入上浮。
 */
export function 数字跳动({
  value,
  children,
  className,
}: {
  value: string | number;
  children: ReactNode;
  className?: string;
}) {
  const reduce = useReducedMotion();
  return (
    <motion.span
      key={String(value)}
      className={className}
      initial={reduce ? { opacity: 0 } : { opacity: 0, y: 2 }}
      animate={reduce ? { opacity: 1 } : { opacity: 1, y: 0 }}
      transition={{ duration: 时长.fast, ease: 缓动.进入 }}
    >
      {children}
    </motion.span>
  );
}
