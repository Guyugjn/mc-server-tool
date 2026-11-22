import { describe, expect, it } from "vitest";
import javaRequirements from "./java-requirements.fixture.json";
import javaRules from "./java-requirements.rules.json";

import {
  JAVA_TABLE,
  javaSatisfies,
  parseVersion,
  requiredJavaFor,
  tableRowFor,
} from "./java";

describe("版本解析", () => {
  it("三段版本正常解析", () => {
    expect(parseVersion("1.20.1")).toEqual([1, 20, 1]);
  });

  it("两段版本补 0", () => {
    expect(parseVersion("26.2")).toEqual([26, 2, 0]);
  });

  it("带预发布后缀只取数字段", () => {
    expect(parseVersion("1.21.10-pre1")).toEqual([1, 21, 10]);
  });

  it("解析不出来返回 null，不猜", () => {
    expect(parseVersion("不知道")).toBeNull();
    expect(parseVersion("")).toBeNull();
  });
});

describe("游戏版本 → 推荐 Java（与后端 required_java_for 对齐）", () => {
  it.each(javaRequirements)("共享契约：$version 需要 Java $required", ({ version, required }) => {
    expect(requiredJavaFor(version)).toBe(required);
  });

  it("1.20.4 与 1.20.5 的分界：只差一个小版本，Java 从 17 跳到 21", () => {
    // 这是最容易写错、后果最严重的一处：
    // 用 17 开 1.20.6 的服，服务端会在启动阶段直接退出
    expect(requiredJavaFor("1.20.4")).toBe(17);
    expect(requiredJavaFor("1.20.5")).toBe(21);
  });

  it("解析不出游戏版本时返回 null，不猜", () => {
    expect(requiredJavaFor("")).toBeNull();
    expect(requiredJavaFor("未知")).toBeNull();
  });
});

describe("Java 是否够用", () => {
  it("等于要求时够用", () => {
    expect(javaSatisfies(21, 21)).toBe(true);
  });

  it("高于要求也够用 —— 用 Java 21 跑 1.20.1 是最常见做法", () => {
    expect(javaSatisfies(21, 17)).toBe(true);
    expect(javaSatisfies(17, 8)).toBe(true);
  });

  it("低于要求不够用", () => {
    expect(javaSatisfies(17, 21)).toBe(false);
    expect(javaSatisfies(8, 17)).toBe(false);
  });

  it("要求未知时一律放行（不猜也不拦）", () => {
    expect(javaSatisfies(8, null)).toBe(true);
  });
});

describe("对照表", () => {
  it("中文展示、主版本与样本直接取自生产规则", () => {
    expect(JAVA_TABLE).toEqual(javaRules.rules.map(({ range, major, samples }) => ({
      range, major, samples,
    })));
    expect(JAVA_TABLE).toEqual([
      { range: "26.1 起（26.x）", major: 25, samples: ["26.2", "26.1.1", "26.1"] },
      { range: "1.20.5 – 1.21.x", major: 21, samples: ["1.21.10", "1.21.1", "1.20.6"] },
      { range: "1.18 – 1.20.4", major: 17, samples: ["1.20.4", "1.19.2", "1.18.2"] },
      { range: "1.17.x", major: 16, samples: ["1.17.1"] },
      { range: "1.8 – 1.16.5", major: 8, samples: ["1.16.5", "1.12.2", "1.8.9"] },
    ]);
  });

  it("生产阈值为有界整数、严格降序且覆盖最早版本", () => {
    const thresholds = javaRules.rules.map(({ from }) => from);
    expect(thresholds.at(-1)).toEqual([1, 0, 0]);
    for (const [index, from] of thresholds.entries()) {
      expect(from).toHaveLength(3);
      for (const value of from) {
        expect(Number.isInteger(value) && value >= 0 && value <= 0xffff_ffff).toBe(true);
      }
      const previous = thresholds[index - 1];
      if (previous) {
        expect(previous[0]! > from[0]! ||
          (previous[0] === from[0] && (previous[1]! > from[1]! ||
            (previous[1] === from[1] && previous[2]! > from[2]!)))).toBe(true);
      }
    }
  });

  it("从新到旧排列", () => {
    const majors = JAVA_TABLE.map((r) => r.major);
    expect(majors).toEqual([...majors].sort((a, b) => b - a));
  });

  it("每条样本版本都能算回它自己那一行的 Java", () => {
    // 表与函数必须自洽，否则界面上「1.20.1 推荐 Java 17」
    // 和列表里的标注会互相矛盾
    for (const row of JAVA_TABLE) {
      for (const v of row.samples) {
        expect(requiredJavaFor(v)).toBe(row.major);
      }
    }
  });

  it("能定位某个游戏版本对应哪一行", () => {
    expect(tableRowFor("1.20.1")?.range).toBe("1.18 – 1.20.4");
    expect(tableRowFor("1.21.10")?.range).toBe("1.20.5 – 1.21.x");
    expect(tableRowFor("26.1")?.major).toBe(25);
    expect(tableRowFor("1.8.9")?.range).toBe("1.8 – 1.16.5");
  });

  it("未知版本定位不到任何一行", () => {
    expect(tableRowFor("未知")).toBeNull();
  });
});
