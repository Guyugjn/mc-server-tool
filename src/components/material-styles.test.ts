/**
 * 皮肤与材质在样式层的契约。
 *
 * 这些断言读的是真实 `styles.css`，不是 mock——它们守的是
 * 「令牌写错但界面看起来还行」这类问题：八套皮肤里漏一套、
 * 浅色皮肤被 `html.light` 盖掉、材质只改模糊不改高光，
 * 都不会报错，只会让某一套皮肤「看起来不太对」。
 */
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { spawnSync } from "node:child_process";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { describe, expect, it } from "vitest";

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

const 皮肤 = ["graphite", "harbor", "moss", "clay", "carbon", "paper", "frost", "blush", "cream", "lavender"];

describe("十套皮肤", () => {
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

  it.each(["cream", "lavender"])("%s 是浅色皮肤", (名) => {
    expect(取块(`html[data-skin="${名}"]`)).toContain("color-scheme: light;");
  });

  it.each(皮肤)("%s 声明了自己的 color-scheme", (名) => {
    const 块 = 取块(`html[data-skin="${名}"]`) ?? "";
    // 不声明的话原生滚动条/输入框会跟随上一个值，浅色皮肤配深色滚动条
    expect(块).toMatch(/color-scheme: (dark|light);/);
  });

  it("主按钮与正文保持同一套纯黑白文字", () => {
    for (const 名 of 皮肤) {
      const 块 = 取块(`html[data-skin="${名}"]`) ?? "";
      const 字色 = ["paper", "frost", "blush", "cream", "lavender"].includes(名) ? "#000000" : "#ffffff";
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

describe("两档材质", () => {
  /**
   * ⚠ 材质选择器是**逗号分隔的两行**：
   *
   *     html[data-material="frosted"],
   *     .material-preview[data-material="frosted"] {
   *
   * 所以不能用「选择器 + 空格 + {」去精确匹配。这里改成：
   * 找到以该选择器开头的那一行，再取它后面第一个 `{ ... }` 块。
   */
  function 取材质块(名: string): string | undefined {
    const 行 = new RegExp(`html\\[data-material="${名}"\\][\\s\\S]*?\\{([\\s\\S]*?)\\n\\}`, "m");
    return 行.exec(样式)?.[1];
  }

  it.each(["frosted", "liquid"])("%s 定义了完整的玻璃令牌", (名) => {
    const 块 = 取材质块(名);
    expect(块, `缺少 html[data-material="${名}"]`).toBeTruthy();
    for (const 令牌 of [
      "--glass-base-blur",
      "--glass-edge",
      "--glass-inner-edge",
      "--glass-saturate",
      "--glass-brightness",
      "--glass-sheen",
    ]) {
      expect(块, `${名} 缺少 ${令牌}`).toContain(令牌);
    }
  });

  it("液态玻璃比毛玻璃更透（模糊更小、折射更强）", () => {
    const 毛 = 取材质块("frosted") ?? "";
    const 液 = 取材质块("liquid") ?? "";

    const 取数值 = (块: string, 名: string) => {
      const m = new RegExp(`${名}: ([\\d.]+)`).exec(块);
      return m ? Number(m[1]) : NaN;
    };

    expect(取数值(液, "--glass-base-blur")).toBeLessThan(取数值(毛, "--glass-base-blur"));
    expect(取数值(液, "--glass-saturate")).toBeGreaterThan(取数值(毛, "--glass-saturate"));
  });

  it("有壁纸时两种材质的模糊和光泽用于真实内容卡片", () => {
    const 实际卡片 = /html\.panel-glass\.has-bg \.card-module,\s*html\.panel-glass\.has-bg \.surface-data\s*\{([^}]+)\}/.exec(样式)?.[1] ?? "";
    expect(实际卡片).toContain("blur(var(--glass-base-blur))");
    expect(实际卡片).toContain("saturate(var(--glass-saturate))");
    expect(实际卡片).toContain("brightness(var(--glass-brightness))");
    expect(实际卡片).toContain("var(--glass-sheen)");
  });

  it("材质不再有 solid 分支", () => {
    // 纯色现在是独立开关，不是第三种材质。
    // ⚠ 只在**选择器**里查，注释里出现这个词是允许的（本文件有说明文字）。
    const 选择器 = 样式.replace(/\/\*[\s\S]*?\*\//g, "");
    expect(选择器).not.toContain('data-material="solid"');
    expect(选择器).not.toContain('data-surface="');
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

  it("壁纸下的步骤背景更轻且仍保留选中与悬停样式", () => {
    expect(取块("html.panel-glass.has-bg .button-group-surface"))
      .toContain("color-mix(in srgb, var(--card-tint) 32%, transparent)");
    expect(样式).toContain('html.panel-glass.has-bg .build-step-item[aria-current="step"]');
    expect(样式).toContain("html.panel-glass.has-bg .build-step-item:not(:disabled):hover");
    expect(取块("html.panel-glass.has-bg .build-step-item .build-step-number"))
      .toContain("color-mix(in srgb, var(--card-tint) 35%, transparent)");
  });
});

describe("完整皮肤与局部效果防线", () => {
  const 取值 = (块: string | undefined, 名: string) => new RegExp(`${名}: ([^;]+);`).exec(块 ?? "")?.[1];

  it.each(皮肤)("%s 预览与实际皮肤逐项同源", (名) => {
    const 实际 = 取块(`html[data-skin="${名}"]`);
    const 预览 = 取块(`.skin-preview[data-skin-preview="${名}"]`);
    for (const [图, 真] of [["glow", "color-canvas"], ["chrome", "bg-chrome-solid"], ["surface", "color-surface"], ["ink", "color-ink"], ["brand", "color-brand"], ["radius", "radius-control"]]) {
      expect(取值(预览, `--skin-preview-${图}`), `${名} ${图}`).toBe(取值(实际, `--${真}`));
    }
  });

  it("五系列都有独立表面与几何，皮肤不覆盖材质", () => {
    for (const 令牌 of ["--color-canvas", "--bg-chrome-solid", "--color-surface", "--color-surface-raised"]) {
      const 色阶 = 皮肤.map((名) => 取值(取块(`html[data-skin="${名}"]`), 令牌));
      expect(new Set(色阶).size, 令牌).toBeGreaterThanOrEqual(9);
    }
    expect(new Set(皮肤.map((名) => 取值(取块(`html[data-skin="${名}"]`), "--radius-control"))).size).toBe(5);
    for (const 名 of 皮肤) expect(取块(`html[data-skin="${名}"]`)).not.toMatch(/--glass-|--user-blur|--app-card-opacity/);
  });

  it("真位移仅在导航与顶栏背景伪元素，且有能力、材质和轻量门控", () => {
    const 无注释 = 样式.replace(/\/\*[\s\S]*?\*\//g, "");
    const 位移块 = [...无注释.matchAll(/([^{}]+)\{([^{}]*backdrop-filter:\s*url\([^{}]+)\}/g)];
    expect(位移块).toHaveLength(1);
    const 首块 = 位移块[0];
    if (!首块?.[1] || !首块[2]) throw new Error("缺少局部折射样式声明");
    const 选择器 = 首块[1];
    const 声明 = 首块[2];
    for (const 选择 of 选择器.split(",")) {
      expect(选择).toContain('html.panel-glass[data-material="liquid"]:not([data-lightweight="true"])');
      expect(选择).toMatch(/\.(app-navigation|app-page-header) \.button-group-surface::before/);
    }
    expect(声明).toContain('url("#liquid-refraction")');
    expect(样式).toContain('@supports (backdrop-filter: url("#liquid-refraction"))');
    expect(无注释).not.toMatch(/(?:^|[;\s])filter:\s*url\(/);
  });

  it("轻量不改透明度与壁纸，暂停不改任务，且没有文字衬底", () => {
    const 轻量 = 取块('html[data-lightweight="true"] *::after') ?? "";
    expect(轻量).toContain("backdrop-filter: none !important");
    expect(轻量).not.toMatch(/opacity|background|display/);
    expect(取块('html[data-lightweight="true"] .bg-layer::after')).toContain("filter: none !important");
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
    expect(结果.输出).toContain("10 套皮肤");
  });

  it.each(["cream", "lavender"])("缺少 %s 时脚本必须失败而非沿用兜底", (名) => {
    const 变异 = 样式.replace(new RegExp(`html\\[data-skin="${名}"\\] \\{[\\s\\S]*?\\}`), "");
    expect(变异).not.toBe(样式);
    const 结果 = 运行对比度(变异);
    expect(结果.状态).toBe(1);
    expect(结果.输出).toContain(`${名}`);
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
  it("背景模糊和额外磨砂均归零时，任何材质都不强制模糊图片", () => {
    const 背景 = 取块("html.has-bg .bg-layer::before");
    expect(背景).toContain(
      "filter: blur(calc(var(--app-bg-blur, 0px) + var(--user-blur, 0px)))",
    );
    expect(背景).not.toMatch(/filter:\s*blur\([^;]*--surface-blur/);
    expect(背景).not.toMatch(/filter:\s*blur\([^;]*--glass-base-blur/);
  });

  it("裁切外壳不再重复模糊，拖动保持所有材质效果", () => {
    expect(取块("html.panel-glass.has-bg .app-shell")).toContain("backdrop-filter: none");
    expect(样式).not.toContain("is-dragging");
  });

  it("原图托底不扩大图片定位盒，模糊副本继承同一壁纸与压暗", () => {
    const 背景 = 取块(".bg-layer") ?? "";
    expect(背景).toContain("filter: none;");
    expect(背景).toContain("inset: 0;");
    expect(背景).toContain("clip-path: inset(0 round var(--window-radius))");
    expect(背景).toContain("background-position: center");
    expect(背景).not.toMatch(/transform\s*:/);
    const 图片 = 取块("html.has-bg .bg-layer") ?? "";
    expect(图片).toContain("background-image: var(--bg-image-dim), var(--app-bg-image, none)");
    expect(图片).toContain("background-size: 100% 100%, var(--app-bg-size, cover)");
    expect(图片).toContain("background-repeat: no-repeat, var(--app-bg-repeat, no-repeat)");
    expect(图片).toContain("opacity: var(--app-bg-opacity");
    const 副本 = 取块("html.has-bg .bg-layer::before") ?? "";
    expect(副本).toContain("background: inherit;");
    expect(副本).not.toMatch(/opacity\s*:/);
    expect(取块("html.is-maximized .bg-layer")).toContain("clip-path: none");
  });

  it("深浅压暗色与桌面隔离层保持，轻量模式关闭背景副本滤镜", () => {
    expect(取块(".bg-layer")).toContain("rgb(8 8 10 / var(--app-bg-dim, 0.05))");
    expect(取块(".bg-layer")).toContain("rgb(6 6 8 / calc(var(--app-bg-dim, 0.05) * 1.6))");
    expect(取块("html.light .bg-layer")).toContain("rgb(244 246 250 / var(--app-bg-dim, 0.05))");
    expect(取块("html.light .bg-layer")).toContain("rgb(238 241 246 / calc(var(--app-bg-dim, 0.05) * 1.6))");
    const 轻量 = 取块('html[data-lightweight="true"] .bg-layer::after') ?? "";
    expect(轻量).toContain("filter: none !important");
    expect(取块("body::before")).toContain("background: var(--bg-solid)");
    expect(取块("body::before")).toContain("clip-path: inset(0 round var(--window-radius))");
  });
});
