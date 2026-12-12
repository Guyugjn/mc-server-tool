/**
 * 跨语言契约资产的守门测试。
 *
 * `src/lib/*.json` 里有几份 JSON 不只是前端配置：Rust 侧用 `include_str!`
 * 在编译期把它们读进产物（见下表）。这带来一个跨语言耦合——前端挪了文件、
 * Rust 就编不过，而改动人往往在改 TypeScript。
 *
 * 这里做两件事：
 * 1. 全仓扫描 `include_str!`，确认每个被引用的文件真的存在（改名/移动会在这里失败，
 *    比等 `cargo build` 报「couldn't read ...」更早、更清楚）；
 * 2. 固定「哪份 JSON 是契约、谁在消费它」，避免这份清单随代码漂移。
 */
import { readFileSync, readdirSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { describe, expect, it } from "vitest";

/** 契约资产及其 Rust 消费方（相对仓库根）。 */
const 契约资产 = [
  {
    file: "src/lib/jvm-policy.json",
    consumers: ["crates/triage-config/src/lib.rs"],
    why: "JVM 策略：前端设置页与配置库共用同一份判定规则",
  },
  {
    file: "src/lib/skin-metadata.json",
    consumers: ["crates/triage-config/src/lib.rs"],
    why: "皮肤元数据：配置库用它校验外观字段",
  },
  {
    file: "src/lib/loader-wire-contract.json",
    consumers: ["crates/triage-core/tests/loader_contract.rs"],
    why: "加载器键的序列化契约：Rust 与前端必须序列化成同一组字符串",
  },
  {
    file: "src/lib/java-requirements.rules.json",
    consumers: ["src-tauri/src/builder.rs"],
    why: "Java 版本规则：前端对照表与后端 required_java_for 共用",
  },
] as const;

const 扫描根 = ["crates", "src-tauri/src", "src-tauri/tests"];

function 收集rust文件(目录: string): string[] {
  const 结果: string[] = [];
  for (const entry of readdirSync(目录, { withFileTypes: true })) {
    const 路径 = `${目录}/${entry.name}`;
    if (entry.isDirectory()) {
      if (entry.name === "target" || entry.name === "node_modules") continue;
      结果.push(...收集rust文件(路径));
    } else if (entry.isFile() && entry.name.endsWith(".rs")) {
      结果.push(路径);
    }
  }
  return 结果;
}

/** 抽出 `include_str!("...")` 的目标，按 Rust 语义相对于所在文件目录解析。 */
function 引用文件(文件: string): { spec: string; resolved: string }[] {
  const 文本 = readFileSync(文件, "utf8");
  const 结果: { spec: string; resolved: string }[] = [];
  for (const match of 文本.matchAll(/include_str!\(\s*"([^"]+)"\s*\)/g)) {
    const spec = match[1]!;
    结果.push({ spec, resolved: resolve(dirname(文件), spec).replaceAll("\\", "/") });
  }
  return 结果;
}

describe("跨语言契约资产", () => {
  const rust文件 = 扫描根.flatMap(收集rust文件);

  it("所有 include_str! 指向的文件都真实存在", () => {
    expect(rust文件.length).toBeGreaterThan(50);
    const 缺失: string[] = [];
    for (const 文件 of rust文件) {
      for (const 引用 of 引用文件(文件)) {
        let 存在 = true;
        try {
          readFileSync(引用.resolved);
        } catch {
          存在 = false;
        }
        if (!存在) 缺失.push(`${文件} → ${引用.spec}`);
      }
    }
    expect(缺失).toEqual([]);
  });

  it("列出的契约资产都被声明的消费方引用，且能解析成 JSON", () => {
    const 仓库根 = resolve(".").replaceAll("\\", "/");
    for (const 资产 of 契约资产) {
      const 绝对 = `${仓库根}/${资产.file}`;
      const 内容 = JSON.parse(readFileSync(绝对, "utf8")) as unknown;
      expect(内容).toBeTruthy();
      for (const 消费方 of 资产.consumers) {
        const 引用 = 引用文件(消费方);
        expect(
          引用.some((项) => 项.resolved === 绝对),
          `${消费方} 应当 include_str! 引用 ${资产.file}（${资产.why}）`,
        ).toBe(true);
      }
    }
  });
});
