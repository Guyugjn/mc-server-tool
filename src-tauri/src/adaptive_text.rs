//! 全站文字的自适应着色：按壁纸分区域取样，逐块决定文字该亮还是该暗。
//!
//! ── 为什么需要这个模块 ──
//!
//! 标题栏早就有「背景亮就黑字、背景暗就白字」的能力（见 `palette`），
//! 但那**只覆盖了标题栏那一条 36px**。背景图一透出到整个内容区，
//! 压在壁纸上的正文就没有任何保障了。
//!
//! 实测证据（1200×800 窗口，壁纸 + 全透明面板）：
//!
//! | 区域 | 对比度 | 要求 |
//! |---|---|---|
//! | 页面标题 | 3.18:1 | ≥ 4.5 |
//! | 说明文字 | 3.47:1 | ≥ 4.5 |
//! | 侧栏次要文字 | 2.51:1 | ≥ 4.5 |
//!
//! 而 `npm run check:contrast` 全 24 项 PASS —— 因为它算的是
//! 「文字色 vs 实色底 `#343639`」。背景图一透出，**实际基底就变成了壁纸**，
//! 门禁的假定前提失效：它测的底不是用户看到的底。
//!
//! 这就是「背景图老是不生效、修完还是看不清」反复出现的结构性原因。
//!
//! ── 做法 ──
//!
//! 不猜、不调阈值，直接问那个真正的问题：**在这个位置上，
//! 深色字和浅色字哪个更清楚？** 答案由 WCAG 对比度给出。
//!
//! 1. 壁纸解码后缩到 256 边长（复用 `palette::decode_for_palette` 的同一套缩放，
//!    理由见那里的注释：解码期采样，大图 CPU 与峰值内存低一个量级）；
//! 2. 按 `Region` 切块，每块算平均合成色（合成顺序与 CSS 严格一致，
//!    走 `palette::ToneContext::composite`，不另写一份）；
//! 3. 纯黑文字在全部区域均达到对比度要求时使用纯黑，否则使用纯白；
//! 4. 三档共用同一颜色，下发成 CSS 变量，前端 `color` 直接引用。
//!
//! ── 为什么分区域，而不是全图一个结论 ──
//!
//! 分区域取样可以保留不同位置的平均亮度差异；统一字色可能无法同时
//! 满足明暗差异很大的区域，对比度结果会如实反映已采样的区域。

use serde::Serialize;

use crate::palette::{DecodedImage, Rgb, ToneContext, contrast_ratio};

/// 文字相对于采样基底的明暗方向。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum InkTone {
    /// 背景偏暗 → 用浅色字
    OnDark,
    /// 背景偏亮 → 用深色字
    OnLight,
}

/// 一档文字的最终颜色（`#RRGGBB`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct InkColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl InkColor {
    fn to_hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }
}

impl From<Rgb> for InkColor {
    fn from(c: Rgb) -> Self {
        Self {
            r: c.r,
            g: c.g,
            b: c.b,
        }
    }
}

impl From<InkColor> for Rgb {
    fn from(c: InkColor) -> Self {
        Rgb {
            r: c.r,
            g: c.g,
            b: c.b,
        }
    }
}

/// 三档文字色。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InkTriple {
    /// 正文
    pub ink: InkColor,
    /// 次要文字
    pub ink_muted: InkColor,
    /// 最小字号的弱化文字
    pub ink_faint: InkColor,
    /// 这三档共同采用的明暗档（供诊断与测试断言）
    pub tone: InkTone,
}

/// 界面被切成哪几块来分别取样。
///
/// 取值是「归一化矩形」：`(左, 上, 右, 下)`，各分量 0–1，
/// 相对**整个窗口**。不是相对壁纸——壁纸是 `cover` 铺满并可能被裁切，
/// 而窗口坐标才是文字真正所在的位置。
///
/// ⚠ 这里**只列真正承载正文的区域**。标题栏不在其中：
/// 它已经有自己的 `get_titlebar_tone`，且只在玻璃模式采样，
/// 两套机制并存会互相覆盖。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Region {
    pub name: &'static str,
    pub rect: (f32, f32, f32, f32),
}

/// 全部取样区域。顺序即优先级（同分时靠前者胜出）。
///
/// 三块覆盖了界面上所有「文字压壁纸」的地方：
/// - `sidebar`：左侧导航（含底部说明文字）
/// - `topbar`：顶部工具条（含路径与状态）
/// - `content`：右侧主内容区（页面标题、说明、表单、表格外壳）
pub const REGIONS: &[Region] = &[
    Region {
        name: "sidebar",
        // 侧栏宽 200px / 窗口 1200px ≈ 0.167，留到 0.19 覆盖边界发丝线
        rect: (0.0, 0.10, 0.19, 1.0),
    },
    Region {
        name: "topbar",
        // 标题栏 36px + 顶栏约 44px，相对 800px 高约 0.10
        rect: (0.19, 0.10, 1.0, 0.20),
    },
    Region {
        name: "content",
        rect: (0.19, 0.20, 1.0, 1.0),
    },
];

/// 文字必须达到的对比度下限。
///
/// 4.5 是 WCAG AA 对正文的要求，与 `scripts/check-contrast.mjs` 同一口径。
/// 纯黑不满足全部采样区域时回退为纯白，纯白仍可能不满足全部区域。
pub const TARGET_CONTRAST: f64 = 4.5;

const BLACK: Rgb = Rgb { r: 0, g: 0, b: 0 };
const WHITE: Rgb = Rgb {
    r: 255,
    g: 255,
    b: 255,
};

/// 一块区域的判定结果。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RegionDecision {
    pub name: &'static str,
    /// 这块区域壁纸合成后的平均色
    pub composite: Rgb,
    /// 纯白字的对比度
    pub on_dark_contrast: f64,
    /// 纯黑字的对比度
    pub on_light_contrast: f64,
    pub tone: InkTone,
}

/// 取一块归一化矩形内的平均合成色。
///
/// 空区域（宽或高为 0）返回 `fallback`，不返回黑色——
/// 黑色会被判成「该用白字」，在浅色主题下就是白字压白底。
fn average_region(
    img: &DecodedImage,
    ctx: ToneContext,
    rect: (f32, f32, f32, f32),
    fallback: Rgb,
) -> Rgb {
    let w = usize::from(img.width);
    let h = usize::from(img.height);
    if w == 0 || h == 0 {
        return fallback;
    }

    let (l, t, r, b) = rect;
    // 归一化 → 像素，并夹进图内。四舍五入用 `round` 而不是 `as`：
    // 后者是截断，小区域会退化成 0 宽。
    let x0 = ((l.clamp(0.0, 1.0) * w as f32).round() as usize).min(w.saturating_sub(1));
    let x1 = ((r.clamp(0.0, 1.0) * w as f32).round() as usize).clamp(x0 + 1, w);
    let y0 = ((t.clamp(0.0, 1.0) * h as f32).round() as usize).min(h.saturating_sub(1));
    let y1 = ((b.clamp(0.0, 1.0) * h as f32).round() as usize).clamp(y0 + 1, h);

    let mut sr = 0.0_f64;
    let mut sg = 0.0_f64;
    let mut sb = 0.0_f64;
    let mut n = 0.0_f64;

    for y in y0..y1 {
        for x in x0..x1 {
            let o = (y * w + x) * 3;
            // 索引边界由上面的夹取保证，但缓冲长度来自外部，
            // 仍显式判一次——越界 panic 在 release 里是 abort，代价太大。
            if o + 2 >= img.pixels.len() {
                continue;
            }
            let px = Rgb {
                r: img.pixels[o],
                g: img.pixels[o + 1],
                b: img.pixels[o + 2],
            };
            let c = ctx.composite(px);
            sr += f64::from(c.r);
            sg += f64::from(c.g);
            sb += f64::from(c.b);
            n += 1.0;
        }
    }

    if n <= 0.0 {
        return fallback;
    }

    Rgb {
        r: (sr / n).round().clamp(0.0, 255.0) as u8,
        g: (sg / n).round().clamp(0.0, 255.0) as u8,
        b: (sb / n).round().clamp(0.0, 255.0) as u8,
    }
}

/// 对一块区域做判定。
pub fn decide_region(img: &DecodedImage, ctx: ToneContext, region: Region) -> RegionDecision {
    let composite = average_region(img, ctx, region.rect, ctx.surface);

    let on_dark_contrast = contrast_ratio(WHITE, composite);
    let on_light_contrast = contrast_ratio(BLACK, composite);
    let tone = if on_light_contrast >= TARGET_CONTRAST {
        InkTone::OnLight
    } else {
        InkTone::OnDark
    };

    RegionDecision {
        name: region.name,
        composite,
        on_dark_contrast,
        on_light_contrast,
        tone,
    }
}

/// 对全部区域做判定。纯函数，可直接单测。
pub fn decide_all(img: &DecodedImage, ctx: ToneContext) -> Vec<RegionDecision> {
    REGIONS
        .iter()
        .map(|r| decide_region(img, ctx, *r))
        .collect()
}

/// 同时评估透明骨架与数据卡，避免把数据卡的膜当成整屏的底色。
///
/// 三档玻璃共用同一透明度；模糊与边缘高光不参与区域平均色合成。
fn decide_surfaces(img: &DecodedImage, ctx: ToneContext) -> Vec<RegionDecision> {
    let transparent = ToneContext {
        card_opacity: 0.0,
        ..ctx
    };
    let mut decisions = decide_all(img, transparent);
    for (region, name) in REGIONS
        .iter()
        .zip(["sidebar/card", "topbar/card", "content/card"])
    {
        decisions.push(decide_region(img, ctx, Region { name, ..*region }));
    }
    decisions
}

/// 下发给前端的一组 CSS 变量。
///
/// 前端把它们写到 `documentElement.style` 上，
/// `styles.css` 里 `--color-ink*` 引用这几个变量。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdaptiveText {
    /// 与 `--color-ink` 对齐
    pub ink: String,
    /// 与 `--color-ink-muted` 对齐
    pub ink_muted: String,
    /// 与 `--color-ink-faint` 对齐
    pub ink_faint: String,
    /// `"on-dark"` / `"on-light"`，供诊断
    pub tone: InkTone,
    /// 所选颜色在全部区域平均合成色中的最差对比度。
    pub worst_contrast: f64,
    /// 是否达标（`worst_contrast >= 4.5`）
    pub meets_aa: bool,
}

impl AdaptiveText {
    fn from_triple(t: InkTriple, worst_contrast: f64) -> Self {
        Self {
            ink: t.ink.to_hex(),
            ink_muted: t.ink_muted.to_hex(),
            ink_faint: t.ink_faint.to_hex(),
            tone: t.tone,
            worst_contrast,
            meets_aa: worst_contrast >= TARGET_CONTRAST,
        }
    }
}

/// 从透明骨架与数据卡的区域平均合成色计算统一文字色。
/// 当纯黑文字在全部采样底色上均达到 4.5:1 时使用黑色，否则使用白色。
/// 三档文字统一同色；对比度指标按所选颜色和全部采样底色如实计算。
/// 区域均色不代表区域内每个像素，混合明暗壁纸不保证处处达标。
pub fn adaptive_text_from_image(img: &DecodedImage, ctx: ToneContext) -> Option<AdaptiveText> {
    let decisions = decide_surfaces(img, ctx);
    if decisions.is_empty() {
        return None;
    }
    let black_worst = decisions
        .iter()
        .map(|d| contrast_ratio(BLACK, d.composite))
        .fold(f64::INFINITY, f64::min);
    let (color, tone) = if black_worst >= TARGET_CONTRAST {
        (BLACK, InkTone::OnLight)
    } else {
        (WHITE, InkTone::OnDark)
    };
    let worst = decisions
        .iter()
        .map(|d| contrast_ratio(color, d.composite))
        .fold(f64::INFINITY, f64::min);
    let ink = color.into();
    Some(AdaptiveText::from_triple(
        InkTriple {
            ink,
            ink_muted: ink,
            ink_faint: ink,
            tone,
        },
        worst,
    ))
}

/// 从文件字节直接算（带合成上下文）。命令层调这个。
pub fn adaptive_text_from_bytes(bytes: &[u8], ctx: ToneContext) -> Option<AdaptiveText> {
    let img = crate::palette::decode_for_adaptive(bytes)?;
    adaptive_text_from_image(&img, ctx)
}

/* ───────────────────────── Tauri 命令 ───────────────────────── */

/// 正文与诊断共用采样判据：关掉玻璃或没开背景图时都不读取壁纸。
///
/// ⚠ 玻璃开关与材质是两件事：材质（毛玻璃 / 液态玻璃）只影响模糊强度
/// 与边缘高光，**两者都允许壁纸透出**，所以这里只看 `glass` 开关，
/// 不看 `material`。旧版按四档材质里「是不是 solid」判断，现在统一到这里。
fn wallpaper_text_enabled(glass: bool, background_enabled: bool) -> bool {
    glass && background_enabled
}

/// 算全站文字该用什么颜色。
///
/// 返回 `None` 表示「这次没有可用的自适应结论」，前端**保持静态令牌不动**。
/// 以下情况返回 `None`：实色材质、没开背景图、背景文件读不到或解码失败。
/// 这些都不是错误，不该弹提示；前端应清除旧的自适应变量，回落静态令牌。
///
/// 三档玻璃允许壁纸透出，采样透明骨架与数据卡两种底色；
/// `solid` 完全不透图，必须在读文件和解码前返回，不能再由壁纸决定文字色。
///
/// ⚠ 与 `get_titlebar_tone` 的关系：那个只管标题栏那一条 36px，
/// 且标题栏有自己的 `on-dark` / `on-light` 类。本命令管的是
/// **标题栏以外**的全部正文。两者并存不冲突，但**不要互相覆盖**——
/// 标题栏的颜色由它自己的类决定，本命令下发的变量只被
/// `--color-ink*` 引用，而标题栏文字走的是 `.titlebar.on-*` 的 `color`。
#[tauri::command]
pub async fn get_adaptive_text(
    state: tauri::State<'_, crate::AppState>,
) -> Result<Option<AdaptiveText>, String> {
    let cfg = state.config();
    let bg = cfg.ui.background;
    let light = matches!(cfg.ui.theme, triage_config::Theme::Light);

    if !wallpaper_text_enabled(cfg.ui.glass, bg.enabled) {
        tracing::debug!("自适应文字：玻璃已关闭或背景图未启用，沿用静态令牌");
        return Ok(None);
    }

    let Some(path) = bg.active_file().map(std::path::Path::to_path_buf) else {
        tracing::debug!("自适应文字：没有可用的背景文件，沿用静态令牌");
        return Ok(None);
    };

    let ctx = ToneContext {
        bg_opacity: bg.effective_opacity(),
        bg_dim: bg.effective_dim(),
        card_opacity: bg.effective_card_opacity(),
        ..ToneContext::for_theme(light)
    };

    // 解码 + 三块区域取样是 CPU 活（一张 7 MB 壁纸约几十毫秒），
    // 放阻塞线程池，不占 tokio 的工作线程。
    let result = tauri::async_runtime::spawn_blocking(move || {
        let bytes = std::fs::read(&path).ok()?;
        adaptive_text_from_bytes(&bytes, ctx)
    })
    .await;

    match result {
        Ok(Some(t)) => {
            // ⚠ 这条日志是「到底生效没生效」的唯一现场证据。
            // 曾经因为没有它，只能靠截图猜，连猜两轮都猜错方向。
            tracing::debug!(
                ink = %t.ink,
                ink_muted = %t.ink_muted,
                ink_faint = %t.ink_faint,
                tone = ?t.tone,
                worst = t.worst_contrast,
                meets_aa = t.meets_aa,
                "自适应文字已推导"
            );
            Ok(Some(t))
        }
        Ok(None) => {
            tracing::debug!("自适应文字：图片解码失败，沿用静态令牌");
            Ok(None)
        }
        Err(e) => {
            // 线程 panic 不该让整个命令失败：拿不到结论就沿用静态令牌。
            tracing::warn!(error = %e, "自适应文字着色线程异常，保持静态文字色");
            Ok(None)
        }
    }
}

/// 诊断用：返回每块区域的判定明细。
///
/// 只在开发/排查时用，界面不展示。存在的理由：用户报「某处看不清」时，
/// 能直接看到透明骨架与数据卡各自的合成色、两个方向的对比度。
/// 数据卡区域带 `/card` 后缀；实色或关闭背景时返回空列表，不读取壁纸。
#[tauri::command]
pub async fn adaptive_text_diagnostics(
    state: tauri::State<'_, crate::AppState>,
) -> Result<Vec<RegionReport>, String> {
    let cfg = state.config();
    let bg = cfg.ui.background;
    let light = matches!(cfg.ui.theme, triage_config::Theme::Light);

    if !wallpaper_text_enabled(cfg.ui.glass, bg.enabled) {
        return Ok(Vec::new());
    }

    let Some(path) = bg.active_file().map(std::path::Path::to_path_buf) else {
        return Ok(Vec::new());
    };

    let ctx = ToneContext {
        bg_opacity: bg.effective_opacity(),
        bg_dim: bg.effective_dim(),
        card_opacity: bg.effective_card_opacity(),
        ..ToneContext::for_theme(light)
    };

    let result = tauri::async_runtime::spawn_blocking(move || {
        let bytes = std::fs::read(&path).ok()?;
        let img = crate::palette::decode_for_adaptive(&bytes)?;
        Some(decide_surfaces(&img, ctx))
    })
    .await;

    Ok(match result {
        Ok(Some(ds)) => ds
            .into_iter()
            .map(|d| RegionReport {
                region: d.name.to_string(),
                composite: format!(
                    "#{:02X}{:02X}{:02X}",
                    d.composite.r, d.composite.g, d.composite.b
                ),
                on_dark_contrast: d.on_dark_contrast,
                on_light_contrast: d.on_light_contrast,
                chosen: d.tone,
            })
            .collect(),
        _ => Vec::new(),
    })
}

/// 单块区域的诊断报告（只给 `adaptive_text_diagnostics` 用）。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RegionReport {
    pub region: String,
    /// 这块壁纸合成后的实际颜色，`#RRGGBB`
    pub composite: String,
    pub on_dark_contrast: f64,
    pub on_light_contrast: f64,
    pub chosen: InkTone,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 造一张纯色图，尺寸够大以便切块。
    fn solid(width: u16, height: u16, c: Rgb) -> DecodedImage {
        let mut pixels = Vec::with_capacity(usize::from(width) * usize::from(height) * 3);
        for _ in 0..usize::from(width) * usize::from(height) {
            pixels.push(c.r);
            pixels.push(c.g);
            pixels.push(c.b);
        }
        DecodedImage {
            width,
            height,
            pixels,
        }
    }

    /// 实色上下文：面板完全不透明，壁纸透不上来。
    fn opaque_ctx(surface: Rgb) -> ToneContext {
        ToneContext {
            bg_opacity: 1.0,
            bg_dim: 0.0,
            card_opacity: 1.0,
            surface,
            scrim: surface,
        }
    }

    #[test]
    fn 纯黑壁纸选浅色字() {
        let img = solid(64, 64, Rgb { r: 0, g: 0, b: 0 });
        let ctx = ToneContext {
            bg_opacity: 1.0,
            bg_dim: 0.0,
            card_opacity: 0.0,
            surface: crate::palette::SURFACE_DARK,
            scrim: crate::palette::SURFACE_DARK,
        };
        let t = adaptive_text_from_image(&img, ctx).expect("应当给出结论");
        assert_eq!(t.tone, InkTone::OnDark, "黑底应当用浅色字");
        assert_eq!(
            (&*t.ink, &*t.ink_muted, &*t.ink_faint),
            ("#FFFFFF", "#FFFFFF", "#FFFFFF")
        );
        assert!(t.meets_aa, "黑底上浅色字必须达标，实际 {t:?}");
    }

    #[test]
    fn 纯白壁纸选深色字() {
        let img = solid(
            64,
            64,
            Rgb {
                r: 255,
                g: 255,
                b: 255,
            },
        );
        let ctx = ToneContext {
            bg_opacity: 1.0,
            bg_dim: 0.0,
            card_opacity: 0.0,
            surface: crate::palette::SURFACE_LIGHT,
            scrim: crate::palette::SURFACE_LIGHT,
        };
        let t = adaptive_text_from_image(&img, ctx).expect("应当给出结论");
        assert_eq!(t.tone, InkTone::OnLight, "白底应当用深色字");
        assert_eq!(
            (&*t.ink, &*t.ink_muted, &*t.ink_faint),
            ("#000000", "#000000", "#000000")
        );
        assert!(t.meets_aa, "白底上深色字必须达标，实际 {t:?}");
    }

    #[test]
    fn 面板完全不透明时跟随面板色而非壁纸() {
        // 壁纸纯白，但面板完全不透明 → 文字压在深色面板上，应当用浅色字。
        // 这条守的是「合成顺序」：直接看壁纸原图会判成深色字，
        // 深色字压在 #343639 上就是黑底黑字。
        let img = solid(
            64,
            64,
            Rgb {
                r: 255,
                g: 255,
                b: 255,
            },
        );
        let ctx = opaque_ctx(crate::palette::SURFACE_DARK);
        let decision = decide_region(&img, ctx, REGIONS[0]);
        assert_eq!(decision.composite, ctx.surface);
        assert_eq!(
            decision.tone,
            InkTone::OnDark,
            "数据卡不透明时只看卡片色，不代表透明骨架也有膜"
        );
    }

    #[test]
    fn 分区域能识别一半亮一半暗() {
        // 左半边纯黑、右半边纯白，模拟「左窗右墙」这类壁纸。
        let (w, h) = (128_u16, 64_u16);
        let mut pixels = Vec::with_capacity(usize::from(w) * usize::from(h) * 3);
        for _y in 0..h {
            for x in 0..w {
                let v = if x < w / 2 { 0_u8 } else { 255_u8 };
                pixels.push(v);
                pixels.push(v);
                pixels.push(v);
            }
        }
        let img = DecodedImage {
            width: w,
            height: h,
            pixels,
        };

        // 造两个只覆盖左半与右半的自定义区域
        let left = Region {
            name: "left",
            rect: (0.0, 0.0, 0.5, 1.0),
        };
        let right = Region {
            name: "right",
            rect: (0.5, 0.0, 1.0, 1.0),
        };

        let ctx = ToneContext {
            bg_opacity: 1.0,
            bg_dim: 0.0,
            card_opacity: 0.0,
            surface: crate::palette::SURFACE_DARK,
            scrim: crate::palette::SURFACE_DARK,
        };

        let dl = decide_region(&img, ctx, left);
        let dr = decide_region(&img, ctx, right);

        assert_eq!(dl.tone, InkTone::OnDark, "左半是黑底，应当浅色字");
        assert_eq!(dr.tone, InkTone::OnLight, "右半是白底，应当深色字");
        assert!((dl.on_dark_contrast - 21.0).abs() < 1e-12);
        assert!((dr.on_light_contrast - 21.0).abs() < 1e-12);
        // 关键：两个区域**给出不同结论**，证明是分区域而不是全图平均。
        // 全图平均会得到中灰，两侧都会判错。
        assert_ne!(dl.tone, dr.tone, "分区域取样必须能识别出两侧不同");
    }

    #[test]
    fn 零尺寸图不会崩溃() {
        let img = DecodedImage {
            width: 0,
            height: 0,
            pixels: Vec::new(),
        };
        let ctx = opaque_ctx(crate::palette::SURFACE_DARK);
        // 不应 panic；返回的结论可以是任意方向，但必须是 Some
        let decisions = decide_all(&img, ctx);
        assert_eq!(decisions.len(), REGIONS.len());
    }

    #[test]
    fn 区域矩形都在图内() {
        for r in REGIONS {
            let (l, t, rr, b) = r.rect;
            assert!(
                (0.0..=1.0).contains(&l)
                    && (0.0..=1.0).contains(&t)
                    && (0.0..=1.0).contains(&rr)
                    && (0.0..=1.0).contains(&b),
                "区域 {} 的矩形越界：{rect:?}",
                r.name,
                rect = r.rect
            );
            assert!(l < rr, "区域 {} 左边界必须小于右边界", r.name);
            assert!(t < b, "区域 {} 上边界必须小于下边界", r.name);
        }
    }

    #[test]
    fn 黑字阈值两侧选择纯黑或纯白() {
        for (value, expected) in [(116, "#FFFFFF"), (117, "#000000")] {
            let bg = Rgb {
                r: value,
                g: value,
                b: value,
            };
            let img = solid(64, 64, bg);
            let ctx = ToneContext {
                bg_opacity: 1.0,
                bg_dim: 0.0,
                card_opacity: 0.0,
                surface: bg,
                scrim: bg,
            };
            let result = adaptive_text_from_image(&img, ctx).expect("应当给出结论");
            assert_eq!(result.ink, expected, "底色 {value}");
            assert_eq!(result.ink_muted, expected);
            assert_eq!(result.ink_faint, expected);
            let chosen = if expected == "#000000" { BLACK } else { WHITE };
            let contrast = contrast_ratio(chosen, bg);
            assert!((result.worst_contrast - contrast).abs() < 1e-12);
            assert_eq!(result.meets_aa, contrast >= TARGET_CONTRAST);
        }
    }

    #[test]
    fn 中灰背景选纯黑并如实报告对比度() {
        let img = solid(
            64,
            64,
            Rgb {
                r: 119,
                g: 119,
                b: 119,
            },
        );
        let ctx = ToneContext {
            bg_opacity: 1.0,
            bg_dim: 0.0,
            card_opacity: 0.0,
            surface: Rgb {
                r: 119,
                g: 119,
                b: 119,
            },
            scrim: Rgb {
                r: 119,
                g: 119,
                b: 119,
            },
        };
        let t = adaptive_text_from_image(&img, ctx).expect("应当给出结论");
        assert_eq!(t.ink, "#000000");
        assert_eq!(t.ink_muted, t.ink);
        assert_eq!(t.ink_faint, t.ink);
        let expected = contrast_ratio(
            BLACK,
            Rgb {
                r: 119,
                g: 119,
                b: 119,
            },
        );
        assert!((t.worst_contrast - expected).abs() < 1e-12);
        assert_eq!(t.meets_aa, expected >= TARGET_CONTRAST);
    }

    #[test]
    fn 关玻璃时走静态且只有启用背景才采样() {
        // 玻璃开着、背景开着 → 采样
        assert!(wallpaper_text_enabled(true, true));
        // 任一条件不满足都不采样
        assert!(!wallpaper_text_enabled(true, false));
        assert!(!wallpaper_text_enabled(false, true));
        assert!(!wallpaper_text_enabled(false, false));
    }

    /// 材质不参与采样判据：毛玻璃与液态玻璃都允许壁纸透出。
    ///
    /// ⚠ 这条守的是本轮那次语义拆分。旧版把「是不是 solid」塞在材质枚举里，
    /// 于是 `is_glass()` 必须逐个变体判断；拆成独立开关之后，
    /// 只要有人把 `material` 重新塞回判据，就会变成
    /// 「液态玻璃下壁纸文字不采样」——而那套皮肤恰恰是最透的，
    /// 表现为深色皮肤上出现一片读不清的字。
    #[test]
    fn 材质不影响是否采样() {
        use triage_config::Material;

        // 两种材质都不该改变结论：判据只看 glass 与 enabled
        for material in [Material::Frosted, Material::Liquid] {
            let cfg_glass = true;
            let cfg_enabled = true;
            // 显式绕开 material——若未来有人把它加进签名，这条会编译失败，
            // 提醒他回来想清楚这两件事到底该不该耦合。
            let sampled = wallpaper_text_enabled(cfg_glass, cfg_enabled);
            assert!(sampled, "{material:?} 下启用背景时必须采样");
        }
    }

    #[test]
    fn 透明骨架与数据卡分别采样且共用用户透明度() {
        let wallpaper = Rgb {
            r: 230,
            g: 225,
            b: 220,
        };
        let img = solid(64, 64, wallpaper);
        let ctx = ToneContext {
            card_opacity: 0.37,
            ..ToneContext::dark_glass()
        };
        let transparent = ToneContext {
            card_opacity: 0.0,
            ..ctx
        };
        let decisions = decide_surfaces(&img, ctx);
        assert_eq!(decisions.len(), REGIONS.len() * 2);
        for decision in &decisions[..REGIONS.len()] {
            assert_eq!(decision.composite, transparent.composite(wallpaper));
            assert!(!decision.name.ends_with("/card"));
        }
        for decision in &decisions[REGIONS.len()..] {
            assert_eq!(decision.composite, ctx.composite(wallpaper));
            assert!(decision.name.ends_with("/card"));
        }
        assert_ne!(decisions[0].composite, decisions[REGIONS.len()].composite);
    }

    #[test]
    fn 双底色的最差对比度必须如实覆盖透明骨架() {
        let img = solid(
            64,
            64,
            Rgb {
                r: 255,
                g: 255,
                b: 255,
            },
        );
        let ctx = ToneContext {
            bg_opacity: 1.0,
            bg_dim: 0.0,
            card_opacity: 1.0,
            ..ToneContext::dark_glass()
        };
        let result = adaptive_text_from_image(&img, ctx).expect("双底色应有候选");
        assert_eq!(result.ink, "#FFFFFF", "任一底色黑字不达标时必须选白字");
        assert_eq!(result.ink_muted, result.ink);
        assert_eq!(result.ink_faint, result.ink);
        let chosen = crate::palette::parse_hex_for_check(&result.ink).expect("正文色合法");
        let transparent = ToneContext {
            card_opacity: 0.0,
            ..ctx
        };
        let expected = contrast_ratio(
            chosen,
            transparent.composite(Rgb {
                r: 255,
                g: 255,
                b: 255,
            }),
        )
        .min(contrast_ratio(chosen, ctx.surface));
        assert!((result.worst_contrast - expected).abs() < 1e-12);
        assert_eq!(result.meets_aa, expected >= TARGET_CONTRAST);
        assert!(!result.meets_aa, "亮骨架与暗卡片不能只按卡片宣称达标");
    }
}
