/**
 * 流程推进的纯逻辑。
 *
 * 这个模块只回答四个问题，不碰任何 IO、不引 React：
 *
 *   1. 现在走到第几步了？
 *   2. 这一步做完了没有？
 *   3. 下一步是哪一个？
 *   4. 能不能进某一步？不能的话缺什么？
 *
 * 单独抽出来的理由和 `triage-core` 那层一样：**这些是判定，必须能被测试逐个断言**。
 * 塞进组件里就只能靠点击去试，而「第几步」这种东西一旦算错，
 * 用户看到的是一个永远停在 1/4 的进度条——比没有进度条更糟。
 *
 * ── 两个独立功能，各自一条线 ──
 *
 * 用户明确的划分：
 *
 *   功能一「分类模组」：**只**分类，不生成服务端。
 *       选 mods 目录 → 扫描 → 看结果（可导出、可复制到目录）
 *
 *   功能二「生成服务端」：**内部也做分类**，但最终产出服务端。
 *       选客户端实例 → 分类 → 选 Java → 配选项 → 生成
 *
 * ⚠ 两者**不是上下游关系**，是两条各自完整的线。区别在于终点：
 * 功能一停在「知道每个模组属于哪一侧」，功能二继续走到「产出一个能开服的目录」。
 *
 * 实现上它们共享同一份扫描结果（`store` 里只有一份 `result` / `live`）——
 * 扫描几百个模组要几分钟，重扫一次纯属浪费。但这属于**缓存复用**，
 * 不是流程依赖：功能二的「分类」步骤有自己的完成判据，
 * 不依赖用户是否先走过功能一。
 */

import type { Module } from "../store/app";
import type { ScanResult } from "./types";

/** 只复用同一目录中完整且非空的分类，取消后的部分结果不能用于生成。 */
export function isCompleteScanFor(result: ScanResult | null, directory: string): boolean {
  const normalize = (path: string) => path.trim().replace(/\\/g, "/").replace(/\/+$/, "");
  return Boolean(
    result &&
      !result.cancelled &&
      result.profiles.length > 0 &&
      directory.trim() &&
      normalize(result.directory) === normalize(directory),
  );
}

/** 两个功能各自的流程标识。 */
export type FlowId = "classify" | "build";

/** 一个流程里的一步。 */
export interface FlowStep {
  /** 稳定标识，用于测试与埋点，不显示给用户 */
  id: string;
  /** 这一步对应的模块（点「下一步」时跳到这里） */
  module: Module;
  /** 分类模块内还要切二级标签时用 */
  classifyTab?: "results" | "output";
}

/** 流程定义。数组顺序就是线性顺序。 */
export const FLOWS: Record<FlowId, { label: string; steps: FlowStep[] }> = {
  classify: {
    label: "分类模组",
    steps: [
      { id: "pick", module: "classify", classifyTab: "results" },
      { id: "scan", module: "classify", classifyTab: "results" },
      { id: "review", module: "classify", classifyTab: "results" },
    ],
  },
  build: {
    label: "生成服务端",
    steps: [
      { id: "instance", module: "build" },
      // ⚠ 功能二**自己**就有分类这一步。它不是「从功能一取结果」，
      // 而是这条线里必须走完的一环——没有分类就生成，会得到一个
      // 不含任何模组的空服务端，而界面上看不出来。
      { id: "classify", module: "build" },
      { id: "java", module: "build" },
      { id: "options", module: "build" },
      { id: "generate", module: "build" },
    ],
  },
};

/**
 * 判断每一步「做完了没有」所需的全部输入。
 *
 * 显式列出而不是直接传整个 store：这样测试里造一份最小输入就能断言，
 * 不必去构造一个完整的 AppState。
 */
export interface FlowInput {
  /** 已选的 mods 目录（空串表示还没选） */
  selectedDir: string;
  /** 是否正在扫描 */
  scanning: boolean;
  /** 是否已有扫描结果（本次会话或恢复的上次结果） */
  hasResult: boolean;
  /** 待确认的条目数 */
  unresolved: number;
  /** 是否已选客户端实例 */
  hasInstance: boolean;
  /** 是否已选 Java */
  hasJava: boolean;
  /** 输出目录是否已填 */
  hasOutDir: boolean;
  /** 是否已经生成过服务端 */
  hasBuildResult: boolean;
  /** 用户是否已明确「忽略待确认项继续生成」 */
  acceptUnresolved: boolean;
}

/** 单步状态。 */
export type StepState = "done" | "current" | "pending";

/**
 * 某一步是否已经做完（**不考虑前置**）。
 *
 * 只回答「这一步自己的条件满足了没有」。要问「在线性流程里算不算完成」，
 * 用 `stepStates` / `flowProgress`——它们会额外要求前面的步骤都已完成。
 */
export function isStepDone(flow: FlowId, stepId: string, input: FlowInput): boolean {
  if (flow === "classify") {
    switch (stepId) {
      case "pick":
        return input.selectedDir.trim().length > 0;
      case "scan":
        return input.hasResult && !input.scanning;
      case "review":
        return input.hasResult && !input.scanning && input.unresolved === 0;
      default:
        return false;
    }
  }

  switch (stepId) {
    case "instance":
      return input.hasInstance;
    case "classify":
      return input.hasResult && !input.scanning;
    case "java":
      return input.hasJava;
    case "options":
      return input.hasOutDir;
    case "generate":
      return input.hasBuildResult;
    default:
      return false;
  }
}

/**
 * 在线性流程里，每一步「算不算完成」——**必须是前缀**。
 *
 * ⚠ 这是本模块最容易写错的地方，也是线性流程的核心。
 *
 * 不能直接用 `isStepDone` 的逐项结果：用户可能乱序操作（先选了 Java
 * 才去选实例，或者上次会话留下了某个字段），那时第 3 步的条件明明满足，
 * 但第 1 步没做。逐项判定会给出 `[current, pending, done, ...]`：
 *
 *   · 进度条显示「已完成 1/5」，实际卡在第 1 步——数字自相矛盾；
 *   · 步骤卡片给第 3 步画上对勾，用户会以为自己已经过了那一关。
 *
 * 所以从第一步往后扫，**遇到第一个没满足的就截断**，后面的全部不算完成。
 * 这样「已完成 N 步」永远等于「前 N 步都做完了」，进度条才有意义。
 */
export function completedPrefix(flow: FlowId, input: FlowInput): number {
  let n = 0;
  for (const s of FLOWS[flow].steps) {
    if (!isStepDone(flow, s.id, input)) break;
    n += 1;
  }
  return n;
}

/**
 * 算出一个流程里每一步的状态。
 *
 * 规则只有两条：
 * 1. 前 `completedPrefix` 步是 `done`；
 * 2. 紧接的那一步是 `current`，其余是 `pending`。
 *
 * ⚠ 这里**不做**「跳过」：一步没做完，后面的步骤不会自动变成 current。
 * 线性流程的全部意义就在于此。
 */
export function stepStates(flow: FlowId, input: FlowInput): StepState[] {
  const done = completedPrefix(flow, input);
  return FLOWS[flow].steps.map((_, i) => {
    if (i < done) return "done";
    if (i === done) return "current";
    return "pending";
  });
}

/** 当前应该在哪一步（第一个没做完的）。全部做完时返回最后一步的下标。 */
export function currentStepIndex(flow: FlowId, input: FlowInput): number {
  const n = completedPrefix(flow, input);
  return Math.min(n, FLOWS[flow].steps.length - 1);
}

/** 已完成步数 / 总步数，用于「2/3」这种进度显示。 */
export function flowProgress(flow: FlowId, input: FlowInput): { done: number; total: number } {
  return { done: completedPrefix(flow, input), total: FLOWS[flow].steps.length };
}

/** 下一步是哪一步；已经是最后一步时返回 null。 */
export function nextStep(flow: FlowId, input: FlowInput): FlowStep | null {
  const i = currentStepIndex(flow, input);
  const steps = FLOWS[flow].steps;
  // 当前步还没做完时，「下一步」就是当前步本身——按钮文案会是「继续」，
  // 而不是把人推到一个还进不去的页面
  if (!isStepDone(flow, steps[i]!.id, input)) return steps[i]!;
  return steps[i + 1] ?? null;
}

/**
 * 生成服务端前是否还有未处理的待确认项。
 *
 * 返回 `true` 表示「可以生成」：
 * - 没有待确认项，或
 * - 用户已明确勾选「忽略这 N 个待确认项」。
 *
 * ⚠ 这个逃生舱是必要的。待确认项来自「所有数据源都没给出结论」，
 * 有些模组永远查不清；没有出口的话，这类整合包就**永远**生成不了服务端，
 * 而用户其实只想先跑起来。做法与项目已有的 `accept_java_risk` 一致：
 * 不阻止，但要求明确确认，并把后果写在旁边。
 */
export function canGenerate(input: FlowInput): boolean {
  return input.hasResult && !input.scanning && (input.unresolved === 0 || input.acceptUnresolved);
}

/**
 * 能否进入某个模块，以及不能时的原因。
 *
 * 用户选的是**软锁**：置灰 + 说明原因 + 提供跳转，不把人卡死。
 * 所以这里只负责给出「能不能」和「缺什么」，**不负责禁止**——
 * 界面拿它来置灰与提示，但用户仍然可以点过去看。
 *
 * 返回 `null` 表示可以进。
 *
 * ⚠ 当前实现**对所有模块都返回 null**，因为用户把功能拆成两条
 * 各自独立的线之后，导航层已经不存在「进不去」的情况：
 *
 *   · 分类模组自己从头开始，没有前置；
 *   · 生成服务端自己第一步就是选实例，缺什么由页内的步骤卡说明；
 *   · 设置本来就不该拦。
 *
 * 参数保留是因为**页内仍需要这个判断**（比如「开始生成」按钮该不该置灰），
 * 那时会由 `canGenerate` 之类的页内判据接管。留着签名，
 * 将来要加导航层的拦截不必再改所有调用点。
 */
export function blockReason(target: Module, _input: FlowInput): string | null {
  // 设置用于排障。
  if (target === "settings") {
    return null;
  }

  // 分类模组：自己就是一条从头开始的线，没有前置
  if (target === "classify") return null;

  // 生成服务端：**没有跨功能的前置**。不能因为用户没做过功能一，
  // 就不让他进功能二——这是「两个独立功能」的直接体现。
  if (target === "build") return null;

  return null;
}

/**
 * 当前该把用户往哪儿引导。
 *
 * 用于「下一步」按钮：在哪个功能里，就沿着哪个功能往下走；
 * 该功能走完了，才提示「去另一个功能」。
 *
 * ⚠ **不自动跨功能跳转。** 功能一做完不会把用户弹到功能二去——
 * 用户可能只想分类、导出报告就结束。跨功能只做**提示**，不做跳转。
 */
export function suggestedNext(flow: FlowId, input: FlowInput): FlowStep | null {
  return nextStep(flow, input);
}
