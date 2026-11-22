/**
 * 动效令牌与共享变体。
 *
 * ── 为什么要有这个文件 ──
 *
 * 全项目统一动效最容易失守的地方不是「某个动画写错了」，而是
 * **每个组件各写一套时长、缓动、位移距离**。三处 180ms、两处 220ms、
 * 一处 0.3s，单看每一处都合理，叠在一起就变成「这个软件的动画有点乱」——
 * 而且从任何单个文件都看不出这个问题。
 *
 * 所以这里做两件事：
 * 1. 时长与缓动只在这里定义一次，组件引用常量，不写字面量；
 * 2. 常用进出场组合导出成变体对象，调用方直接用，不自己拼。
 *
 * ── 与 CSS 的关系 ──
 *
 * 这个项目原本就有一套 CSS keyframes（`.anim-page` / `.anim-pop` 等）。
 * 那套继续保留：它们服务的是「纯 CSS 能表达」的场景（悬停、状态切换、
 * 无限循环的 spinner）。这里的 motion 补充的是 CSS 做不到的部分：
 *   · 退出动画（元素卸载前的过渡）—— CSS 无 JS 无法表达；
 *   · 布局动画（列表重排、指示器滑动）—— 需要实时测量元素位置；
 *   · 共享元素过渡（layoutId）。
 * 两者不是替代关系，是分工。**同一个元素不要两套都挂**，
 * 会让 motion 的行内 transform 与 CSS 的 transform 互相覆盖。
 *
 * 导航滑移、浮层展开和按压反馈共同表达状态变化。
 * 页面与表格保持稳定，不编排整窗或批量重播行入场；
 * 位移、缩放与高光短时收束，所有动画期间仍可点击。
 */

/**
 * 时长（秒）。
 *
 * 四个通用档位与一个视图反馈特例，依据是「用户要等多久才能确认操作生效」：
 * - instant  60ms：按下反馈，必须比感知阈值快
 * - fast    120ms：悬停、颜色变化
 * - view    150ms：拖放视图反馈，保留该交互的既有节奏
 * - base    220ms：大多数进出场，清晰呈现再快速收束
 * - slow    260ms：大块内容（整页、模态）
 *
 * ⚠ 上限 260ms。超过它的「入场动画」会被用户读成「卡了一下」，
 * 而不是「这个界面很顺滑」。这条是经验值，不要为了「更明显」往上调。
 */
export const 时长 = {
  instant: 0.06,
  fast: 0.12,
  view: 0.15,
  base: 0.22,
  slow: 0.26,
} as const;

/**
 * 缓动曲线。
 *
 * `标准` 是 Material 的 standard curve 近似值 —— 先快后慢，
 * 覆盖大多数「元素从 A 状态到 B 状态」的场景。
 *
 * `进入` 的尾巴更长并平稳收束，因为元素**出现**时
 * 用户需要「注意到它」，稍微减速能强化这个信号；
 * `离开` 相反，要快速消失，不让用户等一个已经不需要的东西。
 */
export const 缓动 = {
  /** 状态切换、位置变化 */
  标准: [0.2, 0, 0.38, 0.9] as const,
  /** 元素进入：结尾平稳收束 */
  进入: [0, 0, 0.3, 1] as const,
  /** 元素离开：加速离场 */
  离开: [0.2, 0, 1, 0.9] as const,
} as const;

/** 位移距离（px）。统一到 4 / 8 两个档，不要出现 6、10、14 这些值 */
export const 位移 = {
  /** 小元素（弹出、提示条） */
  小: 4,
  /** 大块内容（页面、模态） */
  大: 8,
} as const;

/** 导航指示器的有界滑移，不使用无固定收束时长的弹簧。 */
export const 导航过渡 = { duration: 时长.view, ease: 缓动.标准 } as const;

/* ───────────────────────── 常用变体 ───────────────────────── */

/**
 * 大块内容淡入上浮：整页切换、模块首次渲染。
 *
 * ⚠ 只有 opacity + translateY，没有 scale。
 * 大块内容做缩放会让文字在动画期间重新排版（哪怕只缩 2%），
 * 表现是「文字先糊一下再清晰」——比不做动画更差。
 */
export const 淡入上浮 = {
  initial: { opacity: 0, y: 位移.大 },
  animate: { opacity: 1, y: 0 },
  exit: { opacity: 0, y: 位移.小 },
  transition: { duration: 时长.base, ease: 缓动.进入 },
};

/**
 * 纯淡入：只换内容、不做位移。
 *
 * 用于「静止的外框里换内容」——例如侧栏在「模块」与「设置分区」
 * 之间切换。外框不动、内容淡入，视觉上才是「换了一页」；
 * 加了位移会像整块界面在抖。
 */
export const 淡入 = {
  initial: { opacity: 0 },
  animate: { opacity: 1 },
  exit: { opacity: 0 },
  transition: { duration: 时长.fast, ease: 缓动.标准 },
};

/**
 * 模态弹出。
 *
 * 0.97 → 1 的缩放配合淡入与短距离位移。
 * 再小（0.98）肉眼看不出「它出现了」，再大（0.9）会像从远处飞过来，
 * 对一个工具软件过于戏剧化。
 */
export const 弹出 = {
  initial: { opacity: 0, scale: 0.97, y: 位移.小 },
  animate: { opacity: 1, scale: 1, y: 0 },
  exit: { opacity: 0, scale: 0.985, y: 位移.小 },
  transition: { duration: 时长.base, ease: 缓动.进入 },
};

/**
 * 遮罩淡入。比模态本体**更慢一点点**、且只做透明度。
 *
 * 遮罩跟着缩放会露出窗口边缘的桌面，这在无边框透明窗口里非常明显
 * （见 styles.css：body 是 transparent 的，窗口圆角外就是桌面）。
 */
export const 遮罩 = {
  initial: { opacity: 0 },
  animate: { opacity: 1 },
  exit: { opacity: 0 },
  transition: { duration: 时长.base, ease: 缓动.标准 },
};

/**
 * 提示条从右下滑入。
 *
 * 位移方向与它出现的位置一致（右下角 → 从右往左），
 * 这样「它从哪来」与「它在哪」对得上，用户不会觉得它凭空冒出来。
 */
export const 滑入提示 = {
  initial: { opacity: 0, x: 位移.大 },
  animate: { opacity: 1, x: 0 },
  exit: { opacity: 0, x: 位移.小, transition: { duration: 时长.fast, ease: 缓动.离开 } },
  transition: { duration: 时长.base, ease: 缓动.进入 },
};

/**
 * 高度展开/收起（折叠区）。
 *
 * ⚠ `overflow: hidden` 必须由调用方挂上，motion 只负责 height 过渡。
 * 没有它的话内容会在动画过程中溢出到外面，看起来像「文字炸出来了」。
 */
export const 展开 = {
  initial: { height: 0, opacity: 0 },
  animate: { height: "auto", opacity: 1 },
  exit: { height: 0, opacity: 0 },
  transition: { duration: 时长.base, ease: 缓动.标准 },
};

/**
 * 列表项进入（用于表格行）。
 *
 * ⚠ 这个变体**故意没有 exit**：表格行在筛选时会整批消失，
 * 让几百行逐个播放退出动画既慢又晃眼，直接消失反而更清楚。
 * 只有「进入」值得做动画——它表达「这一行是新的」。
 */
export const 行进入 = {
  initial: { opacity: 0 },
  animate: { opacity: 1 },
  transition: { duration: 时长.fast, ease: 缓动.标准 },
};

/* ───────────────────────── 减少动效 ───────────────────────── */

/**
 * 系统开启「减少动效」时应当使用的替代变体。
 *
 * ⚠ 为什么不是「什么都不做」而是「只保留淡入」：
 * 完全取消所有变化，会让界面在切换时**瞬间跳变**——对前庭敏感的用户
 * 来说，瞬间变化同样不适，甚至更难受。保留一个短促的淡入，
 * 变化仍然被感知，但没有位移与缩放。
 *
 * motion 的 `MotionConfig reducedMotion="user"` 会自动处理 transform，
 * 但那是有损的（它把 transform 全部去掉，可能让元素停在错误位置）。
 * 显式换成这套变体更可控。
 */
export const 减少_淡入上浮 = {
  ...淡入,
  initial: { opacity: 0 },
  exit: { opacity: 0 },
};

export const 减少_弹出 = {
  ...淡入,
  initial: { opacity: 0 },
  exit: { opacity: 0 },
};

/**
 * 按「是否减少动效」挑一组变体。
 *
 * 用法：
 * ```tsx
 * const 变体 = 选变体(reduceMotion, 弹出, 减少_弹出);
 * <motion.div initial={变体.initial} animate={变体.animate} ... />
 * ```
 * ⚠ 不要在组件里写 `reduce ? {...} : {...}` 三元——那样每组都要写两遍，
 * 且容易只改一处忘另一处。
 *
 * ⚠ 返回类型是**联合**而不是单一类型：正常变体与精简变体的字段形状本来就
 * 不同（精简版没有 scale / y）。强行统一成同一类型反而要写一堆可选字段，
 * 调用方读起来更糊涂。两边的 `initial/animate/exit/transition` 键都在，
 * 所以按联合访问这些键是安全的。
 */
export function 选变体<N, R>(减少: boolean, 正常: N, 精简: R): N | R {
  return 减少 ? 精简 : 正常;
}
