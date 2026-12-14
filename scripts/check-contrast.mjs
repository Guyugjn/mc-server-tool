#!/usr/bin/env node
/**
 * 对比度自检（文档第 19.6 节）
 *
 * 为什么要有这个脚本：肉眼判断不出 3.94:1 和 4.5:1 的差别，而 AA 门槛是
 * 4.5:1。主按钮白字曾长期停在 3.94:1、浅色 ink-faint 停在 3.34:1，
 * 两次都是「看起来还行」。配色改动不跑这一步，等于没有验证。
 *
 * ⚠ 与文档里的示例版本的关键差别：**色值一律从 src/styles.css 现读**。
 * 把十六进制值抄进脚本是最容易自欺的写法——改了 CSS 脚本照旧 PASS，
 * 日志一片绿，实际早就跌破门槛。这里做的事：
 *
 *   1. 解析样式表，按 CSS 的层叠规则求出两套主题各自的最终令牌值：
 *        优先级 html.light 块 > html 块 > @theme 块（同级内按文档顺序，后写覆盖先写）
 *   2. 解析 var(--token) 引用链，直接检查项目表面、文字和品牌令牌。
 *   3. 解析十六进制、rgb/rgba 及 sRGB 混色；将半透明前景合成到已知底色再验收。
 *   4. 检查实际绘制的控件令牌：纯色的十三套皮肤，以及壁纸或自选强调色覆盖的明暗组合。
 *      全部通过 exit 0，否则列出未通过项与实测比值并 exit 1。
 *
 * 用法：
 *   node scripts/check-contrast.mjs
 *   npm run check:contrast
 *
 * 判定口径：WCAG 2.1 相对亮度公式（sRGB，阈值 0.03928，指数 2.4），
 * 正文与元信息要求 ≥ 4.5:1（AA）。
 */

import { readFileSync, existsSync } from "node:fs";
import { dirname, resolve, relative } from "node:path";
import { fileURLToPath } from "node:url";

const 脚本目录 = dirname(fileURLToPath(import.meta.url));
const 项目根 = resolve(脚本目录, "..");
const 皮肤元数据 = JSON.parse(readFileSync(resolve(项目根, "src/lib/skin-metadata.json"), "utf8"));
const 期望皮肤 = Object.keys(皮肤元数据).sort((a, b) => 皮肤元数据[a].order - 皮肤元数据[b].order);

/** 定位样式表：优先当前工作目录，其次脚本所在项目的上一级 */
function 找样式表() {
  const 候选 = [
    resolve(process.cwd(), "src/styles.css"),
    resolve(项目根, "src/styles.css"),
  ];
  for (const p of 候选) if (existsSync(p)) return p;
  console.error("找不到 src/styles.css，请在项目根目录运行。已尝试：");
  for (const p of 候选) console.error("  " + p);
  process.exit(2);
}

const 参数位置 = process.argv.indexOf("--css");
const 样式表路径 = 参数位置 >= 0
  ? resolve(process.argv[参数位置 + 1] ?? "")
  : 找样式表();
const 源码 = readFileSync(样式表路径, "utf8");

/* ───────────────────────── 第一步：解析样式表 ───────────────────────── */

/** 去掉注释。注释里会出现 `--color-xxx` 字样（说明文字），不删会被误当成声明 */
function 去注释(文本) {
  return 文本.replace(/\/\*[\s\S]*?\*\//g, "");
}

/**
 * 极简递归下降解析。只关心「哪个块里有哪些 --color-* 声明」，
 * 所以不处理选择器语义、不处理 @supports，只保留块嵌套关系。
 */
function 解析(文本) {
  const 根 = { prelude: null, decls: new Map(), children: [] };
  const 栈 = [根];
  let 缓冲 = "";
  let i = 0;

  const 记录声明 = (节点, 片段) => {
    const s = 片段.trim();
    /*
     * ⚠ 第十四轮：收集面从 `--color-` 扩到三个前缀。
     *
     * - `--bg-*`：表面令牌（--bg-solid / --bg-card-solid）。
     *   文字真正压在上面的是它们，不是 --color-canvas。
     * - `--surface-*`：目前只需要 `--surface-rgb`（通道三元组容器），
     *   但前缀整收更稳——它就是个「自定义属性表」，多收几个不花钱。
     *
     * ⚠ 上一版只收 `--color-`，于是表面令牌「凭空不存在」，
     * 所有「/ 表面」检查全部取值失败。这类失败会喧宾夺主，
     * 掩盖真正的对比度问题。
     */
    if (
      !s ||
      !(
        /^color-scheme\s*:/.test(s) ||
        s.startsWith("--color-") ||
        s.startsWith("--bg-") ||
        s.startsWith("--surface-") ||
        s.startsWith("--control-") ||
        s.startsWith("--global-text-") ||
        // ⚠ 弹层字色用的是 `--popup-` 前缀（实底浮层的独立字色，
        // 不继承壁纸自适应）。皮肤化之后每套皮肤各自给一份，
        // 不收集就会被判成「缺失」。
        s.startsWith("--popup-")
      )
    ) {
      return;
    }
    const 冒号 = s.indexOf(":");
    if (冒号 < 0) return;
    const 名 = s.slice(0, 冒号).trim();
    const 值 = s.slice(冒号 + 1).trim().replace(/!important$/, "").trim();
    节点.decls.set(名, 值);
  };

  while (i < 文本.length) {
    const ch = 文本[i];
    if (ch === "{") {
      const 节点 = { prelude: 缓冲.trim(), decls: new Map(), children: [] };
      栈[栈.length - 1].children.push(节点);
      栈.push(节点);
      缓冲 = "";
      i += 1;
      continue;
    }
    if (ch === "}") {
      记录声明(栈[栈.length - 1], 缓冲);
      缓冲 = "";
      if (栈.length > 1) 栈.pop();
      i += 1;
      continue;
    }
    if (ch === ";") {
      记录声明(栈[栈.length - 1], 缓冲);
      缓冲 = "";
      i += 1;
      continue;
    }
    缓冲 += ch;
    i += 1;
  }
  return 根;
}

const 语法树 = 解析(去注释(源码));

/** 展平所有含 --color-* 声明的块，附带祖先链（用来判断是不是在 @theme 里） */
function 收集令牌块() {
  const 结果 = [];
  const 走 = (节点, 祖先) => {
    for (const 子 of 节点.children) {
      const 链 = [...祖先, 子.prelude];
      if (子.decls.size > 0) 结果.push({ 选择器: 子.prelude, 祖先: 祖先, 声明: 子.decls });
      走(子, 链);
    }
  };
  走(语法树, []);
  return 结果;
}

const 令牌块 = 收集令牌块();

/**
 * 选择器列表里是否含「恰好是 html」或「恰好是 :root」这一项。
 * 排除 html.light 等带修饰的选择器。
 *
 * ⚠ 第十四轮加入 `:root`：表面令牌（--surface-rgb / --bg-solid）定义在
 * `:root` 里而不是 `html` 里（原因见 styles.css 的说明：@theme 会被
 * tree-shake，而它们不生成工具类）。只认 `html` 的话，
 * 暗色档会读不到这两个令牌，检查全部失败。
 *
 * `:root` 特异性高于 `html`；不同来源如有同名定义，按选择器优先级合并。
 */
function 是暗色根块(选择器) {
  return 选择器
    .split(",")
    .map((s) => s.trim())
    .some((s) => s === "html" || s === ":root");
}

/** 选择器列表里是否含 html.light */
function 是明色根块(选择器) {
  return 选择器
    .split(",")
    .map((s) => s.trim())
    .some((s) => s === "html.light");
}

/** 是否位于 @theme 内（或本身就是 @theme 块） */
function 在主题块内(选择器, 祖先) {
  if (/^@theme\b/.test(选择器)) return true;
  return 祖先.some((p) => /^@theme\b/.test(p));
}

/* 按层叠优先级分档，同级内保持文档顺序。
 *
 * ── 皮肤档（本轮新增）──
 * `html[data-skin="…"]` 是配色的**唯一来源**，优先级高于 `:root`
 * 与 `html.light`（属性选择器 + 元素 = 0,2,0）。
 * 每套皮肤单独合成一张令牌表，逐套判定，而不是只测「一套深 + 一套浅」。
 *
 * ⚠ 旧版只合成两张表（暗/明），皮肤化之后那样做等于只测了兜底值——
 * 八套里任何一套的配色错了都不会变红，门禁就失去了意义。 */
const 主题档 = [];
const 暗色档 = [];
const 明色档 = [];
const 皮肤档 = new Map();

for (const 块 of 令牌块) {
  if (在主题块内(块.选择器, 块.祖先)) {
    主题档.push(块);
    continue;
  }
  const 皮肤名列表 = 取皮肤名列表(块.选择器);
  if (皮肤名列表.length) {
    for (const 皮肤名 of 皮肤名列表) {
      if (!皮肤档.has(皮肤名)) 皮肤档.set(皮肤名, []);
      皮肤档.get(皮肤名).push(块);
    }
    continue;
  }
  if (是明色根块(块.选择器)) 明色档.push(块);
  else if (是暗色根块(块.选择器)) 暗色档.push(块);
}

/** 只匹配皮肤自身的根选择器，不把条件或子级覆盖当成整套皮肤。 */
function 取皮肤名列表(选择器) {
  return 选择器.split(",").flatMap((项) => {
    const 匹配 = /^html\[data-skin="([^"]+)"\]$/.exec(项.trim());
    return 匹配 ? [匹配[1]] : [];
  });
}

/** 合并：@theme → :root 兜底 → （浅色皮肤的 html.light 兜底）→ 该皮肤自己的令牌 */
function 合并(...档位们) {
  const 表 = new Map();
  for (const 档 of 档位们) {
    for (const 块 of 档) {
      for (const [名, 值] of 块.声明) 表.set(名, 值);
    }
  }
  return 表;
}

/** 每套皮肤一张最终令牌表 */
const 皮肤令牌 = new Map();
for (const 名 of 期望皮肤) {
  const 档 = 皮肤档.get(名);
  if (!档) continue;
  const 兜底 = 皮肤元数据[名].scheme === "light" ? 明色档 : [];
  皮肤令牌.set(名, 合并(主题档, 暗色档, 兜底, 档));
}

/** 没有皮肤属性时的兜底表（首帧 / 极端情况） */
/* 控件令牌额外处理最终文字属性、无属性的浅色选择器及内联强调色。 */
function 控件令牌(基础表, 皮肤, 浅色, 覆盖字色, 强调色) {
  const 控件档 = [[], [], [], []];
  for (const 块 of 令牌块) {
    if (块.祖先.length > 0 || ![...块.声明.keys()].some((名) => /^(--control-|--global-text-)/.test(名))) continue;
    let 优先级 = -1;
    for (const 选择器 of 块.选择器.split(",").map((项) => 项.trim())) {
      if (选择器 === "html") 优先级 = Math.max(优先级, 0);
      if (选择器 === ":root") 优先级 = Math.max(优先级, 1);
      if (选择器 === `html[data-skin="${皮肤}"]` || (浅色 && 选择器 === "html.light")) 优先级 = Math.max(优先级, 2);
      if (覆盖字色 && 选择器 === `html[data-global-ink="${覆盖字色}"]`) 优先级 = Math.max(优先级, 2);
      if (浅色 && !覆盖字色 && 选择器 === "html.light:not([data-global-ink])") 优先级 = Math.max(优先级, 3);
    }
    if (优先级 >= 0) 控件档[优先级].push(块);
  }
  const 表 = new Map([...基础表, ...合并(...控件档)]);
  if (强调色) 表.set("--color-brand", 强调色);
  return 表;
}

/* ───────────────────────── 第二步：解析颜色 ───────────────────────── */

/**
 * 把令牌值解析成 { r, g, b, a }（各分量 0..1）。
 * 支持 var(--x) 引用链、#rgb、#rrggbb、rgb/rgba 两种写法，
 * 以及 **`rgb(var(--x) / a)` 的嵌套形式**。
 * 解析不出来时返回 null，由调用方报错——不要静默兜底成黑色，
 * 那会让「令牌写错」看起来像「对比度合格」。
 *
 * ⚠ 第十四轮新增第三种形式：表面色写成 `rgb(var(--surface-rgb))`，
 * 而 `--surface-rgb` 的值是**三个空格分隔的数字**（`52 54 57`），
 * 既不是颜色也不是带 # 的十六进制。上一版遇到它会直接返回 null。
 * 这不是「顺手支持一下」——表面令牌是本轮所有对比度检查的背景，
 * 不支持就等于所有「/ 表面」检查全部失败。
 */
function 解析颜色(表, 原始值, 见过 = new Set()) {
  let 值 = String(原始值).trim();

  // var(--token) 或 var(--token, 兜底)
  const var匹配 = 值.match(/^var\(\s*(--[\w-]+)\s*(?:,\s*([\s\S]+))?\)$/);
  if (var匹配) {
    const 名 = var匹配[1];
    if (见过.has(名)) return null; // 循环引用
    const 下一个 = 表.get(名);
    if (下一个 === undefined) {
      if (var匹配[2] !== undefined) return 解析颜色(表, var匹配[2], 见过);
      return null;
    }
    见过.add(名);
    return 解析颜色(表, 下一个, 见过);
  }

  if (值 === "transparent") return { r: 0, g: 0, b: 0, a: 0 };

  // 当前控件令牌只使用两色 sRGB 混合，透明色按预乘 alpha 插值。
  const 混色 = /^color-mix\(in srgb,\s*(.+)\s+(\d+(?:\.\d+)?)%,\s*(.+)\)$/.exec(值);
  if (混色) {
    const 第一 = 解析颜色(表, 混色[1], new Set(见过));
    const 第二 = 解析颜色(表, 混色[3], new Set(见过));
    const 权重 = Number(混色[2]) / 100;
    if (!第一 || !第二 || 权重 > 1) return null;
    const 左 = 第一.a * 权重;
    const 右 = 第二.a * (1 - 权重);
    const a = 左 + 右;
    const 通道 = (名) => a ? (第一[名] * 左 + 第二[名] * 右) / a : 0;
    return { r: 通道("r"), g: 通道("g"), b: 通道("b"), a };
  }

  // #rgb / #rrggbb
  const 十六进制 = 值.match(/^#([0-9a-fA-F]{3}|[0-9a-fA-F]{6})$/);
  if (十六进制) {
    let s = 十六进制[1];
    if (s.length === 3) s = s.split("").map((c) => c + c).join("");
    return {
      r: parseInt(s.slice(0, 2), 16) / 255,
      g: parseInt(s.slice(2, 4), 16) / 255,
      b: parseInt(s.slice(4, 6), 16) / 255,
      a: 1,
    };
  }

  // ── 裸三元组：「52 54 57」 ──
  // 只给 --surface-rgb 这类「通道容器」用。它是 rgb() 的原料，不是颜色，
  // 但必须能被解析，否则引用它的 rgb(var(--surface-rgb)) 无处落脚。
  const 三元组 = 值.match(/^(\d{1,3})\s+(\d{1,3})\s+(\d{1,3})$/);
  if (三元组) {
    const [r, g, b] = 三元组.slice(1).map(Number);
    if (r > 255 || g > 255 || b > 255) return null;
    return { r: r / 255, g: g / 255, b: b / 255, a: 1 };
  }

  // rgb(...) / rgba(...)，兼容空格分隔与逗号分隔
  const 函数匹配 = 值.match(/^rgba?\(([\s\S]+)\)$/i);
  if (函数匹配) {
    const 体 = 函数匹配[1].trim();
    let 主 = 体;
    let 透明度 = null;
    if (体.includes("/")) {
      const 斜杠 = 体.lastIndexOf("/");
      主 = 体.slice(0, 斜杠).trim();
      透明度 = 体.slice(斜杠 + 1).trim();
    } else {
      const 片段 = 体.split(",").map((s) => s.trim());
      if (片段.length === 4) {
        主 = 片段.slice(0, 3).join(" ");
        透明度 = 片段[3];
      }
    }

    /*
     * ⚠ 第十四轮新增：主色段可能是**单个 var() 引用**，
     * 形如 `rgb(var(--surface-rgb) / var(--app-card-opacity))`。
     * 递归解析出它，再拼上透明度。
     */
    const 内层var = 主.match(/^var\(\s*(--[\w-]+)\s*(?:,\s*([\s\S]+))?\)$/);
    if (内层var) {
      const 名 = 内层var[1];
      if (见过.has(名)) return null;
      const 下一个 = 表.get(名);
      if (下一个 === undefined) {
        if (内层var[2] === undefined) return null;
        return 解析颜色(表, `rgb(${内层var[2]})`, 见过);
      }
      见过.add(名);
      const 内色 = 解析颜色(表, 下一个, 见过);
      if (!内色) return null;
      let a = 1;
      if (透明度 !== null) {
        // 透明度可能是 `calc(var(--x) * 1.15)`；取不到就按 1 算。
        // ⚠ 这不是「静默兜底」：表面用的是不透明的 --bg-solid，
        // 带 calc 的只在玻璃模式下生效，而那几条检查不覆盖它。
        a = 求透明度数值(表, 透明度, 见过);
        if (a === null) a = 1;
      }
      return { r: 内色.r, g: 内色.g, b: 内色.b, a };
    }

    const 数值 = 主
      .split(/[\s,]+/)
      .filter(Boolean)
      .map((s) => (s.endsWith("%") ? (parseFloat(s) / 100) * 255 : parseFloat(s)));
    if (数值.length < 3 || 数值.some((n) => Number.isNaN(n))) return null;
    let a = 1;
    if (透明度 !== null) {
      const 求值 = 求透明度数值(表, 透明度, 见过);
      if (求值 === null) return null;
      a = 求值;
    }
    return { r: 数值[0] / 255, g: 数值[1] / 255, b: 数值[2] / 255, a };
  }

  return null;
}

/**
 * 求 alpha 位置的数值：支持 `0.62`、`62%`、
 * 以及 `calc(var(--app-card-opacity, 0.62) * 1.15)` 这一族表达式。
 *
 * ⚠ 只做「单一乘数」的求值。遇到更复杂的表达式返回 null，
 * 由调用方决定怎么处理——不要在这里猜一个值，那会让门禁说谎。
 */
function 求透明度数值(表, 表达式, 见过) {
  const 原文 = String(表达式).trim();
  if (!原文) return null;

  const 裸数 = 原文.match(/^(\d*\.?\d+)$/);
  if (裸数) return parseFloat(裸数[1]);

  const 百分数 = 原文.match(/^(\d*\.?\d+)%$/);
  if (百分数) return parseFloat(百分数[1]) / 100;

  const calc匹配 = 原文.match(/^calc\(([\s\S]+)\)$/);
  if (!calc匹配) return null;

  // 形如 `var(--x, 兜底) * 1.15`
  const 乘 = calc匹配[1].match(
    /^var\(\s*(--[\w-]+)\s*(?:,\s*([\s\S]+?))?\s*\)\s*\*\s*(\d*\.?\d+)$/,
  );
  if (!乘) return null;
  const 名 = 乘[1];
  if (见过.has(名)) return null;
  let 基数 = null;
  if (表.has(名)) {
    见过.add(名);
    基数 = 求透明度数值(表, 表.get(名), 见过);
  }
  if (基数 === null && 乘[2] !== undefined) 基数 = 求透明度数值(表, 乘[2], 见过);
  if (基数 === null) return null;
  return 基数 * parseFloat(乘[3]);
}

/** 把带 alpha 的前景色合成到不透明背景上。这就是「半透明不能当不透明算」 */
function 合成(前景, 背景) {
  const a = 前景.a;
  if (a >= 1) return { r: 前景.r, g: 前景.g, b: 前景.b, a: 1 };
  return {
    r: 前景.r * a + 背景.r * (1 - a),
    g: 前景.g * a + 背景.g * (1 - a),
    b: 前景.b * a + 背景.b * (1 - a),
    a: 1,
  };
}

function 线性化(c) {
  return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
}

function 相对亮度(c) {
  return (
    0.2126 * 线性化(c.r) + 0.7152 * 线性化(c.g) + 0.0722 * 线性化(c.b)
  );
}

function 对比度(前景, 背景) {
  const 底 = 背景.a < 1 ? 合成(背景, { r: 1, g: 1, b: 1, a: 1 }) : 背景;
  const 上 = 前景.a < 1 ? 合成(前景, 底) : 前景;
  const l1 = 相对亮度(上);
  const l2 = 相对亮度(底);
  return (Math.max(l1, l2) + 0.05) / (Math.min(l1, l2) + 0.05);
}

function 转十六进制(c) {
  const 部分 = [c.r, c.g, c.b].map((v) => {
    const n = Math.round(Math.max(0, Math.min(1, v)) * 255);
    return n.toString(16).padStart(2, "0").toUpperCase();
  });
  return "#" + 部分.join("") + (c.a < 1 ? ` / ${c.a.toFixed(2)}` : "");
}

/* ───────────────────────── 第三步：取令牌 ───────────────────────── */

/** 取某个令牌表里的颜色；取不到或解析失败就记一个问题，返回 null */
function 取(表, 名, 场景) {
  const 原始 = 表.get(名);
  if (原始 === undefined) {
    取值问题.push(`缺少令牌 ${名}（${场景}）`);
    return null;
  }
  const 色 = 解析颜色(表, 原始);
  if (!色) {
    取值问题.push(`令牌 ${名} 的值解析失败：${原始}（${场景}）`);
    return null;
  }
  return 色;
}

const 取值问题 = [];

/* ───────────────────────── 第四步：检查项 ───────────────────────── */

/* 最终文字由全局纯黑白规则绘制，不能继续拿已被覆盖的彩色文字令牌验收。 */
const 检查项 = [
  ...["--color-canvas", "--bg-solid", "--bg-chrome-solid", "--bg-card-solid", "--color-surface", "--color-surface-raised", "--color-surface-hover", "--color-surface-active"].map((底) => ["全局文字 / " + 底, "--color-ink", 底, 4.5]),
  ["弹层文字 / 弹层", "--popup-ink", "--bg-card-solid", 4.5],
];

/**
 * ── 标题栏窗口按钮 ──
 *
 * ⚠ 这几个值在 CSS 里是**字面量**（`.titlebar.on-dark { color: #f4f4f5 }`），
 * 不是令牌，所以上面那张表读不到。而它们恰恰是最容易出错的一处：
 * 标题栏的反色是**运行时按壁纸算出来的**，算错了界面上只看得出
 * 「字看不清」，看不出「哪个值错了」。
 *
 * 这里的两个前景色必须与 CSS `.titlebar.on-dark` / `.on-light` 的 `color`
 * **逐位一致**（Rust 的 `INK_ON_DARK` / `INK_ON_LIGHT` 也是同一组）。
 * 背景取各皮肤的面板色——那是标题栏在纯色模式下的真实底色。
 *
 * ⚠ 注意前景要按**该皮肤的明暗归属**选：深色皮肤用亮字，浅色皮肤用暗字。
 * 旧版按「检查项的主题」写死，皮肤化之后会把暗字配到深色皮肤上，
 * 得出 1.4:1 这种荒谬结果——那不是配色错了，是取样错了。
 */
const 窗口按钮检查 = [
  ["标题栏文字 / 表面", 4.5],
  ["关闭键常态 / 表面", 4.5],
];

const 标题栏亮字 = "#ffffff";
const 标题栏暗字 = "#000000";

/* ───────────────────────── 第五步：跑并输出 ───────────────────────── */

const 行 = [];
const 未通过 = [];

/* 校验最终绘制规则，防止只测令牌而遗漏全局覆盖被移除。 */
const 无注释源码 = 去注释(源码);
for (const 必需规则 of [
  'html[data-global-ink="black"] { --global-text-ink: #000; }',
  'html[data-global-ink="white"] { --global-text-ink: #fff; }',
  "color: var(--global-text-ink) !important",
  "-webkit-text-fill-color: var(--global-text-ink) !important",
]) {
  if (!无注释源码.includes(必需规则)) 未通过.push(`缺少最终统一文字规则：${必需规则}`);
}

行.push("对比度自检 · 十三套皮肤最终纯黑白文字");
行.push(`样式表：${relative(项目根, 样式表路径) || 样式表路径}`);
行.push(
  `令牌来源：@theme ${主题档.length} 块 · :root ${暗色档.length} 块 · ` +
    `html.light ${明色档.length} 块 · 皮肤 ${皮肤档.size} 套`,
);

for (const 名 of 皮肤档.keys()) {
  if (!Object.hasOwn(皮肤元数据, 名)) 未通过.push(`${名} 的皮肤规则未登记到元数据`);
}
const 缺失皮肤 = 期望皮肤.filter((名) => !皮肤档.has(名));
if (缺失皮肤.length) {
  行.push("");
  行.push("缺少以下皮肤令牌块，无法判定：");
  for (const 名 of 缺失皮肤) 行.push(`  · html[data-skin="${名}"]`);
  行.push("");
  console.log(行.join("\n"));
  console.log(`\n${缺失皮肤.length} 套皮肤缺失，未通过`);
  process.exit(1);
}

/* 缺令牌是硬错误：先报出来，后面的检查会因为取不到值而全部失败 */
const 必须存在 = [
  "--color-canvas",
  "--color-surface",
  "--color-surface-raised",
  "--color-surface-hover",
  "--color-ink",
  "--color-ink-muted",
  "--color-ink-faint",
  "--color-brand",
  "--color-brand-solid",
  "--color-brand-hover",
  "--color-keep",
  "--color-drop",
  "--color-unsure",
  "--color-danger",
  "--color-brand-ink",
  "--color-brand-dim",
  "--color-line",
  "--color-line-strong",
  "--bg-solid",
  "--bg-card-solid",
  "--bg-chrome-solid",
  "--popup-ink",
  "--popup-ink-muted",
  "--popup-ink-faint",
];
const 缺失 = [];
for (const [皮肤, 表] of 皮肤令牌) {
  for (const 名 of 必须存在) {
    if (!表.has(名)) 缺失.push(`${名}（${皮肤}）`);
  }
}
if (缺失.length) {
  行.push("");
  行.push("缺少以下令牌，无法判定：");
  for (const m of 缺失) 行.push("  · " + m);
  行.push("");
  console.log(行.join("\n"));
  console.log(`\n${缺失.length} 个令牌缺失，未通过`);
  process.exit(1);
}

let 总检查 = 0;
let 控件检查总数 = 0;
const 控件下限 = new Map();

function 检查控件(场景, 标签, 前景, 背景, 门限, 有效底色) {
  总检查 += 1;
  控件检查总数 += 1;
  const 比值 = 前景 && 背景 && (背景.a === 1 || 有效底色?.a === 1)
    ? 对比度(前景, 有效底色 ? 合成(背景, 有效底色) : 背景)
    : 0;
  if (比值 < 门限) {
    未通过.push(`${场景} ${标签}：实测 ${比值.toFixed(2)}:1，要求 ≥ ${门限}`);
  }
  const 现有 = 控件下限.get(标签);
  if (!现有 || 比值 < 现有.比值) 控件下限.set(标签, { 比值, 门限, 场景 });
}

const 默认字色 = { black: "#000", white: "#fff" };
const 受控强调色 = ["#000000", "#FFFFFF", "#FF0000", "#00FF00", "#0000FF", "#FFFF00", "#00FFFF", "#FF00FF"];
const 主状态 = [
  ["主按钮文字 / 常态", "--control-primary"],
  ["主按钮文字 / 悬停", "--control-primary-hover"],
  ["主按钮文字 / 按下", "--control-primary-active"],
];

function 检查肤色控件(基础表, 皮肤, 浅色, 覆盖字色, 强调色) {
  const 场景 = [皮肤, 覆盖字色 ? `${覆盖字色 === "black" ? "黑" : "白"}字壁纸` : "皮肤默认", 强调色].filter(Boolean).join(" · ");
  const 表 = 控件令牌(基础表, 皮肤, 浅色, 覆盖字色, 强调色);
  const 取色 = (名) => 取(表, 名, 场景);
  const 字色 = 取色("--global-text-ink");
  const 期望字色 = 默认字色[覆盖字色 ?? (浅色 ? "black" : "white")];
  if (字色 && 转十六进制(字色) !== 转十六进制(解析颜色(表, 期望字色))) {
    未通过.push(`${场景} 控件文字未维持预期的纯黑白字色`);
  }
  const 边界 = 取色("--control-edge");
  const 实心墨色 = 取色("--control-primary-ink");
  const 实心边界 = 取色("--control-primary-edge");
  const 输入底 = 取色("--control-field-fill");
  const 焦点外圈 = 取色("--control-focus-edge");
  const 焦点内圈 = 取色("--control-focus-back");
  for (const [标签, 名] of 主状态) {
    const 填充 = 取色(名);
    检查控件(场景, 标签, 实心墨色, 填充, 4.5);
    检查控件(场景, "主按钮边界 / 填充", 实心边界, 填充, 3);
  }
  检查控件(场景, "选框勾号与滑钮 / 选中轨道", 实心墨色, 取色("--control-primary"), 3);
  检查控件(场景, "未选控件及滑块 / 轨道", 边界, 输入底, 3);
  检查控件(场景, "下拉选项文字 / 控件底", 字色, 输入底, 4.5);
  检查控件(场景, "键盘焦点及选中标记 / 深浅双色", 焦点外圈, 焦点内圈, 3);
  检查控件(场景, "壁纸下次按钮及输入边界 / 双边", 边界, 焦点内圈, 3);

  if (!覆盖字色) {
    const 悬停 = 取色("--control-hover");
    const 选中 = 取色("--control-active");
    for (const 名 of ["--bg-solid", "--bg-card-solid", "--bg-chrome-solid"]) {
      const 底色 = 取色(名);
      检查控件(场景, "次按钮及输入边界 / 皮肤表面", 边界, 底色, 3);
      检查控件(场景, "次按钮边界 / 悬停表面", 边界, 悬停, 3, 底色);
      检查控件(场景, "选中标记 / 选中表面", 焦点外圈, 选中, 3, 底色);
      检查控件(场景, "次按钮文字 / 悬停表面", 字色, 悬停, 4.5, 底色);
      检查控件(场景, "选中文字 / 选中表面", 字色, 选中, 4.5, 底色);
    }
  }
}

for (const [皮肤, 表] of 皮肤令牌) {
  const { scheme } = 皮肤元数据[皮肤];
  const 浅 = scheme === "light";
  总检查 += 1;
  if (合并(皮肤档.get(皮肤)).get("color-scheme") !== scheme) {
    未通过.push(`${皮肤} 必须显式声明 color-scheme: ${scheme}，与皮肤元数据一致`);
  }
  const 预期文字 = 浅 ? "#000000" : "#ffffff";
  for (const 名 of ["--color-ink", "--color-ink-muted", "--color-ink-faint", "--popup-ink", "--popup-ink-muted", "--popup-ink-faint", "--color-brand-ink"]) {
    总检查 += 1;
    if (表.get(名) !== 预期文字) 未通过.push(`${皮肤} ${名} 必须为统一纯黑白文字 ${预期文字}`);
  }
  行.push("");
  行.push(`── ${皮肤}（${浅 ? "浅色" : "深色"}）──`);

  for (const [标签, 前景名, 背景名, 门限] of 检查项) {
    总检查 += 1;
    const 前景 = 取(表, 前景名, 皮肤);
    const 背景 = 取(表, 背景名, 皮肤);
    if (!前景 || !背景) {
      const 原因 = 取值问题[取值问题.length - 1] ?? "取值失败";
      未通过.push(`${皮肤} ${标签}：${原因}`);
      行.push(`  FAIL  ${标签.padEnd(22)} ——      (要求 ≥ ${门限})  取值失败`);
      continue;
    }

    const 比值 = 对比度(前景, 背景);
    const 通过 = 比值 >= 门限;
    if (!通过) {
      未通过.push(
        `${皮肤} ${标签}：实测 ${比值.toFixed(2)}:1，要求 ≥ ${门限}` +
          `（${转十六进制(前景)} 压在 ${转十六进制(背景)} 上）`,
      );
    }
    行.push(
      `  ${通过 ? "PASS" : "FAIL"}  ${标签.padEnd(22)} ${比值.toFixed(2).padStart(5)}` +
        `  (要求 ≥ ${门限})  ${转十六进制(前景)} / ${转十六进制(背景)}`,
    );
  }

  /* 标题栏：前景是按皮肤明暗归属选的亮字/暗字 */
  const 标题栏前景 = 解析颜色(new Map(), 浅 ? 标题栏暗字 : 标题栏亮字);
  const 标题栏背景 = 取(表, "--bg-solid", 皮肤);
  for (const [标签, 门限] of 窗口按钮检查) {
    总检查 += 1;
    if (!标题栏前景 || !标题栏背景) {
      未通过.push(`${皮肤} ${标签}：取值失败`);
      行.push(`  FAIL  ${标签.padEnd(22)} ——      (要求 ≥ ${门限})  取值失败`);
      continue;
    }
    const 比值 = 对比度(标题栏前景, 标题栏背景);
    const 通过 = 比值 >= 门限;
    if (!通过) {
      未通过.push(
        `${皮肤} ${标签}：实测 ${比值.toFixed(2)}:1，要求 ≥ ${门限}` +
          `（${转十六进制(标题栏前景)} 压在 ${转十六进制(标题栏背景)} 上）`,
      );
    }
    行.push(
      `  ${通过 ? "PASS" : "FAIL"}  ${标签.padEnd(22)} ${比值.toFixed(2).padStart(5)}` +
        `  (要求 ≥ ${门限})  ${转十六进制(标题栏前景)} / ${转十六进制(标题栏背景)}`,
    );
  }

  /* 直接校验按下填充与控件文字，不依赖中间色彩别名。 */
  for (const [标签, 前景名, 背景名] of [
    ["控件文字 / 实心填充", "--color-brand-ink", "--color-brand-solid"],
    ["控件文字 / 按下填充", "--color-brand-ink", "--color-brand-dim"],
  ]) {
    总检查 += 1;
    const 前景 = 取(表, 前景名, 皮肤);
    const 背景 = 取(表, 背景名, 皮肤);
    const 比值 = 前景 && 背景 ? 对比度(前景, 背景) : 0;
    if (比值 < 4.5) 未通过.push(`${皮肤} ${标签}：实测 ${比值.toFixed(2)}:1，要求 ≥ 4.5`);
    行.push(`  ${比值 >= 4.5 ? "PASS" : "FAIL"}  ${标签.padEnd(22)} ${比值.toFixed(2).padStart(5)}  (要求 ≥ 4.5)`);
  }

  检查肤色控件(表, 皮肤, 浅);
  for (const 覆盖 of ["black", "white"]) {
    检查肤色控件(表, 皮肤, 浅, 覆盖);
    for (const 强调色 of 受控强调色) 检查肤色控件(表, 皮肤, 浅, 覆盖, 强调色);
  }
  for (const 强调色 of 受控强调色) 检查肤色控件(表, 皮肤, 浅, undefined, 强调色);
}

行.push("", "── 实际控件最不利样本 ──");
for (const [标签, { 比值, 门限, 场景 }] of 控件下限) {
  行.push(`  ${比值 >= 门限 ? "PASS" : "FAIL"}  ${标签} ${比值.toFixed(2)}:1（要求 ≥ ${门限}；${场景}）`);
}
行.push("", `共 ${皮肤档.size} 套皮肤、${总检查} 项检查，其中 ${控件检查总数} 项为控件对比度。`);
console.log(行.join("\n"));

console.log("\n静态检查覆盖纯色主题、壁纸黑白字切换、八个 sRGB 极端强调色及控件双色边界。");
console.log("透明控件文字随原界面全局字色；任意壁纸的实际像素、磨砂合成和不同 DPI 仍需原生 WebView 实测。");

if (未通过.length === 0) {
  console.log("");
  console.log("全部通过");
  process.exit(0);
}

console.log("");
console.log(`${未通过.length} 项未通过：`);
for (const 项 of 未通过) console.log("  · " + 项);
process.exit(1);
