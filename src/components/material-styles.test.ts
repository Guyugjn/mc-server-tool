/**
 * 皮肤与材质在样式层的契约。
 *
 * 这些断言读的是真实 `styles.css`，不是 mock——它们守的是
 * 「令牌写错但界面看起来还行」这类问题：八套皮肤里漏一套、
 * 浅色皮肤被 `html.light` 盖掉、材质只改模糊不改高光，
 * 都不会报错，只会让某一套皮肤「看起来不太对」。
 */
import { mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import ts from "typescript";
import { __unstable__loadDesignSystem } from "@tailwindcss/node";
import { spawnSync } from "node:child_process";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { describe, expect, it } from "vitest";
import { isLightSkin, skinsForScheme, type Skin } from "../lib/skins";

const 样式 = readFileSync("src/styles.css", "utf8");

/**
 * 取某个选择器块的内容（第一个匹配）。
 *
 * ⚠ 必须容忍**行首缩进**：项目里绝大多数规则写在 `@layer components { }`
 * 内部，选择器前面有两个空格。用 `^\s*` 锚定而不是 `\n选择器`，
 * 否则这些规则一条都取不到——而 `toContain(undefined)` 的报错
 * 看起来像「断言写错了」，很容易误导人去改测试而不是改正则。
 */
function 取块(选择器: string): string | undefined {
  const 转义 = 选择器.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  return new RegExp(`^[ \\t]*${转义} \\{([\\s\\S]*?)^[ \\t]*\\}`, "m").exec(样式)?.[1];
}

const 皮肤 = [...skinsForScheme("dark"), ...skinsForScheme("light")];

// 表面和控件几何是持久化皮肤的外观契约，不随工具类实现变动。
const 皮肤外观: Record<Skin, string[]> = {
  void: ["#1d193a", "#55417f", "14px", "9px"],
  graphite: ["#222222", "#343434", "8px", "6px"],
  harbor: ["#112d42", "#215574", "12px", "8px"],
  moss: ["#223326", "#3c5e36", "16px", "10px"],
  clay: ["#3b2921", "#75422d", "10px", "7px"],
  carbon: ["#30233f", "#634180", "14px", "9px"],
  aurora: ["#0f3036", "#176254", "12px", "8px"],
  paper: ["#fafafa", "#d4d4d4", "8px", "6px"],
  frost: ["#eff8ff", "#b9ddf3", "12px", "8px"],
  blush: ["#f3f7eb", "#c8dbb5", "16px", "10px"],
  cream: ["#faf1e3", "#e6c4a1", "10px", "7px"],
  lavender: ["#f8f1ff", "#d9c3ee", "14px", "9px"],
  sakura: ["#fff1f5", "#efc6d4", "14px", "9px"],
};

describe("项目直接样式语义", () => {
  it("生产源码不使用依赖通用圆角刻度的工具类", () => {
    const 旧圆角 = /(?:^|[\s:])rounded(?:-[trblse]{1,2})?(?:-(?:sm|md|lg|xl))?(?=\s|$)/;
    const 检查目录 = (目录: string) => {
      for (const 项 of readdirSync(目录, { withFileTypes: true })) {
        const 路径 = join(目录, 项.name);
        if (项.isDirectory()) { 检查目录(路径); continue; }
        if (!/\.(?:tsx?|css)$/.test(路径) || /\.test\./.test(路径)) continue;
        const 内容 = readFileSync(路径, "utf8");
        if (路径.endsWith(".css")) {
          expect(内容.replace(/\/\*[\s\S]*?\*\//g, ""), 路径).not.toMatch(旧圆角);
          continue;
        }
        const 文件 = ts.createSourceFile(路径, 内容, ts.ScriptTarget.Latest, true, 路径.endsWith(".tsx") ? ts.ScriptKind.TSX : ts.ScriptKind.TS);
        const 检查节点 = (节点: ts.Node) => {
          if (ts.isStringLiteralLike(节点) || 节点.kind === ts.SyntaxKind.TemplateHead || 节点.kind === ts.SyntaxKind.TemplateMiddle || 节点.kind === ts.SyntaxKind.TemplateTail) {
            expect((节点 as ts.StringLiteralLike).text, `${路径}:${文件.getLineAndCharacterOfPosition(节点.pos).line + 1}`).not.toMatch(旧圆角);
          }
          ts.forEachChild(节点, 检查节点);
        };
        检查节点(文件);
      }
    };
    检查目录("src");
  });

  it("真实编译的整角与方向圆角均引用皮肤控件几何", async () => {
    const 系统 = await __unstable__loadDesignSystem(样式, { base: resolve("src") });
    const 类名 = ["rounded-[var(--radius-control)]", "rounded-r-[var(--radius-control)]", "hover:rounded-[var(--radius-control)]"];
    const 规则 = 系统.candidatesToCss(类名);
    for (const [索引, 声明] of 规则.entries()) {
      expect(声明, 类名[索引]).toBeTruthy();
      expect(声明).toContain("var(--radius-control)");
      expect(声明).not.toMatch(/var\(--radius(?:-md)?\)/);
      for (const 名 of 皮肤) {
        const 半径 = /--radius-control:\s*([^;]+);/.exec(取块(`html[data-skin="${名}"]`)!)![1]!;
        expect(声明!.replaceAll("var(--radius-control)", 半径), `${名} ${类名[索引]}`).toContain(`: ${皮肤外观[名]![3]};`);
      }
    }
    expect(规则[0]).toContain("border-radius:");
    expect(规则[1]).toContain("border-top-right-radius:");
    expect(规则[1]).toContain("border-bottom-right-radius:");
    expect(规则[1]).not.toContain("border-radius:");
  });

  it("颜色与圆角只定义项目令牌，不保留通用兼容别名", () => {
    const 定义 = 样式.replace(/\/\*[\s\S]*?\*\//g, "");
    expect(定义).not.toMatch(/--color-(?:background|foreground|card(?:-foreground)?|popover(?:-foreground)?|primary(?:-foreground)?|secondary(?:-foreground)?|muted(?:-foreground)?|accent(?:-foreground)?|destructive(?:-foreground)?|border|input|ring)\s*:/);
    expect(定义).not.toMatch(/--radius(?:-(?:sm|md|lg|xl))?\s*:/);
    const 弹层 = 取块(".surface-card");
    expect(弹层).toContain("--color-ink-muted: var(--popup-ink-muted)");
    expect(弹层).not.toMatch(/--color-(?:foreground|muted-foreground)/);
  });

  it.each(皮肤)("%s 保持表面、实心强调与控件几何", (名) => {
    const 块 = 取块(`html[data-skin="${名}"]`)!;
    const 令牌 = ["--color-surface", "--color-brand-solid", "--radius-card", "--radius-control"];
    皮肤外观[名]!.forEach((值, 索引) => expect(块).toContain(`${令牌[索引]}: ${值};`));
  });
});

describe("十三套皮肤", () => {
  it.each(皮肤)("%s 有完整的令牌块", (名) => {
    const 块 = 取块(`html[data-skin="${名}"]`);
    expect(块, `缺少 html[data-skin="${名}"] 块`).toBeTruthy();

    // 每套皮肤必须自己给出这几组，缺一个都会让界面「半边沿用上一套」
    for (const 令牌 of [
      "--color-canvas",
      "--color-surface",
      "--color-ink",
      "--color-brand",
      "--color-brand-solid",
      "--color-brand-ink",
      "--color-line",
      "--bg-solid",
      "--popup-ink",
      "--app-glow",
      "--bg-chrome-solid",
      "--bg-card-solid",
      "--color-surface-raised",
      "--color-surface-active",
      "--radius-card",
      "--radius-control",
      "--radius-panel",
      "--shadow-card",
      "--shadow-card-strong",
      "--surface-highlight",
    ]) {
      expect(块, `${名} 缺少 ${令牌}`).toContain(令牌);
    }
  });

  it.each(皮肤)("%s 提供完整预览令牌", (名) => {
    const 块 = 取块(`.skin-preview[data-skin-preview="${名}"]`);
    expect(块).toBeTruthy();
    for (const 令牌 of ["--skin-preview-glow", "--skin-preview-chrome", "--skin-preview-surface", "--skin-preview-ink", "--skin-preview-brand"]) {
      expect(块, `${名} 缺少 ${令牌}`).toContain(令牌);
    }
  });

  it.each(皮肤)("%s 声明与共享元数据一致的 color-scheme", (名) => {
    const 块 = 取块(`html[data-skin="${名}"]`) ?? "";
    expect(块).toContain(`color-scheme: ${isLightSkin(名) ? "light" : "dark"};`);
  });

  it("皮肤正文、弹层与基础品牌文字保留纯黑白，实心操作独立使用反色", () => {
    expect(样式).toContain("--control-primary-ink: var(--control-paper)");
    for (const 名 of 皮肤) {
      const 块 = 取块(`html[data-skin="${名}"]`) ?? "";
      const 字色 = isLightSkin(名) ? "#000000" : "#ffffff";
      for (const 令牌 of ["--color-brand-ink", "--color-ink", "--color-ink-muted", "--color-ink-faint", "--popup-ink"]) {
        expect(块, `${名} 的 ${令牌} 不应另作彩色字或灰字`).toContain(`${令牌}: ${字色}`);
      }
    }
  });

  /**
   * ⚠ 这条守的是一个**真实踩过的坑**：`html.light` 与
   * `html[data-skin="paper"]` 特异性相同，若前者写在后面且不带
   * `:not([data-skin])`，浅色皮肤会被整套盖掉——表现是
   * 「选了纸白，界面还是原来那个白」。
   */
  it("明色兜底不得覆盖皮肤配色", () => {
    const 块 = 取块("html.light:not([data-skin])");
    expect(块, "明色兜底必须写成 html.light:not([data-skin])").toBeTruthy();

    // 不能存在裸的 html.light { ... } 令牌块
    const 裸块 = /\nhtml\.light \{/.test(样式);
    expect(裸块, "不得再有裸的 html.light 令牌块").toBe(false);
  });
});

describe("统一毛玻璃", () => {
  it("固定磨砂令牌完整且不再挂载其他材质或折射", () => {
    const 块 = 取块('html[data-material="frosted"]');
    for (const 令牌 of ["--glass-base-blur", "--glass-edge", "--glass-inner-edge", "--glass-saturate", "--glass-brightness", "--glass-sheen"]) expect(块).toContain(令牌);
    expect(样式).not.toContain('data-material="liquid"');
    expect(样式).not.toContain("material-option");
    expect(样式).not.toContain("liquid-refraction");
    expect(readFileSync("src/App.tsx", "utf8")).not.toContain("GlassRefraction");
  });
  it("壁纸下的内容卡不重复采样图片，仍保留边界", () => {
    const 实际卡片 = /html\.panel-glass\.has-bg \.card-module,\s*html\.panel-glass\.has-bg \.surface-data\s*\{([^}]+)\}/.exec(样式)?.[1] ?? "";
    expect(实际卡片).toContain("backdrop-filter: none;");
    expect(实际卡片).toContain("var(--color-hairline-strong)");
  });
});

describe("玻璃开关与弥散光", () => {
  it("没有壁纸时背景层仍然可见（弥散光靠它显示）", () => {
    const 块 = 取块("html.panel-glass .bg-layer");
    expect(块, "开玻璃时背景层必须可见，否则弥散光被 opacity:0 抹掉").toBeTruthy();
    expect(块).toContain("opacity: 1");
  });

  it("无壁纸且开启玻璃时，皮肤弥散光进入主界面", () => {
    const 块 = 取块("html.panel-glass:not(.has-bg) .app-shell");
    expect(块).toContain("background: var(--app-glow, none), var(--bg-solid)");
    expect(样式).toContain("html.panel-glass:not(.has-bg) .surface-chrome");
  });

  it("有壁纸时不透明度跟用户滑块走", () => {
    const 块 = 取块("html.has-bg .bg-layer");
    expect(块).toContain("opacity: var(--app-bg-opacity");
  });

  it("弥散光画在独立伪元素上，不受壁纸参数连坐", () => {
    const 块 = 取块(".bg-layer::after");
    expect(块, "缺少弥散光层").toBeTruthy();
    expect(块).toContain("var(--app-glow");
  });

  it("关玻璃时整层背景不绘制", () => {
    expect(样式).toContain("html:not(.panel-glass) .bg-layer");
  });
});

describe("全窗口文字颜色", () => {
  it("覆盖普通文字、伪元素、输入占位符和文字填充色", () => {
    expect(样式).toContain('html[data-global-ink="black"] { --global-text-ink: #000; }');
    expect(样式).toContain('html[data-global-ink="white"] { --global-text-ink: #fff; }');
    expect(样式).toContain("html body *::placeholder");
    expect(样式).toContain("color: var(--global-text-ink) !important");
    expect(样式).toContain("-webkit-text-fill-color: var(--global-text-ink) !important");
  });
});

describe("内容卡片层次", () => {
  it("模块卡与数据卡有可见边界", () => {
    expect(取块(".card-module")).toContain("var(--color-hairline-strong)");
    expect(取块(".surface-data")).toContain("var(--color-hairline-strong)");
  });

  it("纯色界面使用与背景不同的卡片底色，壁纸模式仍使用用户透明度", () => {
    expect(样式).toContain("html:not(.has-bg) .card-module");
    expect(样式).toContain("html:not(.panel-glass) .card-module");
    expect(样式).toContain("color-mix(in srgb, var(--bg-card-solid) 98%, var(--color-ink) 2%)");
    expect(样式).toContain("--card-tint: rgb(var(--surface-rgb) / var(--app-card-opacity, 0.62))");
  });

  it("纯色工作台保留卡片边界，壁纸玻璃模式不铺大块蒙层", () => {
    const 块 = 取块(".build-workspace-main");
    expect(块).toContain("background: var(--card-tint)");
    expect(块).toContain("var(--color-hairline-strong)");
    const 壁纸块 = 取块("html.panel-glass.has-bg .build-workspace-main");
    expect(壁纸块).toContain("background: transparent");
    expect(壁纸块).toContain("box-shadow: none");
  });

  it("壁纸下操作组不重复铺膜且仍保留选中与悬停样式", () => {
    expect(取块("html.panel-glass.has-bg .button-group-surface"))
      .toContain("background-color: transparent");
    expect(样式).toContain('html.panel-glass.has-bg .build-step-item[aria-current="step"]');
    expect(样式).toContain("html.panel-glass.has-bg .build-step-item:not(:disabled):hover");
    expect(取块("html.panel-glass.has-bg .build-step-item .build-step-number"))
      .toContain("color-mix(in srgb, var(--card-tint) 35%, transparent)");
  });
});

describe("完整皮肤与局部效果防线", () => {
  const 取值 = (块: string | undefined, 名: string) => new RegExp(`${名}\\s*:\\s*([^;]+);`).exec(块 ?? "")?.[1]?.trim();

  function 解析同块令牌(块: string | undefined, 名: string, 已访问 = new Set<string>()): string {
    if (已访问.has(名)) throw new Error(`令牌循环引用：${名}`);
    const 值 = 取值(块, 名);
    if (!值) throw new Error(`缺少令牌：${名}`);
    const 引用 = /^var\(\s*(--[\w-]+)\s*\)$/.exec(值);
    if (!引用) return 值;
    已访问.add(名);
    return 解析同块令牌(块, 引用[1]!, 已访问);
  }

  it.each(皮肤)("%s 预览与实际皮肤逐项同源", (名) => {
    const 实际 = 取块(`html[data-skin="${名}"]`);
    const 预览 = 取块(`.skin-preview[data-skin-preview="${名}"]`);
    for (const [图, 真] of [["glow", "color-canvas"], ["chrome", "bg-chrome-solid"], ["surface", "color-surface"], ["ink", "color-ink"], ["brand", "color-brand"], ["radius", "radius-control"]]) {
      expect(解析同块令牌(预览, `--skin-preview-${图}`), `${名} ${图}`).toBe(解析同块令牌(实际, `--${真}`));
    }
  });

  it("预览校验可解析同块别名，拒绝缺失或循环引用", () => {
    const 别名 = "\n  --a: var(--b);";
    expect(解析同块令牌(`${别名}\n  --b: var(--c);\n  --c: #222222;`, "--a")).toBe("#222222");
    expect(() => 解析同块令牌(别名, "--a")).toThrow("缺少令牌：--b");
    expect(() => 解析同块令牌(`${别名}\n  --b: var(--a);`, "--a")).toThrow("令牌循环引用：--a");
  });

  it("各套皮肤都有独立表面与几何，皮肤不覆盖材质", () => {
    for (const 令牌 of ["--color-canvas", "--bg-chrome-solid", "--color-surface", "--color-surface-raised"]) {
      const 色阶 = 皮肤.map((名) => 取值(取块(`html[data-skin="${名}"]`), 令牌));
      expect(new Set(色阶).size, 令牌).toBeGreaterThanOrEqual(9);
    }
    expect(new Set(皮肤.map((名) => 取值(取块(`html[data-skin="${名}"]`), "--radius-control"))).size).toBe(5);
    for (const 名 of 皮肤) expect(取块(`html[data-skin="${名}"]`)).not.toMatch(/--glass-(?!saturate)|--user-blur|--app-card-opacity/);
  });

  it("固定磨砂不含局部位移，窗口隐藏仍暂停视觉但不改变内容", () => {
    expect(样式).not.toMatch(/backdrop-filter:\s*url\(/);
    expect(样式).not.toContain('data-lightweight="true"');
    const 暂停 = 取块('html[data-visual-paused="true"] *::after') ?? "";
    expect(暂停).toContain("animation-play-state: paused !important");
    expect(暂停).toContain("transition: none !important");
    expect(样式).not.toMatch(/text-scrim|text-on-image|is-dragging/);
    expect(取块(".anim-row")).toContain("animation: none");
  });

  function 运行对比度(内容: string) {
    const 目录 = mkdtempSync(join(tmpdir(), "皮肤对比度-"));
    try {
      const 路径 = join(目录, "styles.css");
      writeFileSync(路径, 内容, "utf8");
      const 结果 = spawnSync(process.execPath, [resolve("scripts/check-contrast.mjs"), "--css", 路径], { encoding: "utf8" });
      if (结果.error) throw 结果.error;
      return { 状态: 结果.status, 输出: 结果.stdout + 结果.stderr };
    } finally {
      rmSync(目录, { recursive: true, force: true });
    }
  }

  it("真实脚本接受当前样式", () => {
    const 结果 = 运行对比度(样式);
    expect(结果.状态, 结果.输出).toBe(0);
    expect(结果.输出).toContain("13 套皮肤");
    expect(结果.输出).toMatch(/PASS\s+主按钮文字 \/ 悬停/);
    expect(结果.输出).toMatch(/PASS\s+键盘焦点及选中标记 \/ 深浅双色/);
    expect(结果.输出).toContain("八个 sRGB 极端强调色");
  });

  it("主按钮误用高比例强调色时，极端手选黑白色必须让门禁失败", () => {
    const 变异 = 样式.replace("--control-primary: color-mix(in srgb, var(--color-brand) 30%", "--control-primary: color-mix(in srgb, var(--color-brand) 80%");
    expect(变异).not.toBe(样式);
    const 结果 = 运行对比度(变异);
    expect(结果.状态).toBe(1);
    expect(结果.输出).toContain("白字壁纸 · #000000 主按钮文字 / 悬停");
    expect(结果.输出).toContain("黑字壁纸 · #FFFFFF 主按钮文字 / 悬停");
  });

  it("皮肤实心操作基底退化时，不可用根节点兜底掩盖", () => {
    const 变异 = 样式.replace("--control-primary-base: #22262a", "--control-primary-base: #ffffff");
    expect(变异).not.toBe(样式);
    const 结果 = 运行对比度(变异);
    expect(结果.状态).toBe(1);
    expect(结果.输出).toContain("paper · 皮肤默认 主按钮文字 / 常态");
  });

  it("壁纸的双边被改成同色时，焦点和输入边界的门禁必须失败", () => {
    const 变异 = 样式.replace("--control-focus-back: var(--control-paper)", "--control-focus-back: var(--global-text-ink)");
    expect(变异).not.toBe(样式);
    const 结果 = 运行对比度(变异);
    expect(结果.状态).toBe(1);
    expect(结果.输出).toContain("键盘焦点及选中标记 / 深浅双色：实测 1.00:1");
    expect(结果.输出).toContain("壁纸下次按钮及输入边界 / 双边：实测");
  });

  it.each(["cream", "lavender"])("缺少 %s 时脚本必须失败而非沿用兜底", (名) => {
    const 变异 = 样式.replace(new RegExp(`html\\[data-skin="${名}"\\] \\{[\\s\\S]*?\\}`), "");
    expect(变异).not.toBe(样式);
    const 结果 = 运行对比度(变异);
    expect(结果.状态).toBe(1);
    expect(结果.输出).toContain(`${名}`);
  });

  it("皮肤的原生控件明暗错误时，即使色彩令牌一致仍报告失败", () => {
    const 原块 = 取块('html[data-skin="graphite"]')!;
    const 坏块 = 原块.replace("color-scheme: dark;", "color-scheme: light;");
    expect(坏块).not.toBe(原块);
    const 结果 = 运行对比度(样式.replace(原块, 坏块));
    expect(结果.状态).toBe(1);
    expect(结果.输出).toContain("graphite 必须显式声明 color-scheme: dark");
  });

  it("控件按下填充破坏对比度时直接令牌门禁必须失败", () => {
    const 原块 = 取块('html[data-skin="graphite"]')!;
    const 坏块 = 原块.replace(/--color-brand-dim: [^;]+;/, "--color-brand-dim: #ffffff;");
    expect(坏块).not.toBe(原块);
    const 结果 = 运行对比度(样式.replace(原块, 坏块));
    expect(结果.状态).toBe(1);
    expect(结果.输出).toContain("graphite 控件文字 / 按下填充");
    expect(结果.输出).toContain("1.00:1");
  });

  it("最终全局文字绘制规则缺失时脚本必须失败", () => {
    const 变异 = 样式.replace("-webkit-text-fill-color: var(--global-text-ink) !important", "-webkit-text-fill-color: inherit");
    expect(变异).not.toBe(样式);
    const 结果 = 运行对比度(变异);
    expect(结果.状态).toBe(1);
    expect(结果.输出).toContain("缺少最终统一文字规则");
  });

  it("实际侧栏底色跌破阈值时脚本必须失败", () => {
    const 原块 = 取块('html[data-skin="harbor"]')!;
    const 坏块 = 原块.replace(/--bg-chrome-solid: [^;]+;/, "--bg-chrome-solid: #ffffff;");
    expect(坏块).not.toBe(原块);
    const 结果 = 运行对比度(样式.replace(原块, 坏块));
    expect(结果.状态).toBe(1);
    expect(结果.输出).toContain("harbor 全局文字 / --bg-chrome-solid");
    expect(结果.输出).toContain("1.00:1");
  });
});

describe("玻璃合成层契约", () => {
  it("壁纸只使用图片模糊参数，零值不叠加固定面板磨砂", () => {
    const 背景 = 取块("html.has-bg .bg-layer::before");
    expect(背景).toContain("filter: var(--app-bg-filter, none)");
    expect(背景).not.toContain("--user-blur");
    expect(背景).not.toMatch(/filter:\s*blur\([^;]*--surface-blur/);
    expect(背景).not.toMatch(/filter:\s*blur\([^;]*--glass-base-blur/);
  });

  it("裁切外壳不再重复模糊，拖动保持所有材质效果", () => {
    expect(取块("html.panel-glass.has-bg .app-shell")).toContain("backdrop-filter: none");
    expect(样式).not.toContain("is-dragging");
  });

  it("壁纸只绘制一次，铺排盒不缩放；压暗与模糊在不同层，透明图不会重复叠加", () => {
    const 背景 = 取块(".bg-layer") ?? "";
    expect(背景).not.toContain("background-image:");
    expect(背景).toContain("inset: 0;");
    expect(背景).toContain("clip-path: inset(0 round var(--window-radius))");
    expect(背景).not.toMatch(/transform\s*:/);
    const 图片 = 取块("html.has-bg .bg-layer") ?? "";
    expect(图片).not.toContain("background-image:");
    expect(图片).toContain("opacity: var(--app-bg-opacity");
    const 原图 = 取块("html.has-bg .bg-layer::before") ?? "";
    for (const 声明 of ["background-image: var(--app-bg-image, none)", "background-size: var(--app-bg-size, cover)", "background-position: var(--app-bg-position, center)", "background-repeat: var(--app-bg-repeat, no-repeat)"]) expect(原图).toContain(声明);
    expect(原图).not.toContain("--bg-image-dim");
    expect(取块("html.has-bg .bg-layer::after")).toContain("background: var(--bg-image-dim)");
    expect(取块("html.is-maximized .bg-layer")).toContain("clip-path: none");
  });

  it("深浅压暗色与桌面隔离层保持", () => {
    expect(取块(".bg-layer")).toContain("rgb(8 8 10 / var(--app-bg-dim, 0.05))");
    expect(取块(".bg-layer")).toContain("rgb(6 6 8 / calc(var(--app-bg-dim, 0.05) * 1.6))");
    expect(取块("html.light .bg-layer")).toContain("rgb(244 246 250 / var(--app-bg-dim, 0.05))");
    expect(取块("html.light .bg-layer")).toContain("rgb(238 241 246 / calc(var(--app-bg-dim, 0.05) * 1.6))");
    expect(取块("body::before")).toContain("background: var(--bg-solid)");
    expect(取块("body::before")).toContain("clip-path: inset(0 round var(--window-radius))");
  });
});
