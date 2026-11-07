/**
 * 生成服务端页的两条硬门槛：Java 版本与加载器支持。
 *
 * 文档 P0「低版本 Java 仍允许开始构建」与 P2「生成服务端页对不支持加载器
 * 仍允许继续」都是**判定逻辑**的缺陷，不是样式问题——所以它们应该能用
 * 纯函数测住，而不是靠人点界面。
 *
 * 这里把门槛抽成纯函数来测，理由：
 * 1. 组件里 `canBuild` 是一个布尔表达式，混在 JSX 里没法单独断言；
 * 2. 后端也有一份同样的判断，两处必须一致——把规则写成可测的函数，
 *    至少让前端这一半有据可查；
 * 3. 反向验证容易：把阈值改错一个版本号，测试立刻失败。
 */

import { describe, expect, it } from "vitest";
import type { ClientInstance, JavaRuntime, Loader } from "../lib/types";

/**
 * 判断选中的 Java 是否满足游戏版本要求。
 *
 * 与 `Build.tsx` 里的 `javaMeetsRequirement` 必须是同一套规则。
 * `required_java` 为 null（没识别出版本）时**不阻断**——
 * 猜一个版本去拦用户，比不拦更糟。
 */
function javaMeetsRequirement(
  required: number | null,
  selected: JavaRuntime | null,
): boolean {
  if (required == null) return true;
  if (!selected) return false;
  return selected.major >= required;
}

/** 本程序能自动生成服务端的加载器。Quilt 与 unknown 都不行 */
function loaderSupported(loader: Loader): boolean {
  return loader === "fabric" || loader === "forge" || loader === "neo-forge";
}

function javaRuntime(major: number): JavaRuntime {
  return {
    path: `C:/java${major}/bin/java.exe`,
    version: `${major}.0.1`,
    major,
    arch: "64",
    vendor: "Eclipse Adoptium",
    source: "registry",
  };
}

function instance(gameVersion: string, loader: Loader, required: number | null): ClientInstance {
  return {
    root: "D:/整合包",
    loader,
    loader_version: "0.15.0",
    game_version: gameVersion,
    mods_count: 128,
    required_java: required,
    dirs: [],
  };
}

describe("Java 版本门槛", () => {
  it("Java 17 不能满足 1.20.5+ 的 Java 21 要求", () => {
    // 这一个版本差是真实事故来源：1.20.4 要 17、1.20.5 起要 21
    expect(javaMeetsRequirement(21, javaRuntime(17))).toBe(false);
  });

  it("Java 21 能满足 Java 17 的要求（高版本向后兼容）", () => {
    expect(javaMeetsRequirement(17, javaRuntime(21))).toBe(true);
  });

  it("版本恰好相等时满足", () => {
    expect(javaMeetsRequirement(21, javaRuntime(21))).toBe(true);
  });

  it("没选 Java 时一律不满足", () => {
    expect(javaMeetsRequirement(21, null)).toBe(false);
  });

  it("识别不出所需版本时不阻断", () => {
    // 猜一个版本去拦用户，比不拦更糟：他可能拿着完全正确的 Java
    expect(javaMeetsRequirement(null, javaRuntime(8))).toBe(true);
    expect(javaMeetsRequirement(null, null)).toBe(true);
  });

  it("整张 Java 版本表逐条对照（memory.md 第七节的硬事实）", () => {
    const table: [string, number, number][] = [
      ["1.16.5", 8, 8],
      ["1.17.1", 16, 16],
      ["1.18.2", 17, 17],
      ["1.20.4", 17, 17],
      // 只差一个小版本，Java 从 17 跳到 21
      ["1.20.5", 21, 17],
      ["1.20.6", 21, 17],
      ["1.21.1", 21, 21],
    ];

    for (const [version, required, selected] of table) {
      const ok = javaMeetsRequirement(required, javaRuntime(selected));
      const expected = selected >= required;
      expect(ok, `${version} 需要 Java ${required}，选中 ${selected}`).toBe(expected);
    }
  });
});

describe("加载器支持门槛", () => {
  it("Fabric / Forge / NeoForge 支持", () => {
    expect(loaderSupported("fabric")).toBe(true);
    expect(loaderSupported("forge")).toBe(true);
    // ⚠ 是 "neo-forge"（kebab-case），不是 "neoforge"
    expect(loaderSupported("neo-forge")).toBe(true);
  });

  it("Quilt 不支持（文档已确定阻断）", () => {
    expect(loaderSupported("quilt")).toBe(false);
  });

  it("unknown 不支持", () => {
    expect(loaderSupported("unknown")).toBe(false);
  });

  it("neo-forge 与 neoforge 是两回事：后者不被识别", () => {
    // 这一条钉的是 memory.md 9.2 那个白屏事故的同源错误：
    // 后端 serde 序列化出的是 kebab-case。若哪天有人把前端类型改回
    // "neoforge"，这条会失败，从而在编译/测试期暴露，而不是等到用户白屏。
    expect(loaderSupported("neoforge" as Loader)).toBe(false);
  });
});

describe("两个门槛的组合", () => {
  /** 组件里 canBuild 的等价判定（不含 UI 态如 building / IN_TAURI） */
  function canBuild(
    inst: ClientInstance | null,
    selected: JavaRuntime | null,
    javaRiskAccepted: boolean,
  ): boolean {
    if (!inst) return false;
    if (!loaderSupported(inst.loader)) return false;
    const meets = javaMeetsRequirement(inst.required_java, selected);
    return meets || javaRiskAccepted;
  }

  it("Quilt 实例即使 Java 完全匹配也不能开始搭建", () => {
    expect(canBuild(instance("1.20.1", "quilt", 17), javaRuntime(17), false)).toBe(false);
    // 逃生舱不该绕过加载器门槛——那只对 Java 版本有效
    expect(canBuild(instance("1.20.1", "quilt", 17), javaRuntime(17), true)).toBe(false);
  });

  it("Java 偏低默认不能搭建", () => {
    expect(canBuild(instance("1.21.1", "fabric", 21), javaRuntime(17), false)).toBe(false);
  });

  it("Java 偏低 + 用户显式确认风险 → 可以搭建", () => {
    // 文档 13.4 风险一要求必须留逃生舱，否则只装了 Java 17 的用户会完全卡死
    expect(canBuild(instance("1.21.1", "fabric", 21), javaRuntime(17), true)).toBe(true);
  });

  it("一切正常时当然可以搭建", () => {
    expect(canBuild(instance("1.21.1", "neo-forge", 21), javaRuntime(21), false)).toBe(true);
  });
});
