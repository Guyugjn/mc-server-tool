//! 配置：把原先写死在代码里的策略参数变成可保存、可修改的数据。
//!
//! 值得配置化的东西分两类：
//!
//! 一是**判定策略**——启用哪些数据源、按什么顺序查、本地规则表、复筛策略。
//! 这些直接影响结论，用户需要能看见并调整。
//!
//! 二是**使用偏好**——主题、密度、路径记忆、并发、JVM 参数、覆写记录。
//! 这些不影响判定正确性，但决定用起来顺不顺手。
//!
//! 全部以 JSON 保存。选 JSON 而不选 TOML 或 YAML 的理由：前端可以直接
//! 读写，不需要额外解析器，且字段增删时向后兼容最好处理——所有新字段
//! 都带 `#[serde(default)]`，旧配置文件读到新版本程序里不会失败。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
#[cfg(test)]
use triage_core::SideRequirement;
use triage_core::rules::RuleSet;

pub mod copyspec;
mod overrides;
pub use overrides::{OverrideEntry, OverrideScope, OverrideScopeError, OverrideTable};

pub use copyspec::{CopySpec, defaults as default_copy_specs};

/// 内置客户端名单在设置、扫描和证据中的来源标识。
pub const BUILTIN_CLIENT_LIST_SOURCE_ID: &str = "builtin-client-list";

/// 单个联网来源可配置的并发下限，不是进程的全局在途下限。
pub const MIN_SOURCE_CONCURRENCY: usize = 1;
/// 单个联网来源可配置的并发上限，不是进程的全局在途上限。
pub const MAX_SOURCE_CONCURRENCY: usize = 12;

/// 一个数据源的配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceConfig {
    /// 来源的稳定标识
    pub id: String,
    /// 是否启用
    pub enabled: bool,
    /// 查询顺序，小的先查
    pub order: u32,
    /// 单来源并发上限；旧配置缺失时使用对应来源的默认值。
    #[serde(default)]
    pub concurrency: Option<usize>,
}

impl SourceConfig {
    fn new(id: &str, enabled: bool, order: u32) -> Self {
        Self {
            id: id.to_string(),
            enabled,
            order,
            concurrency: None,
        }
    }

    /// 返回有效的单来源并发上限；全局限制由网络层独立执行。
    pub fn effective_concurrency(&self) -> usize {
        self.concurrency
            .unwrap_or_else(|| default_source_concurrency(&self.id))
            .clamp(MIN_SOURCE_CONCURRENCY, MAX_SOURCE_CONCURRENCY)
    }
}

/// 老配置和尚未设置的来源使用的并发上限。
pub fn default_source_concurrency(id: &str) -> usize {
    let configured = match id {
        "minekuai" => 3,
        "modrinth" => 4,
        _ => MIN_SOURCE_CONCURRENCY,
    };
    configured.clamp(MIN_SOURCE_CONCURRENCY, MAX_SOURCE_CONCURRENCY)
}

/// 复筛策略。
///
/// **复筛不能访问被禁用的来源。** 这是一条硬约束：
/// 用户关掉某个来源就是明确表示「别去访问它」，
/// 复筛绕过去等于违背用户意愿。
///
/// 因此 `extra_sources` 的语义是「复筛时额外启用哪些**已启用的**来源」，
/// 而不是「额外打开哪些来源」。默认留空——复筛就用首轮那些来源换个查询方式再试。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RecheckConfig {
    /// 是否启用复筛
    pub enabled: bool,
    /// 复筛时额外启用哪些来源。
    ///
    /// 只有出现在 `Config::sources` 里且 `enabled == true` 的来源才会真正生效，
    /// 其余一律忽略。
    pub extra_sources: Vec<String>,
}

/// 报告导出格式开关。
///
/// 带 `#[serde(default)]`：早期版本的配置文件只有前三个字段，
/// 少了这一行，读到新版本会因缺字段整体失败，用户的全部设置都会丢。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct OutputConfig {
    pub write_csv: bool,
    pub write_json: bool,
    pub write_summary: bool,
    pub write_html: bool,
    pub write_markdown: bool,
}

impl Default for OutputConfig {
    fn default() -> Self {
        Self {
            write_csv: true,
            write_json: true,
            write_summary: true,
            write_html: true,
            write_markdown: true,
        }
    }
}

impl OutputConfig {
    /// 至少要选一种格式，否则导出等于没做。
    pub fn any_enabled(&self) -> bool {
        self.write_csv
            || self.write_json
            || self.write_summary
            || self.write_html
            || self.write_markdown
    }
}

/// 界面主题。**只描述明暗，不再承载配色。**
///
/// 配色由 [`Skin`] 决定。两者解耦之后：
/// - 同一套皮肤可以有自己的明暗归属（见 [`Skin::is_light`]）；
/// - 主题仍是**持久化字段**，因为标题栏、弹层字色、遮罩色这些
///   「非皮肤」的地方要按明暗走，而不是按某套皮肤走。
///
/// 默认浅色；该字段保留在配置中，用于兼容旧数据及内部明暗计算。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Theme {
    Dark,
    #[default]
    Light,
}

/// 皮肤：一整套配色 + 气质。
///
/// ── 命名口径 ──
/// 按「工作场景的气质」取名，而不是按颜色描述：
/// 这个工具是长时间盯着表格干活的，用户选的其实是**工作状态**，
/// 不是「我喜欢紫色」。十三套里有七套深色（长时间用）、六套浅色
/// （白天截图、演示、投影）。
///
/// ── 为什么皮肤自己带明暗，而主题是独立字段 ──
///
/// 皮肤是一套**语义配色**（画布、表面、文字三档、强调色、边框四档……），
/// 每套天生属于明或暗。用户选「纸白」就是选了浅色，
/// 再把主题单独拨回深色只会得到一套自相矛盾的配色。
///
/// 但主题字段**不能删**：`titlebar` 的明暗判定、弹层字色、
/// 背景压暗遮罩色都是按「明/暗」而不是按某套皮肤走的，
/// 它们必须能独立问一句「现在是亮的还是暗的」。
///
/// 选皮肤时将 `theme` 同步为皮肤的明暗归属；读取已有配置时也会按皮肤
/// 同步运行态主题。没有皮肤字段的旧配置按已有主题选择对应的默认皮肤。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Skin {
    /// 石墨：中性深灰，长时间看表格最省眼（深色）
    Graphite,
    /// 港湾：青灰底，冷调但不刺眼（深色）
    Harbor,
    /// 苔原：灰绿底，安静耐看（深色）
    Moss,
    /// 陶土：暖灰底，暖调但不腻（深色）
    Clay,
    /// 碳黑：近乎无彩，极简（深色）
    Carbon,
    /// 星渊：深蓝紫与星光紫高光（深色）
    Void,
    /// 极光：深海蓝绿与荧光薄荷高光（深色）
    Aurora,
    /// 纸白：暖白纸感，白天截图最干净（浅色，默认）
    ///
    /// ⚠ 默认值**必须与 `Theme::default()`（浅色）同属明色**。
    /// 两者一个默认深、一个默认浅时，首次启动就是
    /// 「深色配色 + 浅色标题栏判定」的自相矛盾状态，
    /// 表现为顶部与弹窗按浅色走、内容区是深的，像只坏了一半。
    #[default]
    Paper,
    /// 霜白：冷白底，通透轻盈（浅色）
    Frost,
    /// 藕粉：极淡粉白，柔和（浅色）
    Blush,
    /// 奶油：柔和暖白（浅色）
    Cream,
    /// 薰衣草：淡紫白（浅色）
    Lavender,
    /// 樱色：暖粉白与樱花粉高光（浅色）
    Sakura,
}

impl Skin {
    /// 全部皮肤，顺序即设置页的展示顺序：先深色，再浅色。
    pub const ALL: [Self; 13] = [
        Self::Void,
        Self::Graphite,
        Self::Harbor,
        Self::Moss,
        Self::Clay,
        Self::Carbon,
        Self::Aurora,
        Self::Paper,
        Self::Frost,
        Self::Blush,
        Self::Cream,
        Self::Lavender,
        Self::Sakura,
    ];

    /// 该皮肤属于明色还是暗色。皮肤切换时用它同步 `ui.theme`。
    #[must_use]
    pub fn is_light(self) -> bool {
        matches!(
            self,
            Self::Paper | Self::Frost | Self::Blush | Self::Cream | Self::Lavender | Self::Sakura
        )
    }

    /// 序列化用的稳定标识，与前端 `data-skin` 逐字一致。
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Self::Graphite => "graphite",
            Self::Harbor => "harbor",
            Self::Moss => "moss",
            Self::Clay => "clay",
            Self::Carbon => "carbon",
            Self::Void => "void",
            Self::Aurora => "aurora",
            Self::Paper => "paper",
            Self::Frost => "frost",
            Self::Blush => "blush",
            Self::Cream => "cream",
            Self::Lavender => "lavender",
            Self::Sakura => "sakura",
        }
    }

    /// 所有皮肤统一使用毛玻璃。
    #[must_use]
    pub fn default_material(self) -> Material {
        Material::Frosted
    }
}

/// 列表信息密度。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Density {
    /// 宽松，一屏 10 行左右
    Comfortable,
    /// 紧凑，实际可见行数由窗口大小决定
    #[default]
    Compact,
}

/// 兼容读取旧密度字段，当前界面统一采用紧凑布局。
fn read_fixed_density<'de, D: serde::Deserializer<'de>>(reader: D) -> Result<Density, D::Error> {
    let _legacy = Density::deserialize(reader)?;
    Ok(Density::Compact)
}

/// 兼容历史配置的材质标识。
///
/// 材质标识保留用于读取历史配置；运行和保存统一为毛玻璃。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Material {
    /// 毛玻璃：细腻均匀的磨砂，柔和亮边（默认）
    #[default]
    Frosted,
    /// 旧液态玻璃标识，读入界面配置时统一为毛玻璃。
    Liquid,
}

impl Material {
    /// 序列化用的稳定标识，与前端 `data-material` 逐字一致。
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Self::Frosted => "frosted",
            Self::Liquid => "liquid",
        }
    }
}

/// 旧的材质枚举，**仅为读取老配置而存在**。
///
/// ⚠ 不要在新代码里使用它。它保留的唯一理由是：
/// 直接删掉会让 serde 在遇到旧 JSON 时报「未知变体」，
/// 而 `ConfigStore::load` 对解析失败的处理是**整份回落到默认值**——
/// 用户的路径记忆、数据源开关、覆写表会一起消失。
///
/// 加载后由 [`migrate_surface`] 消费旧字段并固定毛玻璃，
/// 下一次正常存盘才移除旧字段。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SurfaceStyle {
    /// 旧：磨砂玻璃
    Glass,
    /// 旧：晶透玻璃
    Crystal,
    /// 旧：轻透玻璃
    Subtle,
    /// 旧：不透明的实色
    Solid,
    /// 更旧的一版，只出现在历史配置里
    #[serde(alias = "refined")]
    Refined,
}

impl SurfaceStyle {
    /// 所有旧材质统一为启用的毛玻璃。
    #[must_use]
    pub fn migrate(self) -> (Material, bool) {
        (Material::Frosted, true)
    }
}

/// 背景图的铺排方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BackgroundFit {
    /// 铺满窗口，超出裁掉。照片类首选
    #[default]
    Cover,
    /// 完整显示，可能有留白
    Contain,
    /// 平铺。图案类首选
    Tile,
    /// 拉伸填满，会变形
    Stretch,
}

/// 自定义背景。
///
/// 图片在用户选择时就被复制到数据目录（见 `background_file`），
/// 因此这里存的是**程序自己的副本路径**，不是原图的路径。
/// 用户之后移动或删除原图，背景照样能用。
///
/// 壁纸保留铺排、压暗、不透明度及图片模糊；卡片材质参数固定。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct BackgroundConfig {
    /// 是否启用背景图。关掉时文件仍然保留，方便再打开
    pub enabled: bool,
    /// 数据目录里那份副本的绝对路径。`None` 表示还没选过
    pub file: Option<String>,
    pub fit: BackgroundFit,
    /// 0.0–1.0。背景图上的压暗遮罩，保证文字可读
    pub dim: f32,
    /// 旧配置兼容字段，固定为 0.12。
    #[serde(deserialize_with = "read_fixed_blur")]
    pub blur: f32,
    /// 0.0–1.0。**图片自身**的不透明度。1 = 完全不透明，0 = 完全看不见
    pub opacity: f32,
    /// 0.0–1.0。背景图自身的高斯模糊，0 = 清晰
    pub backdrop_blur: f32,
    /// 旧配置兼容字段，固定为 0.62。
    #[serde(deserialize_with = "read_fixed_card_opacity")]
    pub card_opacity: f32,
}

impl Default for BackgroundConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            file: None,
            fit: BackgroundFit::Cover,
            // 背景优先保留原图细节；卡片底色与自适应文字辅助阅读。
            dim: 0.10,
            blur: 0.12,
            opacity: 1.0,
            backdrop_blur: 0.0,
            card_opacity: 0.62,
        }
    }
}

impl BackgroundConfig {
    /// 夹到合法区间的最终压暗值。
    ///
    /// 前端也会夹一次，但配置是可以手改的文件——
    /// 写进 2.0 会让背景全黑，写进 -1 会让 CSS 失效。
    pub fn effective_dim(&self) -> f32 {
        clamp01(self.dim, Self::default().dim)
    }

    pub fn effective_blur(&self) -> f32 {
        Self::default().blur
    }

    pub fn effective_opacity(&self) -> f32 {
        clamp01(self.opacity, Self::default().opacity)
    }

    pub fn effective_backdrop_blur(&self) -> f32 {
        clamp01(self.backdrop_blur, Self::default().backdrop_blur)
    }

    /// 卡片始终使用统一底色不透明度。
    pub fn effective_card_opacity(&self) -> f32 {
        Self::default().card_opacity
    }

    /// 固定卡片参数，不改壁纸显示偏好。
    pub fn normalize_appearance(&mut self) {
        self.blur = self.effective_blur();
        self.card_opacity = self.effective_card_opacity();
    }

    /// 现在是否真的应该显示背景图。
    ///
    /// 三个条件都要满足：启用、有文件、文件还在。
    /// 文件被用户在资源管理器里删掉时静默回落到底色，
    /// 而不是让界面报错。
    pub fn active_file(&self) -> Option<&Path> {
        if !self.enabled {
            return None;
        }
        let p = Path::new(self.file.as_deref()?);
        if p.is_file() { Some(p) } else { None }
    }
}

/// 把一个可手改的 f32 夹进 [0, 1]，非有限值回落到默认。
///
/// 抽成自由函数而不是在每个 `effective_*` 里复制一遍：
/// 壁纸显示参数用的是**同一条**规则，任何一处写漏 `is_finite` 都会让
/// NaN 直接进 CSS 变量（`rgb(8 8 13 / NaN)` 是非法值，整条声明被丢弃）。
fn clamp01(value: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        fallback
    }
}

/// 壁纸在窗口中的对齐位置。
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WallpaperPosition {
    #[default]
    Center,
    Top,
    Bottom,
    Left,
    Right,
}

/// 界面主色的来源。
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PaletteMode {
    #[default]
    Auto,
    Skin,
    Custom,
}

/// 壁纸与内容衬底的显示偏好。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WallpaperAppearance {
    pub position: WallpaperPosition,
    pub content_opacity: u8,
}

impl Default for WallpaperAppearance {
    fn default() -> Self {
        Self {
            position: WallpaperPosition::Center,
            content_opacity: 80,
        }
    }
}

/// 界面偏好。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct UiConfig {
    pub theme: Theme,
    #[serde(deserialize_with = "read_fixed_density")]
    pub density: Density,
    /// 整体界面缩放百分比，默认 100，范围为 75–125。
    #[serde(deserialize_with = "read_scale_percent")]
    pub scale_percent: u16,
    /// 紧凑排版默认开启，不依赖整页缩小。
    pub compact_layout: bool,
    /// 皮肤：一整套语义配色。见 [`Skin`]。
    pub skin: Skin,
    /// 旧配置兼容字段，固定为毛玻璃。
    #[serde(deserialize_with = "read_fixed_material")]
    pub material: Material,
    /// 旧配置兼容字段，固定开启。
    #[serde(deserialize_with = "read_fixed_glass")]
    pub glass: bool,
    /// 旧配置兼容字段，固定关闭。
    #[serde(deserialize_with = "read_fixed_lightweight")]
    pub lightweight: bool,
    /// 旧版材质字段，**只在读老配置时出现**。
    ///
    /// 读完立刻被 [`migrate_surface`] 消费掉，并在下一次存盘时消失。
    /// 平常是 `None`，序列化时跳过——新配置里不会再有这个键。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub surface: Option<SurfaceStyle>,
    pub background: BackgroundConfig,
    pub wallpaper_appearance: WallpaperAppearance,
    pub palette_mode: PaletteMode,
    pub custom_palette_hex: Option<String>,
    /// 首次引导是否已完成。完成后不再自动弹出
    pub first_run_done: bool,
    /// 是否允许把文件夹拖进窗口来选目录。
    ///
    /// 默认开启。关掉之后拖放**不会有任何反应**——这是有意的：
    /// 用户明确关了它，每次拖都弹一条「已禁用」反而是骚扰。
    ///
    /// ⚠ 这个字段必须真的存在于结构体里。前端 `types.ts` 的 `UiConfig`
    /// 早就有它，而这里曾经没有——于是设置页的开关写进前端状态、
    /// `save_config` 序列化时被 serde 当成未知字段忽略，落盘即丢，
    /// 重启后回到默认值。表现是「开关一开一关，重启就变回去了」。
    pub allow_drag_drop: bool,
}

/// 数值缩放先取整再夹紧，避免手改的负数或小数导致整份配置回退。
fn read_scale_percent<'de, D: serde::Deserializer<'de>>(reader: D) -> Result<u16, D::Error> {
    let value = f64::deserialize(reader)?;
    Ok(if value.is_finite() {
        value.round().clamp(75.0, 125.0) as u16
    } else {
        UiConfig::default().scale_percent
    })
}

impl UiConfig {
    /// 外观兼容字段不再提供可变模式；其余偏好完整保留。
    pub fn normalize_appearance(&mut self) {
        self.material = Material::Frosted;
        self.glass = true;
        self.lightweight = false;
        self.surface = None;
        self.background.normalize_appearance();
        self.wallpaper_appearance.content_opacity =
            self.wallpaper_appearance.content_opacity.clamp(70, 100);
        if self.custom_palette_hex.as_ref().is_some_and(|hex| {
            hex.len() != 7
                || !hex.starts_with('#')
                || !hex.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)
        }) {
            self.custom_palette_hex = None;
        }
    }

    /// 程序内直接构造的缩放值也必须位于有效区间。
    #[must_use]
    pub fn effective_scale_percent(&self) -> u16 {
        self.scale_percent.clamp(75, 125)
    }
}

/// 消费旧材质字段并统一固定毛玻璃；仅修改内存，不主动写盘。
pub fn migrate_surface(ui: &mut UiConfig) {
    ui.normalize_appearance();
}

fn read_fixed_material<'de, D: serde::Deserializer<'de>>(reader: D) -> Result<Material, D::Error> {
    let _ = Material::deserialize(reader)?;
    Ok(Material::Frosted)
}

fn read_fixed_glass<'de, D: serde::Deserializer<'de>>(reader: D) -> Result<bool, D::Error> {
    let _ = bool::deserialize(reader)?;
    Ok(true)
}

fn read_fixed_lightweight<'de, D: serde::Deserializer<'de>>(reader: D) -> Result<bool, D::Error> {
    let _ = bool::deserialize(reader)?;
    Ok(false)
}

fn read_fixed_blur<'de, D: serde::Deserializer<'de>>(reader: D) -> Result<f32, D::Error> {
    let _ = f32::deserialize(reader)?;
    Ok(BackgroundConfig::default().blur)
}

fn read_fixed_card_opacity<'de, D: serde::Deserializer<'de>>(reader: D) -> Result<f32, D::Error> {
    let _ = f32::deserialize(reader)?;
    Ok(BackgroundConfig::default().card_opacity)
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            theme: Theme::default(),
            density: Density::Compact,
            scale_percent: 100,
            compact_layout: true,
            skin: Skin::default(),
            material: Material::default(),
            // 默认开玻璃：壁纸从面板里透出来，是产品出厂的观感基准。
            glass: true,
            lightweight: false,
            // 新配置不写旧字段
            surface: None,
            background: BackgroundConfig::default(),
            wallpaper_appearance: WallpaperAppearance::default(),
            palette_mode: PaletteMode::default(),
            custom_palette_hex: None,
            first_run_done: false,
            // 拖放默认开启：这是「选目录」最省事的方式
            allow_drag_drop: true,
        }
    }
}

/// 仅记住两个输入目录。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PathConfig {
    pub last_mods_dir: Option<String>,
    pub last_client_root: Option<String>,
}

/// 扫描行为参数。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ScanConfig {
    /// 并发上限：**同时处理几个模组**。
    ///
    /// 与站点限流（`triage_net::ThrottleConfig`，单站点 3 路）不是一回事，
    /// 但两者会相乘：总在途 ≈ 本值 × 站点路数，再由全局 `DEFAULT_MAX_INFLIGHT`
    /// 兜住。所以这两个数字必须一起看，单独调一个容易失控。
    ///
    /// 2026-11-05 随站点限流一并改为 3（原为 4）。原注释里的实测结论
    /// （麦块 16 并发时单请求 2.8 秒，串行 0.1–0.9 秒）仍然成立，
    /// 只是用户明确要求整体往低调。
    pub concurrency: usize,
    /// 单个模组查询失败后的重试次数
    pub retries: u32,
}

impl Default for ScanConfig {
    fn default() -> Self {
        Self {
            concurrency: 3,
            retries: 2,
        }
    }
}

/// JVM 参数。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct JvmConfig {
    /// 初始堆，如 `4G`
    pub xms: String,
    /// 最大堆，如 `8G`
    pub xmx: String,
    /// 是否显式选择 G1GC；沿用已有配置字段名。
    pub use_preset: bool,
    /// 用户追加的参数，一行一个
    pub extra_args: Vec<String>,
}

impl Default for JvmConfig {
    fn default() -> Self {
        Self {
            xms: "4G".into(),
            xmx: "8G".into(),
            use_preset: true,
            extra_args: Vec::new(),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct JvmPolicy {
    g1gc_args: Vec<String>,
}

static JVM_POLICY: std::sync::LazyLock<JvmPolicy> = std::sync::LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../src/lib/jvm-policy.json"))
        .expect("编译内置的 JVM 策略声明必须符合 JvmPolicy 结构")
});

impl JvmConfig {
    /// 顺序为初始堆、最大堆、可选 G1GC 选择参数、用户追加参数。
    pub fn expand(&self) -> Vec<String> {
        let mut out = vec![format!("-Xms{}", self.xms), format!("-Xmx{}", self.xmx)];
        if self.use_preset {
            out.extend(JVM_POLICY.g1gc_args.iter().cloned());
        }
        out.extend(
            self.extra_args
                .iter()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(std::string::ToString::to_string),
        );
        out
    }
}

/// `server.properties` 的常用项默认值。
///
/// 只放真正会被改的那几项。全量 60 多项没必要暴露，
/// 用户要改别的可以直接编辑文件。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerPropertiesDefaults {
    pub port: u16,
    pub max_players: u32,
    pub view_distance: u32,
    pub simulation_distance: u32,
    pub online_mode: bool,
    pub motd: String,
}

impl Default for ServerPropertiesDefaults {
    fn default() -> Self {
        Self {
            port: 25565,
            max_players: 20,
            view_distance: 10,
            simulation_distance: 10,
            online_mode: true,
            motd: "一个 Minecraft 服务器".into(),
        }
    }
}

impl ServerPropertiesDefaults {
    /// 渲染成 properties 文件内容。
    ///
    /// 保持与官方文件一致的键顺序，方便用户手工对照。
    pub fn render(&self) -> String {
        format!(
            "server-port={}\nmax-players={}\nview-distance={}\nsimulation-distance={}\n\
             online-mode={}\nmotd={}\n",
            self.port,
            self.max_players,
            self.view_distance,
            self.simulation_distance,
            self.online_mode,
            escape_properties_value(&self.motd)
        )
    }
}

/// 编码 Java properties 值，保留字面反斜杠、控制字符和前导空白。
pub fn escape_properties_value(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut leading = true;
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{c}' => out.push_str("\\f"),
            ' ' if leading => out.push_str("\\ "),
            _ => out.push(ch),
        }
        if !matches!(ch, ' ' | '\t' | '\u{c}') {
            leading = false;
        }
    }
    out
}

/// 搭服务端配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerBuildConfig {
    pub jvm: JvmConfig,
    pub properties: ServerPropertiesDefaults,
    /// 优先从固定镜像下载有官方摘要的服务端资源；失败后回官方。保留原配置字段名。
    pub installer_mirror: bool,
    /// 默认勾选复制哪些目录（**旧字段，保留兼容**）
    ///
    /// 新代码请读 [`ServerBuildConfig::effective_specs`]：
    /// 它会优先用 `copy_specs`，为空时才回退到本字段。
    /// 这样旧配置文件一个字段都不用改，行为逐字不变。
    pub copy_dirs: Vec<String>,
    /// 复制规格（新）。为空表示沿用 `copy_dirs` 的等价规格
    #[serde(default)]
    pub copy_specs: Vec<CopySpec>,
    /// 是否做两次启动验证。默认关闭——启动一次要等几十秒
    pub verify_launch: bool,
    /// 生成完后是否打包 zip
    pub zip_after: bool,
}

impl ServerBuildConfig {
    /// 实际生效的复制规格。
    ///
    /// 两条优先级：`copy_specs` 非空就用它；否则把 `copy_dirs` 逐条
    /// 转成等价规格。**两者都空时也返回空**——用户明确清空了列表，
    /// 不该替他补默认值。
    pub fn effective_specs(&self) -> Vec<CopySpec> {
        resolve_copy_specs(&self.copy_specs, &self.copy_dirs, true)
    }
}

/// 统一配置与构建请求的复制规则。明确解析的空目录列表保持为空；旧请求缺省时沿用默认目录。
pub fn resolve_copy_specs(specs: &[CopySpec], dirs: &[String], resolved: bool) -> Vec<CopySpec> {
    if !specs.is_empty() {
        specs.to_vec()
    } else if !dirs.is_empty() || resolved {
        copyspec::from_dir_names(dirs)
    } else {
        copyspec::defaults()
    }
}

impl Default for ServerBuildConfig {
    fn default() -> Self {
        Self {
            jvm: JvmConfig::default(),
            properties: ServerPropertiesDefaults::default(),
            installer_mirror: true,
            copy_dirs: vec!["config".into(), "defaultconfigs".into()],
            copy_specs: Vec::new(),
            verify_launch: false,
            zip_after: false,
        }
    }
}

/// 兼容旧配置的扫描模式字段；当前分类不再用该值切换来源策略。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScanMode {
    #[default]
    Fast,
    Full,
}

/// 本程序可读写的最新配置格式版本；不接受更高版本。
pub const CONFIG_FORMAT_VERSION: u32 = 2;

/// 应用的全部配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// 配置格式版本，将来迁移用
    pub version: u32,

    #[serde(default = "default_network_sources")]
    pub sources: Vec<SourceConfig>,
    pub recheck: RecheckConfig,
    pub output: OutputConfig,

    /// 本地判定规则表
    pub rules: RuleSet,

    /// 单次扫描的并发上限（旧字段，保留兼容；实际读取 `scan.concurrency`）
    pub worker_limit: usize,
    /// 应用缓存有效期（秒）。缺省为 30 天，保留已保存的显式值。
    /// 查询键包含版本，版本变化后不复用旧版本的结果。
    pub cache_ttl_secs: u64,

    #[serde(deserialize_with = "read_config_ui")]
    pub ui: UiConfig,
    pub paths: PathConfig,
    pub scan: ScanConfig,
    pub scan_mode: ScanMode,
    pub server: ServerBuildConfig,
    pub overrides: OverrideTable,
    /// 旧版名单开关的兼容镜像；新配置由 `sources` 内的名单条目决定。
    pub client_list: ClientListConfig,
    /// 更早的平面开关只用于反序列化迁移，不再输出。
    #[serde(skip_serializing)]
    pub use_client_list: Option<bool>,
}

fn read_config_ui<'de, D: serde::Deserializer<'de>>(reader: D) -> Result<UiConfig, D::Error> {
    #[derive(Deserialize)]
    struct UiWithExplicitSkin {
        #[serde(default, deserialize_with = "read_explicit_skin")]
        skin: Option<Skin>,
        #[serde(flatten)]
        ui: UiConfig,
    }

    let UiWithExplicitSkin { skin, mut ui } = UiWithExplicitSkin::deserialize(reader)?;
    // 区分旧配置缺项和用户明确选纸白；只在界面配置子对象内记录存在性。
    ui.skin = skin.unwrap_or(match ui.theme {
        Theme::Light => Skin::Paper,
        Theme::Dark => Skin::Graphite,
    });
    Ok(ui)
}

fn read_explicit_skin<'de, D: serde::Deserializer<'de>>(
    reader: D,
) -> Result<Option<Skin>, D::Error> {
    // 缺项才取默认；显式 null 或未知标识仍报解码错误。
    Skin::deserialize(reader).map(Some)
}

/// 内置客户端名单的配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ClientListConfig {
    /// 旧版启用开关，历史默认开启。
    pub enabled: bool,
}

impl Default for ClientListConfig {
    fn default() -> Self {
        Self { enabled: true }
    }
}

fn default_network_sources() -> Vec<SourceConfig> {
    vec![
        SourceConfig::new("mcmod", true, 1),
        SourceConfig::new("minekuai", true, 2),
        SourceConfig::new("modrinth", true, 3),
        SourceConfig::new("curseforge", false, 4),
    ]
}

impl Default for Config {
    fn default() -> Self {
        let mut sources = default_network_sources();
        sources.push(SourceConfig::new(BUILTIN_CLIENT_LIST_SOURCE_ID, true, 5));
        Self {
            version: CONFIG_FORMAT_VERSION,
            sources,
            recheck: RecheckConfig::default(),
            output: OutputConfig::default(),
            rules: RuleSet::default(),
            worker_limit: 4,
            cache_ttl_secs: 30 * 24 * 3600,
            ui: UiConfig::default(),
            paths: PathConfig::default(),
            scan: ScanConfig::default(),
            scan_mode: ScanMode::default(),
            server: ServerBuildConfig::default(),
            overrides: OverrideTable::default(),
            client_list: ClientListConfig::default(),
            use_client_list: None,
        }
    }
}

impl Config {
    /// 从旧开关补齐名单来源，由已存在的来源条目优先决定开关。
    pub fn normalize_client_list_source(&mut self) {
        let legacy = self.use_client_list.take().unwrap_or(true) && self.client_list.enabled;
        let mut listed = false;
        self.sources.retain(|source| {
            source.id != BUILTIN_CLIENT_LIST_SOURCE_ID || !std::mem::replace(&mut listed, true)
        });
        if let Some(source) = self
            .sources
            .iter_mut()
            .find(|s| s.id == BUILTIN_CLIENT_LIST_SOURCE_ID)
        {
            source.concurrency = None;
            self.client_list.enabled = source.enabled;
        } else {
            self.sources
                .push(SourceConfig::new(BUILTIN_CLIENT_LIST_SOURCE_ID, legacy, 5));
            self.client_list.enabled = legacy;
        }
    }

    /// 名单的当前开关，兼容尚未迁移的配置。
    pub fn client_list_enabled(&self) -> bool {
        self.sources
            .iter()
            .find(|s| s.id == BUILTIN_CLIENT_LIST_SOURCE_ID)
            .map_or_else(
                || self.use_client_list.unwrap_or(true) && self.client_list.enabled,
                |s| s.enabled,
            )
    }

    /// 按顺序取启用的来源 ID。
    pub fn enabled_sources(&self) -> Vec<String> {
        let mut list: Vec<_> = self
            .sources
            .iter()
            .filter(|s| s.enabled && s.id != BUILTIN_CLIENT_LIST_SOURCE_ID)
            .map(|s| (s.order, s.id.as_str()))
            .collect();
        if self.client_list_enabled() {
            let order = self
                .sources
                .iter()
                .find(|s| s.id == BUILTIN_CLIENT_LIST_SOURCE_ID)
                .map_or(5, |s| s.order);
            list.push((order, BUILTIN_CLIENT_LIST_SOURCE_ID));
        }
        list.sort_by_key(|&(order, _)| order);
        list.into_iter().map(|(_, id)| id.to_owned()).collect()
    }

    /// 切换某个来源的启用状态。
    pub fn set_source_enabled(&mut self, id: &str, enabled: bool) -> bool {
        if id == BUILTIN_CLIENT_LIST_SOURCE_ID {
            self.normalize_client_list_source();
            self.client_list.enabled = enabled;
        }
        match self.sources.iter_mut().find(|s| s.id == id) {
            Some(s) => {
                s.enabled = enabled;
                true
            }
            None => false,
        }
    }

    /// 旧版配置里并发写在 `worker_limit` 上。这个常量是它的默认值。
    const LEGACY_WORKER_LIMIT: usize = 4;

    /// 实际生效的并发数。兼容旧的 `worker_limit`。
    pub fn effective_concurrency(&self) -> usize {
        // 旧配置里可能只有 worker_limit，此时 scan.concurrency 还是默认值 4。
        // 判断依据：如果 scan.concurrency 仍是默认值、而 worker_limit 被改过，
        // 说明用户改的是旧字段，应该尊重它。
        let scan_is_default = self.scan.concurrency == ScanConfig::default().concurrency;
        let legacy_changed = self.worker_limit != Self::LEGACY_WORKER_LIMIT;

        if scan_is_default && legacy_changed {
            return self.worker_limit.clamp(1, 32);
        }
        self.scan.concurrency.clamp(1, 32)
    }
}

/// 当前时刻的 ISO 8601 字符串，固定使用 UTC 和秒精度。
pub fn now_iso8601() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};

    let secs = match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_secs()).unwrap_or(i64::MAX),
        Err(error) => {
            let d = error.duration();
            let secs = d.as_secs().saturating_add(u64::from(d.subsec_nanos() != 0));
            i64::try_from(secs).map_or(i64::MIN, |secs| -secs)
        }
    };
    triage_core::time::format_utc(secs)
}

/// 配置读写。
pub struct ConfigStore {
    path: PathBuf,
    load_failure: std::sync::Mutex<Option<String>>,
    observed_existing: std::sync::atomic::AtomicBool,
    revision: std::sync::Mutex<ConfigRevision>,
}

/// 出厂重置的备份凭条，绑定产生它的配置存储及原件字节版本。
pub struct ConfigResetBackup<'store> {
    store: &'store ConfigStore,
    revision: ConfigRevision,
    path: Option<PathBuf>,
}

impl ConfigResetBackup<'_> {
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// 仅当当前原件仍对应本次备份时，提交新配置。
    pub fn commit(self, config: &Config) -> Result<(), ConfigError> {
        self.store.commit_reset(self.revision, config)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ConfigRevision {
    Unobserved,
    Missing,
    Present(sha2::digest::Output<sha2::Sha256>),
}

fn config_revision(bytes: &[u8]) -> ConfigRevision {
    use sha2::Digest;
    ConfigRevision::Present(sha2::Sha256::digest(bytes))
}

impl ConfigStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            load_failure: std::sync::Mutex::new(None),
            observed_existing: std::sync::atomic::AtomicBool::new(false),
            revision: std::sync::Mutex::new(ConfigRevision::Unobserved),
        }
    }

    /// 默认位置：用户配置目录下的 `config.json`。
    pub fn default_location(config_dir: &Path) -> Self {
        Self::new(config_dir.join("config.json"))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 兼容读取入口；已有文件故障时仅提供关闭全部来源的临时配置。
    /// 生产初始化使用 `try_load`，将具体故障交给用户处理。
    pub fn load(&self) -> Config {
        self.try_load().unwrap_or_else(|error| {
            tracing::warn!(%error, "配置不可用，已阻止覆盖并关闭全部来源");
            Self::recovery_config()
        })
    }

    /// 故障期间的临时配置，不允许发起默认来源请求。
    pub fn recovery_config() -> Config {
        let mut config = Config::default();
        for source in &mut config.sources {
            source.enabled = false;
        }
        config.normalize_client_list_source();
        config
    }

    pub fn load_failure(&self) -> Option<String> {
        self.load_failure
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// 只有初次缺失可直接使用默认配置；已有文件读取或解析错误必须可见。
    pub fn try_load(&self) -> Result<Config, ConfigLoadError> {
        let mut revision = self
            .revision
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let result = self.read_config();
        *self
            .load_failure
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            result.as_ref().err().map(std::string::ToString::to_string);
        result.map(|(config, observed)| {
            *revision = observed;
            config
        })
    }

    fn read_config(&self) -> Result<(Config, ConfigRevision), ConfigLoadError> {
        let text = match std::fs::read_to_string(&self.path) {
            Ok(text) => {
                self.observed_existing
                    .store(true, std::sync::atomic::Ordering::Relaxed);
                text
            }
            Err(source) if source.kind() == std::io::ErrorKind::NotFound => {
                // 悬空链接不是首次缺失，不得把其当作可覆盖的新配置。
                if self.load_failure().is_none()
                    && !self
                        .observed_existing
                        .load(std::sync::atomic::Ordering::Relaxed)
                    && std::fs::symlink_metadata(&self.path)
                        .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
                {
                    return Ok((Config::default(), ConfigRevision::Missing));
                }
                return Err(ConfigLoadError::Read {
                    path: self.path.clone(),
                    source,
                });
            }
            Err(source) => {
                return Err(ConfigLoadError::Read {
                    path: self.path.clone(),
                    source,
                });
            }
        };
        match serde_json::from_str::<Config>(&text) {
            Ok(cfg) if cfg.version > CONFIG_FORMAT_VERSION => {
                Err(self.unsupported_version(u64::from(cfg.version)))
            }
            Ok(mut cfg) => {
                // ⚠ 读进来之后立刻迁移旧材质字段。
                //
                // 旧配置里 `ui.surface` 是四档枚举（glass / crystal /
                // subtle / solid），新版换成了 `material` + `glass` 开关。
                // 这里把它消费掉，调用方拿到的永远是当前形态；
                // 下一次存盘旧键自然消失（`skip_serializing_if`）。
                migrate_surface(&mut cfg.ui);
                cfg.normalize_client_list_source();
                cfg.ui.scale_percent = cfg.ui.effective_scale_percent();
                cfg.ui.theme = if cfg.ui.skin.is_light() {
                    Theme::Light
                } else {
                    Theme::Dark
                };
                Ok((cfg, config_revision(text.as_bytes())))
            }
            Err(source) => {
                // 新版可能也改了已知字段的类型；仅失败时再读版本，跳过其余值。
                #[derive(Deserialize)]
                struct VersionHeader {
                    version: u64,
                }
                if let Ok(header) = serde_json::from_str::<VersionHeader>(&text)
                    && header.version > u64::from(CONFIG_FORMAT_VERSION)
                {
                    return Err(self.unsupported_version(header.version));
                }
                Err(ConfigLoadError::Parse {
                    path: self.path.clone(),
                    source,
                })
            }
        }
    }

    fn unsupported_version(&self, found: u64) -> ConfigLoadError {
        ConfigLoadError::UnsupportedVersion {
            path: self.path.clone(),
            found,
            supported: CONFIG_FORMAT_VERSION,
        }
    }

    /// 在配置写锁内备份原件或确认首次缺失；备份失败不删除或移动原件。
    pub fn backup_before_reset(&self) -> Result<ConfigResetBackup<'_>, ConfigError> {
        let _writer = self.lock_writer()?;
        let (revision, path) = if let Some(bytes) = self.read_reset_original()? {
            (config_revision(&bytes), Some(self.backup_bytes(&bytes)?))
        } else {
            if self.load_failure().is_some()
                || self
                    .observed_existing
                    .load(std::sync::atomic::Ordering::Relaxed)
            {
                return Err(ConfigError::ConcurrentChange);
            }
            (ConfigRevision::Missing, None)
        };
        Ok(ConfigResetBackup {
            store: self,
            revision,
            path,
        })
    }

    fn read_reset_original(&self) -> Result<Option<Vec<u8>>, ConfigError> {
        match std::fs::symlink_metadata(&self.path) {
            Ok(metadata) if metadata.is_file() => Ok(Some(std::fs::read(&self.path)?)),
            Ok(_) => Err(std::io::Error::other("配置原件不是普通文件").into()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    fn backup_bytes(&self, bytes: &[u8]) -> Result<PathBuf, ConfigError> {
        use std::io::Write;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        for attempt in 0..128 {
            let backup = self.path.with_extension(format!(
                "json.backup-{stamp}-{}-{attempt}",
                std::process::id()
            ));
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&backup)
            {
                Ok(mut file) => {
                    if let Err(error) = file.write_all(bytes).and_then(|()| file.sync_all()) {
                        drop(file);
                        let _ = std::fs::remove_file(&backup);
                        return Err(ConfigError::Io(error));
                    }
                    return Ok(backup);
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(ConfigError::Io(error)),
            }
        }
        Err(ConfigError::Io(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "无法创建独占配置备份",
        )))
    }

    /// 保存配置。
    ///
    /// 先写临时文件再改名，避免写一半断电留下半个 JSON——
    /// 那种文件下次启动会解析失败，等于把用户的设置全丢了。
    pub fn save(&self, config: &Config) -> Result<(), ConfigError> {
        if let Some(detail) = self.load_failure() {
            return Err(ConfigError::LoadBlocked(detail));
        }
        let mut revision = self
            .revision
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _writer = self.lock_writer()?;
        // 必须在跨进程锁内重新读取旧版本，且不把它误记为本进程已载入的版本。
        let (_, on_disk) = self.read_config().map_err(|error| {
            let message = error.to_string();
            *self
                .load_failure
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(message.clone());
            ConfigError::LoadBlocked(message)
        })?;
        if *revision != ConfigRevision::Unobserved && *revision != on_disk {
            return Err(ConfigError::ConcurrentChange);
        }
        *revision = self.write_config(config)?;
        Ok(())
    }

    fn commit_reset(&self, backed_up: ConfigRevision, config: &Config) -> Result<(), ConfigError> {
        let mut revision = self
            .revision
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _writer = self.lock_writer()?;
        let on_disk = self
            .read_reset_original()?
            .as_deref()
            .map_or(ConfigRevision::Missing, config_revision);
        if backed_up != on_disk {
            return Err(ConfigError::ConcurrentChange);
        }
        *revision = self.write_config(config)?;
        *self
            .load_failure
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        Ok(())
    }

    fn parent_dir(&self) -> &Path {
        self.path
            .parent()
            .filter(|dir| !dir.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
    }

    fn lock_writer(&self) -> Result<std::fs::File, ConfigError> {
        use std::fs::{OpenOptions, TryLockError};
        std::fs::create_dir_all(self.parent_dir())?;
        // 锁文件不存放配置，不截断、不删除；持锁范围包括版本核对与发布。
        let path = self.path.with_extension("json.write-lock");
        match std::fs::symlink_metadata(&path) {
            Ok(meta) if !meta.is_file() || meta.file_type().is_symlink() => {
                return Err(std::io::Error::other("配置写锁不是普通文件").into());
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(3).custom_flags(0x0020_0000);
        }
        let lock = options.open(path)?;
        if !lock.metadata()?.is_file() {
            return Err(std::io::Error::other("配置写锁不是普通文件").into());
        }
        match lock.try_lock() {
            Ok(()) => Ok(lock),
            Err(TryLockError::WouldBlock) => Err(ConfigError::WriterBusy),
            Err(TryLockError::Error(error)) => Err(error.into()),
        }
    }

    fn write_config(&self, config: &Config) -> Result<ConfigRevision, ConfigError> {
        use std::io::Write;
        if config.version > CONFIG_FORMAT_VERSION {
            return Err(ConfigError::UnsupportedVersion {
                found: config.version,
                supported: CONFIG_FORMAT_VERSION,
            });
        }
        let mut normalized = config.clone();
        normalized.ui.normalize_appearance();
        normalized.normalize_client_list_source();
        let text = serde_json::to_vec_pretty(&normalized)
            .map_err(|e| ConfigError::Serialize(e.to_string()))?;
        let mut file = tempfile::NamedTempFile::new_in(self.parent_dir())?;
        file.write_all(&text)?;
        file.as_file().sync_all()?;
        file.persist(&self.path).map_err(|error| error.error)?;
        self.observed_existing
            .store(true, std::sync::atomic::Ordering::Relaxed);
        Ok(config_revision(&text))
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigLoadError {
    #[error("无法读取已有配置 {}：{source}；原件已保留，请修复文件后重试或明确恢复出厂设置", path.display())]
    Read {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("已有配置 {} 格式损坏：{source}；原件已保留，请修复文件后重试或明确恢复出厂设置", path.display())]
    Parse {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },
    #[error("已有配置 {} 使用版本 {found}，本程序最高支持版本 {supported}；原件已保留，请使用支持该版本的程序、换回兼容配置后重试，或确认备份原件并恢复出厂设置", path.display())]
    UnsupportedVersion {
        path: PathBuf,
        found: u64,
        supported: u32,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("配置加载故障尚未解决，禁止覆盖原件：{0}")]
    LoadBlocked(String),

    #[error("禁止保存配置版本 {found}：本程序最高支持版本 {supported}")]
    UnsupportedVersion { found: u32, supported: u32 },

    #[error("同一数据目录的另一个窗口正在写入配置或备份配置，等待片刻后重试")]
    WriterBusy,

    #[error("配置已被其他窗口或程序更新，本次未覆盖；请重启以读取最新设置后重试")]
    ConcurrentChange,

    #[error("写入配置失败：{0}")]
    Io(#[from] std::io::Error),

    #[error("序列化配置失败：{0}")]
    Serialize(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 服务端镜像缺省开启但保留已保存的关闭选项() {
        for old in ["{}", r#"{"server":{}}"#] {
            assert!(
                serde_json::from_str::<Config>(old)
                    .unwrap()
                    .server
                    .installer_mirror
            );
        }
        let config: Config =
            serde_json::from_str(r#"{"server":{"installer_mirror":false}}"#).unwrap();
        assert!(!config.server.installer_mirror);
        assert_eq!(
            serde_json::to_value(config).unwrap()["server"]["installer_mirror"],
            false
        );
    }

    #[test]
    fn 扫描模式默认快速且完整可往返() {
        let old: Config = serde_json::from_str("{}").unwrap();
        assert_eq!(old.scan_mode, ScanMode::Fast);
        let full: Config = serde_json::from_str(r#"{"scan_mode":"full"}"#).unwrap();
        assert_eq!(full.scan_mode, ScanMode::Full);
        assert_eq!(serde_json::to_value(full).unwrap()["scan_mode"], "full");
    }

    #[test]
    fn 旧来源配置并发默认值及边界() {
        for (id, expected) in [
            ("mcmod", 1),
            ("minekuai", 3),
            ("modrinth", 4),
            ("curseforge", 1),
        ] {
            let old = format!(r#"{{"id":"{id}","enabled":true,"order":1}}"#);
            let mut source: SourceConfig = serde_json::from_str(&old).unwrap();
            assert_eq!(source.concurrency, None);
            assert_eq!(source.effective_concurrency(), expected);
            source.concurrency = Some(0);
            assert_eq!(source.effective_concurrency(), 1);
            source.concurrency = Some(usize::MAX);
            assert_eq!(source.effective_concurrency(), 12);
            source.concurrency = Some(7);
            let roundtrip: SourceConfig =
                serde_json::from_str(&serde_json::to_string(&source).unwrap()).unwrap();
            assert_eq!(roundtrip.concurrency, Some(7));
        }
    }

    #[test]
    fn 默认启用三个联网来源及内置名单() {
        let cfg = Config::default();
        assert_eq!(
            cfg.enabled_sources(),
            [
                "mcmod",
                "minekuai",
                "modrinth",
                BUILTIN_CLIENT_LIST_SOURCE_ID
            ]
        );
    }

    /// ⚠ 这条测试的含义在 2026-11-05 变了，别再按老版本理解。
    ///
    /// 旧版本断言「MC百科默认关闭」，理由是「要过验证码，未经用户同意
    /// 不该访问」。用户当天明确拍板改成默认开启，因为 jar 元数据
    /// **结构上**判不出「服务端能不能装」，而 MC百科的「运行环境」
    /// 是唯一直接回答这个问题的字段——关掉它等于放弃主判据。
    ///
    /// 所以现在这条测试守的是另一件事：**MC百科确实在默认列表里**
    /// （防止有人「顺手」按老规矩改回去），而 CurseForge 仍然默认关闭
    /// （它要代理、要 Key，这个理由没有变）。
    #[test]
    fn mcmod_默认开启而_curseforge_默认关闭() {
        let cfg = Config::default();
        let enabled = cfg.enabled_sources();

        assert!(
            enabled.contains(&"mcmod".to_string()),
            "MC百科是本项目的主判据，默认必须开启；改回关闭前先确认\
             本地元数据能独立判出服务端需求（目前不能）"
        );
        assert!(
            !enabled.contains(&"curseforge".to_string()),
            "CurseForge 要代理、官方接口要 Key，默认不能访问"
        );
    }

    #[test]
    fn 复筛默认不额外启用来源() {
        let cfg = Config::default();

        // 这是防回归测试：曾经这里硬编码了 mcmod / curseforge，
        // 导致复筛去访问用户明确关掉的站点。
        assert!(
            cfg.recheck.extra_sources.is_empty(),
            "复筛不该默认塞进任何来源，实际得到 {:?}",
            cfg.recheck.extra_sources
        );
    }

    #[test]
    fn 复筛来源必须是已启用的() {
        // 即使配置文件里写了被禁用的来源，也不该真的去访问。
        // 扫描器只认 enabled_sources()，这里验证两者关系。
        //
        // 用 curseforge 举例：它默认关闭，所以写进 extra_sources 也不该生效。
        let mut cfg = Config::default();
        cfg.recheck.extra_sources = vec!["curseforge".into()];

        let enabled = cfg.enabled_sources();
        let would_access = cfg
            .recheck
            .extra_sources
            .iter()
            .any(|id| enabled.contains(id));

        assert!(!would_access, "复筛请求的来源不在启用列表里，不该被访问");
    }

    #[test]
    fn 全部来源都关闭时启用列表为空() {
        let mut cfg = Config::default();
        for s in &mut cfg.sources {
            s.enabled = false;
        }
        assert_eq!(cfg.enabled_sources(), [] as [String; 0]);
    }

    #[test]
    fn 来源按_order_排序() {
        let mut cfg = Config::default();
        cfg.set_source_enabled("curseforge", true);
        // 顺序字段仍向旧调用方兼容。
        assert_eq!(
            cfg.enabled_sources(),
            vec![
                "mcmod",
                "minekuai",
                "modrinth",
                "curseforge",
                BUILTIN_CLIENT_LIST_SOURCE_ID
            ]
        );
    }

    #[test]
    fn 切换不存在的来源返回_false() {
        let mut cfg = Config::default();
        assert!(!cfg.set_source_enabled("不存在", true));
    }

    #[test]
    fn 旧名单开关关闭状态迁移且不修改联网来源() {
        for raw in [
            r#"{"client_list":{"enabled":false}}"#,
            r#"{"use_client_list":false}"#,
            r#"{"use_client_list":false,"client_list":{"enabled":true}}"#,
            r#"{"use_client_list":true,"client_list":{"enabled":false}}"#,
        ] {
            let mut config: Config = serde_json::from_str(raw).unwrap();
            config.normalize_client_list_source();
            assert!(!config.client_list_enabled());
            assert!(!config.client_list.enabled);
            assert_eq!(config.enabled_sources(), ["mcmod", "minekuai", "modrinth"]);
            assert!(
                serde_json::to_value(&config)
                    .unwrap()
                    .get("use_client_list")
                    .is_none()
            );
        }
    }

    #[test]
    fn 名单来源优先且旧字段不另行启用来源() {
        let mut config: Config = serde_json::from_value(serde_json::json!({
            "sources":[{"id":BUILTIN_CLIENT_LIST_SOURCE_ID,"enabled":false,"order":9,"concurrency":12}],
            "client_list":{"enabled":true},
            "use_client_list":true
        })).unwrap();
        config.normalize_client_list_source();
        assert!(!config.client_list_enabled());
        assert_eq!(config.enabled_sources(), Vec::<String>::new());
        assert_eq!(config.sources[0].order, 9);
        assert_eq!(config.sources[0].effective_concurrency(), 1);
        assert!(config.set_source_enabled(BUILTIN_CLIENT_LIST_SOURCE_ID, true));
        assert!(config.client_list.enabled);
        assert_eq!(config.enabled_sources(), [BUILTIN_CLIENT_LIST_SOURCE_ID]);
    }

    #[test]
    fn 配置可序列化往返() {
        let cfg = Config::default();
        let text = serde_json::to_string(&cfg).unwrap();
        let back: Config = serde_json::from_str(&text).unwrap();
        assert_eq!(back.version, cfg.version);
        assert_eq!(back.rules.rules.len(), cfg.rules.rules.len());
        assert_eq!(back.scan.concurrency, cfg.scan.concurrency);
    }

    #[test]
    fn 缺失文件返回默认配置() {
        let store = ConfigStore::new(std::env::temp_dir().join("不存在的目录/配置.json"));
        let cfg = store.load();
        assert_eq!(cfg.version, 2);
        assert_eq!(cfg.cache_ttl_secs, 2_592_000);
    }

    #[test]
    fn 缓存只对缺省值使用三十天() {
        let default: Config = serde_json::from_str("{}").unwrap();
        assert_eq!(default.cache_ttl_secs, 2_592_000);
        for saved in [259_200, 604_800, 604_801, 7_776_000] {
            let config: Config =
                serde_json::from_value(serde_json::json!({ "cache_ttl_secs": saved })).unwrap();
            assert_eq!(config.cache_ttl_secs, saved);
        }
    }

    #[test]
    fn 保存后可读回() {
        let dir = std::env::temp_dir().join(format!("modtriage_test_{}", std::process::id()));
        let store = ConfigStore::default_location(&dir);
        let mut cfg = Config::default();
        cfg.scan.concurrency = 8;
        store.save(&cfg).unwrap();

        let back = store.load();
        assert_eq!(back.scan.concurrency, 8);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 并发配置写入拒绝过期版本并保留旧的暂存文件() {
        let dir = tempfile::tempdir().unwrap();
        let first = ConfigStore::default_location(dir.path());
        let second = ConfigStore::default_location(dir.path());
        let mut older = first.try_load().unwrap();
        let mut newer = second.try_load().unwrap();
        let existing = first.path().with_extension("json.tmp");
        std::fs::write(&existing, "不属于新保存的旧文件").unwrap();

        let lock = first.lock_writer().unwrap();
        assert!(matches!(second.save(&newer), Err(ConfigError::WriterBusy)));
        drop(lock);
        newer.scan.concurrency = 7;
        second.save(&newer).unwrap();
        older.scan.concurrency = 8;
        assert!(matches!(
            first.save(&older),
            Err(ConfigError::ConcurrentChange)
        ));
        assert_eq!(first.try_load().unwrap().scan.concurrency, 7);
        assert_eq!(
            std::fs::read_to_string(existing).unwrap(),
            "不属于新保存的旧文件"
        );
    }

    #[test]
    fn 备份后另一存储提交新配置则重置拒绝覆盖() {
        let dir = tempfile::tempdir().unwrap();
        let resetter = ConfigStore::default_location(dir.path());
        let writer = ConfigStore::default_location(dir.path());
        let mut config = Config::default();
        config.scan.concurrency = 7;
        resetter.save(&config).unwrap();
        let original = std::fs::read(resetter.path()).unwrap();

        let backup = resetter.backup_before_reset().unwrap();
        let backup_path = backup.path().unwrap().to_path_buf();
        config = writer.try_load().unwrap();
        config.scan.concurrency = 8;
        writer.save(&config).unwrap();
        let newer = std::fs::read(writer.path()).unwrap();

        assert!(matches!(
            backup.commit(&Config::default()),
            Err(ConfigError::ConcurrentChange)
        ));
        assert_eq!(std::fs::read(resetter.path()).unwrap(), newer);
        assert_eq!(writer.try_load().unwrap().scan.concurrency, 8);
        assert_eq!(std::fs::read(backup_path).unwrap(), original);
    }

    #[test]
    fn 首次缺失备份只能在原件仍缺失时提交() {
        let dir = tempfile::tempdir().unwrap();
        let resetter = ConfigStore::default_location(dir.path());
        let writer = ConfigStore::default_location(dir.path());
        let mut config = writer.try_load().unwrap();
        let backup = resetter.backup_before_reset().unwrap();
        assert!(backup.path().is_none());
        config.scan.concurrency = 8;
        writer.save(&config).unwrap();
        assert!(matches!(
            backup.commit(&Config::default()),
            Err(ConfigError::ConcurrentChange)
        ));
        assert_eq!(writer.try_load().unwrap().scan.concurrency, 8);

        let empty_dir = tempfile::tempdir().unwrap();
        let empty = ConfigStore::default_location(empty_dir.path());
        let backup = empty.backup_before_reset().unwrap();
        assert!(backup.path().is_none());
        backup.commit(&Config::default()).unwrap();
        assert_eq!(empty.try_load().unwrap().version, Config::default().version);
    }

    #[test]
    fn 重置凭条只在持有跨进程写锁时允许备份或提交() {
        let dir = tempfile::tempdir().unwrap();
        let resetter = ConfigStore::default_location(dir.path());
        let writer = ConfigStore::default_location(dir.path());
        let locked = writer.lock_writer().unwrap();
        assert!(matches!(
            resetter.backup_before_reset(),
            Err(ConfigError::WriterBusy)
        ));
        drop(locked);
        let backup = resetter.backup_before_reset().unwrap();
        let locked = writer.lock_writer().unwrap();
        assert!(matches!(
            backup.commit(&Config::default()),
            Err(ConfigError::WriterBusy)
        ));
        drop(locked);
        assert!(!resetter.path().exists());
    }

    #[test]
    fn 损坏原件的字节变化阻止旧凭条提交而新备份可以重置() {
        let dir = tempfile::tempdir().unwrap();
        let store = ConfigStore::default_location(dir.path());
        std::fs::write(store.path(), b"\xfffirst").unwrap();
        assert!(store.try_load().is_err());
        let backup = store.backup_before_reset().unwrap();
        assert_eq!(std::fs::read(backup.path().unwrap()).unwrap(), b"\xfffirst");
        std::fs::write(store.path(), b"\xffsecond").unwrap();
        assert!(matches!(
            backup.commit(&Config::default()),
            Err(ConfigError::ConcurrentChange)
        ));
        assert!(store.load_failure().is_some());
        assert_eq!(std::fs::read(store.path()).unwrap(), b"\xffsecond");

        let backup = store.backup_before_reset().unwrap();
        let path = backup.path().unwrap().to_path_buf();
        backup.commit(&Config::default()).unwrap();
        assert!(store.load_failure().is_none());
        assert_eq!(std::fs::read(path).unwrap(), b"\xffsecond");
    }

    #[test]
    fn 更高版本保留原件且兼容配置可以显式重新加载() {
        let temp = tempfile::tempdir().unwrap();
        let store = ConfigStore::default_location(temp.path());
        let future = u64::from(CONFIG_FORMAT_VERSION) + 1;
        for (version, ui) in [
            (future, r#"{"skin":"paper"}"#),
            (future, r#"{"skin":{"新版格式":true}}"#),
            (u64::from(u32::MAX) + 1, r#"{"skin":"paper"}"#),
        ] {
            let original = format!(
                "{{\n  \"ui\": {ui},\n  \"新版专用\": [1,2],\n  \"version\": {version}\n}}\n"
            );
            std::fs::write(store.path(), &original).unwrap();
            assert!(matches!(
                store.try_load(),
                Err(ConfigLoadError::UnsupportedVersion { found, supported, .. })
                    if found == version && supported == CONFIG_FORMAT_VERSION
            ));
            assert!(store.load_failure().is_some());
            let temporary = store.load();
            assert_eq!(temporary.enabled_sources(), Vec::<String>::new());
            assert!(matches!(
                store.save(&temporary),
                Err(ConfigError::LoadBlocked(_))
            ));
            assert_eq!(std::fs::read(store.path()).unwrap(), original.as_bytes());
        }

        let compatible = br#"{"version":1,"ui":{"theme":"dark"},"scan":{"concurrency":7}}"#;
        std::fs::write(store.path(), compatible).unwrap();
        assert!(store.save(&Config::default()).is_err());
        let mut loaded = store.try_load().unwrap();
        assert_eq!(loaded.version, 1);
        assert_eq!(loaded.ui.skin, Skin::Graphite);
        assert_eq!(loaded.scan.concurrency, 7);
        assert_eq!(std::fs::read(store.path()).unwrap(), compatible);
        assert!(store.load_failure().is_none());
        loaded.scan.concurrency = 8;
        store.save(&loaded).unwrap();
        assert_eq!(store.try_load().unwrap().scan.concurrency, 8);
    }

    #[test]
    fn 保存复核拒绝磁盘上的超前配置且显式重置备份精确字节() {
        let temp = tempfile::tempdir().unwrap();
        let store = ConfigStore::default_location(temp.path());
        let original = format!(
            r#"{{ "version": {}, "新字段": {{ "示例": "保留" }} }}"#,
            CONFIG_FORMAT_VERSION + 1
        );
        let stale = store.try_load().unwrap();
        std::fs::write(store.path(), &original).unwrap();
        assert!(matches!(
            store.save(&stale),
            Err(ConfigError::LoadBlocked(_))
        ));
        assert_eq!(std::fs::read(store.path()).unwrap(), original.as_bytes());
        let backup = store.backup_before_reset().unwrap();
        let backup_path = backup.path().unwrap().to_path_buf();
        assert_eq!(std::fs::read(store.path()).unwrap(), original.as_bytes());
        assert_eq!(std::fs::read(&backup_path).unwrap(), original.as_bytes());
        backup.commit(&Config::default()).unwrap();
        assert!(store.load_failure().is_none());
        assert_eq!(store.try_load().unwrap().version, CONFIG_FORMAT_VERSION);
        assert_eq!(std::fs::read(&backup_path).unwrap(), original.as_bytes());
    }

    #[test]
    fn 普通保存和显式重置都不写出程序无法读的版本() {
        let temp = tempfile::tempdir().unwrap();
        let store = ConfigStore::default_location(temp.path());
        store.save(&Config::default()).unwrap();
        let original = std::fs::read(store.path()).unwrap();
        let future = Config {
            version: CONFIG_FORMAT_VERSION + 1,
            ..Config::default()
        };
        assert!(matches!(
            store.save(&future),
            Err(ConfigError::UnsupportedVersion { .. })
        ));
        let backup = store.backup_before_reset().unwrap();
        assert!(matches!(
            backup.commit(&future),
            Err(ConfigError::UnsupportedVersion { .. })
        ));
        assert_eq!(std::fs::read(store.path()).unwrap(), original);
        assert!(store.load_failure().is_none());
    }

    #[test]
    fn 损坏配置不得静默覆盖且禁用所有来源() {
        let dir = 回归目录("损坏配置");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");
        std::fs::write(&path, "{ 这不是合法 json").unwrap();

        let store = ConfigStore::new(&path);
        let original = std::fs::read(&path).unwrap();
        assert!(matches!(
            store.try_load(),
            Err(ConfigLoadError::Parse { .. })
        ));
        let cfg = store.load();
        assert_eq!(cfg.enabled_sources().len(), 0);
        assert!(store.save(&cfg).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        assert!(!path.with_extension("json.tmp").exists());
        let backup = store.backup_before_reset().unwrap();
        assert_eq!(std::fs::read(backup.path().unwrap()).unwrap(), original);
        assert_eq!(std::fs::read(&path).unwrap(), original);
        let mut restored = Config::default();
        restored
            .sources
            .iter_mut()
            .for_each(|source| source.enabled = false);
        std::fs::write(&path, serde_json::to_vec(&restored).unwrap()).unwrap();
        assert_eq!(store.try_load().unwrap().enabled_sources().len(), 0);
        store.save(&restored).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn 回归目录(name: &str) -> PathBuf {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.tmp-test/logi-fixes-20261118/config")
            .join(format!(
                "{name}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn 已备份原件随后缺失不能当作首次启动或允许旧凭条提交() {
        let dir = 回归目录("配置消失与重置");
        let store = ConfigStore::default_location(&dir);
        let mut original = Config::default();
        original.scan.concurrency = 9;
        store.save(&original).unwrap();
        let backup = store.backup_before_reset().unwrap();
        let backup_path = backup.path().unwrap().to_path_buf();
        std::fs::remove_file(store.path()).unwrap();
        assert!(store.try_load().is_err());
        assert!(store.save(&Config::default()).is_err());
        assert_eq!(
            serde_json::from_slice::<Config>(&std::fs::read(&backup_path).unwrap())
                .unwrap()
                .scan
                .concurrency,
            9
        );
        assert!(matches!(
            backup.commit(&Config::default()),
            Err(ConfigError::ConcurrentChange)
        ));
        assert!(matches!(
            store.backup_before_reset(),
            Err(ConfigError::ConcurrentChange)
        ));
        assert!(!store.path().exists());
        assert!(backup_path.is_file());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn 不可读取已有配置不得当首次启动且备份失败不动原件() {
        let dir = 回归目录("不可读配置");
        let path = dir.join("config.json");
        std::fs::create_dir(&path).unwrap();
        let store = ConfigStore::new(&path);
        assert!(matches!(
            store.try_load(),
            Err(ConfigLoadError::Read { .. })
        ));
        assert_eq!(store.load().enabled_sources().len(), 0);
        assert!(store.save(&Config::default()).is_err());
        assert!(store.backup_before_reset().is_err());
        assert!(path.is_dir());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    #[cfg(windows)]
    fn 已有配置被独占占用时保留原件并阻止写入和重置() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = 回归目录("配置独占占用");
        let path = dir.join("config.json");
        let original = serde_json::to_vec(&Config::default()).unwrap();
        std::fs::write(&path, &original).unwrap();
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        let store = ConfigStore::new(&path);
        assert!(matches!(
            store.try_load(),
            Err(ConfigLoadError::Read { .. })
        ));
        assert_eq!(store.load().enabled_sources().len(), 0);
        assert!(store.save(&Config::default()).is_err());
        assert!(store.backup_before_reset().is_err());
        drop(held);
        assert_eq!(std::fs::read(&path).unwrap(), original);
        assert!(store.try_load().is_ok());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn 首次属性转义保留中文反斜杠控制字符和前导空格() {
        for (value, expected) in [
            (r"我的服务器\n\t\u1234", r"我的服务器\\n\\t\\u1234"),
            ("  中文'\"", r#"\ \ 中文'""#),
            ("首行\n次行\r\t结束", r"首行\n次行\r\t结束"),
            ("", ""),
        ] {
            let settings = ServerPropertiesDefaults {
                motd: value.into(),
                ..Default::default()
            };
            assert_eq!(escape_properties_value(value), expected);
            assert!(settings.render().ends_with(&format!("motd={expected}\n")));
        }
    }

    #[test]
    fn 缩放默认与旧配置均为原生百分百() {
        assert_eq!(UiConfig::default().scale_percent, 100);
        for text in ["{}", r#"{"ui":{}}"#, r#"{"ui":{"first_run_done":true}}"#] {
            let cfg: Config = serde_json::from_str(text).expect("旧配置必须能读取");
            assert_eq!(cfg.ui.scale_percent, 100, "{text}");
            assert!(cfg.ui.compact_layout);
        }
        let value = serde_json::to_value(Config::default()).expect("默认配置必须能序列化");
        assert_eq!(value["ui"]["scale_percent"], 100);
    }

    #[test]
    fn 标准布局与紧凑布局可独立保存() {
        for compact_layout in [true, false] {
            let mut cfg = Config::default();
            cfg.ui.compact_layout = compact_layout;
            cfg.ui.scale_percent = 90;
            let text = serde_json::to_string(&cfg).expect("布局配置可序列化");
            let back: Config = serde_json::from_str(&text).expect("布局配置可读回");
            assert_eq!(back.ui.compact_layout, compact_layout);
            assert_eq!(back.ui.scale_percent, 90);
        }
    }

    #[test]
    fn 缩放可序列化往返且保持整数() {
        for scale_percent in [75, 90, 100, 125] {
            let mut cfg = Config::default();
            cfg.ui.scale_percent = scale_percent;
            let value = serde_json::to_value(&cfg).expect("缩放配置必须能序列化");
            assert_eq!(
                value["ui"]["scale_percent"].as_u64(),
                Some(u64::from(scale_percent))
            );
            let back: Config = serde_json::from_value(value).expect("缩放配置必须能读回");
            assert_eq!(back.ui.scale_percent, scale_percent);
        }
    }

    #[test]
    fn 缩放数值取整夹紧且保留其它配置() {
        for (input, expected) in [
            ("-1", 75),
            ("0", 75),
            ("74", 75),
            ("75", 75),
            ("89.6", 90),
            ("100.4", 100),
            ("125", 125),
            ("126", 125),
            ("65536", 125),
            ("1e100", 125),
        ] {
            let text = format!(
                r#"{{"scan":{{"retries":5}},"ui":{{"scale_percent":{input},"first_run_done":true}}}}"#
            );
            let cfg: Config = serde_json::from_str(&text).expect("数值缩放不能使整份配置回退");
            assert_eq!(cfg.ui.scale_percent, expected, "{input}");
            assert!(cfg.ui.first_run_done);
            assert_eq!(cfg.scan.retries, 5);
        }
        for (scale_percent, expected) in [(0, 75), (75, 75), (90, 90), (125, 125), (u16::MAX, 125)]
        {
            let ui = UiConfig {
                scale_percent,
                ..UiConfig::default()
            };
            assert_eq!(ui.effective_scale_percent(), expected);
        }
    }

    #[test]
    fn 载入缩放夹紧但不写盘且重置恢复默认() {
        let dir = std::env::temp_dir().join(format!("modtriage_scale_{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("创建隔离测试目录");
        let path = dir.join("config.json");
        let text = r#"{"scan":{"retries":5},"ui":{"scale_percent":999,"first_run_done":true}}"#;
        std::fs::write(&path, text).expect("写入隔离配置");
        let store = ConfigStore::new(&path);
        let mut cfg = store.load();
        assert_eq!(cfg.ui.scale_percent, 125);
        assert!(cfg.ui.first_run_done);
        assert_eq!(cfg.scan.retries, 5);
        assert_eq!(std::fs::read_to_string(&path).expect("读取原配置"), text);
        cfg.ui = UiConfig::default();
        assert_eq!(cfg.ui.scale_percent, 100);
        store.save(&cfg).expect("保存默认外观");
        assert_eq!(store.load().ui.scale_percent, 100);
        std::fs::remove_dir_all(&dir).expect("清理隔离测试目录");
    }

    #[test]
    fn 旧宽松配置与缺省密度统一读取为紧凑() {
        assert_eq!(UiConfig::default().density, Density::Compact);
        for density in ["comfortable", "compact"] {
            let text = format!(r#"{{"ui":{{"density":"{density}"}}}}"#);
            let cfg: Config = serde_json::from_str(&text).unwrap();
            assert_eq!(cfg.ui.density, Density::Compact);
        }
        let cfg: Config = serde_json::from_str(r#"{"ui":{}}"#).unwrap();
        assert_eq!(cfg.ui.density, Density::Compact);
    }

    #[test]
    fn 旧配置缺新字段时仍能读() {
        // 模拟只有第一版字段的配置文件
        let old = r#"{
            "version": 1,
            "sources": [{"id":"minekuai","enabled":true,"order":1}],
            "recheck": {"enabled": true, "extra_sources": []},
            "output": {"write_csv": true, "write_json": true, "write_summary": true},
            "rules": {"rules": [], "client_entrypoint_hints": []},
            "worker_limit": 6,
            "cache_ttl_secs": 3600
        }"#;
        let cfg: Config = serde_json::from_str(old).unwrap();
        // 新字段走默认值
        assert!(!cfg.ui.first_run_done);
        assert_eq!(cfg.scan.retries, 2);
        // 旧字段被尊重
        assert_eq!(cfg.effective_concurrency(), 6);
    }

    #[test]
    fn 没有外观字段的旧配置回落到默认外观() {
        // 上一版只有 theme / density / first_run_done，
        // 这一版新增了 skin / material / glass / background。旧配置必须能直接读。
        let old = r#"{
            "version": 2,
            "ui": { "theme": "light", "density": "compact", "first_run_done": true }
        }"#;
        let cfg: Config = serde_json::from_str(old).unwrap();

        // 用户原有偏好不能被新字段挤掉
        assert_eq!(cfg.ui.theme, Theme::Light);
        assert_eq!(cfg.ui.density, Density::Compact);
        assert!(cfg.ui.first_run_done);

        // 新字段取默认：纸白皮肤、毛玻璃、开玻璃、背景未启用。
        assert_eq!(cfg.ui.skin, Skin::Paper);
        assert_eq!(cfg.ui.material, Material::Frosted);
        assert!(cfg.ui.glass);
        assert!(!cfg.ui.lightweight, "旧配置默认不启用轻量模式");
        assert!(!cfg.ui.background.enabled);
        assert!(cfg.ui.background.file.is_none());
        assert_eq!(cfg.ui.background.fit, BackgroundFit::Cover);
        assert!(matches!(
            cfg.ui.wallpaper_appearance.position,
            WallpaperPosition::Center
        ));
        assert_eq!(cfg.ui.wallpaper_appearance.content_opacity, 80);
        assert!(matches!(cfg.ui.palette_mode, PaletteMode::Auto));
        assert!(cfg.ui.custom_palette_hex.is_none());
    }

    /// 默认外观：浅色主题 + 纸白皮肤 + 毛玻璃 + 开玻璃。
    ///
    /// 这些是**用户能直接感知的默认值**，改错不会报错、只会让每个人
    /// 打开软件看到一个不是为他挑的外观。所以单独钉一条，
    /// 而不是散落在其它测试的顺带断言里。
    #[test]
    fn 默认外观是浅色加毛玻璃() {
        let cfg = Config::default();
        assert_eq!(cfg.ui.theme, Theme::Light, "默认主题必须是浅色");
        assert_eq!(cfg.ui.skin, Skin::Paper, "默认皮肤必须是纸白");
        // ⚠ 默认皮肤与默认主题必须**同属明色**：一个深一个浅时，
        // 首次启动就是「深色配色 + 浅色标题栏判定」的自相矛盾状态。
        assert!(
            cfg.ui.skin.is_light(),
            "默认皮肤必须与 Theme::Light 同属明色"
        );
        assert_eq!(cfg.ui.material, Material::Frosted, "默认材质必须是毛玻璃");
        assert!(cfg.ui.glass, "默认必须开玻璃");
        assert!(!cfg.ui.lightweight, "默认必须关闭轻量模式");

        // 序列化出去的值也要对得上，前端按字符串匹配
        let v: serde_json::Value = serde_json::to_value(&cfg).unwrap();
        assert_eq!(v["ui"]["theme"], "light");
        assert_eq!(v["ui"]["skin"], "paper");
        assert_eq!(v["ui"]["material"], "frosted");
        assert_eq!(v["ui"]["glass"], true);
    }

    #[test]
    fn 外观字段能完整往返() {
        let mut cfg = Config::default();
        cfg.ui.skin = Skin::Frost;
        cfg.ui.material = Material::Liquid;
        cfg.ui.glass = false;
        cfg.ui.lightweight = true;
        // 用 `..Default::default()` 补齐其余字段，而不是逐个列全：
        // 这条测试关心的是「外观字段能往返」，不是「BackgroundConfig 有几个字段」。
        // 逐字段列全的话，每次新增参数都要来这里补一行——
        // 而漏补的后果是**编译错误**（结构体字面量必须写全），
        // 那还不如一开始就用更新语法，让测试专注在它该守的事情上。
        cfg.ui.background = BackgroundConfig {
            enabled: true,
            file: Some("D:/data/background/abc.png".into()),
            fit: BackgroundFit::Tile,
            dim: 0.7,
            blur: 0.2,
            ..Default::default()
        };
        cfg.ui.wallpaper_appearance.position = WallpaperPosition::Top;
        cfg.ui.wallpaper_appearance.content_opacity = 95;
        cfg.ui.palette_mode = PaletteMode::Custom;
        cfg.ui.custom_palette_hex = Some("#123ABC".into());

        let text = serde_json::to_string(&cfg).unwrap();
        let back: Config = serde_json::from_str(&text).unwrap();

        assert_eq!(back.ui.skin, Skin::Frost);
        assert_eq!(back.ui.material, Material::Frosted);
        assert!(back.ui.glass);
        assert!(!back.ui.lightweight);
        assert!(back.ui.background.enabled);
        assert_eq!(back.ui.background.fit, BackgroundFit::Tile);
        assert!((back.ui.background.dim - 0.7).abs() < 1e-6);
        assert!(matches!(
            back.ui.wallpaper_appearance.position,
            WallpaperPosition::Top
        ));
        assert_eq!(back.ui.wallpaper_appearance.content_opacity, 95);
        assert!(matches!(back.ui.palette_mode, PaletteMode::Custom));
        assert_eq!(back.ui.custom_palette_hex.as_deref(), Some("#123ABC"));

        // 序列化用的是 kebab-case，前端按这个值匹配
        let v: serde_json::Value = serde_json::to_value(&cfg).unwrap();
        assert_eq!(v["ui"]["skin"], "frost");
        assert_eq!(v["ui"]["material"], "liquid");
        assert_eq!(v["ui"]["background"]["fit"], "tile");
    }

    /// 皮肤必须都能往返，且标识与前端 `data-skin` 一致。
    #[test]
    fn 全部皮肤都能序列化往返() {
        for skin in Skin::ALL {
            let mut cfg = Config::default();
            cfg.ui.skin = skin;
            let value = serde_json::to_value(&cfg).expect("皮肤配置必须能序列化");
            assert_eq!(value["ui"]["skin"], skin.id(), "{skin:?} 的标识不一致");
            let back: Config = serde_json::from_value(value).expect("皮肤配置必须能读回");
            assert_eq!(back.ui.skin, skin);
        }
    }

    #[test]
    fn 皮肤的稳定标识顺序与明暗和前端一致() {
        #[derive(Debug, PartialEq, Eq, Deserialize)]
        #[serde(rename_all = "lowercase")]
        enum Scheme {
            Dark,
            Light,
        }
        #[derive(Deserialize)]
        struct SkinMetadata {
            order: usize,
            scheme: Scheme,
        }

        let metadata: std::collections::HashMap<String, SkinMetadata> =
            serde_json::from_str(include_str!("../../../src/lib/skin-metadata.json"))
                .expect("前端皮肤定义必须使用有效的顺序和明暗归属");
        assert_eq!(metadata.len(), Skin::ALL.len());
        for (order, skin) in Skin::ALL.into_iter().enumerate() {
            let row = metadata.get(skin.id()).expect("前端必须定义此皮肤");
            assert_eq!(row.order, order, "{skin:?} 的展示顺序不一致");
            assert_eq!(
                row.scheme == Scheme::Light,
                skin.is_light(),
                "{skin:?} 的明暗归属不一致"
            );
        }
    }

    #[test]
    fn 新增皮肤使用准确的持久化标识() {
        for (skin, id, light) in [
            (Skin::Cream, "cream", true),
            (Skin::Lavender, "lavender", true),
            (Skin::Void, "void", false),
            (Skin::Aurora, "aurora", false),
            (Skin::Sakura, "sakura", true),
        ] {
            assert_eq!(skin.is_light(), light);
            assert_eq!(skin.id(), id);
            assert_eq!(serde_json::to_string(&skin).unwrap(), format!("\"{id}\""));
            assert_eq!(
                serde_json::from_str::<Skin>(&format!("\"{id}\"")).unwrap(),
                skin
            );
        }
    }

    #[test]
    fn 加载时按皮肤统一主题且不改原配置文件() {
        let dir =
            std::env::temp_dir().join(format!("modtriage_skin_migration_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");
        let store = ConfigStore::new(&path);
        for (text, skin, theme) in [
            (
                r#"{"ui":{"theme":"dark","skin":"cream"}}"#,
                Skin::Cream,
                Theme::Light,
            ),
            (
                r#"{"ui":{"theme":"light","skin":"graphite"}}"#,
                Skin::Graphite,
                Theme::Dark,
            ),
            (
                r#"{"ui":{"skin":"paper","theme":"dark"}}"#,
                Skin::Paper,
                Theme::Light,
            ),
            (r#"{"ui":{"theme":"dark"}}"#, Skin::Graphite, Theme::Dark),
            (r#"{"ui":{"theme":"light"}}"#, Skin::Paper, Theme::Light),
            ("{}", Skin::Paper, Theme::Light),
        ] {
            std::fs::write(&path, text).unwrap();
            let cfg = store.load();
            assert_eq!(cfg.ui.skin, skin, "{text}");
            assert_eq!(cfg.ui.theme, theme, "{text}");
            assert_eq!(
                std::fs::read_to_string(&path).unwrap(),
                text,
                "读取不能写盘"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 无效显式皮肤不能冒充旧配置缺项() {
        let temp = tempfile::tempdir().unwrap();
        let store = ConfigStore::default_location(temp.path());
        for text in [
            r#"{"ui":{"theme":"dark","skin":null}}"#,
            r#"{"ui":{"theme":"dark","skin":"未知"}}"#,
            r#"{"ui":{"theme":"dark","skin":"paper","skin":"graphite"}}"#,
        ] {
            std::fs::write(store.path(), text).unwrap();
            assert!(matches!(
                store.try_load(),
                Err(ConfigLoadError::Parse { .. })
            ));
            assert_eq!(std::fs::read(store.path()).unwrap(), text.as_bytes());
        }
    }

    #[test]
    fn 旧可变外观加载保存固定且不主动迁移磁盘() {
        let dir =
            std::env::temp_dir().join(format!("modtriage_fixed_glass_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");
        let store = ConfigStore::new(&path);
        for surface in ["glass", "crystal", "subtle", "solid", "refined"] {
            let original = format!(
                r#"{{"ui":{{"surface":"{surface}","material":"liquid","glass":false,"lightweight":true,"skin":"frost","scale_percent":80,"first_run_done":true,"allow_drag_drop":false,"background":{{"enabled":true,"file":"隔离壁纸.png","fit":"tile","dim":0.3,"opacity":0.7,"backdrop_blur":0.4,"blur":1,"card_opacity":0}}}},"paths":{{"last_mods_dir":"隔离实例/mods"}},"cache_ttl_secs":1234}}"#
            );
            std::fs::write(&path, &original).unwrap();
            let loaded = store.load();
            assert_eq!(
                std::fs::read_to_string(&path).unwrap(),
                original,
                "加载不得为迁移写盘"
            );
            assert_eq!(loaded.ui.material, Material::Frosted);
            assert!(loaded.ui.glass);
            assert!(!loaded.ui.lightweight);
            assert_eq!(loaded.ui.skin, Skin::Frost);
            assert_eq!(loaded.ui.scale_percent, 80);
            assert!(loaded.ui.first_run_done);
            assert!(!loaded.ui.allow_drag_drop);
            assert_eq!(loaded.cache_ttl_secs, 1234);
            assert_eq!(loaded.ui.background.file.as_deref(), Some("隔离壁纸.png"));
            assert_eq!(loaded.ui.background.fit, BackgroundFit::Tile);
            assert_eq!(loaded.ui.background.blur.to_bits(), 0.12_f32.to_bits());
            assert_eq!(
                loaded.ui.background.card_opacity.to_bits(),
                0.62_f32.to_bits()
            );
            let mut changed = loaded.clone();
            changed.ui.material = Material::Liquid;
            changed.ui.glass = false;
            changed.ui.lightweight = true;
            changed.ui.background.blur = 0.0;
            changed.ui.background.card_opacity = 1.0;
            store.save(&changed).unwrap();
            let written: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            assert_eq!(written["ui"]["material"], "frosted");
            assert_eq!(written["ui"]["glass"], true);
            assert_eq!(written["ui"]["lightweight"], false);
            assert!(written["ui"].get("surface").is_none());
            assert_eq!(
                (written["ui"]["background"]["blur"].as_f64().unwrap() as f32).to_bits(),
                0.12_f32.to_bits()
            );
            assert_eq!(
                (written["ui"]["background"]["card_opacity"]
                    .as_f64()
                    .unwrap() as f32)
                    .to_bits(),
                0.62_f32.to_bits()
            );
            assert_eq!(changed.ui.material, Material::Liquid, "保存不改调用方快照");
            let restored = store.load();
            assert_eq!(
                serde_json::to_value(restored).unwrap(),
                serde_json::to_value(loaded).unwrap()
            );
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// 历史材质标识可读取，界面统一固定毛玻璃。
    #[test]
    fn 历史材质标识可读且界面固定毛玻璃() {
        for (material, name) in [(Material::Frosted, "frosted"), (Material::Liquid, "liquid")] {
            let mut cfg = Config::default();
            cfg.ui.material = material;
            cfg.ui.background.card_opacity = 0.37;
            let value = serde_json::to_value(&cfg).expect("材质配置必须能序列化");
            assert_eq!(value["ui"]["material"], name);
            let back: Config = serde_json::from_value(value).expect("材质配置必须能读回");
            assert_eq!(back.ui.material, Material::Frosted);
            assert_eq!(
                back.ui.background.card_opacity.to_bits(),
                0.62_f32.to_bits()
            );
        }
    }

    /// 所有旧材质必须可读，并统一为固定毛玻璃。
    ///
    /// 这条守的是一次**真实会发生的升级事故**：如果直接删掉旧枚举，
    /// serde 遇到旧 JSON 里的 `"solid"` 会报「未知变体」，而
    /// `ConfigStore::load` 对解析失败的处理是**整份回落到默认值**——
    /// 用户升级后会发现数据源开关、路径记忆、覆写表全没了。
    /// 那种 bug 不会崩溃、只会静默丢设置，极难归因。
    #[test]
    fn 旧的四档材质全部迁移到新形态() {
        // (旧值, 期望材质, 期望是否开玻璃)
        let cases = [
            ("glass", Material::Frosted, true),
            ("subtle", Material::Frosted, true),
            ("refined", Material::Frosted, true),
            ("crystal", Material::Frosted, true),
            ("solid", Material::Frosted, true),
        ];

        for (old, material, glass) in cases {
            let text =
                format!(r#"{{ "version": 2, "ui": {{ "theme": "dark", "surface": "{old}" }} }}"#);
            let mut cfg: Config =
                serde_json::from_str(&text).unwrap_or_else(|e| panic!("旧值 {old} 必须能读：{e}"));

            // 读进来时旧字段还在，迁移之后才被消费
            assert!(cfg.ui.surface.is_some(), "{old} 应先被解析成旧字段");
            migrate_surface(&mut cfg.ui);

            assert_eq!(cfg.ui.material, material, "{old} 迁移后的材质不对");
            assert_eq!(cfg.ui.glass, glass, "{old} 迁移后的玻璃开关不对");
            assert!(cfg.ui.surface.is_none(), "{old} 迁移后旧字段必须被清掉");
            assert_eq!(cfg.ui.theme, Theme::Dark, "{old} 迁移不得改动主题");

            // 存盘后旧键消失，新键就位
            let value = serde_json::to_value(&cfg).unwrap();
            assert!(
                value["ui"].get("surface").is_none(),
                "{old} 存盘后不得再写 surface 键"
            );
            assert_eq!(value["ui"]["material"], material.id());
            assert_eq!(value["ui"]["glass"], glass);
        }
    }

    /// 迁移必须幂等：跑第二遍什么都不改。
    #[test]
    fn 材质迁移是幂等的() {
        let mut cfg = Config::default();
        cfg.ui.material = Material::Liquid;
        cfg.ui.glass = true;

        migrate_surface(&mut cfg.ui);
        assert_eq!(cfg.ui.material, Material::Frosted);
        assert!(cfg.ui.glass);

        migrate_surface(&mut cfg.ui);
        assert_eq!(cfg.ui.material, Material::Frosted, "第二遍保持固定");
        assert!(cfg.ui.glass);
    }

    #[test]
    fn 所有皮肤默认材质固定毛玻璃() {
        for skin in Skin::ALL {
            assert_eq!(skin.default_material(), Material::Frosted);
        }
    }

    #[test]
    fn 覆写表增删查() {
        let mut table = OverrideTable::default();
        assert_eq!(table.len(), 0, "空表不该含任何条目");

        table.insert(OverrideEntry {
            mod_id: "jei".into(),
            requirement: SideRequirement::BothSides,
            scope: OverrideScope::All,
            mod_version: None,
            loader: None,
            file_sha256: None,
            note: "服务端需要物品注册".into(),
            created_at: String::new(),
            last_used_at: None,
        });
        assert_eq!(table.len(), 1);

        let got = table.get("jei").unwrap();
        assert_eq!(got.requirement, SideRequirement::BothSides);
        assert_ne!(got.created_at, "", "空时间戳应被自动填充");

        assert!(table.remove("jei"));
        assert!(!table.remove("jei"));
        assert_eq!(table.len(), 0, "空表不该含任何条目");
    }

    #[test]
    fn 覆写表按时间倒序() {
        let mut table = OverrideTable::default();
        for (id, ts) in [("a", "2024-01-01T00:00:00Z"), ("b", "2025-01-01T00:00:00Z")] {
            table.insert(OverrideEntry {
                mod_id: id.into(),
                requirement: SideRequirement::Unresolved,
                scope: OverrideScope::All,
                mod_version: None,
                loader: None,
                file_sha256: None,
                note: String::new(),
                created_at: ts.into(),
                last_used_at: None,
            });
        }
        let list = table.list();
        assert_eq!(list[0].mod_id, "b", "新的应排在前面");
    }

    #[test]
    fn jvm_参数展开() {
        let jvm = JvmConfig {
            xms: "2G".into(),
            xmx: "4G".into(),
            use_preset: false,
            extra_args: vec!["-Dfoo=bar".into(), "  ".into()],
        };
        let args = jvm.expand();
        assert_eq!(args, vec!["-Xms2G", "-Xmx4G", "-Dfoo=bar"]);
    }

    #[test]
    fn jvm_显式选择仅加入g1参数() {
        let jvm = JvmConfig {
            xms: "1G".into(),
            xmx: "1G".into(),
            use_preset: true,
            extra_args: vec![],
        };
        let args = jvm.expand();
        assert_eq!(args, ["-Xms1G", "-Xmx1G", "-XX:+UseG1GC"]);
    }

    #[test]
    fn 旧输出配置不影响读取和保存输入目录() {
        let paths: PathConfig = serde_json::from_value(serde_json::json!({
            "last_mods_dir": "D:/客户端/mods",
            "last_client_root": "D:/客户端",
            "output_mode": "sibling",
            "server_out_dir": "D:/旧分类输出",
            "last_build_dir": "D:/旧生成输出",
            "last_export_dir": "D:/旧报告输出",
        }))
        .unwrap();
        let encoded = serde_json::to_value(paths).unwrap();
        assert_eq!(
            encoded,
            serde_json::json!({
                "last_mods_dir": "D:/客户端/mods",
                "last_client_root": "D:/客户端",
            })
        );
    }

    #[test]
    fn properties_渲染包含所有项() {
        let p = ServerPropertiesDefaults {
            port: 25566,
            max_players: 10,
            view_distance: 8,
            simulation_distance: 6,
            online_mode: false,
            motd: "测试服".into(),
        };
        let text = p.render();
        assert!(text.contains("server-port=25566"));
        assert!(text.contains("max-players=10"));
        assert!(text.contains("online-mode=false"));
        assert!(text.contains("motd=测试服"));
    }

    #[test]
    fn 时间戳格式正确() {
        let ts = now_iso8601();
        // 形如 2026-10-30T13:30:50Z
        assert_eq!(ts.len(), 20, "实际得到 {ts}");
        assert!(ts.ends_with('Z'));
        assert_eq!(&ts[4..5], "-");
        assert_eq!(&ts[10..11], "T");
    }

    #[test]
    fn 并发数被限制在合理范围() {
        let mut cfg = Config::default();
        cfg.scan.concurrency = 999;
        assert_eq!(cfg.effective_concurrency(), 32);

        cfg.scan.concurrency = 0;
        assert_eq!(cfg.effective_concurrency(), 1);
    }

    #[test]
    fn 导出格式至少要选一个() {
        let mut o = OutputConfig::default();
        assert!(o.any_enabled());

        o.write_csv = false;
        o.write_json = false;
        o.write_summary = false;
        o.write_html = false;
        o.write_markdown = false;
        assert!(!o.any_enabled());
    }

    /* ── 背景显示参数：默认值口径 + 旧配置兼容 ── */

    /// 默认值就是「背景铺满、卡片半透明」这一版口径。
    ///
    /// 逐个断言而不是只比结构体相等：这几个数字是**设计决定**，
    /// 将来有人「顺手调一下」时必须先让这条测试红一次，被迫解释原因。
    #[test]
    fn 背景默认值符合半透明卡片口径() {
        let bg = BackgroundConfig::default();

        assert!(!bg.enabled, "默认不启用背景图");
        assert!(bg.file.is_none(), "默认没有选过图");
        assert_eq!(bg.fit, BackgroundFit::Cover);

        // 完整显示背景图
        assert!(
            (bg.opacity - 1.0).abs() < f32::EPSILON,
            "opacity 默认应为 1.0，实际 {}",
            bg.opacity
        );
        // 0.0：不糊背景图
        assert!(
            bg.backdrop_blur.abs() < f32::EPSILON,
            "backdrop_blur 默认应为 0.0，实际 {}",
            bg.backdrop_blur
        );
        // 保留照片明暗层次
        assert!(
            (bg.dim - 0.10).abs() < f32::EPSILON,
            "dim 默认应为 0.10，实际 {}",
            bg.dim
        );
        // 0.12：一点磨砂，让半透明卡片像玻璃而不是半透的纸
        assert!(
            (bg.blur - 0.12).abs() < f32::EPSILON,
            "blur 默认应为 0.12（约 2px），实际 {}",
            bg.blur
        );
        // 0.62：卡片半透明，背景从卡片里透出来
        assert!(
            (bg.card_opacity - 0.62).abs() < f32::EPSILON,
            "card_opacity 默认应为 0.62，实际 {}",
            bg.card_opacity
        );
    }

    /// 卡片透明度固定，壁纸透明度仍允许为零。
    #[test]
    fn 卡片透明度固定而图片不透明度保留() {
        let bg = BackgroundConfig {
            card_opacity: 0.0,
            ..BackgroundConfig::default()
        };
        assert!(
            (bg.effective_card_opacity() - 0.62).abs() < f32::EPSILON,
            "card_opacity 必须固定为 0.62，实际 {}",
            bg.effective_card_opacity()
        );

        let bg = BackgroundConfig {
            opacity: 0.0,
            ..BackgroundConfig::default()
        };
        assert!(
            bg.effective_opacity().abs() < f32::EPSILON,
            "opacity 到 0 时必须保持 0（等于关掉背景），实际 {}",
            bg.effective_opacity()
        );

        // 非有限值回落到默认，不能变成 NaN 进 CSS
        let bg = BackgroundConfig {
            card_opacity: f32::NAN,
            ..BackgroundConfig::default()
        };
        assert!(
            (bg.effective_card_opacity() - 0.62).abs() < f32::EPSILON,
            "NaN 应回落到默认 0.62，实际 {}",
            bg.effective_card_opacity()
        );
    }

    /// **旧配置里带 `veil` 时必须能正常读进来。**
    ///
    /// `veil` 已从结构体彻底删除，但用户机器上的 `config.json` 里还留着它。
    /// serde 默认忽略未知字段，所以正常情况能读；但这条性质没有任何东西守着——
    /// 将来有人为了「配置写错时能发现」给结构体加上 `deny_unknown_fields`，
    /// 升级后**整份配置会静默回落到默认**：数据源开关、覆写表、路径记忆全丢，
    /// 而用户只会觉得「更新完设置都没了」。
    ///
    /// 所以这条测试的价值不在「验证 serde 会忽略未知字段」，
    /// 而在于**钉死 `deny_unknown_fields` 不许出现**。
    #[test]
    fn 旧配置里的_veil_字段被忽略() {
        let old = r#"{
            "enabled": true,
            "file": "C:/data/background/abc.png",
            "fit": "cover",
            "dim": 0.42,
            "blur": 0.55,
            "opacity": 0.72,
            "backdrop_blur": 0.28,
            "veil": 0.62
        }"#;

        let bg: BackgroundConfig =
            serde_json::from_str(old).expect("带 veil 的旧配置必须能读，不能被拒绝");

        // 用户显式设过的值要原样保留
        assert!(bg.enabled);
        assert_eq!(bg.file.as_deref(), Some("C:/data/background/abc.png"));
        assert!((bg.dim - 0.42).abs() < 1e-6);
        assert!((bg.blur - 0.12).abs() < 1e-6);
        assert!((bg.opacity - 0.72).abs() < 1e-6);
        assert!((bg.backdrop_blur - 0.28).abs() < 1e-6);
    }

    /// 序列化结果里**不能再出现 `veil`**。
    ///
    /// 与上一条互补：上一条守「读得进旧配置」，这条守「写出去的是新形状」。
    /// 少了它，某个 `#[serde(flatten)]` 或手写序列化实现可能把字段又带回来，
    /// 前端按新类型解析时多一个未知键虽然不报错，但会让人以为功能还在。
    #[test]
    fn 序列化结果不含_veil() {
        let v = serde_json::to_value(BackgroundConfig::default()).expect("序列化失败");
        let obj = v.as_object().expect("应当是对象");

        assert!(
            !obj.contains_key("veil"),
            "veil 已删除，序列化结果里不该再有它。实际键：{:?}",
            obj.keys().collect::<Vec<_>>()
        );

        // 新形状是 8 个键：enabled / file / fit / dim / blur / opacity /
        // backdrop_blur / card_opacity
        assert_eq!(
            obj.len(),
            8,
            "字段数量变了，实际键：{:?}",
            obj.keys().collect::<Vec<_>>()
        );
    }
}
