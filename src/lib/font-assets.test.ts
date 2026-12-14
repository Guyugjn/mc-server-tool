/**
 * 字体契约：界面只用系统自带字族，程序不打包任何字体文件。
 *
 * 这条门禁守的是三件事，任何一件被破坏都不会报错，只会悄悄变重或变丑：
 * 1. 有人又把 woff2 塞进 `src/assets/fonts` 并加回 `@font-face`；
 * 2. `--font-sans` 被改成某个只在开发者本机装了的字族；
 * 3. 「关于」页重新出现字体许可区块——既然不打包字体，就没有可许可的东西。
 */
import { existsSync, readFileSync, readdirSync } from "node:fs";
import { describe, expect, it } from "vitest";

const 全局样式 = readFileSync("src/styles.css", "utf8");
const 关于页 = readFileSync("src/pages/settings/ProgramAbout.tsx", "utf8");
const 词条 = readFileSync("src/i18n/zh-CN.ts", "utf8");

/** 逐层收集样式文件，含 components 与 pages 下的分表。 */
function 样式文件(目录: string): string[] {
  const 结果: string[] = [];
  for (const 项 of readdirSync(目录, { withFileTypes: true })) {
    const 路径 = `${目录}/${项.name}`;
    if (项.isDirectory()) 结果.push(...样式文件(路径));
    else if (项.name.endsWith(".css")) 结果.push(路径);
  }
  return 结果;
}

describe("字体只来自系统", () => {
  it("仓库里没有字体二进制", () => {
    expect(existsSync("src/assets/fonts")).toBe(false);
    const 字体文件 = readdirSync("src", { recursive: true })
      .map((项) => String(项))
      .filter((名称) => /\.(?:woff2?|ttf|otf|ttc)$/i.test(名称));
    expect(字体文件).toEqual([]);
  });

  it("任何样式表都不声明外部或本地字体文件", () => {
    for (const 路径 of 样式文件("src")) {
      const 内容 = readFileSync(路径, "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
      expect(内容, 路径).not.toMatch(/@font-face/);
      expect(内容, 路径).not.toMatch(/\.(?:woff2?|ttf|otf)\b/i);
    }
  });

  it("主字族按 Windows 自带字体排定，并以通用族收尾", () => {
    const 声明 = /--font-sans:\s*([^;]+);/.exec(全局样式)?.[1]?.replace(/\s+/g, " ") ?? "";
    expect(声明).toContain('"Segoe UI"');
    expect(声明).toContain('"Microsoft YaHei UI"');
    expect(声明).toContain('"Microsoft YaHei"');
    expect(声明).toContain('"DengXian"');
    expect(声明.trimEnd().endsWith("sans-serif")).toBe(true);
    // 顺序即优先级：西文在前、中文在后，系统里缺哪个都不会掉到无衬线上
    expect(声明.indexOf('"Segoe UI"')).toBeLessThan(声明.indexOf('"Microsoft YaHei UI"'));
    expect(全局样式).toContain('@import "tailwindcss" source(none);');
    expect(全局样式).not.toMatch(/@import "[^"]*fonts/);
  });

  it("等宽字族同样只用系统字体", () => {
    const 声明 = /--font-mono:\s*([^;]+);/.exec(全局样式)?.[1]?.replace(/\s+/g, " ") ?? "";
    expect(声明).toContain('"Cascadia Code"');
    expect(声明).toContain('"Consolas"');
    expect(声明.trimEnd().endsWith("monospace")).toBe(true);
  });

  it("「关于」页不再展示字体许可", () => {
    expect(关于页).not.toMatch(/OFL|字体许可|\?raw/);
    expect(词条).not.toMatch(/"program\.font(?:License|Description)/);
  });
});
