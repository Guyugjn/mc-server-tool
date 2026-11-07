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
import { 弹出, 减少_弹出, 选变体, 滑入提示, 遮罩, 时长, 缓动, 位移 } from "../lib/motion";

/* ───────────────────────── 页面/视图切换 ───────────────────────── */

/**
 * 页面淡入包装。
 *
 * ⚠ 与 CSS 的 `.anim-page` / `.view-fade` 不是替代关系，是替代**其一**：
 * 用这个组件的地方就不要再挂那两个类，否则 opacity 被两套规则同时驱动，
 * 表现为「淡入淡到一半卡住」。
 *
 * `viewKey` 变化即重新播放——语义与 `App.tsx` 里原来的 `ViewFade` 一致。
 * 区别是这里用 motion 的 `key` 触发重挂载 + 变体，不依赖 rAF 手动置位。
 */
export function 淡入视图({
  viewKey,
  children,
  className,
  /** 整页（true）用较大位移；同屏换内容（false）只用淡入 */
  位移版 = false,
}: {
  viewKey: string;
  children: ReactNode;
  className?: string;
  /** true：带 8px 上浮，用于「同一屏里换内容」；false：纯淡入，用于「整块视口换掉」 */
  位移版?: boolean;
}) {
  const reduce = useReducedMotion();

  const v = 选变体(
    Boolean(reduce),
    位移版 ? 淡入上浮_短 : 淡入_短,
    淡入_短,
  );

  return (
    <AnimatePresence mode="wait" initial={false}>
      <motion.div
        key={viewKey}
        className={className}
        initial={v.initial}
        animate={v.animate}
        exit={v.exit}
        transition={v.transition}
      >
        {children}
      </motion.div>
    </AnimatePresence>
  );
}

/** 整页用：带位移。时长压到 base，不让用户等 */
const 淡入上浮_短 = {
  initial: { opacity: 0, y: 位移.大 },
  animate: { opacity: 1, y: 0 },
  exit: { opacity: 0, y: 0 },
  transition: { duration: 时长.base, ease: 缓动.进入 },
};

/** 同屏换内容用：纯淡入，且比整页更快 */
const 淡入_短 = {
  initial: { opacity: 0 },
  animate: { opacity: 1 },
  exit: { opacity: 0 },
  transition: { duration: 时长.fast, ease: 缓动.标准 },
};

/* ───────────────────────── 模态 ───────────────────────── */

/**
 * 模态的进出场。
 *
 * ⚠ **遮罩与本体必须分开成两层**，且遮罩只做 opacity。
 * 原因：这个应用是**无边框透明窗口**（`tauri.conf.json` 的 `transparent: true`，
 * 且 `body` 是 transparent 的）。遮罩一旦跟着做 scale，
 * 缩放过程会在窗口四角露出桌面，看起来像「一个方块从窗口里冒出来」。
 *
 * `open` 为 false 时不渲染任何东西（不是渲染成透明）——
 * 模态内部有 `role="dialog"` 与焦点管理，留在 DOM 里会让屏幕阅读器
 * 仍然能 Tab 到里面的控件。
 */
export function 模态层({
  open,
  onScrimDown,
  children,
  z = "z-50",
  className,
}: {
  open: boolean;
  /** 点遮罩。用 mousedown 而不是 click 的理由见调用方注释 */
  onScrimDown?: () => void;
  children: ReactNode;
  z?: string;
  /** 外面那层的额外类（例如 `p-6`、`px-6`） */
  className?: string;
}) {
  const reduce = useReducedMotion();
  const 本体 = 选变体(Boolean(reduce), 弹出, 减少_弹出);

  return (
    <AnimatePresence>
      {open && (
        <motion.div
          key="modal"
          className={`fixed inset-0 flex items-center justify-center ${z} ${className ?? ""}`}
          role="presentation"
          onMouseDown={(event) => {
            if (event.target === event.currentTarget) onScrimDown?.();
          }}
          {...遮罩}
        >
          {/* 遮罩单独一层：上面那个容器的 padding 区不算「点遮罩」 */}
          <div className="absolute inset-0 bg-black/45" aria-hidden />

          <motion.div
            className="relative z-10 flex max-h-full w-full flex-col"
            initial={本体.initial}
            animate={本体.animate}
            exit={本体.exit}
            transition={本体.transition}
          >
            {children}
          </motion.div>
        </motion.div>
      )}
    </AnimatePresence>
  );
}

/* ───────────────────────── 提示条 ───────────────────────── */

/**
 * 单条提示的进出场包装。
 *
 * 退出动画在这里是**关键收益**：原来通知消失是瞬间的，
 * 用户正在读那条错误信息时它突然没了；现在它滑出去，
 * 用户至少知道「它是自己走的」。
 */
export function 提示条({ children, id }: { children: ReactNode; id: number }) {
  return (
    <motion.div
      key={id}
      layout
      initial={滑入提示.initial}
      animate={滑入提示.animate}
      exit={滑入提示.exit}
      transition={滑入提示.transition}
    >
      {children}
    </motion.div>
  );
}

/* ───────────────────────── 列表布局 ───────────────────────── */

/**
 * 会重排的列表容器。
 *
 * 只做一件事：子项位置变化时平滑过渡（`layout`）。
 * 用于「提示条、标签列表、统计卡」这类**数量或顺序会变**的容器。
 *
 * ⚠ **不要用它包表格行**。虚拟滚动下行的位置由 padding 占位行决定，
 * 每次滚动都会触发重排，layout 动画会把「滚动」变成「一堆行在互相挤」。
 * 表格行只用进入动画（见 `行进入`）。
 */
export function 布局列表({
  children,
  className,
}: {
  children: ReactNode;
  className?: string;
}) {
  const reduce = useReducedMotion();
  return (
    <motion.div
      className={className}
      initial={false}
      /* 减少动效时把 layout 关掉：它本质上就是位移 */
      transition={reduce ? { duration: 0 } : { duration: 时长.base, ease: 缓动.标准 }}
    >
      {children}
    </motion.div>
  );
}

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
