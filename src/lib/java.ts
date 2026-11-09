/**
 * Minecraft 版本与 Java 主版本的对应关系。
 *
 * 这张表是 Minecraft 的**硬事实**，不是经验值。分界点尤其关键：
 * 1.20.4 与 1.20.5 只差一个小版本，Java 要求却从 17 跳到 21。
 *
 * 后端 `src-tauri/src/builder.rs` 的 `required_java_for` 是同一张表的另一份
 * 实现（那边要给安装器与启动脚本用）。两份必须一致——这里多一份是为了
 * 让界面能在**不调后端**的情况下画出「各版本推荐」对照表。
 *
 * 两侧测试均读取 `java-requirements.fixture.json`，覆盖版本分界与解析边界。
 */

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
export const JAVA_TABLE: JavaRecommendation[] = [
  { range: "1.20.5 及以后", major: 21, samples: ["1.21.10", "1.21.1", "1.20.6"] },
  { range: "1.18 – 1.20.4", major: 17, samples: ["1.20.4", "1.19.2", "1.18.2"] },
  { range: "1.17.x", major: 16, samples: ["1.17.1"] },
  { range: "1.8 – 1.16.5", major: 8, samples: ["1.16.5", "1.12.2", "1.8.9"] },
];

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
 * 与后端 `required_java_for` 逐分支对齐：
 * - 主版本不是 1（如 26.2）→ 按当前最新要求给 21
 * - 1.0–1.16 → 8
 * - 1.17 → 16
 * - 1.18 / 1.19 → 17
 * - 1.20 → patch ≥ 5 时 21，否则 17
 * - 1.21 及以后 → 21
 */
export function requiredJavaFor(gameVersion: string): number | null {
  const parsed = parseVersion(gameVersion);
  if (!parsed) return null;
  const [major, minor, patch] = parsed;

  if (major !== 1) return 21;

  if (minor <= 16) return 8;
  if (minor === 17) return 16;
  if (minor === 18 || minor === 19) return 17;
  if (minor === 20) return patch >= 5 ? 21 : 17;
  return 21;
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
