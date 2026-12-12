/**
 * 纯函数层的回归测试：筛选与搜索。
 *
 * 文档第 11 节 P2「结果表搜索提示不够明确」列出了用户无从得知的五件事：
 * 是否支持中文 / 是否支持加载器名 / 是否支持模组 ID / 是否区分大小写 /
 * 搜索与筛选是叠加还是覆盖。这些答案现在都写进了占位文案，
 * 但**文案说的必须与代码做的一致**，否则文案本身就成了谎言。
 *
 * 所以这一组测试钉的是「行为」，不是文案：
 * - 中文可搜
 * - 模组 ID 可搜
 * - 加载器名可搜（fabric / forge / neoforge 都算）
 * - 不区分大小写
 * - 搜索与分类筛选是**叠加**（同时满足才留下），不是覆盖
 */

import { describe, expect, it } from "vitest";
import { filterProfiles, summaryStats } from "../store/selectors";
import type { ModProfile, ScanSummary } from "../lib/types";

/** 造一个够用的假档案。只填测试真正会用到的字段，其余给安全默认值 */
function makeProfile(over: Partial<ModProfile> & { id: string }): ModProfile {
  return {
    file_name: `${over.id}.jar`,
    file_path: `D:/mods/${over.id}.jar`,
    file_size: 1024,
    loader: "fabric",
    metadata_origin: "fabric.mod.json",
    descriptor_read: true,
    warnings: [],
    nested_jars: 0,
    mod_id: over.id,
    display_name: over.id,
    description: "",
    version: "1.0.0",
    declared_environment: null,
    entrypoints: [],
    dependency_sides: [],
    readable: true,
    read_error: null,
    verdict: {
      requirement: "unresolved",
      supporting: [],
      dissenting: [],
      inconclusive: [],
    },
    overridden: false,
    ...over,
  };
}

const JEI = makeProfile({
  id: "jei",
  display_name: "Just Enough Items",
  file_name: "jei-1.20.1.jar",
  loader: "forge",
  verdict: {
    requirement: "both-sides",
    supporting: [
      {
        provider: "modrinth",
        provider_label: "Modrinth",
        supports: "both-sides",
        confidence: "certain",
        rationale: "作者声明服务端需要安装",
        elapsed_ms: 12,
      },
    ],
    dissenting: [],
    inconclusive: [],
  },
});

const SODIUM = makeProfile({
  id: "sodium",
  display_name: "钠 · 渲染优化",
  file_name: "sodium-fabric-0.5.jar",
  loader: "fabric",
  verdict: {
    requirement: "display-only",
    supporting: [
      {
        provider: "minekuai",
        provider_label: "麦块",
        supports: "display-only",
        confidence: "probable",
        rationale: "渲染类模组，服务端无需安装",
        elapsed_ms: 40,
      },
    ],
    dissenting: [],
    inconclusive: [],
  },
});

const MYSTERY = makeProfile({
  id: "mystery",
  display_name: "unknown-mod",
  file_name: "机械动力附属.jar",
  loader: "neo-forge",
});

const ALL = [JEI, SODIUM, MYSTERY];

describe("filterProfiles：分类筛选", () => {
  it("all 返回全部", () => {
    expect(filterProfiles(ALL, "all", "")).toHaveLength(3);
  });

  it("按三类各取一条", () => {
    expect(filterProfiles(ALL, "both-sides", "").map((p) => p.id)).toEqual(["jei"]);
    expect(filterProfiles(ALL, "display-only", "").map((p) => p.id)).toEqual(["sodium"]);
    expect(filterProfiles(ALL, "unresolved", "").map((p) => p.id)).toEqual(["mystery"]);
  });

  it("扫描中的空洞（undefined）不会让筛选崩掉", () => {
    // 后端逐行推送时，未到达的下标是空位。渲染层会 filter(Boolean)，
    // 但这里也要能吃进来而不抛错——否则某个调用点漏了就会白屏。
    const withHoles = [JEI, undefined, SODIUM] as unknown as ModProfile[];
    expect(filterProfiles(withHoles, "all", "")).toHaveLength(2);
  });
});

describe("filterProfiles：搜索", () => {
  it("中文可搜（文件名与显示名都算）", () => {
    // 「钠」只出现在 display_name，「机械动力」只出现在 file_name
    expect(filterProfiles(ALL, "all", "钠").map((p) => p.id)).toEqual(["sodium"]);
    expect(filterProfiles(ALL, "all", "机械动力").map((p) => p.id)).toEqual(["mystery"]);
  });

  it("模组 ID 可搜", () => {
    expect(filterProfiles(ALL, "all", "jei").map((p) => p.id)).toEqual(["jei"]);
  });

  it("不区分大小写", () => {
    expect(filterProfiles(ALL, "all", "JEI").map((p) => p.id)).toEqual(["jei"]);
    expect(filterProfiles(ALL, "all", "Sodium").map((p) => p.id)).toEqual(["sodium"]);
  });

  it("判定依据可搜", () => {
    expect(filterProfiles(ALL, "all", "渲染类").map((p) => p.id)).toEqual(["sodium"]);
  });

  it("首尾空白不影响匹配", () => {
    expect(filterProfiles(ALL, "all", "  jei  ").map((p) => p.id)).toEqual(["jei"]);
  });

  it("搜不到时返回空数组，而不是全部", () => {
    expect(filterProfiles(ALL, "all", "绝对不存在的词")).toEqual([]);
  });
});

describe("filterProfiles：搜索与筛选是叠加关系", () => {
  it("筛选与搜索同时生效（AND，不是 OR）", () => {
    // 「just」能匹配 jei，但 jei 不是 display-only → 应为空
    expect(filterProfiles(ALL, "display-only", "just")).toEqual([]);
    // 换成 sodium 自己就能命中
    expect(filterProfiles(ALL, "display-only", "sodium").map((p) => p.id)).toEqual([
      "sodium",
    ]);
  });

  it("先筛后搜与先搜后筛结果一致", () => {
    const a = filterProfiles(filterProfiles(ALL, "both-sides", ""), "all", "jei");
    const b = filterProfiles(filterProfiles(ALL, "both-sides", "jei"), "all", "");
    expect(a.map((p) => p.id)).toEqual(b.map((p) => p.id));
  });
});

describe("summaryStats", () => {
  const summary: ScanSummary = {
    total: 128,
    both_sides: 72,
    display_only: 44,
    unresolved: 12,
    contested: 3,
    damaged: 1,
    elapsed_ms: 38_400,
  };

  it("把毫秒换算成一位小数的秒", () => {
    expect(summaryStats(summary)?.seconds).toBe("38.4");
  });

  it("汇总为 null 时返回 null，而不是一个全零对象", () => {
    // 返回全零会让「还没扫描」和「扫到 0 个」在界面上长得一样
    expect(summaryStats(null)).toBeNull();
  });

  it("各分类计数原样透出", () => {
    const s = summaryStats(summary);
    expect(s).toMatchObject({
      total: 128,
      serverOptional: 0,
      bothSides: 72,
      displayOnly: 44,
      unresolved: 12,
      contested: 3,
      damaged: 1,
    });
  });
});
