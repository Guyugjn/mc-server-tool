import { describe, expect, it } from "vitest";

import {
  FLOWS,
  blockReason,
  canGenerate,
  isCompleteScanFor,
  currentStepIndex,
  flowProgress,
  isStepDone,
  nextStep,
  stepStates,
  suggestedNext,
  type FlowInput,
} from "./flow";

/** 一份「什么都没做」的输入。每个测试只改自己关心的字段。 */
function blank(over: Partial<FlowInput> = {}): FlowInput {
  return {
    selectedDir: "",
    scanning: false,
    hasResult: false,
    unresolved: 0,
    hasInstance: false,
    hasJava: false,
    hasOutDir: false,
    hasBuildResult: false,
    acceptUnresolved: false,
    ...over,
  };
}

describe("流程定义：两个功能各自一条线", () => {
  it("分类模组是三步：选目录 → 扫描 → 处理待确认", () => {
    expect(FLOWS.classify.steps.map((s) => s.id)).toEqual([
      "pick",
      "scan",
      "review",
    ]);
  });

  it("生成服务端是五步，且**自己就带分类**", () => {
    // 这是用户明确要求的：生成服务端这条线里也要分类，
    // 而不是「先去别的页面分类好再回来」
    expect(FLOWS.build.steps.map((s) => s.id)).toEqual([
      "instance",
      "classify",
      "java",
      "options",
      "generate",
    ]);
  });

  it("两条线的步骤不共享模块依赖：分类全部在 classify 模块", () => {
    expect(FLOWS.classify.steps.every((s) => s.module === "classify")).toBe(true);
  });

  it("生成服务端的每一步都在 build 模块内完成", () => {
    // 用户不该为了生成服务端而在模块之间来回跳
    expect(FLOWS.build.steps.every((s) => s.module === "build")).toBe(true);
  });
});

describe("步骤状态：线性推进", () => {
  it("什么都没做时，只有第一步是当前", () => {
    expect(stepStates("classify", blank())).toEqual([
      "current",
      "pending",
      "pending",
    ]);
  });

  it("选了目录之后，当前步推进到扫描", () => {
    expect(stepStates("classify", blank({ selectedDir: "D:/mc/mods" }))).toEqual([
      "done",
      "current",
      "pending",
    ]);
  });

  it("扫完但还有待确认时，停在处理待确认这一步", () => {
    const s = stepStates(
      "classify",
      blank({ selectedDir: "D:/mc/mods", hasResult: true, unresolved: 3 }),
    );
    expect(s).toEqual(["done", "done", "current"]);
  });

  it("待确认清零后整条线完成", () => {
    const s = stepStates(
      "classify",
      blank({ selectedDir: "D:/mc/mods", hasResult: true, unresolved: 0 }),
    );
    expect(s).toEqual(["done", "done", "done"]);
  });

  it("扫描进行中不算扫完", () => {
    const input = blank({ selectedDir: "D:/mc/mods", hasResult: true, scanning: true });
    expect(isStepDone("classify", "scan", input)).toBe(false);
    // 扫描中也不该把「处理待确认」提前标成当前——第 2 步还没做完
    expect(stepStates("classify", input)).toEqual(["done", "current", "pending"]);
  });

  it("跳过中间一步是不可能的：前面没做完时后面不会变当前", () => {
    // 只选了 Java 但没选实例 —— 这是「乱序操作」的典型
    const s = stepStates("build", blank({ hasJava: true }));
    expect(s[0]).toBe("current");
    // ⚠ 第 3 步（java）的条件其实满足了，但**线性流程里不算完成**：
    // 前缀没走到那儿，它只能显示「待开始」，否则用户以为已经过了那一关
    expect(s[2]).toBe("pending");
  });

  it("乱序操作不会让进度条虚高（前缀判定）", () => {
    // 只选了 Java 与输出目录，前两步都没做
    const input = blank({ hasJava: true, hasOutDir: true });
    expect(flowProgress("build", input)).toEqual({ done: 0, total: 5 });
    // 逐项判定的旧实现会算成 2/5，而用户实际卡在第 1 步——数字自相矛盾
    expect(currentStepIndex("build", input)).toBe(0);
  });
});

describe("生成服务端：分类步骤的判据与分类模组不同", () => {
  it("只要扫过就能进下一步，不要求待确认清零", () => {
    const input = blank({
      hasInstance: true,
      hasResult: true,
      unresolved: 5,
    });
    expect(isStepDone("build", "classify", input)).toBe(true);
  });

  it("但没扫过就走不过去", () => {
    const input = blank({ hasInstance: true, hasResult: false });
    expect(isStepDone("build", "classify", input)).toBe(false);
    expect(currentStepIndex("build", input)).toBe(1);
  });

  it("分类模组那条线要求待确认清零，生成服务端不要求 —— 这是刻意的差异", () => {
    const input = blank({ hasResult: true, unresolved: 2 });
    // 功能一的终点是「结论本身」，所以必须处理干净
    expect(isStepDone("classify", "review", input)).toBe(false);
    // 功能二的终点是「能开服」，有逃生舱
    expect(isStepDone("build", "classify", input)).toBe(true);
  });
});

describe("生成前的待确认逃生舱", () => {
  it("没有待确认项时可以直接生成", () => {
    expect(canGenerate(blank({ hasResult: true, unresolved: 0 }))).toBe(true);
  });

  it("有待确认项且未确认时不能生成", () => {
    expect(canGenerate(blank({ unresolved: 4, acceptUnresolved: false }))).toBe(false);
  });

  it("明确确认忽略后可以生成", () => {
    expect(canGenerate(blank({ hasResult: true, unresolved: 4, acceptUnresolved: true }))).toBe(true);
  });
});

describe("完整分类结果复用", () => {
  const result = {
    directory: "D:/实例/mods",
    profiles: [{ id: "示例模组" }],
    cancelled: false,
  } as import("./types").ScanResult;

  it("同目录的完整非空结果可以复用，分隔符与尾斜杠不影响", () => {
    expect(isCompleteScanFor(result, "D:\\实例\\mods\\")).toBe(true);
  });

  it("不能复用其它目录、空目录或大小写不同的目录", () => {
    expect(isCompleteScanFor(result, "D:/另一个实例/mods")).toBe(false);
    expect(isCompleteScanFor(result, "")).toBe(false);
    expect(isCompleteScanFor(result, "d:/实例/mods")).toBe(false);
  });

  it("取消后的部分结果和空扫描都不是可生成结果", () => {
    expect(isCompleteScanFor({ ...result, cancelled: true }, result.directory)).toBe(false);
    expect(isCompleteScanFor({ ...result, profiles: [] }, result.directory)).toBe(false);
    expect(isCompleteScanFor(null, result.directory)).toBe(false);
  });

  it("没有完整结果时，待确认计数为零或接受风险都不能放行", () => {
    expect(canGenerate(blank())).toBe(false);
    expect(canGenerate(blank({ acceptUnresolved: true }))).toBe(false);
  });

  it("重扫过程中旧结果不能放行", () => {
    expect(canGenerate(blank({ hasResult: true, scanning: true, acceptUnresolved: true }))).toBe(false);
  });
});

describe("进度与下一步", () => {
  it("进度按已完成步数算", () => {
    expect(flowProgress("classify", blank())).toEqual({ done: 0, total: 3 });
    // 选了目录 + 扫完 + 待确认清零，三步都完成
    expect(
      flowProgress("classify", blank({ selectedDir: "D:/m", hasResult: true })),
    ).toEqual({ done: 3, total: 3 });
    // 只选了目录
    expect(flowProgress("classify", blank({ selectedDir: "D:/m" }))).toEqual({
      done: 1,
      total: 3,
    });
    expect(flowProgress("build", blank())).toEqual({ done: 0, total: 5 });
  });

  it("当前步没做完时，下一步就是当前步本身（按钮说「继续」）", () => {
    const step = nextStep("classify", blank());
    expect(step?.id).toBe("pick");
  });

  it("全部做完后没有下一步", () => {
    const done = blank({
      hasInstance: true,
      hasResult: true,
      hasJava: true,
      hasOutDir: true,
      hasBuildResult: true,
    });
    expect(nextStep("build", done)).toBeNull();
  });

  it("suggestedNext 不跨功能跳转：功能一做完也不会把人推到功能二", () => {
    // 用户可能只想分类、导出报告就结束
    const classifyDone = blank({
      selectedDir: "D:/m",
      hasResult: true,
      unresolved: 0,
    });
    expect(suggestedNext("classify", classifyDone)).toBeNull();
  });
});

describe("导航软锁：只在真进不去时给原因", () => {
  it("设置永远可进", () => {
    for (const m of ["settings"] as const) {
      expect(blockReason(m, blank())).toBeNull();
    }
  });

  it("两个功能各自独立：没做过分类也能进生成服务端", () => {
    // 这是「两个功能」的直接体现。若这里返回原因，
    // 就等于把功能二做成了功能一的下游——用户明确否掉了这个模型。
    expect(blockReason("build", blank())).toBeNull();
    expect(blockReason("classify", blank())).toBeNull();
  });
});
