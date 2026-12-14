import { readFileSync, readdirSync } from "node:fs";
import ts from "typescript";
import { describe, expect, it } from "vitest";
import { zhCN } from "../i18n/zh-CN";
import { formatSize } from "./units";

const 生产文件 = readdirSync("src", { recursive: true, encoding: "utf8" })
  .filter((文件) => /\.tsx?$/.test(文件) && !文件.includes(".test."));

/**
 * 读一个源文件里所有 `import … from "x"` 的模块说明符。
 *
 * 用语法树而不是正则/字符串匹配：格式化、引号风格、换行、别名都不影响结果，
 * 查的只是「这个文件到底依赖了谁」这条模块边界事实。
 */
function 导入来源(路径: string): string[] {
  const 语法树 = ts.createSourceFile(
    路径,
    readFileSync(路径, "utf8"),
    ts.ScriptTarget.Latest,
    true,
    路径.endsWith(".tsx") ? ts.ScriptKind.TSX : ts.ScriptKind.TS,
  );
  return 语法树.statements
    .filter(ts.isImportDeclaration)
    .map((声明) => 声明.moduleSpecifier)
    .filter(ts.isStringLiteral)
    .map((说明) => 说明.text);
}

describe("前端结构回归", () => {
  it("Motion组件不绕过共享时长与缓动令牌，减少动效允许零时长", () => {
    for (const 文件 of 生产文件.filter((文件) => 文件.endsWith(".tsx"))) {
      const 源码 = readFileSync(`src/${文件}`, "utf8");
      expect(源码, 文件).not.toMatch(/duration:\s*(?:\w+\s*\?\s*0\s*:\s*)?0\.\d+/);
      expect(源码, 文件).not.toMatch(/ease:\s*\[/);
    }
  });

  it("基础UI不反向依赖业务store或桌面bridge", () => {
    // 用语法树只查「导入了什么」，而不是匹配源码文本：格式化、引号风格、
    // 换行都不影响结论，真正被禁止的只是这条依赖边。
    const 说明 = 导入来源("src/components/ui.tsx");
    expect(说明.some((模块) => /(?:store\/app|lib\/bridge)$/.test(模块))).toBe(false);
  });

  it("store入口只组合各域动作，不直接承载动作实现", () => {
    const 说明 = 导入来源("src/store/app.ts");
    for (const 模块 of [
      "./appearance-actions",
      "./classify-log-actions",
      "./config-actions",
      "./generation-actions",
      "./import-actions",
      "./override-actions",
      "./scan-actions",
      "./utility-actions",
    ]) {
      expect(说明, 模块).toContain(模块);
    }
    // 动作实现留在各自域模块；入口不应重新长回直接调用后端或实现动作的单文件。
    expect(说明).not.toContain("../lib/bridge");
    expect(readFileSync("src/store/app.ts", "utf8")).not.toMatch(/\basync\s+(?:init|runScan|startBuild|importPack)\s*\(/);
  });

  it("JVM生成与完整展示引用同一份策略声明", () => {
    const policy = JSON.parse(readFileSync("src/lib/jvm-policy.json", "utf8"));
    expect(policy).toEqual({ g1gc_args: ["-XX:+UseG1GC"] });

    // 这里只守真正的模块边界：设置页必须从这份共享声明导入，而不是自己抄一份
    // 常量。渲染结果是否等于声明内容，由 src/pages/settings/Server.test.tsx 的
    // DOM 断言覆盖；后端展开的同一份参数由 src-tauri/tests/ipc_contract.rs 的
    // 「jvm_预设来自前端共享策略声明且完整展开」覆盖。
    expect(导入来源("src/pages/settings/Server.tsx")).toContain("../../lib/jvm-policy.json");
  });

  it("字节展示的统一格式化覆盖四档单位", () => {
    // 格式化函数的真实行为。数据位置弹窗确实用它，由
    // src/components/DataLocationNotice.test.tsx 的渲染断言覆盖（1.00 GB / 1.5 KB）。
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
