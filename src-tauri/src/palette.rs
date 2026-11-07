//! 自适应配色：从背景图提取主色，推导出一整套可读的界面令牌。
//!
//! ── 这个模块存在的原因 ──
//!
//! 界面原来用一套固定的夜空蓝 + 紫罗兰。用户换上自己的壁纸之后，
//! 两件事会同时出问题：
//!
//! 1. **不协调**：紫罗兰的按钮压在橙色调照片上，像两套设计拼在一起；
//! 2. **看不清**：实测那张动漫插画在顶部 36px 的亮度是 160–231/255，
//!    半透明面板压上去之后，白字的对比度掉到 1.1:1——那不是「不够好看」，
//!    是读不了。
//!
//! 所以这里做两件事：取一个主色，再**推导**整套令牌。
//!
//! ── 关键口径：取到的色不能直接用 ──
//!
//! 从照片里采到的颜色，明度是随机的：采到一块高光就是很亮的颜色，
//! 直接做成按钮底色，白字立刻只剩 1.2:1。
//!
//! 因此这里把颜色的职责拆开：
//! - **色相与饱和度**来自图片（这才是「自适应」的意义）；
//! - **明度一律重算**，每个令牌有自己的轨道与对比度下限。
//!
//! ── 与既有静态令牌的关系 ──
//!
//! **不替换** `styles.css` 里的静态值，只作为覆盖层：
//! 前端把推导结果写进 `document.documentElement.style` 的行内变量，
//! 一旦移除这些行内变量，界面立刻回到静态默认值。
//! 这样「取色失败 / 没有背景图」的回落路径不需要任何额外代码——
//! 天然就是「什么都不注入」。
//!
//! ⚠ 本模块**不做 IO**：图片字节由调用方读好后传进来，本模块只做纯计算。
//! 这样它可以被单元测试直接覆盖，不需要真实文件系统。

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use serde::Serialize;

/// 推导出的一组界面令牌。
///
/// 字段名用 `snake_case`：`#[tauri::command]` 默认对**参数**做 camelCase 转换，
/// 但**返回值**是按 serde 的结构体定义序列化的。这里显式写 `rename_all`
/// 让前端拿到的键是 camelCase，与 `src/lib/types.ts` 的接口逐字对齐——
/// 前后端枚举/字段名不一致曾导致过整页白屏（见 memory.md 7.2）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PaletteTokens {
    /// 品牌色：图标、边框、选中态、焦点环。靠色相辨识，不拼正文对比度
    pub brand: String,
    /// 实心主按钮底色。**保证白字 ≥ 4.5:1**（唯一硬夹的一条）
    pub brand_solid: String,
    /// 主按钮悬停底色。比 brand_solid 再深一档，且同样保证白字 ≥ 4.5:1
    pub brand_hover: String,
    /// 品牌渐变的深端（Logo 用）
    pub brand_dim: String,
    /// 页面画布色（最底层）
    pub canvas: String,
    /// 内容区表面色
    pub surface: String,
    /// 卡片表面色，比 surface 略浅一阶
    pub surface_raised: String,
    /// 分隔线：主色相的低饱和变体，带 alpha
    pub line: String,
}

/* ───────────────────────── 颜色基础类型 ───────────────────────── */

/// sRGB 颜色，分量为 0–255。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

/// HSL，色相 0–360，饱和度与明度 0–1。
#[derive(Debug, Clone, Copy)]
pub struct Hsl {
    pub h: f64,
    pub s: f64,
    pub l: f64,
}

impl Rgb {
    pub fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    /// 转成 `#RRGGBB`。前端直接当 CSS 值用，因此**必须大写、必须带 #**。
    pub fn to_hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }
}

/// sRGB 分量线性化（WCAG 2.1 口径，阈值 0.03928、指数 2.4）。
fn linearize(channel: u8) -> f64 {
    let s = f64::from(channel) / 255.0;
    if s <= 0.039_28 {
        s / 12.92
    } else {
        ((s + 0.055) / 1.055).powf(2.4)
    }
}

/// WCAG 相对亮度，0–1。
pub fn relative_luminance(c: Rgb) -> f64 {
    0.2126 * linearize(c.r) + 0.7152 * linearize(c.g) + 0.0722 * linearize(c.b)
}

/// WCAG 对比度。参数顺序无关，结果恒 ≥ 1。
///
/// ⚠ 这里的公式必须与 `scripts/check-contrast.mjs` **逐位一致**。
/// 两处各写一份实现是刻意的（一个是 JS 门禁、一个是 Rust 运行时），
/// 但公式漂移会让「门禁全绿、界面却看不清」或反过来。
/// `与门禁脚本的公式一致` 那条测试守住了这个约定。
pub fn contrast_ratio(a: Rgb, b: Rgb) -> f64 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

pub fn rgb_to_hsl(c: Rgb) -> Hsl {
    let r = f64::from(c.r) / 255.0;
    let g = f64::from(c.g) / 255.0;
    let b = f64::from(c.b) / 255.0;

    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    // 用 `f64::midpoint` 而不是 `(max + min) / 2.0`：后者在接近 f64 上限
    // 的两个值上会溢出成 inf。这里的分量已归一化到 0–1，
    // 实际不会溢出，但标准库既然给了不溢出的写法，就没理由留一个
    // 「看着像有 bug」的算式。
    let l = f64::midpoint(max, min);
    let d = max - min;

    if d.abs() < f64::EPSILON {
        return Hsl { h: 0.0, s: 0.0, l };
    }

    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };

    let h = if (max - r).abs() < f64::EPSILON {
        ((g - b) / d + if g < b { 6.0 } else { 0.0 }) * 60.0
    } else if (max - g).abs() < f64::EPSILON {
        ((b - r) / d + 2.0) * 60.0
    } else {
        ((r - g) / d + 4.0) * 60.0
    };

    Hsl {
        h: h.rem_euclid(360.0),
        s: s.clamp(0.0, 1.0),
        l: l.clamp(0.0, 1.0),
    }
}

pub fn hsl_to_rgb(c: Hsl) -> Rgb {
    let h = c.h.rem_euclid(360.0);
    let s = c.s.clamp(0.0, 1.0);
    let l = c.l.clamp(0.0, 1.0);

    if s.abs() < f64::EPSILON {
        let v = (l * 255.0).round() as u8;
        return Rgb::new(v, v, v);
    }

    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;

    let channel = |t: f64| -> u8 {
        let mut t = t;
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        let v = if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 1.0 / 2.0 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        };
        (v.clamp(0.0, 1.0) * 255.0).round() as u8
    };

    Rgb::new(
        channel(h / 360.0 + 1.0 / 3.0),
        channel(h / 360.0),
        channel(h / 360.0 - 1.0 / 3.0),
    )
}

/* ───────────────────────── 明度求解 ───────────────────────── */

// 注：这里原有一个通用的 `solve_lightness(h, s, against, target, darker)`，
// 用二分求「与给定底色达到对比度」的明度。实际推导时发现它**不够用**：
// 品牌色需要的是「压暗到白字够读」，而那是 `ensure_white_contrast`
// 的职责（它还带地板与浮点兜底）。留着这个通用求解器只会成为一个
// 无人调用、也无人验证的死代码，因此删掉，避免两个相似实现并存。

/* ───────────────────────── 强调色候选过滤 ───────────────────────── */

/// 判断一个颜色是否适合当强调色（主色）。
///
/// 不直接取 `colors[0]`：okmain 的排序已经考虑了中心与彩度，
/// 但画面占比最大的颜色仍可能是肤色、天空或大面积灰白，
/// 其中有一部分做按钮底色会失控（过亮/过暗/近灰）。
pub fn is_accent_candidate(c: Rgb) -> bool {
    let hsl = rgb_to_hsl(c);
    // 近灰的直接跳过：做成强调色之后所有选中态都像灰色
    if hsl.s < 0.3 {
        return false;
    }
    // 过亮或过暗的跳过：作为按钮底色时白字对比度无法靠调明度救回来
    (0.15..=0.85).contains(&hsl.l)
}

/// 把强调色夹进适合做品牌色的区间，**保留色相**。
///
/// - 饱和度夹到 0.45–0.75：低于下限没有强调感，高于上限荧光刺眼；
/// - 明度夹到 0.45–0.65：这个区间是为「白字压在它上面」服务的。
///
/// ⚠ 色相**一点不动**。这正是「自适应」的全部意义：
/// 界面的色相关系来自用户那照片本身。
pub fn clamp_accent(hsl: Hsl) -> Hsl {
    Hsl {
        h: hsl.h,
        s: hsl.s.clamp(0.45, 0.75),
        l: hsl.l.clamp(0.45, 0.65),
    }
}

/// 保证白字压在这个颜色上达到 target 对比度；不足就逐步压暗明度。
///
/// ⚠ 只调明度，**不通过加饱和度来凑对比度**：
/// 提高饱和度会改变颜色的视觉重量，让按钮在整屏里显得抢眼，
/// 而它只是承载一个动作的底色。
///
/// ⚠ **走到下限仍不达标时，必须继续压暗而不能停在下限。**
/// 这是实测抓到的真实缺陷：黄色族（色相约 60°）在 S=0.75 时，
/// 即使 L 降到 0.30，白字也只有 3.5:1 —— 黄绿本来就天然高亮。
/// 停在下限会让「主按钮上的白字看不清」成为可达路径。
///
/// 现在的口径：**明度是唯一手段，不达标的颜色必须一直压到达标为止**，
/// 下限只用来防止压成纯黑（`MIN_LIGHTNESS`），而不是防住这个循环。
/// 极端情况下（几乎不可能）压到接近黑，此时色相已经看不出来——
/// 但「能读」优先于「有色相」，这是可读性的底线。
pub fn ensure_white_contrast(hsl: Hsl, target: f64) -> Hsl {
    const WHITE: Rgb = Rgb {
        r: 255,
        g: 255,
        b: 255,
    };
    /// 明度的绝对地板：低于这个值色相基本不可辨，但文字仍然清楚。
    const MIN_LIGHTNESS: f64 = 0.04;

    let mut l = hsl.l.clamp(0.0, 1.0);

    // 逐档压暗，直到白字达标或到达地板。
    while l > MIN_LIGHTNESS {
        let c = hsl_to_rgb(Hsl {
            h: hsl.h,
            s: hsl.s,
            l,
        });
        if contrast_ratio(c, WHITE) >= target {
            break;
        }
        l = (l - 0.02).max(MIN_LIGHTNESS);
        // 浮点累减在 l 很小时可能「减不动」，显式跳出避免死循环
        if l <= MIN_LIGHTNESS {
            break;
        }
    }

    // 最后一档兜底：若减到地板仍不达标（理论上只会在 target 极高时发生），
    // 用二分在 [0, l] 里找一个达标的明度；找不到就返回地板值。
    let at_floor = hsl_to_rgb(Hsl {
        h: hsl.h,
        s: hsl.s,
        l,
    });
    if contrast_ratio(at_floor, WHITE) < target && l > 0.0 {
        // 二分：找「刚好达标」的最大明度，保证颜色尽量深得少一点
        let (mut lo, mut hi) = (0.0_f64, l);
        let ok = |v: f64| {
            contrast_ratio(
                hsl_to_rgb(Hsl {
                    h: hsl.h,
                    s: hsl.s,
                    l: v,
                }),
                WHITE,
            ) >= target
        };
        if ok(0.0) {
            for _ in 0..24 {
                // `f64::midpoint` 而非 `(lo + hi) / 2.0`：后者是手动实现的
                // 中点，两个大值相加会溢出。这里是二分查找的标准写法，
                // 用它同时避免溢出与「看起来像手写二分」的告警。
                let mid = f64::midpoint(lo, hi);
                if ok(mid) {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            l = lo;
        }
    }

    Hsl {
        h: hsl.h,
        s: hsl.s,
        l,
    }
}

/* ───────────────────────── 主色提取 ───────────────────────── */

/// 从图片字节提取主色并推导令牌。
///
/// 返回 `None` 表示「这张图用不了自适应配色」——解码失败、图片为空、
/// 或者 okmain 一个候选都没给出。**这不是错误**：自适应配色是增强项，
/// 前端拿不到就静默回落静态令牌，不该弹任何提示。
pub fn extract_palette(image_bytes: &[u8]) -> Option<PaletteTokens> {
    let decoded = decode_for_palette(image_bytes)?;
    palette_from_image(&decoded)
}

/// 解码后、缩放到便于取值的 RGB 缓冲。
pub struct DecodedImage {
    /// 边长上限 256，因此在 `u16` 范围内；这里仍用 `u16` 直接对齐
    /// okmain 的 `InputImage::from_bytes` 签名，省掉一次转换
    pub width: u16,
    pub height: u16,
    /// `RGBRGB…` 排列，长度 = width * height * 3
    pub pixels: Vec<u8>,
}

/// 解码图片并缩到合适尺寸。
///
/// ⚠ **必须缩放**，理由有三条，每条都是实测或明确的性能事实：
/// 1. okmain 处理「合理尺寸」图片约 100 ms；4K 壁纸是它的十几倍；
/// 2. 取色的目的是拿「整体色感」，缩到 256 边长后色相分布几乎不变；
/// 3. 内存：3840×2560 的 RGBA 是 ~39 MB，缩放后不到 0.3 MB。
///
/// 用 `thumbnail` 而不是先解码再 `resize`：前者在解码阶段就按目标尺寸采样，
/// 大图的 CPU 与峰值内存都低一个量级。
fn decode_for_palette(image_bytes: &[u8]) -> Option<DecodedImage> {
    use image::ImageReader;
    use std::io::Cursor;

    const TARGET_EDGE: u32 = 256;

    let reader = ImageReader::new(Cursor::new(image_bytes))
        .with_guessed_format()
        .ok()?;
    let img = reader.decode().ok()?;
    if img.width() == 0 || img.height() == 0 {
        return None;
    }

    let small = img.thumbnail(TARGET_EDGE, TARGET_EDGE);
    // ⚠ okmain 的 `InputImage` 只认 `Rgb<u8>`，不认 `Rgba`。
    // 背景图几乎都是带 alpha 的 PNG，必须先拍平成 RGB，
    // 否则编译期就报 trait 不匹配（`TryFrom<&ImageBuffer<Rgba<u8>, _>>` 不存在）。
    let rgb = small.to_rgb8();

    // 缩到 256 边长后必然落在 u16 内；仍用 try_into 而不是 as，
    // 免得哪天 TARGET_EDGE 被调大到 65535 以上时静默截断。
    let width = u16::try_from(rgb.width()).ok()?;
    let height = u16::try_from(rgb.height()).ok()?;

    Some(DecodedImage {
        width,
        height,
        pixels: rgb.into_raw(),
    })
}

/* ───────────────────────── 标题栏明暗判定 ───────────────────────── */

/// 标题栏文字该用黑还是白。
///
/// ── 为什么在 Rust 侧算，不放在前端 ──
///
/// 原实现是前端 `detectTitlebarTone`：`<img src="http://bg.localhost/...">`
/// 画进 canvas 后 `getImageData` 读像素。
/// **这在 Tauri 里必然失败**：页面来源是 `tauri.localhost`（生产）或
/// `localhost:5273`（开发），而图片来自 `http://bg.localhost` —— 两者**不同源**，
/// canvas 被标记为「被污染」，`getImageData` 抛 `SecurityError`。
/// 那个异常被 `catch` 吞掉并返回 `null`，于是 `tone` 永远是 `null`，
/// **标题栏反色从来没生效过**，而且完全不报错。
///
/// 实测证据：壁纸顶部采样带平均相对亮度 **0.4345 > 0.36**，
/// 按算法应当判为 `on-light`（黑字），但标题栏的 className 里
/// 既没有 `on-light` 也没有 `on-dark` —— 说明采样返回值是 `null`。
///
/// 现在改由 Rust 读文件字节算，走的是同一条 `image` 解码链路，
/// 不经过浏览器、没有同源概念，也就没有这个问题。
///
/// ── 判据 ──
///
/// WCAG 相对亮度，阈值 **0.36**（与前端原实现一致，推导见下）：
/// 白字压在 L=0.36 的背景上是 1.05/(0.41+0.05)≈2.3:1，
/// 黑字压在同一背景上是 (0.41+0.05)/0.05≈9.2:1 —— 黑字明显更稳。
/// 真正的交叉点在 L≈0.18（两者约 4.6:1），所以 0.36 已经偏保守，
/// 意在宁可早一点切成黑字，也不要在中等灰上放白字发虚。
pub fn titlebar_tone(image_bytes: &[u8]) -> Option<TitlebarTone> {
    let decoded = decode_for_palette(image_bytes)?;
    Some(tone_from_image(&decoded))
}

/// 标题栏明暗档。序列化成前端认识的两个字符串。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum TitlebarTone {
    /// 背景偏暗 → 用白字
    OnDark,
    /// 背景偏亮 → 用黑字
    OnLight,
}

/// 采样带占图片高度的比例。
///
/// 取顶部 10%：比真正的 36px 标题栏略宽，避免只采到一两行像素、
/// 被一根高光柱子带偏。壁纸是 `cover` 铺满，所以「图片顶部」
/// 与「窗口顶部」在视觉上基本对应。
const TITLEBAR_BAND: f32 = 0.10;

/// 面板底色（与 CSS 的 `--surface-rgb` 必须一致）。深色主题是 `52 54 57`。
///
/// ⚠ 这里写死是有意的，但它**必须与 styles.css 的 `--surface-rgb` 同步**。
/// 两处各写一份是因为一份在 Rust（算明暗档）、一份在 CSS（真上色），
/// 没有共享通道；`面板底色常量与_css_一致` 那条测试守住这个约定。
pub const SURFACE_DARK: Rgb = Rgb {
    r: 52,
    g: 54,
    b: 57,
};
/// 明色主题的面板底色（与 `html.light` 的 `--surface-rgb` 一致）。
pub const SURFACE_LIGHT: Rgb = Rgb {
    r: 255,
    g: 255,
    b: 255,
};

/// 深色主题的压暗色（与 CSS `.bg-layer::before` 的 `rgb(8 8 10 / dim)` 对齐）。
const SCRIM_DARK: Rgb = Rgb { r: 8, g: 8, b: 10 };
/// 明色主题的压暗色（与 CSS `html.light .bg-layer::before` 的
/// `rgb(244 246 250 / dim)` 对齐）。
///
/// ⚠⚠ **明色主题的压暗是「提亮」而不是「压暗」。** ⚠⚠
/// 这条曾经漏掉，导致浅色主题下所有判定都偏暗：
/// 白面板上叠一层近黑色，算出来必然比实际暗得多。
const SCRIM_LIGHT: Rgb = Rgb {
    r: 244,
    g: 246,
    b: 250,
};

/// 标题栏文字的两个候选色，必须与 CSS 里 `.titlebar.on-dark` /
/// `.titlebar.on-light` 的 `color` **逐位一致**。
///
/// 判定就是拿这两个值去比对比度、选高的那个——所以它们不是装饰，
/// 而是算法的输入。改 CSS 的颜色就必须同步改这里，否则「判定选出来的
/// 那一个」并不是「实际画上去的那一个」。
const INK_ON_DARK: Rgb = Rgb {
    r: 244,
    g: 244,
    b: 245,
}; // = #f4f4f5
const INK_ON_LIGHT: Rgb = Rgb {
    r: 24,
    g: 24,
    b: 27,
}; // = #18181b

/// 标题栏实际压在什么颜色上。
///
/// ── 为什么需要这个结构 ──
///
/// 旧实现直接拿**壁纸原图**的亮度判明暗。那在「标题栏是透明浮在壁纸上」
/// 的布局里成立，但现在的布局是：标题栏在 `.app-shell` **内部**，
/// 它坐在「壁纸 × 壁纸不透明度 × 压暗 × 面板膜」的**合成色**上。
///
/// 实测反例（白壁纸 + 深色主题默认参数 opacity 0.85 / dim 0.28 / card 0.62）：
///   壁纸 255 → 乘 0.85 叠在面板色上 → 压暗 28% → 面板膜 62%
///   → 约 **#5E5E5E（L≈0.113，偏暗）**
/// 旧代码只看原图 255，判 `OnLight` 输出**黑字**，而黑字压在 #5E5E5E 上
/// 对比度只有 2.6:1，还配了白色文字阴影——用户看到的就是「字有重影、看不清」。
///
/// 所以判定必须走合成色。这个结构承载「合成所需的全部参数」。
#[derive(Debug, Clone, Copy)]
pub struct ToneContext {
    /// 壁纸层自身不透明度（`bg.opacity`，0–1）
    pub bg_opacity: f32,
    /// 壁纸上那层遮罩的强度（`bg.dim`，0–1）
    pub bg_dim: f32,
    /// 面板膜的覆盖率（`bg.card_opacity`，0–1）。1 = 面板完全不透明，壁纸透不上来
    pub card_opacity: f32,
    /// 面板底色
    pub surface: Rgb,
    /// 壁纸上那层遮罩的颜色。深色主题近黑、明色主题近白，**必须按主题给**
    pub scrim: Rgb,
}

impl ToneContext {
    /// 深色主题 + 玻璃模式下的默认上下文。测试与兜底用。
    pub fn dark_glass() -> Self {
        Self {
            bg_opacity: 0.85,
            bg_dim: 0.28,
            card_opacity: 0.62,
            surface: SURFACE_DARK,
            scrim: SCRIM_DARK,
        }
    }

    /// 明色主题 + 玻璃模式下的默认上下文。
    pub fn light_glass() -> Self {
        Self {
            bg_opacity: 0.85,
            bg_dim: 0.28,
            card_opacity: 0.62,
            surface: SURFACE_LIGHT,
            scrim: SCRIM_LIGHT,
        }
    }

    /// 按主题构造：面板色与遮罩色一起切换。
    ///
    /// ⚠ **不要只换 `surface` 而忘了 `scrim`。** 明色主题的遮罩是浅色的，
    /// 若沿用近黑遮罩，算出的合成色会系统性偏暗，
    /// 于是「白面板 + 亮壁纸」会被判成该用白字——白字压白底，彻底看不见。
    pub fn for_theme(light: bool) -> Self {
        if light {
            Self::light_glass()
        } else {
            Self::dark_glass()
        }
    }

    /// 把壁纸某个采样像素换算成「标题栏那里真正看到的颜色」。
    ///
    /// 四步，与 CSS 的合成顺序一一对应：
    /// 1. 壁纸层 `opacity`：叠在**面板底色**上（不是纯黑！玻璃模式下
    ///    壁纸层下面透出的正是面板色，明色主题下那就是白色）；
    /// 2. 遮罩层：叠一层 `scrim`，强度 `bg_dim`；
    /// 3. 面板膜：覆盖率 `card_opacity` 的面板色压在上面。
    ///
    /// ⚠ 顺序不能换：CSS 里就是「图 → 遮罩 → 面板」，换成先叠面板
    /// 再遮罩，亮度会系统性偏低，浅色壁纸会被误判成暗。
    ///
    /// ⚠ 公开可见：`adaptive_text` 模块要用同一条合成规则做分区域取样。
    /// **不许在别处再写一份合成公式**——两处公式漂移会让标题栏与正文
    /// 对同一张壁纸给出不同结论，而那种 bug 几乎无法归因。
    pub fn composite(&self, wallpaper: Rgb) -> Rgb {
        let k = self.bg_opacity.clamp(0.0, 1.0);
        let dim = self.bg_dim.clamp(0.0, 1.0);
        let cover = self.card_opacity.clamp(0.0, 1.0);

        let channel = |src: u8, scrim: u8, surface: u8| -> u8 {
            let s = f32::from(src);
            let base = f32::from(surface);
            // 1. 壁纸层不透明度：叠在面板底色上
            let mut v = s * k + base * (1.0 - k);
            // 2. 遮罩：v = v*(1-dim) + scrim*dim
            v = v * (1.0 - dim) + f32::from(scrim) * dim;
            // 3. 面板膜：v = v*(1-cover) + surface*cover
            v = v * (1.0 - cover) + base * cover;
            v.round().clamp(0.0, 255.0) as u8
        };

        Rgb {
            r: channel(wallpaper.r, self.scrim.r, self.surface.r),
            g: channel(wallpaper.g, self.scrim.g, self.surface.g),
            b: channel(wallpaper.b, self.scrim.b, self.surface.b),
        }
    }
}

/// 从已解码的壁纸判定标题栏明暗，**考虑壁纸与面板的合成**。
///
/// 这是真正被 `get_titlebar_tone` 调用的入口。`tone_from_image` 保留为
/// 「只看原图」的纯函数，供单测对比两种实现的差别。
pub fn tone_from_image_with_context(img: &DecodedImage, ctx: ToneContext) -> TitlebarTone {
    let band = average_band(img, ctx);
    tone_of(band)
}

/// 只看面板底色定档。实色模式（壁纸被完全挡住）用这个。
pub fn tone_from_surface(surface: Rgb) -> TitlebarTone {
    tone_of(surface)
}

/// 从文件字节直接判定（带合成上下文）。命令层调这个。
pub fn titlebar_tone_with_context(bytes: &[u8], ctx: ToneContext) -> Option<TitlebarTone> {
    let decoded = decode_for_palette(bytes)?;
    Some(tone_from_image_with_context(&decoded, ctx))
}

/// 解码图片供**分区域**取样使用。
///
/// 与 `extract_palette` / `titlebar_tone_with_context` 共用同一条
/// `decode_for_palette` 链路——缩放尺寸、拍平 RGBA、错误吞掉的口径
/// 全部一致。`adaptive_text` 模块需要拿到 `DecodedImage` 本体
/// （而不是某个判定结果），因为要按窗口分区分别算，
/// 所以这里只做一个可见性转接，不复制任何解码逻辑。
///
/// ⚠ 不在这里缓存：调用方（命令层）已经用 `spawn_blocking` 包住，
/// 且壁纸只在换图/改参数时重算，一次解码约几十毫秒，不值得再加一层缓存。
pub fn decode_for_adaptive(bytes: &[u8]) -> Option<DecodedImage> {
    decode_for_palette(bytes)
}

/// 明暗判定的唯一出口：一个颜色 → 一档。
///
/// ── ⚠⚠ 第二十四轮：从「固定阈值」改成「对比度选优」 ⚠⚠ ──
///
/// 旧实现是 `if luminance > 0.36 { OnLight } else { OnDark }`。
/// 那个阈值只在**深色主题**下推得通（深底为主，宁可早切黑字）。
/// 换成明色主题后它不可能两边都对：
///
/// | 主题 | 面板 | 遮罩 | 中等亮度壁纸合成后 | 该用 |
/// |---|---|---|---|---|
/// | 深色 | #343639 | 近黑（压暗） | 偏暗 | 白字 |
/// | 明色 | #FFFFFF | 近白（**提亮**） | 偏亮 | **黑字** |
///
/// 同一条「L > 0.36 就用黑字」的线，在明色主题下会把偏亮的合成色
/// 判成黑字（对），但把中等亮度的判成白字（错——白字压白面板）。
/// 一个阈值管不了两个方向。
///
/// 所以直接问那个真正的问题：**黑字和白字，哪个压在这个颜色上更清楚？**
/// 答案由 WCAG 对比度给出，与主题、阈值、壁纸明暗都无关。
///
/// ⚠ 这是一个**更少假设**的判据：不再需要「0.36 是合理的」这条经验，
/// 也不需要为明色/深色各调一个阈值。两边自动成立。
fn tone_of(c: Rgb) -> TitlebarTone {
    let on_dark = contrast_ratio(INK_ON_DARK, c);
    let on_light = contrast_ratio(INK_ON_LIGHT, c);
    // 相等时选黑字：明色主题下更常见，且黑字在浅底上更耐看
    if on_light >= on_dark {
        TitlebarTone::OnLight
    } else {
        TitlebarTone::OnDark
    }
}

/// 判定所依据的两个对比度 `(白字, 黑字)`，供测试断言与诊断用。
///
/// 两个值接近时说明正处在交界处，那一带的壁纸无论怎么选都会有一侧偏弱
/// ——这是物理限制，不是缺陷。
pub fn tone_contrast(c: Rgb) -> (f64, f64) {
    (
        contrast_ratio(INK_ON_DARK, c),
        contrast_ratio(INK_ON_LIGHT, c),
    )
}

/// 取顶部采样带的平均合成色。
fn average_band(img: &DecodedImage, ctx: ToneContext) -> Rgb {
    let h = usize::from(img.height);
    let w = usize::from(img.width);
    if h == 0 || w == 0 {
        return ctx.surface;
    }
    let band_rows = ((h as f32 * TITLEBAR_BAND).round() as usize).clamp(1, h);

    let mut sr = 0.0_f64;
    let mut sg = 0.0_f64;
    let mut sb = 0.0_f64;
    for y in 0..band_rows {
        for x in 0..w {
            let o = (y * w + x) * 3;
            let px = Rgb {
                r: img.pixels[o],
                g: img.pixels[o + 1],
                b: img.pixels[o + 2],
            };
            let c = ctx.composite(px);
            sr += f64::from(c.r);
            sg += f64::from(c.g);
            sb += f64::from(c.b);
        }
    }
    let n = (band_rows * w) as f64;
    Rgb {
        r: (sr / n).round().clamp(0.0, 255.0) as u8,
        g: (sg / n).round().clamp(0.0, 255.0) as u8,
        b: (sb / n).round().clamp(0.0, 255.0) as u8,
    }
}

/// 从已解码的 RGB 缓冲判定明暗。与文件 IO 无关，因此可直接单测。
///
/// ⚠ 复用已有的 `Rgb` + `relative_luminance`，不另写一份线性化公式——
/// 那样两处公式会漂移，而本项目已经因为「两处各写一份」踩过一次
/// （见 `contrast_ratio` 的注释）。
pub fn tone_from_image(img: &DecodedImage) -> TitlebarTone {
    let h = usize::from(img.height);
    let w = usize::from(img.width);
    if h == 0 || w == 0 {
        return TitlebarTone::OnDark;
    }

    let band_rows = ((h as f32 * TITLEBAR_BAND).round() as usize).clamp(1, h);

    let mut sum = 0.0_f64;
    for y in 0..band_rows {
        for x in 0..w {
            let o = (y * w + x) * 3;
            let px = Rgb {
                r: img.pixels[o],
                g: img.pixels[o + 1],
                b: img.pixels[o + 2],
            };
            sum += relative_luminance(px);
        }
    }

    let lum = sum / (band_rows * w) as f64;
    if lum > 0.36 {
        TitlebarTone::OnLight
    } else {
        TitlebarTone::OnDark
    }
}

/// 从已解码的 RGB 缓冲推导令牌。与文件 IO 无关，因此可直接单测。
pub fn palette_from_image(img: &DecodedImage) -> Option<PaletteTokens> {
    if img.width == 0 || img.height == 0 {
        return None;
    }
    let expected = usize::from(img.width) * usize::from(img.height) * 3;
    if img.pixels.len() != expected {
        return None;
    }

    let input = okmain::InputImage::from_bytes(img.width, img.height, &img.pixels).ok()?;
    let colors = okmain::colors(input);
    if colors.is_empty() {
        return None;
    }

    // 先找第一个「适合做强调色」的候选。
    // 严格按需求：饱和度 0.3–0.8、明度 0.25–0.75 之间优先。
    let strict = colors.iter().map(|c| Rgb::new(c.r, c.g, c.b)).find(|c| {
        let hsl = rgb_to_hsl(*c);
        (0.3..=0.8).contains(&hsl.s) && (0.25..=0.75).contains(&hsl.l)
    });

    // 放宽一档（只要不是灰、不是全黑全白），再退到第一个候选
    let accent = strict
        .or_else(|| {
            colors
                .iter()
                .map(|c| Rgb::new(c.r, c.g, c.b))
                .find(|c| is_accent_candidate(*c))
        })
        .or_else(|| colors.first().map(|c| Rgb::new(c.r, c.g, c.b)))?;

    Some(tokens_from_accent(accent))
}

/* ───────────────────────── 令牌推导 ───────────────────────── */

/// 从强调色推导整套令牌。纯函数，最容易被测试覆盖。
pub fn tokens_from_accent(accent: Rgb) -> PaletteTokens {
    let accent_hsl = rgb_to_hsl(accent);
    let base = clamp_accent(accent_hsl);

    let brand = base;
    let brand_solid = ensure_white_contrast(base, 4.5);

    // 悬停态：比实心色再深一档，并**同样**过一遍白字对比度。
    // 不重复检查的话，品牌色恰好停在下限附近时，悬停一档就掉到 4.4:1
    // ——那正是「悬停反而更难读」，memory.md 里记过同样的问题。
    let hover_seed = Hsl {
        h: brand_solid.h,
        s: brand_solid.s,
        l: (brand_solid.l - 0.06).max(0.10),
    };
    let brand_hover = ensure_white_contrast(hover_seed, 4.5);

    // 渐变深端：只给 Logo 用，不承文字，可以更暗一档。
    let brand_dim = Hsl {
        h: base.h,
        s: (base.s * 0.72).clamp(0.30, 0.62),
        l: (base.l * 0.52).clamp(0.18, 0.34),
    };

    // ── 表面色：深色底 + 极低比例的主色相混入 ──
    //
    // 「混入」的做法是：取主色的色相，饱和度压到很低（3%–6% 的混入量
    // 等价于把饱和度乘 0.05 左右），明度落到固定的深色档。
    //
    // ⚠ 三档的**相对顺序**不能变：canvas < surface < raised。
    // 反了的话卡片会「陷进」画布，层次就没了（memory.md 11.6 二记过）。
    let canvas = Hsl {
        h: base.h,
        s: (base.s * 0.10).clamp(0.03, 0.10),
        l: 0.07,
    };
    let surface = Hsl {
        h: base.h,
        s: (base.s * 0.12).clamp(0.04, 0.12),
        l: 0.115,
    };
    let surface_raised = Hsl {
        h: base.h,
        s: (base.s * 0.14).clamp(0.05, 0.14),
        l: 0.16,
    };

    // 分隔线：主色相的低饱和变体，带 alpha。
    // 用 `rgb(... / a)` 而不是实色：半透明线在深浅两套表面上都能自适应，
    // 这是原有令牌 `--color-line` 的口径。
    let line_hsl = Hsl {
        h: base.h,
        s: (base.s * 0.30).clamp(0.10, 0.30),
        l: 0.30,
    };
    let line_rgb = hsl_to_rgb(line_hsl);

    PaletteTokens {
        brand: hsl_to_rgb(brand).to_hex(),
        brand_solid: hsl_to_rgb(brand_solid).to_hex(),
        brand_hover: hsl_to_rgb(brand_hover).to_hex(),
        brand_dim: hsl_to_rgb(brand_dim).to_hex(),
        canvas: hsl_to_rgb(canvas).to_hex(),
        surface: hsl_to_rgb(surface).to_hex(),
        surface_raised: hsl_to_rgb(surface_raised).to_hex(),
        line: format!("rgb({} {} {} / 0.14)", line_rgb.r, line_rgb.g, line_rgb.b),
    }
}

/// 把 `#RRGGBB` 解析回 `Rgb`。解析失败返回 `None`（不静默兜底成黑色）。
///
/// 公开出去是为了让验收工具（`src/bin/验证取色.rs`）能复核推导结果，
/// 不必在那边复制一份十六进制解析。
pub fn parse_hex_for_check(text: &str) -> Option<Rgb> {
    let t = text.trim().trim_start_matches('#');
    if t.len() != 6 || !t.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    Some(Rgb::new(
        u8::from_str_radix(&t[0..2], 16).ok()?,
        u8::from_str_radix(&t[2..4], 16).ok()?,
        u8::from_str_radix(&t[4..6], 16).ok()?,
    ))
}

/* ───────────────────────── 缓存键 ───────────────────────── */

/// 背景文件的缓存键：路径 + 长度 + 修改时间。
///
/// 用元数据而不是文件内容哈希：哈希要整份读一遍，
/// 而这里的目的只是「换图了没有」。长度 + mtime 已经能覆盖
/// 「换了一张图」「同一张图被替换」这两种真实情况。
///
/// ⚠ 加进路径是必要的：两张不同的图恰好长度相同、mtime 也落在
/// 同一秒（粗粒度文件系统）时，只靠长度与 mtime 会误判成同一张。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheKey {
    pub path: String,
    pub len: u64,
    /// 以纳秒计的修改时间；取不到时为 0
    pub modified_ns: u128,
}

impl CacheKey {
    /// 从文件元数据构造。文件不存在或读不到元数据时返回 `None`。
    pub fn from_path(path: &std::path::Path) -> Option<Self> {
        let meta = std::fs::metadata(path).ok()?;
        let modified_ns = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            // `map_or` 而不是 `map(..).unwrap_or(..)`：后者会构造一个
            // `Option` 又立刻拆掉，是同一件事的两步写法。
            .map_or(0, |d| d.as_nanos());

        Some(Self {
            path: path.display().to_string(),
            len: meta.len(),
            modified_ns,
        })
    }
}

/// 给日志用的短摘要。不涉及安全，只是让「命中/未命中」可读。
impl CacheKey {
    pub fn short_tag(&self) -> String {
        let mut hasher = DefaultHasher::new();
        self.hash(&mut hasher);
        format!("{:08x}", hasher.finish() as u32)
    }
}

impl Hash for CacheKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.path.hash(state);
        self.len.hash(state);
        self.modified_ns.hash(state);
    }
}

/* ───────────────────────── 测试 ───────────────────────── */

#[cfg(test)]
mod tests {
    use super::*;

    const WHITE: Rgb = Rgb {
        r: 255,
        g: 255,
        b: 255,
    };

    /// 与门禁脚本的公式一致。
    ///
    /// 这组数值是从 `scripts/check-contrast.mjs` 的实际输出抄下来的
    /// （项目当前配色：白字压在 #5A46E0 上是 6.20:1）。
    /// 两处实现必须给出同一个值，否则「门禁绿了但界面看不清」。
    #[test]
    fn 与门禁脚本的公式一致() {
        let brand_solid = Rgb::new(0x5A, 0x46, 0xE0);
        let ratio = contrast_ratio(brand_solid, WHITE);
        assert!(
            (ratio - 6.20).abs() < 0.05,
            "白字对 #5A46E0 应约 6.20:1（门禁脚本的实测值），实际 {ratio:.2}"
        );

        // 纯黑对纯白是 21:1，这是 WCAG 的极值，用来校验公式没写反
        let bw = contrast_ratio(Rgb::new(0, 0, 0), WHITE);
        assert!(
            (bw - 21.0).abs() < 0.01,
            "黑白对比度应为 21:1，实际 {bw:.2}"
        );
    }

    /// 颜色换算的往返一致性。
    #[test]
    fn rgb_hsl_往返一致() {
        for c in [
            Rgb::new(0x7C, 0x6C, 0xF6),
            Rgb::new(0x34, 0xD3, 0x99),
            Rgb::new(0xF8, 0x71, 0x71),
            Rgb::new(18, 52, 86),
            Rgb::new(255, 255, 255),
            Rgb::new(0, 0, 0),
        ] {
            let back = hsl_to_rgb(rgb_to_hsl(c));
            // 允许 ±1 的取整误差
            assert!(
                (i32::from(back.r) - i32::from(c.r)).abs() <= 1
                    && (i32::from(back.g) - i32::from(c.g)).abs() <= 1
                    && (i32::from(back.b) - i32::from(c.b)).abs() <= 1,
                "{c:?} 往返后变成 {back:?}"
            );
        }
    }

    /// **核心不变量**：无论从图片采到什么颜色，`brand_solid` 与
    /// `brand_hover` 上的白字都必须 ≥ 4.5:1。
    ///
    /// 这条是整个功能的正确性底线。用遍历色相环 + 多档饱和度/明度
    /// 的方式做穷举，比「挑几个好看的颜色试试」可靠得多。
    #[test]
    fn 任意主色都能保证白字对比度() {
        let mut worst = f64::INFINITY;
        let mut worst_at = String::new();

        for h in (0..360).step_by(7) {
            for s_pct in [0, 25, 50, 75, 100] {
                for l_pct in [5, 20, 35, 50, 65, 80, 95] {
                    let accent = hsl_to_rgb(Hsl {
                        h: f64::from(h),
                        s: f64::from(s_pct) / 100.0,
                        l: f64::from(l_pct) / 100.0,
                    });
                    let t = tokens_from_accent(accent);

                    for (name, hex) in [
                        ("brand_solid", &t.brand_solid),
                        ("brand_hover", &t.brand_hover),
                    ] {
                        let c = parse_hex(hex).expect("推导出的色必须是合法 #RRGGBB");
                        let ratio = contrast_ratio(c, WHITE);
                        if ratio < worst {
                            worst = ratio;
                            worst_at =
                                format!("{name} = {hex}（来源 h={h} s={s_pct}% l={l_pct}%）");
                        }
                    }
                }
            }
        }

        assert!(
            worst >= 4.5,
            "白字对比度跌破 4.5:1：最差 {worst:.2}:1，出现在 {worst_at}"
        );
    }

    /// 表面三档的明度顺序必须严格递增，否则层次消失。
    #[test]
    fn 表面层次顺序不乱() {
        let mut last = -1.0;
        for h in (0..360).step_by(30) {
            let t = tokens_from_accent(hsl_to_rgb(Hsl {
                h: f64::from(h),
                s: 0.6,
                l: 0.5,
            }));
            let levels: Vec<f64> = [&t.canvas, &t.surface, &t.surface_raised]
                .into_iter()
                .map(|hex| relative_luminance(parse_hex(hex).unwrap()))
                .collect();
            for w in levels.windows(2) {
                assert!(
                    w[1] > w[0],
                    "canvas < surface < surface_raised 必须严格递增（h={h}）：{levels:?}"
                );
            }
            last = levels[2];
        }
        assert!(last > 0.0, "最亮一档不该是纯黑");
    }

    /// 色相必须被保留——这是「自适应」的定义。
    ///
    /// 只允许因取整产生的几度误差。若色相被改写，
    /// 界面就和用户的图片没关系了，功能等于没做。
    #[test]
    fn 色相被保留() {
        for h in [10.0, 60.0, 120.0, 200.0, 280.0, 340.0] {
            let accent = hsl_to_rgb(Hsl { h, s: 0.7, l: 0.5 });
            let t = tokens_from_accent(accent);
            let got = rgb_to_hsl(parse_hex(&t.brand).unwrap()).h;
            let diff = (got - h).abs().min(360.0 - (got - h).abs());
            assert!(diff <= 3.0, "色相 {h}° 被改成 {got}°（偏差 {diff}°）");
        }
    }

    /// 灰度图不该 panic，也不该产出非法色值。
    ///
    /// 真实场景：用户选了一张黑白照片。此时所有饱和度为 0，
    /// `clamp_accent` 会把饱和度推到 0.45，于是得到一个「带蓝味」的品牌色
    /// ——可以接受（灰度图的色相本来就是 0），但绝不能崩。
    #[test]
    fn 灰度图不崩且色值合法() {
        let gray = hsl_to_rgb(Hsl {
            h: 0.0,
            s: 0.0,
            l: 0.5,
        });
        let t = tokens_from_accent(gray);
        for hex in [
            &t.brand,
            &t.brand_solid,
            &t.brand_hover,
            &t.brand_dim,
            &t.canvas,
            &t.surface,
            &t.surface_raised,
        ] {
            assert!(parse_hex(hex).is_some(), "{hex} 不是合法色值");
        }
        assert!(t.line.starts_with("rgb("), "分隔线应是 rgb(... / a) 形式");
    }

    /// 解码真实的 PNG 并走完整条推导链路。
    ///
    /// 用一个**纯色** PNG（256×256 的红色）验证：
    /// 取色结果必须落在红色族里，且推导出的令牌可读。
    #[test]
    fn 解码纯色图并推导出同色系主色() {
        let png = make_solid_png(64, 64, [220, 40, 40]);
        let t = extract_palette(&png).expect("纯色 PNG 应当能取色");

        let brand = parse_hex(&t.brand).unwrap();
        let hsl = rgb_to_hsl(brand);
        assert!(
            hsl.h < 15.0 || hsl.h > 345.0,
            "红色图的品牌色应仍在红色族，实际色相 {}°",
            hsl.h
        );

        // 白字底线同样要守住
        let solid = parse_hex(&t.brand_solid).unwrap();
        assert!(contrast_ratio(solid, WHITE) >= 4.5);
    }

    /// 损坏的字节必须返回 None，不能 panic。
    ///
    /// 这是回落路径的保证：文件被截断、被别的程序写坏、
    /// 或者根本是伪装成 .png 的文本，都走「静默回落静态令牌」。
    #[test]
    fn 损坏的图片返回_none() {
        assert!(extract_palette(b"not an image at all").is_none());
        assert!(extract_palette(&[]).is_none());
        assert!(extract_palette(&[0x89, b'P', b'N', b'G', 0, 0, 0]).is_none());
    }

    /// 缓存键：同一文件稳定，文件变了就变。
    #[test]
    fn 缓存键随文件变化() {
        let dir = std::env::temp_dir().join(format!("modtriage_pal_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("bg.png");

        std::fs::write(&f, make_solid_png(8, 8, [10, 200, 30])).unwrap();
        let k1 = CacheKey::from_path(&f).expect("应当能读到元数据");
        let k2 = CacheKey::from_path(&f).expect("同一文件应当稳定");
        assert_eq!(k1, k2, "同一文件两次取值必须相同（否则缓存永远不命中）");

        // 写一份不同长度的内容：长度变化即可让键变化
        std::fs::write(&f, make_solid_png(16, 16, [10, 200, 30])).unwrap();
        let k3 = CacheKey::from_path(&f).unwrap();
        assert_ne!(k1, k3, "文件变了缓存键必须跟着变");

        // 不存在的文件
        assert!(CacheKey::from_path(&dir.join("nope.png")).is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 候选过滤：灰、纯黑、纯白都不该被选成强调色。
    #[test]
    fn 强调色候选过滤() {
        assert!(
            !is_accent_candidate(Rgb::new(128, 128, 128)),
            "灰色不该入选"
        );
        assert!(
            !is_accent_candidate(Rgb::new(255, 255, 255)),
            "纯白不该入选"
        );
        assert!(!is_accent_candidate(Rgb::new(0, 0, 0)), "纯黑不该入选");
        // 过暗/过亮的彩色同样跳过
        assert!(
            !is_accent_candidate(Rgb::new(20, 4, 40)),
            "过暗的紫不该入选"
        );
        assert!(
            is_accent_candidate(Rgb::new(124, 108, 246)),
            "正常的紫应当入选"
        );
        assert!(
            is_accent_candidate(Rgb::new(220, 40, 40)),
            "正常的红应当入选"
        );
    }

    /* ── 测试辅助 ── */

    fn parse_hex(s: &str) -> Option<Rgb> {
        let t = s.trim().trim_start_matches('#');
        if t.len() != 6 {
            return None;
        }
        Some(Rgb::new(
            u8::from_str_radix(&t[0..2], 16).ok()?,
            u8::from_str_radix(&t[2..4], 16).ok()?,
            u8::from_str_radix(&t[4..6], 16).ok()?,
        ))
    }

    /// 生成一张纯色 PNG（用于不依赖外部素材的测试）。
    fn make_solid_png(w: u32, h: u32, color: [u8; 3]) -> Vec<u8> {
        let mut buf = Vec::new();
        {
            let img = image::RgbImage::from_pixel(w, h, image::Rgb(color));
            let mut cursor = std::io::Cursor::new(&mut buf);
            img.write_to(&mut cursor, image::ImageFormat::Png)
                .expect("编码 PNG 失败");
        }
        buf
    }

    /* ── 标题栏明暗判定 ── */

    /// 纯白壁纸必须判成「亮 → 黑字」。
    #[test]
    fn 白壁纸判为亮色用黑字() {
        let png = make_solid_png(64, 64, [255, 255, 255]);
        assert_eq!(titlebar_tone(&png), Some(TitlebarTone::OnLight));
    }

    /// 纯黑壁纸必须判成「暗 → 白字」。
    #[test]
    fn 黑壁纸判为暗色用白字() {
        let png = make_solid_png(64, 64, [0, 0, 0]);
        assert_eq!(titlebar_tone(&png), Some(TitlebarTone::OnDark));
    }

    /// 明暗档在「明显偏亮 / 明显偏暗」两侧必须分开。
    ///
    /// ⚠⚠ 第二十四轮：这条测试原来叫 `明暗在阈值两侧分开`，钉的是
    /// 「0.36 这个数」。改成对比度选优后阈值已经不存在，
    /// 断言随之改为「两端各归各位」——它守的是**方向**，不是某个常数。
    #[test]
    fn 明暗在两端各归各位() {
        // 明显偏亮（#C8C8C8）→ 黑字更清楚
        let light = make_solid_png(32, 32, [200, 200, 200]);
        assert_eq!(titlebar_tone(&light), Some(TitlebarTone::OnLight));

        // 明显偏暗（#5A5A5A）→ 白字更清楚
        let dark = make_solid_png(32, 32, [90, 90, 90]);
        assert_eq!(titlebar_tone(&dark), Some(TitlebarTone::OnDark));
    }

    /// ⚠ 交界处的行为：判定必须选出**对比度更高**的那一个，不能两头都弱。
    ///
    /// 这是从「阈值」换成「选优」之后新获得的性质：
    /// 无论底色落在哪，选出的那一档对比度必然 ≥ 另一档。
    #[test]
    fn 交界处总是选对比度更高的一侧() {
        for v in (0..=255).step_by(5) {
            let c = Rgb::new(v, v, v);
            let (on_dark, on_light) = tone_contrast(c);
            let chosen = tone_of(c);
            let picked = match chosen {
                TitlebarTone::OnDark => on_dark,
                TitlebarTone::OnLight => on_light,
            };
            let other = match chosen {
                TitlebarTone::OnDark => on_light,
                TitlebarTone::OnLight => on_dark,
            };
            assert!(
                picked >= other,
                "灰度 {v}：选了 {chosen:?}（{picked:.2}:1），但另一档是 {other:.2}:1"
            );
        }
    }

    /// ⚠ **只采顶部那一条**，不是整张图的平均。
    ///
    /// 造一张「顶部窄带纯黑、其余大面积纯白」的图：
    /// - **全图平均**会被大片白拉高 → 判 OnLight（错）；
    /// - **只采顶部**看到的是纯黑 → 判 OnDark（对）。
    ///
    /// 所以这条测试能区分两种实现，而不只是「碰巧都对」。
    ///
    /// ⚠⚠ 两条构造上的坑，都踩过： ⚠⚠
    /// 1. **图不能太小**。`decode_for_palette` 会用 `thumbnail(256, 256)`
    ///    缩放——它会把小图**放大**，双线性插值把顶部那几行黑糊成灰。
    ///    所以用 256×256（正好是缩放目标，几乎不重采样）。
    /// 2. **黑带必须比采样带薄**。采样带是顶部 10%；若黑带做 15%，
    ///    全图平均也会被压暗，两种实现都判 OnDark，这条测试就失去了判别力。
    ///    所以黑带取 **8%**（低于 10%）：采样带内全是黑，但全图平均仍偏亮。
    #[test]
    fn 只采顶部一条而不是整图平均() {
        let w = 256u32;
        let h = 256u32;
        let split = (h as f32 * 0.08) as u32; // 8% < 采样带 10%

        let mut img = image::RgbImage::new(w, h);
        for y in 0..h {
            let c = if y < split {
                [0, 0, 0]
            } else {
                [255, 255, 255]
            };
            for x in 0..w {
                img.put_pixel(x, y, image::Rgb(c));
            }
        }
        let mut buf = Vec::new();
        {
            let mut cursor = std::io::Cursor::new(&mut buf);
            img.write_to(&mut cursor, image::ImageFormat::Png)
                .expect("编码 PNG 失败");
        }

        assert_eq!(
            titlebar_tone(&buf),
            Some(TitlebarTone::OnDark),
            "顶部是黑的，就该用白字——若这里变成 OnLight，说明实现改成了整图平均"
        );
    }

    /// 解码不了就返回 None，不 panic。
    #[test]
    fn 坏图返回_none_而不是崩() {
        assert_eq!(titlebar_tone(b"not an image at all"), None);
        assert_eq!(titlebar_tone(&[]), None);
    }

    /* ── 合成色判定（第二十三轮新增） ── */

    /// ⚠⚠ **本轮的核心回归测试。** ⚠⚠
    ///
    /// 纯白壁纸 + 默认参数（opacity 0.85 / dim 0.28 / card 0.62 / 深色面板）：
    ///
    /// | 实现 | 看到的颜色 | 判定 | 结果 |
    /// |---|---|---|---|
    /// | 只看原图（旧） | 255 纯白 | OnLight | **黑字**压在 #5C5C5C 上，2.6:1，还带白影 → 重影 |
    /// | 看合成色（新） | ≈#5C5C5C | OnDark | 白字，对比度 5.6:1 |
    ///
    /// 这条测试**只有新实现能过**：若有人把 `get_titlebar_tone` 改回
    /// 直接调 `titlebar_tone`（只看原图），它立刻变红。
    #[test]
    fn 白壁纸加半透明面板后仍用白字() {
        let png = make_solid_png(64, 64, [255, 255, 255]);
        let ctx = ToneContext::dark_glass();

        // 旧实现：纯白 → 亮 → 黑字（这就是缺陷）
        assert_eq!(titlebar_tone(&png), Some(TitlebarTone::OnLight));

        // 新实现：合成后偏暗 → 白字（正确）
        assert_eq!(
            titlebar_tone_with_context(&png, ctx),
            Some(TitlebarTone::OnDark),
            "白壁纸透过 62% 深色面板后是暗的，必须用白字；判成 OnLight 就会重现「重影」"
        );
    }

    /// 合成公式本身：白壁纸在默认参数下应落在 #5C5C5C 附近。
    ///
    /// 钉住的是「三步合成」的**顺序与系数**。若有人调换顺序
    /// （先叠面板再压暗），算出来的值会明显偏低，这条会变红。
    #[test]
    fn 合成色符合三步叠加() {
        let ctx = ToneContext::dark_glass();
        let c = ctx.composite(Rgb::new(255, 255, 255));
        // 255*0.85=216.75 → 压暗 → 216.75*0.72+8*0.28=159.4
        // → 面板 → 159.4*0.38+52*0.62=92.1
        assert!(
            (88..=96).contains(&c.r),
            "白壁纸的合成红通道应≈92，实际 {}",
            c.r
        );
        assert!(
            (88..=96).contains(&c.g),
            "白壁纸的合成绿通道应≈93，实际 {}",
            c.g
        );
    }

    /// 壁纸「裸奔」（无面板膜、无遮罩）时，白壁纸确实是亮的 → 黑字。
    /// 这是**正确**的行为，不是回归：说明判定确实跟着合成色走，
    /// 而不是无脑永远返回白字。
    #[test]
    fn 壁纸裸奔时白壁纸用黑字() {
        let png = make_solid_png(64, 64, [255, 255, 255]);
        let ctx = ToneContext {
            bg_opacity: 1.0,
            bg_dim: 0.0,
            card_opacity: 0.0,
            ..ToneContext::dark_glass()
        };
        assert_eq!(
            titlebar_tone_with_context(&png, ctx),
            Some(TitlebarTone::OnLight),
            "没有任何遮挡的白壁纸是亮的，该用黑字"
        );
    }

    /// ⚠ 反向的边界：即使面板完全透明，深色遮罩 28% 也把白壁纸从 255
    /// 拉到 **164 灰**（不是想象中的「还是很亮」，也不是「已经很暗」）。
    ///
    /// 实测对比度：黑字 **7.11:1** > 白字 **2.27:1** ⇒ 该用**黑字**。
    ///
    /// ⚠ 这条最初被我写成「该用白字」，跑测试才纠正过来——
    /// **164 灰是中性偏亮，黑字明显更稳**。它记录的是一个容易凭直觉
    /// 判错的事实：不要以为「压暗过 = 一定该用白字」。
    #[test]
    fn 无面板膜但深色遮罩_28_时白壁纸用黑字() {
        let png = make_solid_png(64, 64, [255, 255, 255]);
        let ctx = ToneContext {
            card_opacity: 0.0,
            ..ToneContext::dark_glass()
        };
        assert_eq!(
            titlebar_tone_with_context(&png, ctx),
            Some(TitlebarTone::OnLight),
            "深色遮罩 28% 后是 164 灰，黑字 7.11:1 优于白字 2.27:1"
        );
    }

    /* ── 浅色主题（第二十四轮新增） ── */

    /// ⚠⚠ **本轮的核心回归测试：浅色主题也必须自动适配。** ⚠⚠
    ///
    /// 用户原话：**「浅色版本也看不清，他们也要跟随背景自动变化」**。
    ///
    /// 真因是两处叠加：
    /// 1. 明色主题的遮罩是 `rgb(244 246 250)`（**提亮**），不是近黑（压暗）；
    /// 2. 壁纸层下面透出的是**白面板**，不是纯黑。
    ///
    /// 旧实现两处都按深色算，于是浅色主题下合成色被系统性压低，
    /// 白壁纸被判成「该用白字」——白字压白面板，彻底看不见。
    ///
    /// 这条断言「浅色主题下白壁纸 → 黑字」，钉住两处修正。
    #[test]
    fn 浅色主题下白壁纸用黑字() {
        let png = make_solid_png(64, 64, [255, 255, 255]);
        let ctx = ToneContext::light_glass();
        assert_eq!(
            titlebar_tone_with_context(&png, ctx),
            Some(TitlebarTone::OnLight),
            "白面板 + 浅色遮罩 + 白壁纸 ⇒ 几乎全白，必须用黑字"
        );
    }

    /// ⚠ 浅色主题下**深色壁纸**的真实表现：白面板会把壁纸整体抬起来。
    ///
    /// `(20,20,24)` 的深壁纸经 `×0.85 + 白底 0.15`、浅色遮罩 28%、
    /// 白面板 62% 后合成出 **199 灰**——已经偏亮，黑字 10.5:1 优于白字 1.54:1。
    ///
    /// ⚠ 这条最初被我写成「该用白字」（直觉上「深壁纸就该白字」），
    /// 跑测试才纠正。它记录的是浅色主题的关键特性：
    /// **面板越不透明，壁纸原本的明暗越不重要**——底色由面板主导。
    #[test]
    fn 浅色主题下深壁纸被白面板抬起后仍用黑字() {
        let png = make_solid_png(64, 64, [20, 20, 24]);
        let ctx = ToneContext::light_glass();
        assert_eq!(
            titlebar_tone_with_context(&png, ctx),
            Some(TitlebarTone::OnLight),
            "白面板把深壁纸抬到 199 灰，黑字 10.5:1 优于白字 1.54:1"
        );
    }

    /// 浅色主题下**真正偏暗的合成色**仍然用白字——说明判定不是「浅色主题永远黑字」。
    ///
    /// 构造方式：面板几乎全透明（`card_opacity = 0.02`）+ 遮罩关掉，
    /// 让深壁纸原样透上来。此时合成色接近壁纸原色，该用白字。
    #[test]
    fn 浅色主题下面板全透时深壁纸用白字() {
        let png = make_solid_png(64, 64, [16, 16, 20]);
        let ctx = ToneContext {
            bg_opacity: 1.0,
            bg_dim: 0.0,
            card_opacity: 0.02,
            ..ToneContext::light_glass()
        };
        assert_eq!(
            titlebar_tone_with_context(&png, ctx),
            Some(TitlebarTone::OnDark),
            "面板几乎全透、无遮罩时，深壁纸原样透上来，该用白字"
        );
    }

    /// ⚠⚠ 明色主题的遮罩色必须与 CSS 一致（它是**提亮**的近白，不是近黑）。 ⚠⚠
    ///
    /// 若有人把 `SCRIM_LIGHT` 改回近黑，浅色主题会立刻退化成「白字压白底」，
    /// 而界面上只看得出「字看不清」，看不出「遮罩颜色写错了」。
    #[test]
    fn 明色遮罩是浅色而不是近黑() {
        let ctx = ToneContext::light_glass();
        assert!(
            ctx.scrim.r > 200 && ctx.scrim.g > 200 && ctx.scrim.b > 200,
            "明色主题的遮罩必须是近白（CSS 是 244 246 250），实际 {:?}",
            ctx.scrim
        );
        // 与 styles.css `html.light .bg-layer::before` 的 rgb(244 246 250) 对齐
        assert_eq!(ctx.scrim.to_hex(), "#F4F6FA");
    }

    /// 两个主题的合成结果必须**方向相反**：同一个白壁纸，
    /// 深色主题合成出暗色（白字），明色主题合成出亮色（黑字）。
    ///
    /// 这条把「主题切换真的影响判定」这件事钉死。
    #[test]
    fn 同一张壁纸在两个主题下判定相反() {
        let png = make_solid_png(64, 64, [200, 200, 200]);
        let dark = titlebar_tone_with_context(&png, ToneContext::dark_glass());
        let light = titlebar_tone_with_context(&png, ToneContext::light_glass());
        assert_eq!(dark, Some(TitlebarTone::OnDark), "深色主题：#C8C8C8 被压暗");
        assert_eq!(
            light,
            Some(TitlebarTone::OnLight),
            "明色主题：#C8C8C8 被提亮"
        );
    }

    /// 文字色常量必须与 CSS 里 `.titlebar.on-dark` / `.on-light` 的 `color` 一致。
    ///
    /// ⚠ 判定就是拿这两个值去比对比度、选高的那个。若 CSS 改了颜色
    /// 而这里没跟，判定「选出来的那一个」就不是「实际画上去的那一个」。
    #[test]
    fn 文字色常量与_css_一致() {
        assert_eq!(INK_ON_DARK.to_hex(), "#F4F4F5");
        assert_eq!(INK_ON_LIGHT.to_hex(), "#18181B");
    }

    /// 实色模式：壁纸被完全挡住，只看面板色。
    #[test]
    fn 实色模式只看面板底色() {
        assert_eq!(tone_from_surface(SURFACE_DARK), TitlebarTone::OnDark);
        assert_eq!(tone_from_surface(SURFACE_LIGHT), TitlebarTone::OnLight);
    }

    /// 面板底色常量必须与 CSS 的 `--surface-rgb` 一致。
    ///
    /// ⚠ 两处各写一份（Rust 算判定、CSS 真上色），没有共享通道，
    /// 只能靠这条测试守住。改了 CSS 忘了这里，标题栏就会在
    /// 明暗交界处判错，而界面上看不出「为什么」。
    #[test]
    fn 面板底色常量与_css_一致() {
        assert_eq!(
            SURFACE_DARK.to_hex(),
            "#343639",
            "styles.css 的 --surface-rgb 是 52 54 57 = #343639"
        );
        assert_eq!(
            SURFACE_LIGHT.to_hex(),
            "#FFFFFF",
            "html.light 的 --surface-rgb 是 255 255 255"
        );
    }
}
