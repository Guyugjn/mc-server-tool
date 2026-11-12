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

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use triage_core::SideRequirement;
use triage_core::rules::RuleSet;

pub mod copyspec;

pub use copyspec::{CopySpec, defaults as default_copy_specs};

/// 一个数据源的配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceConfig {
    /// 与 `RemoteSource::id` 对应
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

    /// 返回有效并发上限；全局请求上限为 12。
    pub fn effective_concurrency(&self) -> usize {
        self.concurrency
            .unwrap_or_else(|| default_source_concurrency(&self.id))
            .clamp(1, 12)
    }
}

/// 老配置和尚未设置的来源使用的并发上限。
pub fn default_source_concurrency(id: &str) -> usize {
    match id {
        "minekuai" => 3,
        "modrinth" => 4,
        _ => 1,
    }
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
/// 不是「我喜欢紫色」。十套里有五套深色（长时间用）、五套浅色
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
}

impl Skin {
    /// 全部皮肤，顺序即设置页的展示顺序：先深色五套，再浅色五套。
    pub const ALL: [Self; 10] = [
        Self::Graphite,
        Self::Harbor,
        Self::Moss,
        Self::Clay,
        Self::Carbon,
        Self::Paper,
        Self::Frost,
        Self::Blush,
        Self::Cream,
        Self::Lavender,
    ];

    /// 该皮肤属于明色还是暗色。皮肤切换时用它同步 `ui.theme`。
    #[must_use]
    pub fn is_light(self) -> bool {
        matches!(
            self,
            Self::Paper | Self::Frost | Self::Blush | Self::Cream | Self::Lavender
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
            Self::Paper => "paper",
            Self::Frost => "frost",
            Self::Blush => "blush",
            Self::Cream => "cream",
            Self::Lavender => "lavender",
        }
    }

    /// 该皮肤的默认材质。液态玻璃只给冷白那套，其余是毛玻璃。
    ///
    /// 与皮肤绑定而不是全局固定：材质是气质的一部分，
    /// 「霜白」的手感就建立在液态玻璃的强折射上。
    /// 用户之后手动改过材质时，切皮肤**不会**把它覆盖掉。
    #[must_use]
    pub fn default_material(self) -> Material {
        match self {
            Self::Frost => Material::Liquid,
            _ => Material::Frosted,
        }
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

/// 玻璃材质：**两档**，只描述玻璃的质感风格，不描述透明度。
///
/// ── 与旧的四档有什么区别 ──
///
/// 旧的四档（磨砂 / 水晶 / 轻玻璃 / 实色）混了三件不同的事：
/// 「模糊多强」「边缘高光多亮」「壁纸透不透」。所以用户调一档，
/// 同时变了三样东西，说不清自己在调什么。
///
/// 现在拆开：
/// - **材质**只管玻璃的质感（模糊强度 + 边缘高光 + 折射）；
/// - **透明不透明**由 `background.card_opacity` 管；
/// - **要不要玻璃**由 `UiConfig::glass` 这个开关管。
///
/// 旧值必须仍能读：`glass` / `crystal` / `subtle` 归一成 `Frosted`
/// 或 `Liquid`，`solid` 归一成 `Frosted` 并把 `glass` 开关关掉。
/// 归一在 [`SurfaceStyle::migrate`] 里完成，`ConfigStore::load` 时跑一次。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Material {
    /// 毛玻璃：细腻均匀的磨砂，柔和亮边（默认）
    #[default]
    Frosted,
    /// 液态玻璃：强折射感的通透玻璃，边缘高光清晰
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
/// 加载后由 [`migrate_surface`] 迁移成 [`Material`] + `glass` 开关，
/// 下一次存盘就把旧字段彻底换掉。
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
    /// 旧材质如何迁移：返回（材质，是否保留玻璃）。
    ///
    /// `solid` 是唯一会关掉玻璃的旧值——它当初的语义就是「不透图」。
    /// 其余三档都是玻璃，只是质感不同：`crystal` 的高光最亮，
    /// 与液态玻璃的观感最接近，所以迁到 `Liquid`；
    /// `glass` 与 `subtle` 迁到 `Frosted`。
    #[must_use]
    pub fn migrate(self) -> (Material, bool) {
        match self {
            Self::Crystal => (Material::Liquid, true),
            Self::Glass | Self::Subtle | Self::Refined => (Material::Frosted, true),
            Self::Solid => (Material::Frosted, false),
        }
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
/// ── 五个显示参数各管什么，别混 ──
///
/// | 字段 | 作用对象 | 调大之后 |
/// |---|---|---|
/// | `opacity` | **图片自身**的不透明度 | 图更实；调小则透出画布底色 |
/// | `dim` | 背景图上的**压暗遮罩** | 图更暗，文字更清楚 |
/// | `backdrop_blur` | **背景图本身**的高斯模糊 | 图更虚，只当氛围层 |
/// | `card_opacity` | **卡片/侧栏**的底色不透明度 | 卡片更实；调小则背景从卡片里透出来 |
/// | `blur` | 背景层的额外磨砂 | 背景增加少量模糊 |
///
/// `blur` 为 0–20px 玻璃模糊，`backdrop_blur` 为背景图 0–40px 的模糊。
///
/// ⚠ `opacity` 与 `card_opacity` 是**两个不同的旋钮**，别合并：
/// - `opacity` 决定「壁纸本身多醒目」——调到 0 等于关掉背景；
/// - `card_opacity` 决定「卡片多实」——调到 1 卡片完全不透明，背景只剩缝里可见。
///
/// 两者相乘才是最终观感。合并成一个滑杆会让「想看清文字」和「想看壁纸」
/// 这两个相反的诉求绑死，用户永远调不到中间态。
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
    /// 0.0–1.0。玻璃模糊强度，对应 0–20px
    pub blur: f32,
    /// 0.0–1.0。**图片自身**的不透明度。1 = 完全不透明，0 = 完全看不见
    pub opacity: f32,
    /// 0.0–1.0。背景图自身的高斯模糊，0 = 清晰
    pub backdrop_blur: f32,
    /// 0.0–1.0。**卡片与侧栏**底色的不透明度。
    ///
    /// 1 = 完全不透明（卡片是实色块，背景只在卡片之间的空隙可见）；
    /// 0.5 = 半透明（背景从卡片里透出来，是「磨砂玻璃」那种观感）；
    /// 0 = 卡片完全透明（只剩文字与描边浮在背景上）。
    ///
    /// 默认 0.62：既能让背景透出来，又能保证卡片上的文字有稳定底色。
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
        clamp01(self.blur, Self::default().blur)
    }

    pub fn effective_opacity(&self) -> f32 {
        clamp01(self.opacity, Self::default().opacity)
    }

    pub fn effective_backdrop_blur(&self) -> f32 {
        clamp01(self.backdrop_blur, Self::default().backdrop_blur)
    }

    /// 卡片底色的最终不透明度。
    ///
    /// ⚠ 下限不是 0 而是 **0.12**：卡片完全透明时，表格文字会直接压在
    /// 壁纸上——用户调到这里只会看到「界面坏了」，而不是「更通透」。
    /// 0.12 仍然极透（背景几乎完全可见），但还能给文字一层最薄的底。
    /// 这与 `opacity` 不同：那个允许 0（等于关掉背景图，是合法诉求）。
    pub fn effective_card_opacity(&self) -> f32 {
        clamp01(self.card_opacity, Self::default().card_opacity).max(0.12)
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
/// 四个字段用的是**同一条**规则，任何一处写漏 `is_finite` 都会让
/// NaN 直接进 CSS 变量（`rgb(8 8 13 / NaN)` 是非法值，整条声明被丢弃）。
fn clamp01(value: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        fallback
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
    /// 玻璃材质：毛玻璃 / 液态玻璃两档，见 [`Material`]。
    pub material: Material,
    /// 是否启用玻璃。关掉之后界面是**不透明的纯色**：
    /// 壁纸被完全遮住、不做背景模糊、也不参与壁纸文字采样。
    ///
    /// ⚠ 它与 `material` 是**两件事**：
    /// - `material` 管玻璃是磨砂还是液态（关掉玻璃时它仍然保留，下次打开就回来）；
    /// - `glass` 管「要不要玻璃」。
    ///
    /// 这正是旧版 `solid` 那一档的语义，现在拆成独立开关，
    /// 用户切到纯色再切回来不会丢掉自己挑的材质。
    pub glass: bool,
    /// 轻量模式只关闭昂贵视觉效果，不覆盖壁纸、材质及玻璃选择。
    pub lightweight: bool,
    /// 旧版材质字段，**只在读老配置时出现**。
    ///
    /// 读完立刻被 [`migrate_surface`] 消费掉，并在下一次存盘时消失。
    /// 平常是 `None`，序列化时跳过——新配置里不会再有这个键。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub surface: Option<SurfaceStyle>,
    pub background: BackgroundConfig,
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
    /// 程序内直接构造的缩放值也必须位于有效区间。
    #[must_use]
    pub fn effective_scale_percent(&self) -> u16 {
        self.scale_percent.clamp(75, 125)
    }
}

/// 把旧配置里的 `surface` 迁移成 `material` + `glass`。
///
/// 幂等：迁移过一遍之后 `surface` 是 `None`，再调用什么都不做。
/// 调用点：`ConfigStore::load`，在读盘之后、交给上层之前跑一次。
pub fn migrate_surface(ui: &mut UiConfig) {
    let Some(old) = ui.surface.take() else {
        return;
    };
    let (material, glass) = old.migrate();
    ui.material = material;
    ui.glass = glass;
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
            first_run_done: false,
            // 拖放默认开启：这是「选目录」最省事的方式
            allow_drag_drop: true,
        }
    }
}

/// 分类结果的落地方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OutputMode {
    /// 在 mods 目录内建子目录
    #[default]
    Subdir,
    /// 与 mods 目录同级
    Sibling,
}

/// 路径记忆。
///
/// 每一项都是 `Option`：用户还没选过就是 `None`，由程序给默认值，
/// 而不是写一个假的空字符串占位。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PathConfig {
    /// 上次扫描的 mods 目录
    pub last_mods_dir: Option<String>,
    pub output_mode: OutputMode,
    /// 三个落地目录。`None` 时按 `output_mode` 从 mods 目录推导
    pub server_out_dir: Option<String>,
    pub client_out_dir: Option<String>,
    pub pending_out_dir: Option<String>,
    /// 上次导出报告的目标目录
    pub last_export_dir: Option<String>,
    /// 上次搭服务端的输出目录
    pub last_build_dir: Option<String>,
    /// 上次选择的客户端实例目录
    pub last_client_root: Option<String>,
}

impl PathConfig {
    /// 推导三个落地目录。
    ///
    /// 子目录模式放在 mods 里面，同级模式放在 mods 旁边。
    /// 用户显式设过的路径优先。
    pub fn resolve_output_dirs(&self, mods_dir: &Path) -> (PathBuf, PathBuf, PathBuf) {
        let base = if self.output_mode == OutputMode::Subdir {
            mods_dir.to_path_buf()
        } else {
            mods_dir
                .parent()
                .map_or_else(|| mods_dir.to_path_buf(), std::path::Path::to_path_buf)
        };

        let pick = |explicit: &Option<String>, name: &str| match explicit {
            Some(p) if !p.trim().is_empty() => PathBuf::from(p),
            _ => base.join(name),
        };

        (
            pick(&self.server_out_dir, "服务端"),
            pick(&self.client_out_dir, "客户端"),
            pick(&self.pending_out_dir, "待确认"),
        )
    }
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
    /// 是否附加 G1GC 调优预设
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

impl JvmConfig {
    /// G1GC + Aikar 风格调优参数。
    ///
    /// 这些参数针对 Minecraft 服务端的分配模式调过：大量短命对象、
    /// 定期区块加载尖峰。参数本身是社区公开的通用配置，不含任何
    /// 特定软件的私有内容。
    pub const PRESET: &'static [&'static str] = &[
        "-XX:+UseG1GC",
        "-XX:+ParallelRefProcEnabled",
        "-XX:MaxGCPauseMillis=150",
        "-XX:+UnlockExperimentalVMOptions",
        "-XX:+ExplicitGCInvokesConcurrent",
        "-XX:+AlwaysPreTouch",
        "-XX:G1NewSizePercent=30",
        "-XX:G1MaxNewSizePercent=45",
        "-XX:G1HeapRegionSize=8M",
        "-XX:G1ReservePercent=15",
        "-XX:G1HeapWastePercent=5",
        "-XX:G1MixedGCCountTarget=4",
        "-XX:InitiatingHeapOccupancyPercent=15",
        "-XX:G1MixedGCLiveThresholdPercent=85",
        "-XX:G1RSetUpdatingPauseTimePercent=5",
        "-XX:SurvivorRatio=28",
        "-XX:+PerfDisableSharedMem",
        "-XX:MaxTenuringThreshold=2",
        "-XX:+UseStringDeduplication",
        "-Dfml.queryResult=confirm",
        "-Dfml.readTimeout=180",
        "-Djava.net.preferIPv4Stack=true",
        "-Dio.netty.allocator.type=pooled",
        "-Dio.netty.leakDetectionLevel=disabled",
        "-Dlog4j2.formatMsgNoLookups=true",
    ];

    /// 展开成最终要写入文件的参数列表。
    pub fn expand(&self) -> Vec<String> {
        let mut out = vec![format!("-Xms{}", self.xms), format!("-Xmx{}", self.xmx)];
        if self.use_preset {
            out.extend(Self::PRESET.iter().map(std::string::ToString::to_string));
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
            self.motd
        )
    }
}

/// 搭服务端配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerBuildConfig {
    pub jvm: JvmConfig,
    pub properties: ServerPropertiesDefaults,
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
            copy_dirs: vec!["config".into(), "defaultconfigs".into()],
            copy_specs: Vec::new(),
            verify_launch: false,
            zip_after: false,
        }
    }
}

/// 一条手动改判记录。
///
/// 按模组 ID 记住，不按文件名——同一模组换个版本号文件名就变了，
/// 但 ID 不变，用户的判断不该因为一次更新就丢失。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OverrideEntry {
    pub mod_id: String,
    pub requirement: SideRequirement,
    /// 用户填的备注。改判时可以留空，但**修改已有改判时不能被清空**。
    #[serde(default)]
    pub note: String,
    /// 记录时刻，ISO 8601
    #[serde(default)]
    pub created_at: String,
    /// 最近一次被扫描命中的时刻，ISO 8601。从未命中时为 `None`。
    ///
    /// 用途是让「改判记录」页能按「最近还用得上」排序，也让用户看出
    /// 哪些改判已经很久没在真实整合包里出现过了——可能是这个模组被移除了，
    /// 也可能是 ID 变了（换版本后 ID 通常不变，但作者改包名就会）。
    #[serde(default)]
    pub last_used_at: Option<String>,
}

/// 覆写表。
///
/// 内部用 `BTreeMap`：查询按 ID 高频命中，插入低频，
/// map 的 O(log n) 查找比线性扫描合适，且遍历顺序稳定。
///
/// **序列化成数组**（`[{...}, {...}]`），因为前端要直接
/// `map` / `filter` / `length`；`BTreeMap` 默认序列化出的对象
/// `{"jei": {...}}` 会让前端在 `overrides.map(...)` 处抛
/// "not a function"，而且只在有改判记录时才触发。
///
/// **反序列化同时接受两种形状**：
/// - 数组（新格式）
/// - 对象（旧版本的 config.json，用户机器上可能就是这个）
///
/// 只做输出端转换、不做输入端兼容的话，升级后用户的改判记录会被
/// `#[serde(default)]` 静默丢弃——那比报错更糟，用户不会发现。
#[derive(Debug, Clone, Default, Serialize)]
#[serde(into = "Vec<OverrideEntry>")]
pub struct OverrideTable {
    entries: BTreeMap<String, OverrideEntry>,
}

impl<'de> Deserialize<'de> for OverrideTable {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        /// 输入可能是数组，也可能是对象
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Shape {
            List(Vec<OverrideEntry>),
            Map(BTreeMap<String, OverrideEntry>),
        }

        let shape = Shape::deserialize(deserializer)?;
        let mut table = OverrideTable::default();

        match shape {
            Shape::List(list) => {
                for entry in list {
                    table.entries.insert(entry.mod_id.clone(), entry);
                }
            }
            Shape::Map(map) => {
                for (key, mut entry) in map {
                    // 旧格式里键就是 mod_id；若条目里的 mod_id 是空的，
                    // 用键补上。两者都在就以条目里的为准。
                    if entry.mod_id.is_empty() {
                        entry.mod_id = key;
                    }
                    table.entries.insert(entry.mod_id.clone(), entry);
                }
            }
        }

        Ok(table)
    }
}

impl From<OverrideTable> for Vec<OverrideEntry> {
    fn from(table: OverrideTable) -> Self {
        table.entries.into_values().collect()
    }
}

impl From<Vec<OverrideEntry>> for OverrideTable {
    fn from(list: Vec<OverrideEntry>) -> Self {
        let mut table = Self::default();
        for entry in list {
            // 用 mod_id 做键，重复项后者覆盖前者
            table.entries.insert(entry.mod_id.clone(), entry);
        }
        table
    }
}

impl OverrideTable {
    pub fn insert(&mut self, mut entry: OverrideEntry) {
        if entry.created_at.is_empty() {
            entry.created_at = now_iso8601();
        }
        self.entries.insert(entry.mod_id.clone(), entry);
    }

    /// 写入一条改判，**保留旧备注**。
    ///
    /// 规则很简单，但必须由后端保证：`note` 为空字符串时，
    /// 若已有同 ID 的记录，就沿用旧备注。理由是这个字段是可选的：
    /// 用户只想改分类、不重填备注，是很正常的一次操作；
    /// 而整份配置是覆盖写的，一次「没传备注」就会把之前写下的依据永久抹掉。
    ///
    /// `created_at` 同样保留首次记录的时刻——它表示「这个判断是什么时候下的」，
    /// 不该因为改了结论就被刷新。
    ///
    /// 返回落盘后实际生效的条目。
    pub fn upsert_keeping_note(&mut self, entry: OverrideEntry) -> OverrideEntry {
        let mut next = entry;

        // 用 `clone_from` 而不是 `= x.clone()`：前者复用已有的 String 缓冲区，
        // 后者会先丢弃分配再新分配一次。这条是 clippy 的
        // `assigning_clones`（默认 warn，本项目 `-D warnings` 直接卡门禁）。
        //
        // 语义完全等价，只是少了两次分配；这里刻意不用
        // `#[allow(clippy::assigning_clones)]` 压掉——那条 lint 是真的在报浪费。
        if let Some(old) = self.entries.get(&next.mod_id) {
            if next.note.is_empty() && !old.note.is_empty() {
                next.note.clone_from(&old.note);
            }
            if next.created_at.is_empty() {
                next.created_at.clone_from(&old.created_at);
            }
            // 上次使用时刻跟着记录走，不该因为改结论被清空
            if next.last_used_at.is_none() {
                next.last_used_at.clone_from(&old.last_used_at);
            }
        }

        self.insert(next.clone());
        // insert 可能补了时间戳，回读一次拿最终值
        self.entries.get(&next.mod_id).cloned().unwrap_or(next)
    }

    /// 批量更新「最近使用时刻」。
    ///
    /// 只碰命中集合里的条目，其余原样不动；`touched` 用于回报实际改了条。
    /// 扫描结束时调**一次**，而不是每命中一条调一次——
    /// 配置落盘是整份序列化 + 写临时文件 + 改名，几十次下来代价可观。
    pub fn touch_used(
        &mut self,
        used: &std::collections::HashSet<&str>,
        now: &str,
        touched: &std::sync::atomic::AtomicUsize,
    ) {
        for (id, entry) in &mut self.entries {
            if used.contains(id.as_str()) {
                entry.last_used_at = Some(now.to_string());
                touched.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
        }
    }

    pub fn get(&self, mod_id: &str) -> Option<&OverrideEntry> {
        self.entries.get(mod_id)
    }

    pub fn remove(&mut self, mod_id: &str) -> bool {
        self.entries.remove(mod_id).is_some()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// 按记录时间倒序，新的在前。
    pub fn list(&self) -> Vec<&OverrideEntry> {
        let mut all: Vec<&OverrideEntry> = self.entries.values().collect();
        all.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        all
    }
}

/// 应用的全部配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// 配置格式版本，将来迁移用
    pub version: u32,

    pub sources: Vec<SourceConfig>,
    pub recheck: RecheckConfig,
    pub output: OutputConfig,

    /// 本地判定规则表
    pub rules: RuleSet,

    /// 单次扫描的并发上限（旧字段，保留兼容；实际读取 `scan.concurrency`）
    pub worker_limit: usize,
    /// 缓存有效期，秒。
    ///
    /// ⚠ **这是实际生效的那个值，不是 `Cache::with_default_ttl()`。**
    /// `make_http_client` 用 `Cache::with_disk(Duration::from_secs(ttl_secs), …)`
    /// 构造缓存，所以改默认 TTL 必须**同时**改这里，否则改了个寂寞。
    ///
    /// 2026-11-05 用户要求「同一个模组缓存三天」，7 天 → 3 天。
    /// 与它配套的是缓存键带版本号（`CacheKey::with_version`）：
    /// 版本变了立刻重查，不必等这三天。
    pub cache_ttl_secs: u64,

    pub ui: UiConfig,
    pub paths: PathConfig,
    pub scan: ScanConfig,
    pub server: ServerBuildConfig,
    pub overrides: OverrideTable,
    /// 内置客户端模组名单的开关。
    ///
    /// 只有 `enabled` 一个字段：名单内容本身存在数据目录的
    /// `client-mods.json` 里（可编辑、可更新），不该塞进配置文件——
    /// 那份文件会随名单更新而变，混进配置会让「改一个开关」
    /// 变成「重写几百条名单」。
    pub client_list: ClientListConfig,
}

/// 内置客户端名单的配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ClientListConfig {
    /// 是否启用。默认开启——它只产 Hint 证据，不会替用户下结论
    pub enabled: bool,
}

impl Default for ClientListConfig {
    fn default() -> Self {
        Self { enabled: true }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: 2,
            sources: vec![
                // 默认开三个。
                //
                // ⚠ MC百科从「默认关闭」改成「默认开启」是 2026-11-05 用户明确
                // 拍板的决定，理由记在这里，免得以后有人按老规矩把它改回去：
                //
                // jar 里的 `[[dependencies.X]] side=` 描述的是**被依赖方**要在
                // 哪一侧，不表达本模组属于哪一侧；`minecraft` 依赖几乎恒写
                // `BOTH`。所以本地元数据**结构上**判不出「服务端能不能装」，
                // 而 MC百科的「运行环境」字段正是那个答案（原文形如
                // `客户端需装, 服务端无效`）。关掉它等于放弃唯一的主判据。
                //
                // 代价是每个待确认模组多两次请求（搜索页 + 详情页），
                // 且站点可能有反爬。用户接受这个代价（「宁可慢一点，也要判对」）。
                //
                // 排在第一位：它给的是最直接的结论，先拿到它能让后面
                // 两个来源的证据都变成佐证而不是主力。
                SourceConfig::new("mcmod", true, 1),
                SourceConfig::new("minekuai", true, 2),
                SourceConfig::new("modrinth", true, 3),
                // CurseForge 仍默认关闭：国内通常需要代理，且官方接口要 Key。
                SourceConfig::new("curseforge", false, 4),
            ],
            recheck: RecheckConfig::default(),
            output: OutputConfig::default(),
            rules: RuleSet::default(),
            worker_limit: 4,
            cache_ttl_secs: 3 * 24 * 3600,
            ui: UiConfig::default(),
            paths: PathConfig::default(),
            scan: ScanConfig::default(),
            server: ServerBuildConfig::default(),
            overrides: OverrideTable::default(),
            client_list: ClientListConfig::default(),
        }
    }
}

impl Config {
    /// 按顺序取启用的来源 ID。
    pub fn enabled_sources(&self) -> Vec<String> {
        let mut list: Vec<&SourceConfig> = self.sources.iter().filter(|s| s.enabled).collect();
        list.sort_by_key(|s| s.order);
        list.into_iter().map(|s| s.id.clone()).collect()
    }

    /// 切换某个来源的启用状态。
    pub fn set_source_enabled(&mut self, id: &str, enabled: bool) -> bool {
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

/// 当前时刻的 ISO 8601 字符串。
///
/// 不引入 chrono 这类依赖，只用标准库算——格式固定为
/// `YYYY-MM-DDTHH:MM:SSZ`，足够覆写记录排序与展示。
pub fn now_iso8601() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};

    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());

    let (y, mo, d, h, mi, s) = civil_from_unix(secs);
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z")
}

/// Unix 秒 → 公历年月日时分秒（UTC）。
///
/// 用的是 Howard Hinnant 的 civil_from_days 算法：只用整数运算，
/// 没有查表也没有循环，1970 到 9999 年都对。
fn civil_from_unix(secs: u64) -> (i64, u32, u32, u32, u32, u32) {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (h, mi, s) = (
        (rem / 3600) as u32,
        ((rem % 3600) / 60) as u32,
        (rem % 60) as u32,
    );

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = if m <= 2 { y + 1 } else { y };

    (y, m, d, h, mi, s)
}

/// 配置读写。
pub struct ConfigStore {
    path: PathBuf,
}

impl ConfigStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// 默认位置：用户配置目录下的 `config.json`。
    pub fn default_location(config_dir: &Path) -> Self {
        Self::new(config_dir.join("config.json"))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 读配置。文件不存在或损坏时返回默认值而不是报错——
    /// 配置文件坏掉不该让程序打不开。
    pub fn load(&self) -> Config {
        let Ok(text) = std::fs::read_to_string(&self.path) else {
            return Config::default();
        };
        match serde_json::from_str::<Config>(&text) {
            Ok(mut cfg) => {
                // ⚠ 读进来之后立刻迁移旧材质字段。
                //
                // 旧配置里 `ui.surface` 是四档枚举（glass / crystal /
                // subtle / solid），新版换成了 `material` + `glass` 开关。
                // 这里把它消费掉，调用方拿到的永远是当前形态；
                // 下一次存盘旧键自然消失（`skip_serializing_if`）。
                migrate_surface(&mut cfg.ui);
                cfg.ui.scale_percent = cfg.ui.effective_scale_percent();
                let has_skin = serde_json::from_str::<serde_json::Value>(&text)
                    .ok()
                    .and_then(|value| value.get("ui")?.get("skin").cloned())
                    .is_some();
                if !has_skin && cfg.ui.theme == Theme::Dark {
                    cfg.ui.skin = Skin::Graphite;
                }
                cfg.ui.theme = if cfg.ui.skin.is_light() {
                    Theme::Light
                } else {
                    Theme::Dark
                };
                cfg
            }
            Err(e) => {
                tracing::warn!(
                    path = %self.path.display(),
                    error = %e,
                    "配置文件解析失败，使用默认配置"
                );
                Config::default()
            }
        }
    }

    /// 保存配置。
    ///
    /// 先写临时文件再改名，避免写一半断电留下半个 JSON——
    /// 那种文件下次启动会解析失败，等于把用户的设置全丢了。
    pub fn save(&self, config: &Config) -> Result<(), ConfigError> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = serde_json::to_string_pretty(config)
            .map_err(|e| ConfigError::Serialize(e.to_string()))?;

        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, &self.path)?;
        Ok(())
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("写入配置失败：{0}")]
    Io(#[from] std::io::Error),

    #[error("序列化配置失败：{0}")]
    Serialize(String),
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn 默认启用三个结构化来源() {
        let cfg = Config::default();
        assert_eq!(cfg.enabled_sources(), vec!["mcmod", "minekuai", "modrinth"]);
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
        // 四个全开，顺序完全由 order 决定
        assert_eq!(
            cfg.enabled_sources(),
            vec!["mcmod", "minekuai", "modrinth", "curseforge"]
        );
    }

    #[test]
    fn 切换不存在的来源返回_false() {
        let mut cfg = Config::default();
        assert!(!cfg.set_source_enabled("不存在", true));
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
    fn 损坏配置回退到默认() {
        let dir = std::env::temp_dir().join(format!("modtriage_bad_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");
        std::fs::write(&path, "{ 这不是合法 json").unwrap();

        let store = ConfigStore::new(&path);
        let cfg = store.load();
        assert_eq!(cfg.version, 2);

        let _ = std::fs::remove_dir_all(&dir);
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

        let text = serde_json::to_string(&cfg).unwrap();
        let back: Config = serde_json::from_str(&text).unwrap();

        assert_eq!(back.ui.skin, Skin::Frost);
        assert_eq!(back.ui.material, Material::Liquid);
        assert!(!back.ui.glass);
        assert!(back.ui.lightweight);
        assert!(back.ui.background.enabled);
        assert_eq!(back.ui.background.fit, BackgroundFit::Tile);
        assert!((back.ui.background.dim - 0.7).abs() < 1e-6);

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

    /// 皮肤的明暗归属必须与 `ALL` 里的定位自洽：前五深、后五浅。
    ///
    /// 这条守的是「选皮肤顺手同步主题」那一步的前提：
    /// 若某套皮肤的 `is_light` 与它实际配色相反，切过去就会得到
    /// 深色配色 + 浅色标题栏判定，看起来像只坏了一半。
    #[test]
    fn 皮肤的明暗归属正确() {
        for (idx, skin) in Skin::ALL.iter().enumerate() {
            let expect_light = idx >= 5;
            assert_eq!(
                skin.is_light(),
                expect_light,
                "{skin:?} 的明暗归属与它在 ALL 里的位置不符"
            );
        }
    }

    /// 材质必须能被独立切换，且与「关不关玻璃」互不影响。
    ///
    /// ⚠ 这条守的是本轮最关键的一次语义拆分：
    /// 旧版的 `solid` 同时表示「不透明」和「一种材质」，所以用户
    /// 关掉玻璃就丢了自己挑的玻璃质感。现在两者独立，
    /// 关玻璃之后 `material` 必须原样保留。
    #[test]
    fn 新浅色皮肤使用准确的持久化标识() {
        for (skin, id) in [(Skin::Cream, "cream"), (Skin::Lavender, "lavender")] {
            assert!(skin.is_light());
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
    fn 材质与玻璃开关互相独立() {
        let mut cfg = Config::default();
        cfg.ui.material = Material::Liquid;
        cfg.ui.glass = false;

        let text = serde_json::to_string(&cfg).unwrap();
        let back: Config = serde_json::from_str(&text).unwrap();
        assert_eq!(back.ui.material, Material::Liquid, "关玻璃不得改写材质");
        assert!(!back.ui.glass);

        // 再打开，材质还在
        let mut again = back;
        again.ui.glass = true;
        let text = serde_json::to_string(&again).unwrap();
        let back2: Config = serde_json::from_str(&text).unwrap();
        assert_eq!(
            back2.ui.material,
            Material::Liquid,
            "重开玻璃后材质必须还在"
        );
        assert!(back2.ui.glass);
    }

    /// 两种材质都能往返，且序列化值是小写标识。
    #[test]
    fn 两种材质都能序列化往返() {
        for (material, name) in [(Material::Frosted, "frosted"), (Material::Liquid, "liquid")] {
            let mut cfg = Config::default();
            cfg.ui.material = material;
            cfg.ui.background.card_opacity = 0.37;
            let value = serde_json::to_value(&cfg).expect("材质配置必须能序列化");
            assert_eq!(value["ui"]["material"], name);
            let back: Config = serde_json::from_value(value).expect("材质配置必须能读回");
            assert_eq!(back.ui.material, material);
            assert_eq!(
                back.ui.background.card_opacity.to_bits(),
                0.37_f32.to_bits()
            );
        }
    }

    /// ⚠ 旧的四档材质必须全部能读，并迁移成新的两档 + 玻璃开关。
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
            ("crystal", Material::Liquid, true),
            ("solid", Material::Frosted, false),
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
        assert_eq!(cfg.ui.material, Material::Liquid);
        assert!(cfg.ui.glass);

        migrate_surface(&mut cfg.ui);
        assert_eq!(cfg.ui.material, Material::Liquid, "第二遍不得改写");
        assert!(cfg.ui.glass);
    }

    /// 每套皮肤自带的默认材质：只有「霜白」是液态玻璃。
    #[test]
    fn 皮肤自带默认材质() {
        assert_eq!(Skin::Frost.default_material(), Material::Liquid);
        for skin in Skin::ALL {
            if skin != Skin::Frost {
                assert_eq!(
                    skin.default_material(),
                    Material::Frosted,
                    "{skin:?} 的默认材质应为毛玻璃"
                );
            }
        }
    }

    #[test]
    fn 覆写表增删查() {
        let mut table = OverrideTable::default();
        assert_eq!(table.len(), 0, "空表不该含任何条目");

        table.insert(OverrideEntry {
            mod_id: "jei".into(),
            requirement: SideRequirement::BothSides,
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
    fn jvm_预设含关键参数() {
        let jvm = JvmConfig {
            xms: "1G".into(),
            xmx: "1G".into(),
            use_preset: true,
            extra_args: vec![],
        };
        let args = jvm.expand();
        assert!(args.iter().any(|a| a == "-XX:+UseG1GC"));
        assert!(args.iter().any(|a| a.starts_with("-Xms1G")));
    }

    #[test]
    fn 落地目录子目录模式() {
        let paths = PathConfig::default();
        let (s, c, p) = paths.resolve_output_dirs(Path::new("C:/game/mods"));
        assert_eq!(s, PathBuf::from("C:/game/mods/服务端"));
        assert_eq!(c, PathBuf::from("C:/game/mods/客户端"));
        assert_eq!(p, PathBuf::from("C:/game/mods/待确认"));
    }

    #[test]
    fn 落地目录同级模式() {
        let paths = PathConfig {
            output_mode: OutputMode::Sibling,
            ..Default::default()
        };
        let (s, _, _) = paths.resolve_output_dirs(Path::new("C:/game/mods"));
        assert_eq!(s, PathBuf::from("C:/game/服务端"));
    }

    #[test]
    fn 显式路径优先于推导() {
        let paths = PathConfig {
            server_out_dir: Some("D:/我的服务端".into()),
            ..Default::default()
        };
        let (s, _, _) = paths.resolve_output_dirs(Path::new("C:/game/mods"));
        assert_eq!(s, PathBuf::from("D:/我的服务端"));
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
    fn 纪元时间转换正确() {
        // 1970-01-01T00:00:00Z
        assert_eq!(civil_from_unix(0), (1970, 1, 1, 0, 0, 0));
        // 2000-01-01T00:00:00Z
        assert_eq!(civil_from_unix(946_684_800), (2000, 1, 1, 0, 0, 0));
        // 2024-02-29T12:34:56Z（闰日）
        assert_eq!(civil_from_unix(1_709_210_096), (2024, 2, 29, 12, 34, 56));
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

    /// 卡片透明度有 **0.12 下限**，图片不透明度没有下限。
    ///
    /// 这两个下限**刻意不同**，理由要分清楚：
    /// - `opacity` 到 0 = 关掉背景图，是合法诉求（用户想看纯色界面）；
    /// - `card_opacity` 到 0 = 表格文字直接压在壁纸上，用户只会觉得「界面坏了」。
    ///
    /// 把两者都设 0、或者都给 0.12，都会破坏其中一个语义。
    #[test]
    fn 卡片透明度有下限而图片不透明度没有() {
        let bg = BackgroundConfig {
            card_opacity: 0.0,
            ..BackgroundConfig::default()
        };
        assert!(
            (bg.effective_card_opacity() - 0.12).abs() < f32::EPSILON,
            "card_opacity 到 0 时应被抬到 0.12，实际 {}",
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
        assert!((bg.blur - 0.55).abs() < 1e-6);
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
