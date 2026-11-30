//! 领域模型。
//!
//! 这里的类型是纯数据，不含 IO。所有判定结果都由「证据」聚合而来，
//! 而不是某个数据源直接给出结论——这样每个结论都能回溯到具体依据。

use serde::{Deserialize, Serialize};

/// 模组加载器。
///
/// 覆盖 Minecraft 生态里出现过的四类元数据格式。`Unknown` 不是错误，
/// 是「元数据里没有可识别的加载器声明」这一事实的记录。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Loader {
    /// Fabric 加载器，元数据文件是 `fabric.mod.json`
    Fabric,
    /// Quilt 加载器，元数据是 `quilt.mod.json`（格式上与 Fabric 高度相似）
    Quilt,
    /// Forge 加载器，元数据是 `META-INF/mods.toml`
    Forge,
    /// NeoForge 加载器，元数据是 `META-INF/neoforge.mods.toml`。
    /// 与 Forge 的差异主要在依赖块与字段命名，不能混为一谈
    NeoForge,
    /// 元数据存在但无法归入上述任何一种
    #[default]
    Unknown,
}

impl Loader {
    /// 用户界面上显示的名字。Forge 系写作 NeoForge 而非 neoforge。
    pub fn label(self) -> &'static str {
        match self {
            Loader::Fabric => "Fabric",
            Loader::Quilt => "Quilt",
            Loader::Forge => "Forge",
            Loader::NeoForge => "NeoForge",
            Loader::Unknown => "未知",
        }
    }

    /// 元数据文件名，用于「为什么判定成这个加载器」的展示。
    pub fn metadata_file(self) -> Option<&'static str> {
        match self {
            Loader::Fabric => Some("fabric.mod.json"),
            Loader::Quilt => Some("quilt.mod.json"),
            Loader::Forge => Some("META-INF/mods.toml"),
            Loader::NeoForge => Some("META-INF/neoforge.mods.toml"),
            Loader::Unknown => None,
        }
    }
}

/// 模组在服务端的存在必要性。
///
/// 把「允许装但非必需」与「还没查清」区分开，
/// 而不是硬塞进「需要在服务端」或「不需要」里。误判代价不对称——
/// 判成不需要而实际需要，服务端会崩；反过来只是多占一点空间。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SideRequirement {
    /// 服务端必须装配，否则联机时会因为缺少注册内容而失败
    BothSides,
    /// 只在客户端有作用，服务端装了也没有意义
    DisplayOnly,
    /// 可在服务端装配，但该模组本身不要求装配；整包依赖另行核对
    ServerOptional,
    /// 证据不足，不做猜测，等人确认
    Unresolved,
}

impl SideRequirement {
    /// 用户界面上显示的分类名。
    pub fn label(self) -> &'static str {
        match self {
            SideRequirement::BothSides => "两端都需要",
            SideRequirement::DisplayOnly => "仅客户端",
            SideRequirement::ServerOptional => "服务端可选",
            SideRequirement::Unresolved => "待确认",
        }
    }

    /// 一句话说明这个分类对用户意味着什么。
    pub fn advice(self) -> &'static str {
        match self {
            SideRequirement::BothSides => "复制到服务端，缺失会导致联机异常",
            SideRequirement::DisplayOnly => "服务端无需装配，可移出",
            SideRequirement::ServerOptional => "默认保留；没有服务端模组依赖时可不装",
            SideRequirement::Unresolved => "尚未查清，建议人工确认后再处理",
        }
    }

    /// 默认是否勾选「复制到服务端」。
    ///
    /// 保守取值：必需与明确可选默认保留。
    /// 待确认默认不勾选，但不会从界面上消失——留给用户复核。
    pub fn default_checked(self) -> bool {
        matches!(
            self,
            SideRequirement::BothSides | SideRequirement::ServerOptional
        )
    }
}

/// 证据来源的可信度等级。
///
/// 裁决时先取最高有效可信度档位，同档按独立来源多数决定；
/// 平票或同源冲突导致没有多数时保持待确认。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Confidence {
    /// 仅供展示，不参与裁决：比如从文件名猜出来的东西
    Hint = 0,
    /// 有依据但可能过期或解析脆弱：网页抓取、文本匹配
    Probable = 1,
    /// 内置名单精确命中，或已确认项目身份的麦块明确声明。
    Curated = 2,
    /// 平台明确侧别：MC百科精确匹配，或已核实当前文件的 Modrinth 声明。
    Verified = 3,
    /// 本地 JAR 明确声明或人工改判。
    Certain = 4,
}

impl Confidence {
    /// 用户界面上显示的置信度名。
    pub fn label(self) -> &'static str {
        match self {
            Confidence::Hint => "推测",
            Confidence::Probable => "较可信",
            Confidence::Curated => "重点参考",
            Confidence::Verified => "平台明确",
            Confidence::Certain => "确定",
        }
    }
}

/// 一条证据的性质分类。
///
/// **为什么需要这个字段**：在没有它之前，上层要判断「这条无结论的证据是因为
/// 站点没收录，还是因为网络挂了」，只能去匹配 `rationale` 里的中文文案
/// （比如 `contains("请求失败")`）。那是靠子串巧合在工作：某个来源把
/// 「请求异常」写成「请求失败」，重试行为就会整体失效，而且不会有任何
/// 编译期或运行期报错提示。
///
/// 把「性质」变成类型的一部分，重试判定、错误统计、界面提示都读同一个字段，
/// 改文案不再改变行为。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EvidenceKind {
    /// 来源确实查到了东西（可能给出结论，也可能只是「查过但没结论」）
    #[default]
    Data,
    /// 站点明确说没有收录这一条。这不是错误，重试没有意义
    NotFound,
    /// 网络/传输层失败，或服务端 5xx。值得重试
    NetworkError,
    /// 被目标站点限流。值得重试，且应当按站点整体退避
    RateLimited,
    /// 撞上人机验证或反爬拦截页。重试无用，需要人工介入
    Captcha,
    /// 本地读档失败（jar 损坏、元数据不可解析）
    LocalError,
}

impl EvidenceKind {
    /// 这一条是否值得重试。
    pub fn is_retryable(self) -> bool {
        matches!(self, EvidenceKind::NetworkError | EvidenceKind::RateLimited)
    }

    /// 这一条是否意味着「这个来源此刻整体不可用」，应当在后续条目上跳过它。
    pub fn is_source_blocking(self) -> bool {
        matches!(self, EvidenceKind::RateLimited | EvidenceKind::Captcha)
    }
}

/// 侧别声明覆盖的对象范围。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EvidenceScope {
    /// 未证明声明覆盖完整归档。
    #[default]
    Unspecified,
    /// 来源的侧别声明已绑定到扫描的完整归档。
    Archive,
}

impl EvidenceScope {
    fn is_unspecified(&self) -> bool {
        *self == Self::Unspecified
    }
}

/// 一条证据。
///
/// 判定链里的每一步产出的都是这个结构，而不是最终结论。
/// 聚合器收集齐所有证据后统一裁决，这样「为什么是这个结论」
/// 永远可以展开成人能看懂的列表。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Evidence {
    /// 说出这条证据的数据源标识，如 `local-metadata`、`modrinth-api`
    pub provider: String,
    /// 这条证据的性质。默认 `Data`，旧存档读进来不受影响
    #[serde(default)]
    pub kind: EvidenceKind,
    /// 展示给用户的来源名称
    pub provider_label: String,
    /// 这条证据支持哪个分类；`None` 表示这条证据本身不指向任何分类，
    /// 只用于说明「查过了但没查到」
    pub supports: Option<SideRequirement>,
    /// 这条证据本身对分类的把握程度。裁决时按它排序，见 [`crate::adjudicate`]
    pub confidence: Confidence,
    /// 声明适用范围；旧记录缺省时视为未核实整份归档。
    #[serde(default, skip_serializing_if = "EvidenceScope::is_unspecified")]
    pub scope: EvidenceScope,
    /// 一句人话解释，直接显示在界面上
    pub rationale: String,
    /// 可点开的依据链接，没有则空
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    /// 该来源给出这条证据花费的时间，用于性能观察
    #[serde(default)]
    pub elapsed_ms: u64,
}

impl Evidence {
    /// 造一条「性质为 `Data`、无链接、耗时为 0」的证据。
    ///
    /// 这是最常用的构造方式：调用方只需要给出「谁、支持什么、多可信、为什么」，
    /// 其余字段先取默认值，需要时再用 `with_*` 链式补上。
    pub fn new(
        provider: impl Into<String>,
        provider_label: impl Into<String>,
        supports: Option<SideRequirement>,
        confidence: Confidence,
        rationale: impl Into<String>,
    ) -> Self {
        Self {
            provider: provider.into(),
            kind: EvidenceKind::Data,
            provider_label: provider_label.into(),
            supports,
            confidence,
            scope: EvidenceScope::Unspecified,
            rationale: rationale.into(),
            reference: None,
            elapsed_ms: 0,
        }
    }

    /// 标明这条证据的性质。
    ///
    /// 重试判定与错误统计都读这个字段，不再去匹配 `rationale` 的中文文案。
    #[must_use]
    pub fn with_kind(mut self, kind: EvidenceKind) -> Self {
        self.kind = kind;
        self
    }

    /// 标记声明覆盖完整归档，而不是仅覆盖其中一个模组。
    #[must_use]
    pub fn with_archive_scope(mut self) -> Self {
        self.scope = EvidenceScope::Archive;
        self
    }

    /// 附上可点开的依据链接（如来源页面 URL），让用户能自己核对。
    #[must_use]
    pub fn with_reference(mut self, url: impl Into<String>) -> Self {
        self.reference = Some(url.into());
        self
    }

    /// 记下这条来源本次花费的时间（毫秒），用于性能观察与主证据挑选。
    #[must_use]
    pub fn with_elapsed(mut self, ms: u64) -> Self {
        self.elapsed_ms = ms;
        self
    }
}

/// 裁决结果：最终分类以及支撑、冲突、无结论证据。
///
/// 存在无法裁决的冲突时，结论为待确认，冲突双方的有效证据保留在冲突列表。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Verdict {
    /// 最终分类结论
    pub requirement: SideRequirement,
    /// 直接支撑最终结论的证据
    pub supporting: Vec<Evidence>,
    /// 已定论时为反对结论的证据；待确认且存在冲突时保留双方有效证据
    pub dissenting: Vec<Evidence>,
    /// 不指向具体分类或仅供提示的证据
    pub inconclusive: Vec<Evidence>,
}

impl Verdict {
    /// 是否有来源之间互相矛盾。
    ///
    /// 界面上会给这种行加标记——矛盾比单纯的待确认更值得人看一眼。
    pub fn is_contested(&self) -> bool {
        !self.dissenting.is_empty()
    }

    /// 最可信的那条支撑证据，用于在列表里显示主要理由。
    pub fn primary_evidence(&self) -> Option<&Evidence> {
        self.supporting
            .iter()
            .max_by_key(|e| (e.confidence, std::cmp::Reverse(e.elapsed_ms)))
    }
}

/// 一个 jar 的完整档案。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModProfile {
    /// 稳定标识，由文件路径派生，用于界面里选中/操作时定位
    pub id: String,
    /// jar 的文件名（含扩展名）
    pub file_name: String,
    /// jar 的完整磁盘路径。只读：程序从不修改原 mods 目录
    pub file_path: String,
    /// 文件字节数，用于界面展示与「大文件」提示
    pub file_size: u64,
    /// 完整文件 SHA-256；旧扫描没有摘要时为 None。
    #[serde(default)]
    pub file_sha256: Option<String>,

    /// 判定出的加载器。读不出元数据时可能是 `Unknown`
    pub loader: Loader,
    /// 元数据来自哪个文件；`None` 表示只用文件名做了降级
    pub metadata_origin: Option<String>,
    /// 是否真的读到了可解析的描述符。
    ///
    /// **为什么不能只看 `readable`**：`readable` 只说明 zip 能打开。
    /// 「能打开但里面没有可识别的描述符」与「读到了描述符但什么都没声明」
    /// 在数据模型上完全不可区分——两者的 `mod_id`、`loader`、依赖列表
    /// 都会回退成同一组默认值（文件名、Unknown、空）。
    ///
    /// 后果很具体：只看结论时两者一模一样，于是「我什么都没找到」会被
    /// 当成「我找到了，但里面什么都没写」。判定链、界面提示、远程查询
    /// 的优先级排序都需要这个区分。
    ///
    /// 由 `metadata_origin.is_some()` 推导，不需要额外解析。
    #[serde(default)]
    pub descriptor_read: bool,
    /// 读元数据过程中遇到的问题（解压超限、条目损坏、降级为文件名推断等）。
    ///
    /// 刻意保留而不是丢掉：这些是「为什么这一条被判成这样」的现场证据。
    /// 全部为空表示读取过程干净。
    #[serde(default)]
    pub warnings: Vec<String>,

    /// 元数据声明的模组 ID，如 `jei`、`create`
    pub mod_id: String,
    /// 展示用的模组名，优先取元数据，取不到时由文件名推断
    pub display_name: String,
    /// 元数据里的一句话简介，可能为空
    pub description: String,
    /// 元数据声明的版本号，没有则空
    pub version: String,

    /// 元数据里声明的环境字段原文，原样保留便于排查
    pub declared_environment: Option<String>,
    /// 元数据里的入口点名称
    pub entrypoints: Vec<String>,
    /// Forge 系依赖块里出现的 side 声明，去重后的原文
    pub dependency_sides: Vec<String>,
    /// 本模组声明的依赖 ID 列表，供**依赖救援**使用。
    ///
    /// 不含平台依赖（`forge` / `neoforge` / `minecraft`）——那几条不是模组。
    /// 软依赖也收：多救一个的代价远小于漏装。
    ///
    /// `#[serde(default)]`：老存档（`last-result.json`）里没有这个字段，
    /// 缺省成空表即可，救援自然不触发。
    #[serde(default)]
    pub depends_on: Vec<String>,
    /// 保留原生版本要求与关系的依赖详情；旧扫描缺省为空，不改变依赖救援。
    #[serde(default)]
    pub dependency_details: Vec<crate::dependency::DependencyDetail>,
    /// 同一归档内明确声明的其他模组；旧扫描缺省为空。
    #[serde(default)]
    pub bundled_mods: Vec<crate::dependency::BundledMod>,
    /// 本模组对外提供的别名。
    ///
    /// Fabric 生态里 `fabric-api` 会声明 `provides: ["fabric"]`，别的模组写
    /// `depends: {"fabric": "*"}`。救援匹配必须看 `{mod_id} ∪ provides`，
    /// 只比 ID 会把 Fabric API 剔出服务端——**包能装、起不来**。
    #[serde(default)]
    pub provides: Vec<String>,

    /// jar 内任意路径的嵌套 JAR 数量。
    ///
    /// 只计数不展开：嵌套模组随宿主 jar 一起复制，不需要单独判定。
    /// 但「此 jar 还包着 3 个模组」是用户该知道的事实——它会解释
    /// 为什么某些依赖在 `mods/` 目录里找不到对应文件。
    #[serde(default)]
    pub nested_jars: usize,

    /// jar 是否可正常读取；损坏的 jar 不进入判定
    pub readable: bool,
    /// 不可读的原因
    pub read_error: Option<String>,

    /// 这个结论是否来自用户的手动改判
    ///
    /// 界面和报告都要能区分「程序判的」和「人定的」——
    /// 用户过几周回来看到自己改过的地方，需要知道那是自己改的。
    #[serde(default)]
    pub overridden: bool,

    /// 这个 jar 的最终裁决结果（含支撑/反证/无结论三类证据）
    pub verdict: Verdict,
}

impl ModProfile {
    /// 这个 jar 是否因为读不出来而无法判定。
    pub fn is_damaged(&self) -> bool {
        !self.readable
    }
}

/// 扫描阶段：一次任务当前走到哪一步。
///
/// 用于前端展示进度。数值是粗粒度的，不需要精确到毫秒。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum ScanStage {
    /// 正在准备本轮扫描所需的文件身份和缓存。
    Preparing,
    /// 正在枚举目录下的 jar
    Enumerating {
        /// 目前已发现的 jar 数量
        found: usize,
    },
    /// 正在读取元数据
    ReadingMetadata {
        /// 已处理完的条目数
        done: usize,
        /// 本次要处理的条目总数
        total: usize,
        /// 当前正在读的文件名，用于界面上滚动显示
        current: String,
    },
    /// 正在进行本地判定
    LocalVerdict {
        /// 已判定的条目数
        done: usize,
        /// 要判定的条目总数
        total: usize,
    },
    /// 正在向某个远程来源查询
    QueryingSource {
        /// 当前查询的来源显示名，如「Modrinth」
        provider_label: String,
        /// 已查询完的条目数
        done: usize,
        /// 要查询的条目总数
        total: usize,
    },
    /// 首轮联网：该 JAR 的全部来源均已返回或结束。
    OnlineProgress {
        /// 已结算全部来源的 JAR 数。
        done: usize,
        /// 参加首轮联网的 JAR 总数。
        total: usize,
    },
    /// 单个模组查询失败，正在重试
    Retrying {
        /// 当前是第几次尝试（从 1 开始）
        attempt: u32,
        /// 最多尝试的次数
        max: u32,
        /// 正在重试的模组名，让用户知道卡在谁身上
        current: String,
    },
    /// 复筛：只重跑待确认的那些
    Rechecking {
        /// 已复筛的条目数
        done: usize,
        /// 待复筛的条目总数
        total: usize,
    },
    /// 分类器结束（也可能是取消），不表示已经完成命令层核验和保存。
    Finished {
        /// 本次扫描实际读取的条目数。
        total: usize,
    },
    /// 未取消时，命令层正核验身份并保存本轮分类结果。
    Finalizing {
        /// 本次实际处理的条目数；局部复筛不包含旧档案。
        total: usize,
    },
    /// 正在自动复制已提交的分类结果，此阶段不再接受扫描取消。
    CopyingOutput,
}

/// 任务结束后的汇总，用于概览页的指标卡。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ScanSummary {
    /// 本次扫描的条目总数
    pub total: usize,
    /// 判为「两端都需要」的条目数
    pub both_sides: usize,
    /// 判为「仅客户端」的条目数
    pub display_only: usize,
    /// 有明确证据表明服务端可选的条目数
    #[serde(default)]
    pub server_optional: usize,
    /// 仍为「待确认」的条目数
    pub unresolved: usize,
    /// 有来源互相矛盾的条目数
    pub contested: usize,
    /// 读不出来的 jar 数
    pub damaged: usize,
    /// 完成时间，毫秒
    pub elapsed_ms: u64,
}

impl ScanSummary {
    /// 按一组档案统计出分类计数与异常计数。
    ///
    /// `elapsed_ms` 由调用方给，因为「这一趟花了多久」只有编排层知道——
    /// 核心层只看得到结果，读不到时钟。
    pub fn tally(profiles: &[ModProfile], elapsed_ms: u64) -> Self {
        let mut s = ScanSummary {
            total: profiles.len(),
            elapsed_ms,
            ..Default::default()
        };
        for p in profiles {
            if p.is_damaged() {
                s.damaged += 1;
            }
            if p.verdict.is_contested() {
                s.contested += 1;
            }
            match p.verdict.requirement {
                SideRequirement::BothSides => s.both_sides += 1,
                SideRequirement::DisplayOnly => s.display_only += 1,
                SideRequirement::ServerOptional => s.server_optional += 1,
                SideRequirement::Unresolved => s.unresolved += 1,
            }
        }
        s
    }
}

/// 把分类聚合结论映射成可读的一行说明，供报告与导出使用。
pub fn describe_verdict(v: &Verdict) -> String {
    match v.primary_evidence() {
        Some(e) => format!("{}（{}）", e.rationale, e.provider_label),
        None if v.requirement == SideRequirement::Unresolved => "所有来源都没有给出可用结论".into(),
        None => v.requirement.label().into(),
    }
}
