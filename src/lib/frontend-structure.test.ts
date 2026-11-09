import { readFileSync, readdirSync } from "node:fs";
import ts from "typescript";
import { describe, expect, it } from "vitest";
import { zhCN } from "../i18n/zh-CN";
import { formatSize } from "./units";

const 生产文件 = readdirSync("src", { recursive: true, encoding: "utf8" })
  .filter((文件) => /\.tsx?$/.test(文件) && !文件.includes(".test."));

describe("前端结构回归", () => {
  it("Motion组件不绕过共享时长与缓动令牌，减少动效允许零时长", () => {
    for (const 文件 of 生产文件.filter((文件) => 文件.endsWith(".tsx"))) {
      const 源码 = readFileSync(`src/${文件}`, "utf8");
      expect(源码, 文件).not.toMatch(/duration:\s*(?:\w+\s*\?\s*0\s*:\s*)?0\.\d+/);
      expect(源码, 文件).not.toMatch(/ease:\s*\[/);
    }
  });

  it("字节展示仅使用统一大小格式化，覆盖四档单位", () => {
    const 源码 = readFileSync("src/components/DataLocationNotice.tsx", "utf8");
    expect(源码).not.toContain("formatBytes");
    expect(源码).toContain('import { formatSize } from "../lib/units"');
    expect([formatSize(512), formatSize(1536), formatSize(1024 ** 2), formatSize(1024 ** 3)])
      .toEqual(["512 B", "1.5 KB", "1.0 MB", "1.00 GB"]);
  });

  it("词条均有生产字面量引用，动态键的候选也必须显式声明", () => {
    const 引用 = new Set<string>();
    for (const 文件 of 生产文件.filter((文件) => !/[\\/]zh-CN\.ts$/.test(文件))) {
      const 路径 = `src/${文件}`;
      const 语法树 = ts.createSourceFile(路径, readFileSync(路径, "utf8"), ts.ScriptTarget.Latest, true, 文件.endsWith(".tsx") ? ts.ScriptKind.TSX : ts.ScriptKind.TS);
      function 遍历(节点: ts.Node) {
        if (ts.isStringLiteral(节点) || ts.isNoSubstitutionTemplateLiteral(节点)) 引用.add(节点.text);
        ts.forEachChild(节点, 遍历);
      }
      遍历(语法树);
    }
    expect(Object.keys(zhCN).filter((键) => !引用.has(键))).toEqual([]);
  });
});
