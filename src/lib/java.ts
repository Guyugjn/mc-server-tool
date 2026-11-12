/**
 * Minecraft 版本与 Java 主版本的对应关系。
 *
 * 前端推断、中文对照表与后端 required_java_for 共用内嵌生产规则，
 * 不依赖网络、磁盘文件或后端调用。独立契约样本覆盖版本分界与解析边界。
 */
import javaRequirements from "./java-requirements.rules.json";

/** 一条对照记录。 */
export interface JavaRecommendation {
  /** 游戏版本区间，用于展示，如 "1.20.5 及以后" */
  range: string;
  /** 推荐（也是最低要求）的 Java 主版本 */
  major: number;
  /** 该区间的代表性版本，用于测试与提示文案 */
  samples: string[];
}

/**
 * 对照表，**从新到旧**排列（用户更常看新版本）。
 *
 * 只列到 1.8 为止：更早的版本（1.6 及以前）不在本工具的适用范围内，
 * 列出来只会让表格变长而没有决策价值。
 */
export const JAVA_TABLE: JavaRecommendation[] = javaRequirements.rules.map(
  ({ range, major, samples }) => ({ range, major, samples: [...samples] }),
);

/**
 * 解析版本号的前三段。解析不出来返回 null。
 *
 * 只取数字段：`1.21.10-pre1` 取 `1.21.10`，`26.2` 取 `26.2.0`。
 */
export function parseVersion(v: string): [number, number, number] | null {
  const parts = v.trim().split(".");
  if (parts.length < 2) return null;

  const num = (s: string): number => {
    if (!/^\+?\d+$/.test(s)) return Number.NaN;
    const value = Number(s);
    return value <= 0xffff_ffff ? value : Number.NaN;
  };

  const major = num(parts[0]!);
  const minor = num(parts[1]!);
  const patch = parts.length > 2 ? num(parts[2]!.split(/[-+_]/)[0]!) : 0;

  if (Number.isNaN(major) || Number.isNaN(minor)) return null;
  return [major, minor, Number.isNaN(patch) ? 0 : patch];
}

/**
 * 某个游戏版本需要的 Java 主版本。解析不出来返回 null（不猜）。
 *
 * 规则按次版本、补丁版本阈值从新到旧排列；其他主版本使用共享默认要求。
 */
export function requiredJavaFor(gameVersion: string): number | null {
  const parsed = parseVersion(gameVersion);
  if (!parsed) return null;
  const [major, minor, patch] = parsed;

  if (major !== javaRequirements.version_major) return javaRequirements.default_java;

  return javaRequirements.rules.find(({ from }) =>
    minor > from[0]! || (minor === from[0]! && patch >= from[1]!),
  )?.major ?? javaRequirements.default_java;
}

/**
 * 这个 Java 主版本是否满足要求。
 *
 * ⚠ **高于要求是允许的**：用 Java 21 跑 1.20.1 是最常见的做法。
 * 只有低于要求才真的会崩（`UnsupportedClassVersionError`）。
 */
export function javaSatisfies(javaMajor: number, required: number | null): boolean {
  if (required === null) return true;
  return javaMajor >= required;
}

/** 在对照表里找到某个游戏版本对应的那一行；找不到返回 null。 */
export function tableRowFor(gameVersion: string): JavaRecommendation | null {
  const need = requiredJavaFor(gameVersion);
  if (need === null) return null;
  return JAVA_TABLE.find((r) => r.major === need) ?? null;
}
