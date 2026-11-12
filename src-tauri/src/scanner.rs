//! 扫描引擎：把读 jar、本地判定、远程查询、证据裁决串起来。
//!
//! 这是整个程序唯一的编排点。UI 层只调用这里，不自己拼流程；
//! 数据源只产出证据，不决定结论。职责边界清楚，任何一环都能单独替换。
//!
//! 四个设计要点：
//!
//! **逐条推送**。每判定完一个模组就通过 `ProgressFn` 之外的 `RowFn`
//! 推出去，界面可以逐行填充。用户不必等几百个模组全部跑完才看到第一个结果。
//!
//! **读元数据并行、推送有序**。读 jar（open + 解 zip + 解压 + 解析）是纯阻塞
//! 活，几百个模组时是扫描里最长的一段本地等待。这里按批并行读，**但推送严格
//! 按原始下标顺序**：并行只压缩「等」的时间，不改变界面上看到的顺序，
//! 也不改变任何一条结果的内容。详见 [`Scanner::read_all`]。
//!
//! **并发受控**。远程查询按 `concurrency` 有界滚动调度，完成即补位。
//! 实测麦块接口在 16 并发时单请求要 2.8 秒，串行只要 0.1–0.9 秒，
//! 说明服务端有总吞吐上限——并发不是越高越好。
//!
//! **失败重试**。单个模组查询失败按配置重试，退避带随机抖动，仍失败就
//! 归入待确认并记录原因，不中断整批扫描。

use std::hash::BuildHasher;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rayon::prelude::*;
use triage_archive::{Probe, default_probes, read_jar};
use triage_core::{
    Confidence, Evidence, ModProfile, ScanStage, ScanSummary, SideRequirement, Verdict, adjudicate,
    evaluate, needs_recheck, rules::RuleSet,
};
use triage_net::HttpClient;
use triage_sources::{
    CurseForgeSource, McModSource, MinekuaiSource, ModrinthSource, RemoteSource, timed,
};

/// 扫描参数。
pub struct ScanRequest {
    /// 要扫描的 mods 目录
    pub directory: PathBuf,
    /// 启用的来源，按顺序
    pub source_ids: Vec<String>,
    pub rules: RuleSet,
    /// 内置客户端模组名单。`None` 表示不启用。
    ///
    /// 名单只产出 Hint 证据并落进 `inconclusive`，**不参与裁决**——
    /// 它按名字匹配，误伤风险真实存在，不该替用户下结论。
    pub client_list: Option<crate::clientlist::ClientModList>,
    /// 是否对未定条目做二次筛查
    pub recheck: bool,

    /// 只扫这些文件名（`None` 表示全量）。
    ///
    /// 用于「仅重扫待确认」：用户只想把上次没定论的那十几个 jar 再跑一遍，
    /// 而不是把几百个重头读一遍元数据。筛选发生在**枚举 jar 之后**，
    /// 因此不另起一条扫描流水线——判断、查询、复筛、汇总全都走同一条路径。
    ///
    /// 文件名比对忽略大小写（Windows 习惯），且不在名单里的文件直接跳过。
    pub only_files: Option<Vec<String>>,

    /// 远程查询并发上限
    pub concurrency: usize,
    /// 单个模组失败重试次数
    pub retries: u32,
    /// 用户手动改判的覆写表：(模组 ID, 结论)
    pub overrides: Vec<(String, SideRequirement)>,
}

/// 阶段进度回调。
pub type ProgressFn = Arc<dyn Fn(ScanStage) + Send + Sync>;

/// 单条结果就绪回调。
///
/// 参数：序号、总数、档案。用于界面逐行填充。
pub type RowFn = Arc<dyn Fn(usize, usize, ModProfile) + Send + Sync>;

/// 取消检查回调。返回 true 表示应当尽快停止。
pub type CancelFn = Arc<dyn Fn() -> bool + Send + Sync>;

/// 整轮扫描共享的不可用来源，首轮与复筛共同维护。
pub type BlockedSources = Arc<std::sync::Mutex<std::collections::HashSet<&'static str>>>;

/// 分类过程日志回调：把「这一步为什么这么判」交给上层记录。
///
/// 参数依次是：级别、分类、模组 ID、文件名、数据源、说明。
///
/// 用回调而不是让扫描器直接持有日志对象，是为了让扫描器不关心日志存在哪、
/// 是否开启、怎么导出；它只负责在关键时刻说一句。测试也能注入一个只记账的
/// 假回调，不必真的建日志文件。
pub type LogFn = Arc<
    dyn Fn(
            crate::classify_log::LogLevel,
            crate::classify_log::LogCategory,
            &str,
            &str,
            &str,
            String,
        ) + Send
        + Sync,
>;

/// 扫描结果。
pub struct ScanOutcome {
    pub profiles: Vec<ModProfile>,
    pub summary: ScanSummary,
    pub cancelled: bool,
}

/// 扫描器。
pub struct Scanner {
    http: HttpClient,
    probes: Vec<Box<dyn Probe>>,
    /// 测试用：绕过 `build_sources` 直接注入来源。
    ///
    /// 产品路径永远是 `None`，来源由 `source_ids` 决定。存在的唯一理由是
    /// 「取消后不进入复筛」这条行为**没法在真实来源上验证**——真来源要联网，
    /// 测试既不能依赖网络，也不该替用户去敲真实站点。注入一个记账用的假来源，
    /// 就能精确断言「复筛到底有没有发生」。
    source_override: Option<Vec<Arc<dyn RemoteSource>>>,

    /// 测试用：复筛被真正**进入**了几次。
    ///
    /// 为什么要单独计数：`recheck()` 的第一条就是「取消就 break」，
    /// 所以「被取消时进入复筛」在**网络请求**层面没有可观测差异——
    /// 进入了也会立刻退出。但「该不该进入」本身是一个明确的不变量：
    /// 用户点了停止之后，程序不该再走复筛的准备工作（算待确认名单、
    /// 重建来源对象）。这个计数器让那个不变量可以断言。
    #[cfg(test)]
    recheck_entries: Arc<std::sync::atomic::AtomicUsize>,
}

/// 查询阶段共享的回调与整轮来源状态。
#[derive(Clone, Copy)]
struct QueryContext<'a> {
    blocked: &'a BlockedSources,
    progress: &'a ProgressFn,
    on_row: &'a RowFn,
    cancel: &'a CancelFn,
    log: &'a LogFn,
}

/// 一次复筛所需的全部输入。
///
/// 单独成结构体不是为了「少几个参数」，而是因为这个函数有 9 项输入，
/// 其中三个回调的类型在签名里看不出区别（都是 `&Arc<dyn Fn..>`）。
/// 平铺传参时把 `progress` 和 `on_row` 写反，编译器一点意见都没有，
/// 表现为「界面不刷新」这种极难定位的症状。具名字段把这类错误挡在源头。
pub struct RecheckRequest<'a> {
    /// 全部档案（按 `targets` 里的下标就地改写）
    pub profiles: &'a mut [ModProfile],
    /// 要复筛的下标
    pub targets: &'a [usize],
    /// 本轮参与查询的来源
    pub sources: &'a [Arc<dyn RemoteSource>],
    /// 阶段进度回调
    pub progress: &'a ProgressFn,
    /// 单条结果回调
    pub on_row: &'a RowFn,
    /// 取消检查
    pub cancel: &'a CancelFn,
    /// 整轮扫描共享的来源阻断集合
    pub blocked: BlockedSources,
    /// 单条失败重试次数
    pub retries: u32,
    /// 在途并发上限，与首轮同一个值
    pub concurrency: usize,
    /// 分类过程日志
    pub log: &'a LogFn,
}

impl Scanner {
    pub fn new(http: HttpClient) -> Self {
        Self {
            http,
            probes: default_probes(),
            source_override: None,
            #[cfg(test)]
            recheck_entries: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        }
    }

    /// 用指定的来源替换 `build_sources` 的结果。
    ///
    /// **只给测试用**：产品代码一律走 `source_ids`，否则「用户关掉某个来源」
    /// 这条约束就会在某个不经意的分支里被绕过。
    #[cfg(test)]
    fn with_sources(mut self, sources: Vec<Arc<dyn RemoteSource>>) -> Self {
        self.source_override = Some(sources);
        self
    }

    /// 复筛被真正进入过几次。只给测试用。
    #[cfg(test)]
    fn recheck_entries(&self) -> usize {
        self.recheck_entries
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    /// 取本轮要用的来源列表。
    ///
    /// 有测试注入就用注入的（包在 `Arc` 里只读共享）；
    /// 否则按 `source_ids` 现建。两条路径都只产出「来源列表」，
    /// 下游的查询与复筛逻辑完全一致。
    fn sources_for(&self, ids: &[String]) -> Vec<Arc<dyn RemoteSource>> {
        self.source_override
            .clone()
            .unwrap_or_else(|| Self::build_sources(ids))
    }

    /// 创建数据源实例。未知 id 被忽略，不报错——
    /// 配置文件里可能残留已删除的来源名。
    fn build_sources(ids: &[String]) -> Vec<Arc<dyn RemoteSource>> {
        ids.iter()
            .filter_map(|id| -> Option<Arc<dyn RemoteSource>> {
                match id.as_str() {
                    "modrinth" => Some(Arc::new(ModrinthSource::default())),
                    "minekuai" => Some(Arc::new(MinekuaiSource)),
                    "mcmod" => Some(Arc::new(McModSource)),
                    "curseforge" => Some(Arc::new(CurseForgeSource)),
                    _ => {
                        tracing::warn!(source = %id, "未知的数据源，已忽略");
                        None
                    }
                }
            })
            .collect()
    }

    /// 执行一次完整扫描。
    pub async fn run(
        &self,
        req: ScanRequest,
        progress: ProgressFn,
        on_row: RowFn,
        cancel: CancelFn,
        log: LogFn,
    ) -> Result<ScanOutcome, ScanError> {
        let started = Instant::now();

        if !req.directory.is_dir() {
            return Err(ScanError::NotADirectory(
                req.directory.display().to_string(),
            ));
        }

        // ── 1. 枚举 jar ──
        let all_jars = enumerate_jars(&req.directory)?;
        let jars = filter_jars(all_jars, req.only_files.as_deref());
        progress(ScanStage::Enumerating { found: jars.len() });
        log(
            crate::classify_log::LogLevel::Info,
            crate::classify_log::LogCategory::Scan,
            "",
            "",
            "",
            if req.only_files.is_some() {
                format!("开始局部重扫：本轮只处理 {} 个 jar", jars.len())
            } else {
                format!("开始扫描：目录共 {} 个 jar", jars.len())
            },
        );

        let total = jars.len();
        let mut profiles: Vec<ModProfile> = Vec::with_capacity(total);

        // ── 2. 分批并行读元数据、按序推送 ──
        //
        // 读 jar 是本工具最慢的**本地**环节：每个文件都要 open + 定位 central
        // directory + 解压元数据 + 解析 JSON/TOML。机械硬盘上单项几十毫秒，
        // 几百个模组串行读就是十几秒，而这十几秒里界面只能一行行慢慢填。
        //
        // 这里按批并行读、**串行按原下标推送**。这样做的两个理由：
        //
        // 1. 并行只压缩「等 IO」的时间，不改变任何一条结果的内容，也不改变
        //    界面上的行顺序——`on_row` 的 `index` 仍然是原始下标，前端按下标
        //    落位（见 store 的 `live[p.index] = ...`）。
        // 2. 推送必须留在调用方线程里串行做：`on_row` 会发 Tauri 事件，
        //    并发发事件会让前端收到乱序的 `index`，而前端依赖「下标递增」这个
        //    前提。串行推送把顺序保证留在唯一的地方。
        //
        // ⚠ 不用 `tokio::spawn` 做这件事：读 jar 是纯阻塞调用，塞进异步任务
        // 会占住运行时线程，把同时在跑的远程查询一起卡住。rayon 有自己的线程池，
        // 与 tokio 互不干扰。
        let mut cancelled_midway = false;

        for start in batch_starts(total) {
            if cancel() {
                cancelled_midway = true;
                break;
            }

            let end = (start + READ_BATCH).min(total);
            let chunk = &jars[start..end];

            // 并行读这一段。`collect` 保证返回顺序与输入顺序一致；
            // 元素为 `None` 表示这一项读到一半时用户点了停止。
            let batch: Vec<Option<ModProfile>> = chunk
                .par_iter()
                .map(|path| {
                    if cancel() {
                        return None;
                    }
                    Some(read_one_with(
                        path,
                        &self.probes,
                        &req.rules,
                        req.client_list.as_ref(),
                    ))
                })
                .collect();

            for (offset, item) in batch.into_iter().enumerate() {
                let Some(mut profile) = item else {
                    // 取消是从这一刻起永久为真，后面不可能再有 `Some`，
                    // 所以遇到第一个 `None` 就收工，不必继续看。
                    cancelled_midway = true;
                    break;
                };

                let idx = start + offset;

                // 覆写表优先于任何自动判定：用户的判断永远赢
                apply_override(&mut profile, &req.overrides);

                progress(ScanStage::ReadingMetadata {
                    done: idx,
                    total,
                    current: profile.file_name.clone(),
                });

                // 逐条推送，而不是等全部读完再推。
                //
                // 即使并行读，推送也保持「读到一个推一个」的节奏：一批读完立刻
                // 把这一批按序推完，界面看到的是连续填充而不是最后一次性刷出。
                on_row(idx, total, profile.clone());

                // 读取结果是排查的第一现场：读不出来、或读到了但没描述符，
                // 后续所有来源都只能靠文件名猜，必须让人一眼看到。
                if !profile.readable {
                    log(
                        crate::classify_log::LogLevel::Error,
                        crate::classify_log::LogCategory::Read,
                        &profile.mod_id,
                        &profile.file_name,
                        "",
                        profile
                            .read_error
                            .clone()
                            .unwrap_or_else(|| "jar 无法读取".to_string()),
                    );
                } else if !profile.descriptor_read {
                    log(
                        crate::classify_log::LogLevel::Warn,
                        crate::classify_log::LogCategory::Read,
                        &profile.mod_id,
                        &profile.file_name,
                        "",
                        "没有读到可解析的描述符，名称只能由文件名推断".to_string(),
                    );
                } else {
                    log(
                        crate::classify_log::LogLevel::Info,
                        crate::classify_log::LogCategory::Read,
                        &profile.mod_id,
                        &profile.file_name,
                        "",
                        format!(
                            "读取到描述符 {}，加载器 {}",
                            profile.metadata_origin.as_deref().unwrap_or("未知"),
                            profile.loader.label()
                        ),
                    );
                }

                // 本地判定与查询词一起记：查询词是「搜不到」的第一嫌疑，
                // 数量为 0 说明这条根本不会被发出去问。
                let queries = triage_core::text::query_candidates(
                    &profile.display_name,
                    &profile.mod_id,
                    &profile.file_name,
                    &[],
                );
                log(
                    crate::classify_log::LogLevel::Info,
                    crate::classify_log::LogCategory::Local,
                    &profile.mod_id,
                    &profile.file_name,
                    "",
                    format!(
                        "本地判定为「{}」；准备发送的查询词 {} 个：{}",
                        profile.verdict.requirement.label(),
                        queries.len(),
                        if queries.is_empty() {
                            "（无）".to_string()
                        } else {
                            queries.join(" / ")
                        }
                    ),
                );

                profiles.push(profile);
            }

            if cancelled_midway {
                break;
            }
        }

        let blocked = BlockedSources::default();

        // ── 3. 远程查询：只查本地没定论的 ──
        //
        // **这里必须重新读一次取消状态**。曾经在进入首轮查询之前读一次、
        // 存进 `cancelled_now`，然后复筛判断继续用那个值：用户在首轮几百个
        // 模组的联网查询中途点「停止」，首轮确实停了，但复筛判断仍按
        // 「没取消」继续联网——按钮点了、程序还在发请求，最伤信任的一种表现。
        // 每进入下一个联网环节都重新读，不缓存。
        if !cancel() {
            let sources = self.sources_for(&req.source_ids);
            if !sources.is_empty() {
                self.query_pending(
                    &mut profiles,
                    &sources,
                    &req,
                    QueryContext {
                        blocked: &blocked,
                        progress: &progress,
                        on_row: &on_row,
                        cancel: &cancel,
                        log: &log,
                    },
                )
                .await;
            }
        }

        // ── 4. 复筛：只重跑仍待确认的 ──
        //
        // 复筛用**同一批已启用来源**再试一轮，不放宽来源范围。
        //
        // 这一点必须说清楚：用户关掉某个来源就是明确表示「别去访问它」。
        // 任何形式的「复筛时顺手多查几个站」都是在违背用户意愿。
        // 复筛的价值不在扩大范围，而在于：首轮有些查询是网络抖动失败的，
        // 或者用第一个查询词没命中，换个查询词能命中。
        //
        // 取消状态在这里**重新读**，理由见上一段。`recheck` 内部每个来源前
        // 还有第二重检查，两层都保留——用户点停止之后，最坏也只再多发一次请求。
        if cancel() {
            tracing::info!("扫描已取消，跳过复筛");
        } else if req.recheck {
            let pending: Vec<usize> = profiles
                .iter()
                .enumerate()
                .filter(|(_, p)| !p.is_damaged() && !p.overridden && needs_recheck(&p.verdict))
                .map(|(i, _)| i)
                .collect();

            if !pending.is_empty() {
                let recheck_sources = self.sources_for(&req.source_ids);
                if !recheck_sources.is_empty() {
                    #[cfg(test)]
                    self.recheck_entries
                        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);

                    self.recheck(RecheckRequest {
                        profiles: &mut profiles,
                        targets: &pending,
                        sources: &recheck_sources,
                        progress: &progress,
                        on_row: &on_row,
                        cancel: &cancel,
                        blocked: Arc::clone(&blocked),
                        retries: req.retries,
                        concurrency: req.concurrency,
                        log: &log,
                    })
                    .await;
                }
            }
        }

        // ── 5. 依赖救援：把「被服务端模组依赖、却被判成仅客户端」的捞回来 ──
        //
        // ⚠ **必须排在远程查询与复筛之后。** 这一点是硬要求，不是偏好：
        //
        // 救援的输入是「此刻谁被判成两端都需要」这个集合。复筛会把一些
        // 「首轮查不到」的条目**升级成两端都需要**——若救援跑在复筛之前，
        // 那个升级出来的模组根本没进 `kept`，它依赖的库就不会被救回。
        // 具体推演（三模组）：
        //
        //   ① 本地读：A(待确认)、B(flywheel,仅客户端)、C(jei,仅客户端)
        //   ② 首轮远程：只查 A，没给结论 → A 仍是待确认
        //   ③ 救援（若在此处跑）：kept = 空集 → 直接返回，flywheel 救不回
        //   ④ 复筛：A 命中「两端都需要」→ A 变 BothSides
        //   ⑤ 结束：服务端包缺 flywheel，A 装载时 NoClassDefFoundError
        //
        // 这正是这条改动想修的那个静默失败，在「只有复筛才能定论」的模组上
        // 完全没修到。曾经注释写的就是「必须在复筛之后」，而代码排在之前——
        // 注释与实现相反，测试也照不出来（没有覆盖「复筛升级 + 依赖」的组合）。
        //
        // 为什么必须有这一步：一个库模组本地元数据看着像纯客户端
        // （缺入口点、声明 client 环境），但它是某个「两端都需要」模组的
        // 硬依赖。少了它，对方在服务端装载时直接抛 `NoClassDefFoundError`，
        // 服务端起不来——而报告里一个「仅客户端」字样都不会提到这件事。
        //
        // 取消时不救援：用户点了停止就该尽快收尾，而救援本身会改动结论，
        // 半途停下会让结果处于「一部分救了、一部分没救」的中间态。
        if cancel() {
            tracing::info!("扫描已取消，跳过依赖救援");
        } else {
            Self::rescue_dependencies(&mut profiles, &on_row);
        }

        // ── 6. 汇总 ──
        let elapsed_ms = started.elapsed().as_millis() as u64;
        // 取消状态 = 「中途停过」或「此刻仍为真」。
        //
        // 只看 `cancel()` 会漏掉一种情形：用户在最后一批读完之后、汇总之前
        // 点的停止——那时循环已经正常结束，`cancel()` 可能是 true，也可能因为
        // 后续逻辑重置而变回 false。`cancelled_midway` 把「确实中途停过」
        // 这件事钉死，不再依赖时序。
        let cancelled = cancelled_midway || cancel();
        progress(ScanStage::Finished {
            total: profiles.len(),
        });

        let summary = ScanSummary::tally(&profiles, elapsed_ms);
        Ok(ScanOutcome {
            profiles,
            summary,
            cancelled,
        })
    }

    /// 依赖救援：把「被服务端模组依赖、却被判成不需要服务端」的捞回来。
    ///
    /// ## 为什么这一步不能省
    ///
    /// 一个库模组本地元数据看着像纯客户端（缺入口点、声明 client 环境），
    /// 但它是某个「两端都需要」模组的硬依赖。少了它，对方在服务端装载时
    /// 直接抛 `NoClassDefFoundError`，服务端起不来——而报告里一个
    /// 「仅客户端」字样都不会提到这件事。
    ///
    /// ## 三条纪律
    ///
    /// 1. **只往服务端捞，从不往客户端推**。救援把结论改成 `BothSides`，
    ///    绝不会改成 `DisplayOnly`。多装一个的代价是几百 KB，漏装一个的
    ///    代价是开不了服——方向不对称。
    /// 2. **循环到不动点**。救回 A 之后才发现 A 依赖 B，B 依赖 C，
    ///    所以交给 [`triage_core::rescue_dependents`] 迭代，单趟会漏链。
    /// 3. **用户改判过的不动**。改判是明确的人工决定，救援不该覆盖它。
    ///    但它们仍要参与「谁依赖谁」的图——否则一个改判过的模组
    ///    所依赖的库永远救不回来。
    ///
    /// 救回的条目会把证据追加进 `verdict.supporting`，界面上能展开看到
    /// 「因为 X 依赖它」这句话，而不是莫名其妙从「仅客户端」变成「两端都需要」。
    ///
    /// 不需要 `self`：这是一段纯编排，不碰 HTTP 客户端也不碰探测器。
    pub(crate) fn rescue_dependencies(profiles: &mut [ModProfile], on_row: &RowFn) {
        use triage_core::rescue::{RescueCandidate, rescue_dependents};

        if profiles.is_empty() {
            return;
        }

        // 保留资格属于档案本身；别名和重复主身份都不能把资格转给另一条档案。
        let kept: Vec<usize> = profiles
            .iter()
            .enumerate()
            .filter_map(|(index, p)| {
                (p.verdict.requirement == SideRequirement::BothSides).then_some(index)
            })
            .collect();

        if kept.is_empty() {
            // 一个服务端模组都没有，无从谈起「谁依赖谁」
            return;
        }

        // 候选：所有能参与匹配的条目（含已保留的那些——救援需要读它们的
        // `depends_on` 才能展开依赖图）
        let candidates: Vec<RescueCandidate> = profiles
            .iter()
            .map(|p| {
                // 明确的人工排除不参与自动救援，也不能间接传播它自己的依赖。
                if p.overridden && p.verdict.requirement != SideRequirement::BothSides {
                    return RescueCandidate::default();
                }
                let mut identities = vec![p.mod_id.clone()];
                identities.extend(p.provides.iter().cloned());
                identities.retain(|id| !id.trim().is_empty());
                RescueCandidate {
                    identities,
                    display_name: if p.display_name.is_empty() {
                        p.file_name.clone()
                    } else {
                        p.display_name.clone()
                    },
                    depends_on: p.depends_on.clone(),
                }
            })
            .collect();

        let outcome = rescue_dependents(&kept, &candidates);
        if outcome.rescued.is_empty() {
            return;
        }

        tracing::info!(
            rescued = outcome.rescued.len(),
            "依赖救援：把被依赖的库模组保留进服务端"
        );

        // 核心返回原候选下标与对应证据；按档案查表，重复主身份也不会串用依据。
        let mut evidence_by_index: std::collections::HashMap<usize, Evidence> =
            outcome.rescued.into_iter().zip(outcome.evidence).collect();

        let total = profiles.len();
        for (idx, profile) in profiles.iter_mut().enumerate() {
            // 用户改判过的不动：那是明确的人工决定
            if profile.overridden {
                continue;
            }
            if profile.verdict.requirement == SideRequirement::BothSides {
                continue;
            }
            let Some(evidence) = evidence_by_index.remove(&idx) else {
                continue;
            };

            profile.verdict.requirement = SideRequirement::BothSides;
            profile.verdict.supporting.push(evidence);
            profile
                .verdict
                .supporting
                .sort_by_key(|e| std::cmp::Reverse(e.confidence));

            // 逐行推送更新后的档案，界面不必等整轮结束才看到变化
            on_row(idx, total, profile.clone());
        }
    }

    /// 首轮与复筛共用有界滚动调度；单个慢任务不占住其它空闲通道。
    async fn query_pending(
        &self,
        profiles: &mut [ModProfile],
        sources: &[Arc<dyn RemoteSource>],
        req: &ScanRequest,
        context: QueryContext<'_>,
    ) {
        let QueryContext {
            blocked,
            progress,
            on_row,
            cancel,
            log,
        } = context;
        let targets: Vec<usize> = profiles
            .iter()
            .enumerate()
            .filter(|(_, profile)| {
                profile.readable
                    && !profile.overridden
                    && profile.verdict.requirement == SideRequirement::Unresolved
            })
            .map(|(index, _)| index)
            .collect();
        self.query_targets(
            RecheckRequest {
                profiles,
                targets: &targets,
                sources,
                progress,
                on_row,
                cancel,
                blocked: Arc::clone(blocked),
                retries: req.retries,
                concurrency: req.concurrency,
                log,
            },
            false,
        )
        .await;
    }

    /// 复筛仅使用调用方明确启用的来源，并沿用本轮来源阻断状态。
    async fn recheck(&self, req: RecheckRequest<'_>) {
        self.query_targets(req, true).await;
    }

    async fn query_targets(&self, req: RecheckRequest<'_>, rechecking: bool) {
        let RecheckRequest {
            profiles,
            targets,
            sources,
            progress,
            on_row,
            cancel,
            blocked,
            retries,
            concurrency,
            log,
        } = req;
        let total = targets.len();
        let total_all = profiles.len();
        let concurrency = concurrency.clamp(1, 32);
        let done = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mut pending = targets.iter().copied();
        let mut tasks = tokio::task::JoinSet::new();
        loop {
            if cancel() {
                tasks.abort_all();
                while tasks.join_next().await.is_some() {}
                break;
            }
            while tasks.len() < concurrency {
                let Some(index) = pending.next() else { break };
                if cancel() {
                    break;
                }
                let query = SourceQuery {
                    profile: profiles[index].clone(),
                    sources: sources.to_vec(),
                    http: self.http.clone(),
                    blocked: Arc::clone(&blocked),
                    done: Arc::clone(&done),
                    progress: Arc::clone(progress),
                    cancel: Arc::clone(cancel),
                    log: Arc::clone(log),
                    retries,
                    total,
                    rechecking,
                };
                tasks.spawn(async move { (index, query.run().await) });
            }
            if tasks.is_empty() {
                break;
            }
            // CancelFn 没有通知句柄；短定时检查可及时中止正在等待网络或退避的任务。
            let joined = tokio::select! {
                joined = tasks.join_next() => joined,
                () = tokio::time::sleep(Duration::from_millis(25)) => continue,
            };
            let Some(joined) = joined else { break };
            let Ok((index, evidence)) = joined else {
                continue;
            };
            let completed = done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
            if rechecking {
                progress(ScanStage::Rechecking {
                    done: completed.min(total),
                    total,
                });
            }
            if evidence.is_empty() {
                continue;
            }
            let mut all = collect_evidence(&profiles[index].verdict);
            all.extend(evidence);
            profiles[index].verdict = adjudicate_scanned(all);
            on_row(index, total_all, profiles[index].clone());
        }
    }
}

/// 一条档案的来源查询上下文；首轮和复筛共用失败处理。
struct SourceQuery {
    profile: ModProfile,
    sources: Vec<Arc<dyn RemoteSource>>,
    http: HttpClient,
    blocked: BlockedSources,
    done: Arc<std::sync::atomic::AtomicUsize>,
    progress: ProgressFn,
    cancel: CancelFn,
    log: LogFn,
    retries: u32,
    total: usize,
    rechecking: bool,
}

impl SourceQuery {
    fn blocked(&self, source: &dyn RemoteSource) -> bool {
        self.blocked
            .lock()
            .is_ok_and(|blocked| blocked.contains(source.id()))
    }

    async fn run(self) -> Vec<Evidence> {
        let mut all = Vec::new();
        for source in &self.sources {
            if (self.cancel)() {
                break;
            }
            if self.blocked(source.as_ref()) {
                continue;
            }
            let done = self
                .done
                .load(std::sync::atomic::Ordering::Relaxed)
                .min(self.total);
            (self.progress)(if self.rechecking {
                ScanStage::Rechecking {
                    done,
                    total: self.total,
                }
            } else {
                ScanStage::QueryingSource {
                    provider_label: source.label().to_string(),
                    done,
                    total: self.total,
                }
            });
            let mut attempt = 0;
            let evidence = loop {
                if (self.cancel)() || self.blocked(source.as_ref()) {
                    break Vec::new();
                }
                let (evidence, _) = timed(source.as_ref(), || async {
                    source.probe(&self.profile, &self.http).await
                })
                .await;
                // 来源级故障先阻断，不能因为同一响应里还有网络错误而再次重试。
                let source_blocking = evidence.iter().any(|item| item.kind.is_source_blocking());
                if source_blocking && let Ok(mut blocked) = self.blocked.lock() {
                    blocked.insert(source.id());
                }
                if source_blocking
                    || !evidence.iter().any(|item| item.kind.is_retryable())
                    || attempt >= self.retries
                    || (self.cancel)()
                {
                    break evidence;
                }
                attempt += 1;
                (self.progress)(ScanStage::Retrying {
                    attempt,
                    max: self.retries,
                    current: self.profile.display_name.clone(),
                });
                let entropy = std::collections::hash_map::RandomState::new().hash_one((
                    &self.profile.id,
                    source.id(),
                    attempt,
                ));
                tokio::time::sleep(retry_delay(attempt, entropy)).await;
            };
            for item in &evidence {
                (self.log)(
                    if item.kind == triage_core::EvidenceKind::Data {
                        crate::classify_log::LogLevel::Info
                    } else {
                        crate::classify_log::LogLevel::Warn
                    },
                    crate::classify_log::LogCategory::Query,
                    &self.profile.mod_id,
                    &self.profile.file_name,
                    source.id(),
                    if self.rechecking {
                        format!("复筛：{}", item.rationale)
                    } else {
                        item.rationale.clone()
                    },
                );
            }
            all.extend(evidence);
        }
        all
    }
}

/// 退避中心为 1 秒、3 秒，随机抖动限制在中心值的正负四分之一内。
fn retry_delay(attempt: u32, entropy: u64) -> Duration {
    let base = if attempt <= 1 { 1_000 } else { 3_000 };
    Duration::from_millis(base * 3 / 4 + entropy % (base / 2 + 1))
}

/// 扫描期的裁决：在通用裁决之上加一层「多模组归档」保护。
///
/// 有些 jar 内部打包了多个模组（`META-INF/jars/` 或多份描述符）。这类文件的
/// 元数据只描述**其中一个**模组，于是「那个模组是仅客户端」会被当成整个文件的
/// 结论——而文件里可能还有一个必须在服务端跑的模组。
///
/// 因此：只要读取阶段标记了 `multipleMods`，且通用裁决给出「仅客户端」，
/// 就降级为**待确认**，并把支撑「仅客户端」的证据移进「查过但没有结论」。
///
/// 为什么只降 `DisplayOnly` 而不动 `BothSides`：多模组归档里只要有一个模组
/// 需要服务端，整体就该留着。而判成「仅客户端」才是会导致漏装的那个方向，
/// 正是铁律「宁可多留，不可漏装」要挡住的情形。
fn adjudicate_scanned(evidence: Vec<Evidence>) -> Verdict {
    let multi = evidence
        .iter()
        .any(|e| e.provider == "multi-mod-archive" && e.supports.is_none());
    let verdict = adjudicate(evidence);

    if !multi || verdict.requirement != SideRequirement::DisplayOnly {
        return verdict;
    }

    // 降级：结论改为待确认，把原先支撑「仅客户端」的证据改记为「无结论」。
    let mut inconclusive = verdict.inconclusive;
    inconclusive.extend(verdict.supporting.into_iter().map(|mut e| {
        // 保留原有可信度说明，但明确它不足以定死整个归档
        e.rationale = format!("（多模组文件，不足以定论）{}", e.rationale);
        e.supports = None;
        e
    }));
    inconclusive.extend(verdict.dissenting);

    Verdict {
        requirement: SideRequirement::Unresolved,
        supporting: Vec::new(),
        dissenting: Vec::new(),
        inconclusive,
    }
}

/// 应用用户改判。
///
/// 覆写命中时把结论换成用户的，并清掉自动证据——
/// 保留自动证据会造成「结论是用户的但依据是程序找的」这种混淆。
fn apply_override(profile: &mut ModProfile, overrides: &[(String, SideRequirement)]) {
    if profile.mod_id.is_empty() {
        return;
    }

    let Some((_, requirement)) = overrides.iter().find(|(id, _)| id == &profile.mod_id) else {
        return;
    };

    profile.overridden = true;
    profile.verdict = Verdict {
        requirement: *requirement,
        supporting: vec![Evidence::new(
            "manual",
            "手动判定",
            Some(*requirement),
            Confidence::Certain,
            "你在待确认列表里为这个模组指定了分类",
        )],
        dissenting: Vec::new(),
        inconclusive: Vec::new(),
    };
}

/// 一批并行读多少个 jar。
///
/// 为什么是 32 而不是「几百个一起」：读 jar 会同时占用磁盘句柄与 rayon 线程。
/// 一次把几百个文件全丢进线程池，在机械硬盘上会把磁头来回拽（吞吐反而下降），
/// 而且用户点「停止」后要等一整批读完才能响应。32 在两类盘上都是「足够喂满
/// 线程池、又能在几十毫秒内响应取消」的量级。
const READ_BATCH: usize = 32;

/// 把总数切成批次起点。空输入返回空迭代器（不能返回 `0..1`，那会读越界）。
fn batch_starts(total: usize) -> impl Iterator<Item = usize> {
    (0..total).step_by(READ_BATCH)
}

/// 读一个 jar 并跑本地判定。
///
/// 写成自由函数而不是 `Scanner` 的方法：并行读时线程池里只有 `probes` 与
/// `rules` 两个共享引用，拿不到（也不需要）整个 `Scanner`——它身上的
/// `HttpClient` 与这一步无关，把入参收窄能让并行调用不需要额外的 `Sync` 约束。
fn read_one_with(
    path: &Path,
    probes: &[Box<dyn Probe>],
    rules: &RuleSet,
    client_list: Option<&crate::clientlist::ClientModList>,
) -> ModProfile {
    let id = id_for_path(path);
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_string();
    let file_size = std::fs::metadata(path).map_or(0, |m| m.len());

    match read_jar(path, probes) {
        Ok(parsed) => {
            // ⚠ 必须先取出 `parsed.warnings`：`parsed.metadata` 被移动之后
            // 整个 `parsed` 就不能再用了。历史上这里只取了 metadata，
            // 于是「未找到可用的元数据文件，改用文件名推断」这条关键信息
            // 被静默丢掉，导致「读不到」与「读到了但没声明」无法区分。
            let triage_archive::ParsedJar {
                metadata: meta,
                warnings: read_warnings,
            } = parsed;
            let local = evaluate(&meta.to_local_input(), rules);

            // 内置客户端名单：只产 Hint 证据，**放进 inconclusive 而不是 supporting**。
            //
            // 这是刻意的：名单按名字匹配，误伤风险真实存在。让它参与裁决
            // 等于让一个可能误判的启发式替用户下结论；放进 inconclusive 则
            // 只起「帮你缩小范围」的作用，结论仍由元数据与远程来源决定。
            // 这与项目「宁可多留，不可漏装」的取向一致。
            let mut inconclusive: Vec<Evidence> = Vec::new();
            if let Some(list) = client_list
                && let Some(hit) =
                    list.match_mod(&meta.mod_id, &meta.provides, &meta.display_name, &file_name)
            {
                inconclusive.push(Evidence::new(
                    "builtin-client-list",
                    "内置客户端名单",
                    // supports 留 None：这条证据不指向任何分类
                    None,
                    Confidence::Hint,
                    hit.rationale,
                ));
            }

            // 多模组归档：这个 jar 里打包了多个模组，而描述符只描述其中一个。
            // 记一条提示证据，用来在裁决阶段阻止「按单个模组判成仅客户端」。
            if meta.flags.iter().any(|f| f == "multipleMods") {
                inconclusive.push(Evidence::new(
                    "multi-mod-archive",
                    "多模组文件",
                    None,
                    Confidence::Hint,
                    "这个 jar 内打包了多个模组，描述符只描述了其中一个；\
                     单个模组的客户端声明不足以判定整个文件",
                ));
            }

            let verdict = Verdict {
                requirement: local.verdict,
                supporting: vec![local.evidence],
                dissenting: Vec::new(),
                inconclusive,
            };

            ModProfile {
                id,
                file_name,
                file_path: path.display().to_string(),
                file_size,
                loader: meta.loader,
                // 由 origin 推导，不需要额外解析：有 origin 就是真读到了描述符
                descriptor_read: meta.origin.is_some(),
                warnings: read_warnings,
                metadata_origin: meta.origin,
                mod_id: meta.mod_id,
                display_name: meta.display_name,
                description: truncate(&meta.description, 300),
                version: meta.version,
                declared_environment: meta.environment,
                entrypoints: meta.entrypoints,
                dependency_sides: meta.dependency_sides,
                // 依赖救援的输入：只收模组依赖，平台（forge/neoforge/minecraft）不算
                depends_on: meta
                    .dependencies
                    .iter()
                    .map(|d| d.mod_id.clone())
                    .filter(|id| !triage_archive::is_platform_mod(id))
                    .collect(),
                provides: meta.provides,
                nested_jars: meta.nested_jars,
                readable: true,
                read_error: None,
                verdict,
                overridden: false,
            }
        }
        Err(e) => {
            // 读不出来：给出 damaged 档案，不进入判定
            let mut meta = triage_archive::RawMetadata::from_filename_only(&file_name);
            meta.loader = triage_core::Loader::Unknown;

            ModProfile {
                id,
                file_name,
                file_path: path.display().to_string(),
                file_size,
                loader: triage_core::Loader::Unknown,
                // 读不出来就肯定没读到描述符，这个 false 是事实而不是默认值
                descriptor_read: false,
                warnings: vec![format!("jar 无法读取：{e}")],
                metadata_origin: None,
                mod_id: String::new(),
                display_name: meta.display_name,
                description: String::new(),
                version: String::new(),
                declared_environment: None,
                entrypoints: Vec::new(),
                dependency_sides: Vec::new(),
                // 读不出来就没有依赖信息：救援对它无从判断，空表是对的
                depends_on: Vec::new(),
                provides: Vec::new(),
                nested_jars: 0,
                readable: false,
                read_error: Some(e.to_string()),
                verdict: Verdict {
                    requirement: SideRequirement::Unresolved,
                    supporting: Vec::new(),
                    dissenting: Vec::new(),
                    inconclusive: vec![Evidence::new(
                        "archive",
                        "本地文件",
                        None,
                        Confidence::Hint,
                        format!("jar 无法读取：{e}"),
                    )],
                },
                overridden: false,
            }
        }
    }
}

/// 把已有裁决里的证据全部取出，用于和新证据一起重新裁决。
fn collect_evidence(verdict: &Verdict) -> Vec<Evidence> {
    let mut all = Vec::new();
    all.extend(verdict.supporting.iter().cloned());
    all.extend(verdict.dissenting.iter().cloned());
    all.extend(verdict.inconclusive.iter().cloned());
    all
}

/// 按文件名白名单过滤待扫描的 jar。
///
/// `None` 表示全量扫描，原样返回。`Some` 时空名单也照原样返回空——
/// 这意味着「只重扫 0 个」，不是「重扫全部」：用户上次结果里没有待确认项时，
/// 退化成全量重扫几百个 jar 完全违背他的意图。
///
/// 比对忽略大小写：Windows 上同名文件的大小写并不可靠，
/// 而名单来自上次扫描结果、真实文件来自磁盘，两者可能不一致。
fn filter_jars(jars: Vec<PathBuf>, only: Option<&[String]>) -> Vec<PathBuf> {
    let Some(only) = only else {
        return jars;
    };

    let wanted: std::collections::HashSet<String> = only.iter().map(|n| n.to_lowercase()).collect();

    jars.into_iter()
        .filter(|p| {
            p.file_name()
                .map(|n| n.to_string_lossy().to_lowercase())
                .is_some_and(|n| wanted.contains(&n))
        })
        .collect()
}

/// 列出目录下的 jar 文件，按名字排序保证结果稳定。
fn enumerate_jars(dir: &Path) -> Result<Vec<PathBuf>, ScanError> {
    let entries = std::fs::read_dir(dir).map_err(|e| ScanError::ReadDir {
        path: dir.display().to_string(),
        detail: e.to_string(),
    })?;
    collect_jar_paths(dir, entries.map(|entry| entry.map(|item| item.path())))
}

fn collect_jar_paths(
    dir: &Path,
    entries: impl IntoIterator<Item = std::io::Result<PathBuf>>,
) -> Result<Vec<PathBuf>, ScanError> {
    let mut jars = Vec::new();
    for entry in entries {
        let path = entry.map_err(|e| ScanError::ReadDir {
            path: dir.display().to_string(),
            detail: e.to_string(),
        })?;
        let is_jar = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("jar"));
        if !is_jar {
            continue;
        }
        let metadata = std::fs::metadata(&path).map_err(|e| ScanError::ReadDir {
            path: path.display().to_string(),
            detail: e.to_string(),
        })?;
        if metadata.is_file() {
            jars.push(path);
        }
    }

    jars.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
    Ok(jars)
}

/// 流式计算文件摘要，可在读取过程中取消。
pub(crate) fn digest_file(path: &Path, cancel: &dyn Fn() -> bool) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut input =
        std::fs::File::open(path).map_err(|e| format!("读取模组 {} 失败：{e}", path.display()))?;
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 65536];
    loop {
        if cancel() {
            return Err("操作已取消".into());
        }
        let n = input
            .read(&mut buf)
            .map_err(|e| format!("读取模组 {} 失败：{e}", path.display()))?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    let mut digest = String::with_capacity(64);
    for byte in hash.finalize() {
        use std::fmt::Write as _;
        write!(digest, "{byte:02x}").expect("写入字符串不会失败");
    }
    Ok(digest)
}

/// 为目录中的全部 JAR 建立内容身份。
pub(crate) fn jar_snapshot(
    dir: &Path,
    cancel: &dyn Fn() -> bool,
) -> Result<std::collections::BTreeMap<String, String>, String> {
    let mut result = std::collections::BTreeMap::new();
    for path in enumerate_jars(dir).map_err(|e| e.to_string())? {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or("模组文件名不是有效 UTF-8，请重命名后重试。")?
            .to_owned();
        let digest = digest_file(&path, cancel)?;
        if result.insert(name, digest).is_some() {
            return Err("模组文件名重复，请重新分类。".into());
        }
    }
    Ok(result)
}

/// 由完整路径的 UTF-8 展示字节派生稳定 ID，沿用既有 FNV-1a 编码。
pub fn id_for_path(path: &Path) -> String {
    let hash = triage_core::fingerprint::fingerprint(path.display().to_string().as_bytes());
    format!("{hash:016x}")
}

fn truncate(s: &str, max_chars: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max_chars {
        s.to_string()
    } else {
        format!("{}…", chars[..max_chars].iter().collect::<String>())
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ScanError {
    #[error("目录不存在：{0}")]
    NotADirectory(String),

    #[error("读取目录失败（{path}）：{detail}")]
    ReadDir { path: String, detail: String },
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use std::sync::atomic::{AtomicBool, AtomicUsize};
    use triage_core::rules::RuleSet;
    use triage_net::{Cache, SiteLimiter, ThrottleConfig};
    use triage_sources::inconclusive;

    #[test]
    fn 枚举错误和模组属性读取失败不能当作完整扫描() {
        let dir = std::env::temp_dir().join(format!(
            "modtriage-enumerate-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&dir).unwrap();
        let jar = dir.join("模组.jar");
        std::fs::write(&jar, "测试").unwrap();
        let entries = vec![
            Ok(jar.clone()),
            Err(std::io::Error::other("模拟目录读取失败")),
        ];
        let error = collect_jar_paths(&dir, entries).err().unwrap();
        assert!(error.to_string().contains("模拟目录读取失败"));

        let missing = dir.join("缺失.jar");
        let error = collect_jar_paths(&dir, vec![Ok(missing)]).err().unwrap();
        assert!(error.to_string().contains("缺失.jar"));
        assert_eq!(
            collect_jar_paths(&dir, vec![Ok(jar.clone())])
                .unwrap()
                .len(),
            1
        );
        std::fs::remove_file(jar).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    fn make_http() -> HttpClient {
        HttpClient::new(
            SiteLimiter::new(ThrottleConfig::api()),
            Cache::new(Duration::from_mins(1)),
        )
        .unwrap()
    }

    /// 一个只在内存里记账的假来源：不发请求、不读网络。
    ///
    /// **存在的理由**：验证「取消后不进入复筛」必须能精确数出复筛进没进。
    /// 用真实来源做不到——那要联网，还要看运气等它失败。
    ///
    /// `cancel_after` 表示「被调用到第 N 次时置取消位」，用来模拟
    /// 用户在首轮查询过程中点停止。置位时机很重要：太早会被
    /// `query_pending` 的入口检查拦下（那一轮根本不发请求），
    /// 太晚则赶不上复筛判断。用「第一次 probe 时置位」最贴近真实：
    /// 请求已经发出去了，用户在这时点的停止。
    struct 记账来源 {
        /// 被调用了几次
        calls: Arc<AtomicUsize>,
        /// 被调用到第几次时把取消标志置位
        cancel_at: Option<(usize, Arc<AtomicBool>)>,
    }

    #[async_trait]
    impl RemoteSource for 记账来源 {
        fn id(&self) -> &'static str {
            "fake"
        }

        fn label(&self) -> &'static str {
            "测试来源"
        }

        async fn probe(&self, _profile: &ModProfile, _http: &HttpClient) -> Vec<Evidence> {
            let n = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if let Some((at, flag)) = &self.cancel_at
                && n == *at
            {
                flag.store(true, std::sync::atomic::Ordering::SeqCst);
            }
            // 返回一条「查过但没结论」的证据，让条目保持待确认，
            // 这样复筛的目标列表不会为空——只有非空的复筛才会真的去查。
            vec![inconclusive("fake", "测试来源", "测试用：没有结论")]
        }
    }

    /// 带固定延迟、并记录「同时在途峰值」的来源。
    ///
    /// 用来验证复筛确实是**有界并发**在跑：串行实现的峰值恒为 1，
    /// 而不设上限的实现会一口气把全部目标同时发出去。
    struct 延迟来源 {
        延迟: Duration,
        在途: Arc<AtomicUsize>,
        峰值: Arc<AtomicUsize>,
    }

    #[async_trait]
    impl RemoteSource for 延迟来源 {
        fn id(&self) -> &'static str {
            "fake"
        }

        fn label(&self) -> &'static str {
            "延迟来源"
        }

        async fn probe(&self, _profile: &ModProfile, _http: &HttpClient) -> Vec<Evidence> {
            let now = self.在途.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            self.峰值
                .fetch_max(now, std::sync::atomic::Ordering::SeqCst);
            tokio::time::sleep(self.延迟).await;
            self.在途.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
            vec![inconclusive("fake", "延迟来源", "测试用：没有结论")]
        }
    }

    /// 复筛必须有界并发，且结果一条不丢。
    ///
    /// 串行版在这里的耗时是 `12 × 40ms ≈ 480ms`，并发版应接近
    /// `12 / 4 × 40ms ≈ 160ms`。断言只看**峰值在界内**与**结果齐全**，
    /// 不写死时间——时间断言在 CI 上必然不稳。
    #[tokio::test]
    async fn 复筛有界并发且结果齐全() {
        let 在途 = Arc::new(AtomicUsize::new(0));
        let 峰值 = Arc::new(AtomicUsize::new(0));
        let source = Arc::new(延迟来源 {
            延迟: Duration::from_millis(40),
            在途: Arc::clone(&在途),
            峰值: Arc::clone(&峰值),
        });

        let scanner = Scanner::new(make_http()).with_sources(vec![source]);
        let mut profiles: Vec<ModProfile> = (0..12)
            .map(|i| fake_profile(&format!("m{i}"), SideRequirement::Unresolved))
            .collect();
        let targets: Vec<usize> = (0..profiles.len()).collect();

        let progress: ProgressFn = Arc::new(|_| {});
        let on_row: RowFn = Arc::new(|_, _, _| {});
        let cancel: CancelFn = Arc::new(|| false);

        scanner
            .recheck(RecheckRequest {
                profiles: &mut profiles,
                targets: &targets,
                sources: &[Arc::new(延迟来源 {
                    延迟: Duration::from_millis(40),
                    在途: Arc::clone(&在途),
                    峰值: Arc::clone(&峰值),
                }) as Arc<dyn RemoteSource>],
                progress: &progress,
                on_row: &on_row,
                cancel: &cancel,
                blocked: BlockedSources::default(),
                retries: 0,
                concurrency: 4,
                log: &空日志(),
            })
            .await;

        let peak = 峰值.load(std::sync::atomic::Ordering::SeqCst);
        assert!(peak <= 4, "在途峰值不得超过配置的并发上限 4，实际 {peak}");
        assert!(peak > 1, "复筛应当是并发的，实际峰值为 {peak}（等于串行）");

        // 每一条都拿到了证据：并发不能以丢结果为代价
        assert!(
            profiles
                .iter()
                .all(|p| p.verdict.inconclusive.iter().any(|e| e.provider == "fake")),
            "并发执行后每一条都应有一份来源证据"
        );
    }

    struct 阻断来源 {
        calls: Arc<AtomicUsize>,
        kind: triage_core::EvidenceKind,
    }

    #[async_trait]
    impl RemoteSource for 阻断来源 {
        fn id(&self) -> &'static str {
            "blocked"
        }
        fn label(&self) -> &'static str {
            "阻断测试源"
        }
        async fn probe(&self, _: &ModProfile, _: &HttpClient) -> Vec<Evidence> {
            self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            vec![inconclusive(self.id(), self.label(), "来源不可用").with_kind(self.kind)]
        }
    }

    #[tokio::test]
    async fn 首轮阻断沿用到复筛且不重复重试() {
        for kind in [
            triage_core::EvidenceKind::RateLimited,
            triage_core::EvidenceKind::Captcha,
        ] {
            let calls = Arc::new(AtomicUsize::new(0));
            let healthy = Arc::new(AtomicUsize::new(0));
            let sources: Vec<Arc<dyn RemoteSource>> = vec![
                Arc::new(阻断来源 {
                    calls: Arc::clone(&calls),
                    kind,
                }),
                Arc::new(记账来源 {
                    calls: Arc::clone(&healthy),
                    cancel_at: None,
                }),
            ];
            let scanner = Scanner::new(make_http());
            let mut profiles = vec![
                fake_profile("a", SideRequirement::Unresolved),
                fake_profile("b", SideRequirement::Unresolved),
            ];
            let mut req = 扫描请求(Path::new("."), true);
            req.concurrency = 1;
            req.retries = 2;
            let blocked = BlockedSources::default();
            let progress: ProgressFn = Arc::new(|_| {});
            let row: RowFn = Arc::new(|_, _, _| {});
            let cancel: CancelFn = Arc::new(|| false);
            scanner
                .query_pending(
                    &mut profiles,
                    &sources,
                    &req,
                    QueryContext {
                        blocked: &blocked,
                        progress: &progress,
                        on_row: &row,
                        cancel: &cancel,
                        log: &空日志(),
                    },
                )
                .await;
            scanner
                .recheck(RecheckRequest {
                    profiles: &mut profiles,
                    targets: &[0, 1],
                    sources: &sources,
                    progress: &progress,
                    on_row: &row,
                    cancel: &cancel,
                    blocked,
                    retries: 2,
                    concurrency: 1,
                    log: &空日志(),
                })
                .await;
            assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
            assert_eq!(
                healthy.load(std::sync::atomic::Ordering::SeqCst),
                4,
                "阻断一个来源不能阻断其它启用来源"
            );
        }
    }

    #[test]
    fn 随机退避有界且不会固定同步() {
        for (attempt, minimum, maximum) in [(1, 750, 1250), (2, 2250, 3750), (99, 2250, 3750)] {
            let delays: std::collections::BTreeSet<_> = (0..4096)
                .map(|entropy| retry_delay(attempt, entropy).as_millis())
                .collect();
            assert_eq!(delays.first(), Some(&minimum));
            assert_eq!(delays.last(), Some(&maximum));
            assert!(delays.len() > 100);
        }
    }

    struct 闸门来源 {
        gate: Arc<tokio::sync::Semaphore>,
        started: Arc<tokio::sync::Notify>,
        third: Arc<tokio::sync::Notify>,
        active: Arc<AtomicUsize>,
        peak: Arc<AtomicUsize>,
    }

    struct 在途守卫(Arc<AtomicUsize>);
    impl Drop for 在途守卫 {
        fn drop(&mut self) {
            self.0.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
        }
    }

    #[async_trait]
    impl RemoteSource for 闸门来源 {
        fn id(&self) -> &'static str {
            "gate"
        }
        fn label(&self) -> &'static str {
            "闸门测试源"
        }
        async fn probe(&self, profile: &ModProfile, _: &HttpClient) -> Vec<Evidence> {
            let current = self
                .active
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
                + 1;
            self.peak
                .fetch_max(current, std::sync::atomic::Ordering::SeqCst);
            let _guard = 在途守卫(Arc::clone(&self.active));
            if profile.mod_id == "slow" {
                self.started.notify_one();
                let _permit = self.gate.acquire().await.unwrap();
            } else if profile.mod_id == "third" {
                self.third.notify_one();
            }
            vec![inconclusive(self.id(), self.label(), "查询结束")]
        }
    }

    #[tokio::test]
    async fn 首轮慢任务不阻塞补位且有界() {
        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        let third = Arc::new(tokio::sync::Notify::new());
        let active = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let sources: Vec<Arc<dyn RemoteSource>> = vec![Arc::new(闸门来源 {
            gate: Arc::clone(&gate),
            started: Arc::new(tokio::sync::Notify::new()),
            third: Arc::clone(&third),
            active: Arc::clone(&active),
            peak: Arc::clone(&peak),
        })];
        let work = tokio::spawn(async move {
            let scanner = Scanner::new(make_http());
            let mut profiles: Vec<_> = ["slow", "fast", "third"]
                .into_iter()
                .map(|id| fake_profile(id, SideRequirement::Unresolved))
                .collect();
            let mut req = 扫描请求(Path::new("."), false);
            req.concurrency = 2;
            let progress: ProgressFn = Arc::new(|_| {});
            let row: RowFn = Arc::new(|_, _, _| {});
            let cancel: CancelFn = Arc::new(|| false);
            scanner
                .query_pending(
                    &mut profiles,
                    &sources,
                    &req,
                    QueryContext {
                        blocked: &BlockedSources::default(),
                        progress: &progress,
                        on_row: &row,
                        cancel: &cancel,
                        log: &空日志(),
                    },
                )
                .await;
            profiles
        });
        // 只有第二个通道能够立即补位，第三项才能在慢任务释放前开始。
        let observed = tokio::time::timeout(Duration::from_secs(2), third.notified()).await;
        gate.add_permits(1);
        let profiles = work.await.unwrap();
        assert!(observed.is_ok(), "慢任务未释放时，第三项仍应开始查询");
        assert_eq!(peak.load(std::sync::atomic::Ordering::SeqCst), 2);
        assert_eq!(active.load(std::sync::atomic::Ordering::SeqCst), 0);
        assert!(
            profiles
                .iter()
                .all(|profile| profile.verdict.inconclusive.len() == 1)
        );
    }

    #[tokio::test]
    async fn 首轮取消会中止在途来源且不再补位() {
        let started = Arc::new(tokio::sync::Notify::new());
        let third = Arc::new(tokio::sync::Notify::new());
        let active = Arc::new(AtomicUsize::new(0));
        let flag = Arc::new(AtomicBool::new(false));
        let sources: Vec<Arc<dyn RemoteSource>> = vec![Arc::new(闸门来源 {
            gate: Arc::new(tokio::sync::Semaphore::new(0)),
            started: Arc::clone(&started),
            third: Arc::clone(&third),
            active: Arc::clone(&active),
            peak: Arc::new(AtomicUsize::new(0)),
        })];
        let flag_cb = Arc::clone(&flag);
        let work = tokio::spawn(async move {
            let scanner = Scanner::new(make_http());
            let mut profiles = vec![
                fake_profile("slow", SideRequirement::Unresolved),
                fake_profile("third", SideRequirement::Unresolved),
            ];
            let mut req = 扫描请求(Path::new("."), false);
            req.concurrency = 1;
            let progress: ProgressFn = Arc::new(|_| {});
            let row: RowFn = Arc::new(|_, _, _| {});
            let cancel: CancelFn =
                Arc::new(move || flag_cb.load(std::sync::atomic::Ordering::SeqCst));
            scanner
                .query_pending(
                    &mut profiles,
                    &sources,
                    &req,
                    QueryContext {
                        blocked: &BlockedSources::default(),
                        progress: &progress,
                        on_row: &row,
                        cancel: &cancel,
                        log: &空日志(),
                    },
                )
                .await;
        });
        tokio::time::timeout(Duration::from_secs(2), started.notified())
            .await
            .unwrap();
        flag.store(true, std::sync::atomic::Ordering::SeqCst);
        tokio::time::timeout(Duration::from_secs(2), work)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(active.load(std::sync::atomic::Ordering::SeqCst), 0);
        assert!(
            tokio::time::timeout(Duration::ZERO, third.notified())
                .await
                .is_err()
        );
    }

    /// 造一个**可读但本地无法定论**的 fabric 模组 jar。
    ///
    /// 关键在于「可读」：内容不是合法 zip 时 `read_jar` 会失败，档案被打上
    /// `readable = false`，`query_pending` 第一件事就是把 damaged 的跳过——
    /// 于是查询一次都不会发生，测试会因为「没东西可查」而以 0 次调用失败，
    /// 看起来像复筛没实现。
    ///
    /// 元数据里刻意不写 `environment`、不写 `entrypoints`：
    /// 本地规则全部落空，最终落到兜底规则 → 待确认 → 正好进远程查询与复筛。
    /// 造一个**可读但本地无法定论**的 fabric 模组 jar，可以指定依赖。
    fn 造_待确认_jar(dir: &Path, name: &str) {
        造_待确认_jar_带依赖(dir, name, &[]);
    }

    /// 同上，但带 `depends`（Fabric 的 `depends` 键即模组 ID）。
    fn 造_待确认_jar_带依赖(dir: &Path, name: &str, depends: &[&str]) {
        use std::io::Write;

        let file = std::fs::File::create(dir.join(name)).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);

        let mod_id = name.trim_end_matches(".jar");
        let depends_json: Vec<String> = depends.iter().map(|d| format!("\"{d}\": \"*\"")).collect();
        let body = format!(
            r#"{{"id":"{mod_id}","version":"1.0.0","name":"{mod_id}","depends":{{{}}}}}"#,
            depends_json.join(",")
        );

        zip.start_file("fabric.mod.json", options).unwrap();
        zip.write_all(body.as_bytes()).unwrap();
        zip.finish().unwrap();
    }

    /// **只在复筛那一轮**给出「两端都需要」的来源。
    ///
    /// 用来复现「首轮查不到、复筛才定论」这条路径：只有这样，
    /// `kept` 集合才会在**复筛之后**才第一次非空，
    /// 从而检验依赖救援有没有排在复筛之后。
    struct 复筛才定论的来源 {
        calls: Arc<AtomicUsize>,
        /// 从第几次调用开始给「两端都需要」（0 基）
        upgrade_from: usize,
    }

    #[async_trait]
    impl RemoteSource for 复筛才定论的来源 {
        fn id(&self) -> &'static str {
            "fake"
        }

        fn label(&self) -> &'static str {
            "测试来源"
        }

        async fn probe(&self, profile: &ModProfile, _http: &HttpClient) -> Vec<Evidence> {
            let n = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            // 只给那个「被依赖的宿主」下结论，其余保持待确认
            let is_host = profile.mod_id == "宿主模组";
            if is_host && n >= self.upgrade_from {
                vec![Evidence::new(
                    "fake",
                    "测试来源",
                    Some(SideRequirement::BothSides),
                    Confidence::Certain,
                    "测试用：两端都需要",
                )]
            } else {
                vec![inconclusive("fake", "测试来源", "测试用：没有结论")]
            }
        }
    }

    /// **依赖救援必须在复筛之后。**
    ///
    /// ## 这条守的是什么
    ///
    /// 救援的输入是「此刻谁被判成两端都需要」。复筛会把「首轮查不到」的
    /// 条目**升级成两端都需要**——若救援跑在复筛之前，那个升级出来的模组
    /// 根本没进 `kept`，它依赖的库就永远救不回来。
    ///
    /// 具体走位（本测试就是照这个搭的）：
    /// 1. `宿主模组` 首轮查不到 → 待确认；`依赖库` 本地判成仅客户端
    /// 2. 救援若在此处跑：`kept` 是空集 → 直接返回，`依赖库` 救不回
    /// 3. 复筛：`宿主模组` 命中「两端都需要」
    /// 4. 结束：服务端包缺 `依赖库` → `宿主模组` 装载时 `NoClassDefFoundError`
    ///
    /// 曾经的注释写的就是「必须在复筛之后」，而代码排在之前。
    /// 注释与实现相反，而没有一条测试覆盖「复筛升级 + 依赖」这个组合。
    #[tokio::test]
    async fn 复筛升级出来的模组它的依赖也能被救回() {
        let dir =
            std::env::temp_dir().join(format!("modtriage_rescue_after_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // 宿主依赖「依赖库」，两个都本地无定论
        造_待确认_jar_带依赖(&dir, "宿主模组.jar", &["依赖库"]);
        造_待确认_jar(&dir, "依赖库.jar");

        let calls = Arc::new(AtomicUsize::new(0));
        let scanner =
            Scanner::new(make_http()).with_sources(vec![Arc::new(复筛才定论的来源 {
                calls: Arc::clone(&calls),
                // 首轮那一次不下结论，复筛那一次才下
                upgrade_from: 1,
            })]);

        let progress: ProgressFn = Arc::new(|_| {});
        let on_row: RowFn = Arc::new(|_, _, _| {});
        let cancel: CancelFn = Arc::new(|| false);

        let outcome = scanner
            .run(扫描请求(&dir, true), progress, on_row, cancel, 空日志())
            .await
            .unwrap();

        let 宿主 = outcome
            .profiles
            .iter()
            .find(|p| p.mod_id == "宿主模组")
            .expect("宿主模组应当在结果里");
        assert_eq!(
            宿主.verdict.requirement,
            SideRequirement::BothSides,
            "复筛应当把宿主模组升级成两端都需要"
        );

        let 库 = outcome
            .profiles
            .iter()
            .find(|p| p.mod_id == "依赖库")
            .expect("依赖库应当在结果里");
        assert_eq!(
            库.verdict.requirement,
            SideRequirement::BothSides,
            "宿主在复筛里才被定为两端都需要，它依赖的库必须被救回——\
             这说明依赖救援排在复筛之前（kept 还是空集时就跑完了）"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 测试用：不记录任何内容的日志回调。
    ///
    /// 绝大多数扫描测试只关心「结果对不对」，日志是辅助功能；
    /// 需要断言日志内容的测试自己收集。
    fn 空日志() -> LogFn {
        Arc::new(|_, _, _, _, _, _| {})
    }

    fn 扫描请求(dir: &Path, recheck: bool) -> ScanRequest {
        ScanRequest {
            directory: dir.to_path_buf(),
            source_ids: vec!["fake".into()],
            rules: RuleSet::default(),
            client_list: None,
            recheck,
            only_files: None,
            concurrency: 3,
            retries: 0,
            overrides: vec![],
        }
    }

    /// **A 的核心回归测试**：首轮查询中途取消后，不得进入复筛。
    ///
    /// 曾经的写法是在进入首轮查询前读一次 `cancel()` 存进 `cancelled_now`，
    /// 复筛判断继续用那个陈旧值。用户点停止、首轮停下、复筛照样联网。
    #[tokio::test]
    async fn 首轮查询中取消后不进入复筛() {
        let dir = std::env::temp_dir().join(format!("modtriage_norecheck_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        造_待确认_jar(&dir, "a.jar");

        let cancel = Arc::new(AtomicBool::new(false));
        let calls = Arc::new(AtomicUsize::new(0));

        let scanner = Scanner::new(make_http()).with_sources(vec![Arc::new(记账来源 {
            calls: Arc::clone(&calls),
            cancel_at: Some((0, Arc::clone(&cancel))),
        })]);

        let progress: ProgressFn = Arc::new(|_| {});
        let on_row: RowFn = Arc::new(|_, _, _| {});
        let cancel_cb: CancelFn = {
            let flag = Arc::clone(&cancel);
            Arc::new(move || flag.load(std::sync::atomic::Ordering::SeqCst))
        };

        let outcome = scanner
            .run(扫描请求(&dir, true), progress, on_row, cancel_cb, 空日志())
            .await
            .unwrap();

        assert!(outcome.cancelled, "取消标志已置位，结果应当被标记为已取消");
        assert_eq!(
            scanner.recheck_entries(),
            0,
            "首轮查询中途取消后，绝不能进入复筛"
        );
        assert_eq!(
            calls.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "只有首轮那一次查询——实际调用了 {} 次",
            calls.load(std::sync::atomic::Ordering::SeqCst)
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 对照组：没取消时复筛**应当**发生，否则上一条测试会因为
    /// 「复筛根本没实现」而假通过。
    #[tokio::test]
    async fn 未取消时复筛会再查一轮() {
        let dir = std::env::temp_dir().join(format!("modtriage_yesrecheck_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        造_待确认_jar(&dir, "a.jar");

        let calls = Arc::new(AtomicUsize::new(0));
        let scanner = Scanner::new(make_http()).with_sources(vec![Arc::new(记账来源 {
            calls: Arc::clone(&calls),
            cancel_at: None,
        })]);

        let progress: ProgressFn = Arc::new(|_| {});
        let on_row: RowFn = Arc::new(|_, _, _| {});
        let cancel: CancelFn = Arc::new(|| false);

        scanner
            .run(扫描请求(&dir, true), progress, on_row, cancel, 空日志())
            .await
            .unwrap();

        assert_eq!(scanner.recheck_entries(), 1, "没取消时应当进入复筛一次");
        assert_eq!(
            calls.load(std::sync::atomic::Ordering::SeqCst),
            2,
            "首轮一次 + 复筛一次，实际 {} 次",
            calls.load(std::sync::atomic::Ordering::SeqCst)
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 复筛关闭时只查一轮。
    #[tokio::test]
    async fn 关闭复筛时只查一轮() {
        let dir = std::env::temp_dir().join(format!("modtriage_norchk_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        造_待确认_jar(&dir, "a.jar");

        let calls = Arc::new(AtomicUsize::new(0));
        let scanner = Scanner::new(make_http()).with_sources(vec![Arc::new(记账来源 {
            calls: Arc::clone(&calls),
            cancel_at: None,
        })]);

        let progress: ProgressFn = Arc::new(|_| {});
        let on_row: RowFn = Arc::new(|_, _, _| {});
        let cancel: CancelFn = Arc::new(|| false);

        scanner
            .run(扫描请求(&dir, false), progress, on_row, cancel, 空日志())
            .await
            .unwrap();

        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    /* ── K：局部重扫的文件名过滤 ── */

    #[test]
    fn 文件名单为_none_时全量() {
        let jars = vec![
            PathBuf::from("/m/a.jar"),
            PathBuf::from("/m/b.jar"),
            PathBuf::from("/m/c.jar"),
        ];
        assert_eq!(filter_jars(jars.clone(), None).len(), 3);
    }

    #[test]
    fn 文件名单只留下名单里的() {
        let jars = vec![
            PathBuf::from("/m/a.jar"),
            PathBuf::from("/m/b.jar"),
            PathBuf::from("/m/c.jar"),
        ];
        let kept = filter_jars(jars, Some(&["b.jar".to_string()]));
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].file_name().unwrap(), "b.jar");
    }

    #[test]
    fn 文件名比对忽略大小写() {
        let jars = vec![PathBuf::from("/m/A.JAR")];
        let kept = filter_jars(jars, Some(&["a.jar".to_string()]));
        assert_eq!(kept.len(), 1, "Windows 上大小写不可靠，必须忽略");
    }

    /// 空名单 = 一个都不扫，**不是**退化成全量。
    ///
    /// 用户上次结果里没有待确认项时，全量重扫几百个 jar 完全违背他的意图。
    #[test]
    fn 空文件名名单不退化为全量() {
        let jars = vec![PathBuf::from("/m/a.jar"), PathBuf::from("/m/b.jar")];
        assert!(
            filter_jars(jars, Some(&[])).is_empty(),
            "空名单意味着「只重扫 0 个」，不能扫全部"
        );
    }

    #[test]
    fn 空目录返回空列表() {
        let dir = std::env::temp_dir().join(format!("modtriage_empty_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();

        let jars = enumerate_jars(&dir).unwrap();
        assert_eq!(jars, [] as [String; 0]);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 只枚举_jar_且忽略大小写扩展名() {
        let dir = std::env::temp_dir().join(format!("modtriage_enum_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.jar"), b"x").unwrap();
        std::fs::write(dir.join("b.JAR"), b"x").unwrap();
        std::fs::write(dir.join("c.txt"), b"x").unwrap();
        std::fs::create_dir_all(dir.join("sub.jar")).unwrap();

        let jars = enumerate_jars(&dir).unwrap();
        assert_eq!(jars.len(), 2, "应只包含两个 jar 文件，不含目录与 txt");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 枚举结果排序稳定() {
        let dir = std::env::temp_dir().join(format!("modtriage_sort_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["c.jar", "a.jar", "b.jar"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }

        let jars = enumerate_jars(&dir).unwrap();
        let names: Vec<String> = jars
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().to_string())
            .collect();
        assert_eq!(names, vec!["a.jar", "b.jar", "c.jar"]);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 不存在的目录报错() {
        let dir = std::env::temp_dir().join("modtriage_不存在的目录_xyz");
        assert!(enumerate_jars(&dir).is_err());
    }

    #[test]
    fn 不同路径产生不同_id() {
        let a = id_for_path(Path::new("C:/mods/a.jar"));
        let b = id_for_path(Path::new("C:/mods/b.jar"));
        assert_ne!(a, b);
    }

    #[test]
    fn 同一路径_id_稳定() {
        let a = id_for_path(Path::new("C:/mods/a.jar"));
        let b = id_for_path(Path::new("C:/mods/a.jar"));
        assert_eq!(a, b);
    }

    /// ⚠ **钉住具体的哈希值**，防止算法被无意换掉。
    ///
    /// 「同一路径得到同一 id」那条测试只能证明「同一次运行内稳定」，
    /// 它**证不了跨版本稳定**：把 `DefaultHasher` 换回来、或者换成
    /// 别的哈希，那条测试照样通过——因为两次调用都在同一个进程里。
    ///
    /// 而 `id` 的语义是「跨版本稳定标识」（局部重扫要按 id 把新结论
    /// 合并回上次结果）。所以这里直接断言字面值：算法一改，这条必红。
    ///
    /// 如果**确实要**改算法，改这条断言里的期望值就可以——
    /// 但那是一个需要同步考虑「旧 last-result.json 的 id 全部失效」的决定，
    /// 不该被顺手做掉。
    #[test]
    fn id_算法不许漂移() {
        // FNV-1a("C:/mods/a.jar") 的固定值
        assert_eq!(
            id_for_path(Path::new("C:/mods/a.jar")),
            fnv1a_hex("C:/mods/a.jar"),
            "id 的哈希算法必须固定；换算法会让所有已存结果的 id 失效"
        );
        // 长度恒定 16 位十六进制，便于按字符串排序与显示
        assert_eq!(id_for_path(Path::new("C:/mods/a.jar")).len(), 16);
    }

    /// 测试内重算一遍 FNV-1a，用来校验生产实现的哈希值没有漂移。
    fn fnv1a_hex(s: &str) -> String {
        const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
        const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;
        let mut hash = FNV_OFFSET;
        for b in s.as_bytes() {
            hash ^= u64::from(*b);
            hash = hash.wrapping_mul(FNV_PRIME);
        }
        format!("{hash:016x}")
    }

    /* ── 依赖救援 ── */

    /// 造一个带依赖信息的档案。
    fn profile_with_deps(
        mod_id: &str,
        req: SideRequirement,
        provides: &[&str],
        depends_on: &[&str],
    ) -> ModProfile {
        let mut p = fake_profile(mod_id, req);
        // 展示名与 ID 一致，便于断言证据文案里提到的是谁
        p.display_name = mod_id.to_string();
        p.provides = provides.iter().map(|s| (*s).to_string()).collect();
        p.depends_on = depends_on.iter().map(|s| (*s).to_string()).collect();
        p
    }

    #[test]
    fn 共别名未保留档案不能传播依赖() {
        for swapped in [false, true] {
            let mut profiles = vec![
                profile_with_deps("host", SideRequirement::BothSides, &[], &["real"]),
                profile_with_deps(
                    "client",
                    SideRequirement::DisplayOnly,
                    &["shared"],
                    &["extra"],
                ),
                profile_with_deps("extra", SideRequirement::DisplayOnly, &[], &[]),
                profile_with_deps("real", SideRequirement::DisplayOnly, &["shared"], &[]),
            ];
            if swapped {
                profiles.swap(1, 3);
            }
            let row: RowFn = Arc::new(|_, _, _| {});
            Scanner::rescue_dependencies(&mut profiles, &row);
            for profile in &profiles {
                let expected = if matches!(profile.mod_id.as_str(), "host" | "real") {
                    SideRequirement::BothSides
                } else {
                    SideRequirement::DisplayOnly
                };
                assert_eq!(profile.verdict.requirement, expected, "{}", profile.mod_id);
            }
        }
    }

    #[test]
    fn 保留档案的别名或重名不能授予其他档案传播资格() {
        for identity in ["shared", "host"] {
            let mut profiles = vec![
                profile_with_deps("host", SideRequirement::BothSides, &["shared"], &[]),
                profile_with_deps(identity, SideRequirement::DisplayOnly, &[], &["extra"]),
                profile_with_deps("extra", SideRequirement::DisplayOnly, &[], &[]),
            ];
            let row: RowFn = Arc::new(|_, _, _| {});
            Scanner::rescue_dependencies(&mut profiles, &row);
            assert_eq!(
                profiles[1].verdict.requirement,
                SideRequirement::DisplayOnly
            );
            assert_eq!(
                profiles[2].verdict.requirement,
                SideRequirement::DisplayOnly
            );
        }
    }

    #[test]
    fn 人工排除的候选不救回也不传播其依赖() {
        let mut profiles = vec![
            profile_with_deps("host", SideRequirement::BothSides, &[], &["manual"]),
            profile_with_deps("manual", SideRequirement::DisplayOnly, &[], &["extra"]),
            profile_with_deps("extra", SideRequirement::DisplayOnly, &[], &[]),
        ];
        profiles[1].overridden = true;
        let row: RowFn = Arc::new(|_, _, _| {});
        Scanner::rescue_dependencies(&mut profiles, &row);
        assert_eq!(
            profiles[1].verdict.requirement,
            SideRequirement::DisplayOnly
        );
        assert_eq!(
            profiles[2].verdict.requirement,
            SideRequirement::DisplayOnly
        );
    }

    /// 被服务端模组硬依赖的库模组必须被救回。
    ///
    /// 这是「宁可多留，不可漏装」这条红线的守卫：库模组本地元数据看着像
    /// 纯客户端（缺入口点），但 create 依赖它。少了它，create 在服务端
    /// 装载时抛 `NoClassDefFoundError`，而报告里一个「仅客户端」字样
    /// 都不会提到这件事。
    #[test]
    fn 被依赖的库模组会被救回服务端() {
        let mut profiles = vec![
            profile_with_deps("create", SideRequirement::BothSides, &[], &["flywheel"]),
            profile_with_deps("flywheel", SideRequirement::DisplayOnly, &[], &[]),
        ];
        let pushed = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = std::sync::Arc::clone(&pushed);
        let on_row: RowFn = std::sync::Arc::new(move |_i, _t, p: ModProfile| {
            if let Ok(mut g) = sink.lock() {
                g.push(p.mod_id.clone());
            }
        });

        Scanner::rescue_dependencies(&mut profiles, &on_row);

        assert_eq!(
            profiles[1].verdict.requirement,
            SideRequirement::BothSides,
            "flywheel 被 create 依赖，必须留在服务端"
        );
        assert!(
            profiles[1]
                .verdict
                .supporting
                .iter()
                .any(|e| e.provider == "dependency-rescue"),
            "救回时必须留下证据，否则界面会莫名其妙从「仅客户端」变成「两端都需要」"
        );
        assert!(
            profiles[1]
                .verdict
                .supporting
                .iter()
                .any(|e| e.rationale.contains("create")),
            "证据里要说明「被谁依赖」"
        );
        assert!(
            pushed
                .lock()
                .is_ok_and(|g| g.contains(&"flywheel".to_string())),
            "救回后要逐行推送给界面"
        );
    }

    /// `provides` 别名也要能匹配。
    ///
    /// Fabric API 的真实形态：`id: fabric-api` + `provides: ["fabric"]`，
    /// 而别的模组写 `depends: {"fabric": "*"}`。只比 ID 会把它剔出服务端。
    #[test]
    fn 依赖救援认_provides_别名() {
        let mut profiles = vec![
            profile_with_deps("lithium", SideRequirement::BothSides, &[], &["fabric"]),
            profile_with_deps("fabric-api", SideRequirement::DisplayOnly, &["fabric"], &[]),
        ];
        let noop: RowFn = std::sync::Arc::new(|_, _, _| {});

        Scanner::rescue_dependencies(&mut profiles, &noop);

        assert_eq!(
            profiles[1].verdict.requirement,
            SideRequirement::BothSides,
            "fabric-api 通过 provides 别名被依赖，必须救回"
        );
    }

    /// 用户改判过的条目不动，但它仍参与依赖图。
    #[test]
    fn 依赖救援不动用户改判() {
        let mut flywheel = profile_with_deps("flywheel", SideRequirement::DisplayOnly, &[], &[]);
        flywheel.overridden = true;
        let mut profiles = vec![
            profile_with_deps("create", SideRequirement::BothSides, &[], &["flywheel"]),
            flywheel,
        ];
        let noop: RowFn = std::sync::Arc::new(|_, _, _| {});

        Scanner::rescue_dependencies(&mut profiles, &noop);

        assert_eq!(
            profiles[1].verdict.requirement,
            SideRequirement::DisplayOnly,
            "改判是明确的人工决定，救援不该覆盖它"
        );
    }

    /// 一个服务端模组都没有时，救援是空操作（不能把全部模组都当成候选去改）。
    #[test]
    fn 没有服务端模组时救援不做任何事() {
        let mut profiles = vec![
            profile_with_deps("a", SideRequirement::DisplayOnly, &[], &["b"]),
            profile_with_deps("b", SideRequirement::DisplayOnly, &[], &[]),
        ];
        let before: Vec<_> = profiles.iter().map(|p| p.verdict.requirement).collect();
        let noop: RowFn = std::sync::Arc::new(|_, _, _| {});

        Scanner::rescue_dependencies(&mut profiles, &noop);

        let after: Vec<_> = profiles.iter().map(|p| p.verdict.requirement).collect();
        assert_eq!(before, after, "没有 BothSides 就没有「谁依赖谁」的起点");
    }

    /// 依赖链要循环到不动点：救回 b 之后才发现它还需要 c。
    #[test]
    fn 依赖救援沿链条传递() {
        let mut profiles = vec![
            profile_with_deps("a", SideRequirement::BothSides, &[], &["b"]),
            profile_with_deps("b", SideRequirement::DisplayOnly, &[], &["c"]),
            profile_with_deps("c", SideRequirement::DisplayOnly, &[], &[]),
        ];
        let noop: RowFn = std::sync::Arc::new(|_, _, _| {});

        Scanner::rescue_dependencies(&mut profiles, &noop);

        assert_eq!(profiles[1].verdict.requirement, SideRequirement::BothSides);
        assert_eq!(
            profiles[2].verdict.requirement,
            SideRequirement::BothSides,
            "单趟会漏掉 c：救回 b 之后才发现它还需要 c"
        );
    }

    /// 救回的证据必须落到**它自己**头上，不能配错模组。
    ///
    /// 构造「救回顺序 ≠ 下标顺序」的场景：下标是 [c, b, a]，
    /// 而 a 依赖 b、b 依赖 c，于是救回顺序是 b（第 1 轮）→ c（第 2 轮）。
    #[test]
    fn 依赖救援的证据不会配错模组() {
        let mut profiles = vec![
            profile_with_deps("c", SideRequirement::DisplayOnly, &[], &[]),
            profile_with_deps("b", SideRequirement::DisplayOnly, &[], &["c"]),
            profile_with_deps("a", SideRequirement::BothSides, &[], &["b"]),
        ];
        let noop: RowFn = std::sync::Arc::new(|_, _, _| {});

        Scanner::rescue_dependencies(&mut profiles, &noop);

        let rationale_of = |p: &ModProfile| -> String {
            p.verdict
                .supporting
                .iter()
                .find(|e| e.provider == "dependency-rescue")
                .map(|e| e.rationale.clone())
                .unwrap_or_default()
        };

        let c_ev = rationale_of(&profiles[0]);
        let b_ev = rationale_of(&profiles[1]);

        assert!(
            c_ev.contains("「b」"),
            "c 是被 b 依赖的，证据该说「b」依赖它，实际：{c_ev}"
        );
        assert!(
            b_ev.contains("「a」"),
            "b 是被 a 依赖的，证据该说「a」依赖它，实际：{b_ev}"
        );
    }

    #[test]
    fn 未知数据源被忽略() {
        let sources =
            Scanner::build_sources(&["modrinth".into(), "已删除的来源".into(), "mcmod".into()]);
        assert_eq!(sources.len(), 2);
    }

    /// 所有能建出来的来源，都必须出现在限流配置表里。
    ///
    /// 这是一条**跨模块一致性**测试：`build_sources` 决定「有哪些来源」，
    /// `crate::scrape_sites` 决定「哪个来源该用保守限流」。两处各写一份名单，
    /// 只要有人新增一个网页抓取类来源却忘了在限流表里登记，
    /// 它就会以 API 的 4 并发去打对方站点，触发反爬后条目全部落进待确认——
    /// 而且不会有任何报错。这条测试就是钉死这个契约。
    #[test]
    fn 每个来源都在限流配置表里有归属() {
        // 全部已知来源。新增来源时必须同步更新这里，否则断言会失败——
        // 这正是我们要的提醒。
        const ALL_KNOWN: &[&str] = &["minekuai", "modrinth", "mcmod", "curseforge"];

        let ids: Vec<String> = ALL_KNOWN
            .iter()
            .map(std::string::ToString::to_string)
            .collect();
        let built = Scanner::build_sources(&ids);
        assert_eq!(
            built.len(),
            ALL_KNOWN.len(),
            "每个已知来源都应当能建出来，实际 {} / {}",
            built.len(),
            ALL_KNOWN.len()
        );

        // 建出来的来源 id 必须都在 ALL_KNOWN 里（没有漏登记的新来源）
        for s in &built {
            assert!(
                ALL_KNOWN.contains(&s.id()),
                "build_sources 建出了 {0}，但它不在测试的已知名单里——\
                 新增来源时要同步更新这条测试与 scrape_sites()",
                s.id()
            );
        }

        // 限流表里的每个站点也必须是真实存在的来源，不能是拼错的 id
        for site in crate::scrape_sites() {
            assert!(
                ALL_KNOWN.contains(site),
                "限流表里写了 {site}，但它不是任何已知来源——多半是 id 拼错了"
            );
        }
    }

    #[test]
    fn 证据收集不丢反证() {
        let verdict = Verdict {
            requirement: SideRequirement::BothSides,
            supporting: vec![Evidence::new(
                "a",
                "A",
                Some(SideRequirement::BothSides),
                Confidence::Certain,
                "s",
            )],
            dissenting: vec![Evidence::new(
                "b",
                "B",
                Some(SideRequirement::DisplayOnly),
                Confidence::Probable,
                "d",
            )],
            inconclusive: vec![inconclusive("c", "C", "i")],
        };
        let all = collect_evidence(&verdict);
        assert_eq!(all.len(), 3);
    }

    /// 多模组归档不能被单个模组的「仅客户端」结论拖下水。
    ///
    /// 这是「宁可多留，不可漏装」在扫描层的落点：一个 jar 里打包了多个模组，
    /// 描述符只描述其中一个；若那个恰好声明为仅客户端，整个文件就会被剔除，
    /// 而文件里真正需要在服务端跑的那个就漏装了。
    #[test]
    fn 多模组文件不因单个模组结论被判仅客户端() {
        let evidence = |supports: Option<SideRequirement>, provider: &str| {
            Evidence::new(
                provider,
                provider,
                supports,
                Confidence::Certain,
                "测试证据",
            )
        };

        // 没有多模组标记时，仅客户端的结论照常成立
        let plain = adjudicate_scanned(vec![evidence(Some(SideRequirement::DisplayOnly), "mcmod")]);
        assert_eq!(plain.requirement, SideRequirement::DisplayOnly);

        // 有多模组标记时，降级为待确认，并且不再有任何「支撑仅客户端」的证据
        let multi = adjudicate_scanned(vec![
            evidence(Some(SideRequirement::DisplayOnly), "mcmod"),
            evidence(None, "multi-mod-archive"),
        ]);
        assert_eq!(
            multi.requirement,
            SideRequirement::Unresolved,
            "多模组文件不该仅凭一个模组的声明就判成仅客户端"
        );
        assert!(
            multi.supporting.is_empty(),
            "降级后不应残留指向仅客户端的支撑证据"
        );
        // 原证据不能丢：用户要能看到为什么会这么判
        assert!(
            multi
                .inconclusive
                .iter()
                .any(|e| e.rationale.contains("多模组文件")),
            "降级原因必须留在证据里，实际：{:?}",
            multi.inconclusive
        );
    }

    /// 多模组标记不得把「两端都需要」也降级——那个方向不会导致漏装。
    #[test]
    fn 多模组文件不降级两端都需要() {
        let evidence = |supports: Option<SideRequirement>, provider: &str| {
            Evidence::new(
                provider,
                provider,
                supports,
                Confidence::Certain,
                "测试证据",
            )
        };
        let verdict = adjudicate_scanned(vec![
            evidence(Some(SideRequirement::BothSides), "mcmod"),
            evidence(None, "multi-mod-archive"),
        ]);
        assert_eq!(verdict.requirement, SideRequirement::BothSides);
    }

    fn fake_profile(mod_id: &str, req: SideRequirement) -> ModProfile {
        ModProfile {
            id: "x".into(),
            file_name: "x.jar".into(),
            file_path: "C:/mods/x.jar".into(),
            file_size: 1,
            loader: triage_core::Loader::Fabric,
            descriptor_read: true,
            warnings: vec![],
            metadata_origin: Some("fabric.mod.json".into()),
            mod_id: mod_id.into(),
            display_name: "X".into(),
            description: String::new(),
            version: "1.0".into(),
            declared_environment: None,
            entrypoints: vec![],
            dependency_sides: vec![],
            depends_on: vec![],
            provides: vec![],
            nested_jars: 0,
            readable: true,
            read_error: None,
            verdict: Verdict {
                requirement: req,
                supporting: vec![],
                dissenting: vec![],
                inconclusive: vec![],
            },
            overridden: false,
        }
    }

    #[test]
    fn 覆写命中时替换结论() {
        let mut p = fake_profile("jei", SideRequirement::DisplayOnly);
        let overrides = vec![("jei".to_string(), SideRequirement::BothSides)];

        apply_override(&mut p, &overrides);

        assert!(p.overridden);
        assert_eq!(p.verdict.requirement, SideRequirement::BothSides);
        assert_eq!(p.verdict.supporting.len(), 1);
        assert_eq!(p.verdict.supporting[0].provider, "manual");
    }

    #[test]
    fn 覆写未命中时不改动() {
        let mut p = fake_profile("jei", SideRequirement::DisplayOnly);
        apply_override(&mut p, &[("sodium".into(), SideRequirement::BothSides)]);

        assert!(!p.overridden);
        assert_eq!(p.verdict.requirement, SideRequirement::DisplayOnly);
    }

    #[test]
    fn 无模组_id_时跳过覆写() {
        let mut p = fake_profile("", SideRequirement::Unresolved);
        // 空 id 不能被空字符串覆写命中
        apply_override(&mut p, &[(String::new(), SideRequirement::BothSides)]);
        assert!(!p.overridden);
    }

    #[tokio::test]
    async fn 对非目录返回错误() {
        let scanner = Scanner::new(make_http());

        let req = ScanRequest {
            directory: std::env::temp_dir().join("不存在的目录_abc_xyz"),
            source_ids: vec![],
            rules: RuleSet::default(),
            client_list: None,
            recheck: false,
            only_files: None,
            concurrency: 3,
            retries: 2,
            overrides: vec![],
        };

        let progress: ProgressFn = Arc::new(|_| {});
        let on_row: RowFn = Arc::new(|_, _, _| {});
        let cancel: CancelFn = Arc::new(|| false);

        let result = scanner.run(req, progress, on_row, cancel, 空日志()).await;
        assert!(matches!(result, Err(ScanError::NotADirectory(_))));
    }

    #[tokio::test]
    async fn 空目录扫描出零结果() {
        let dir = std::env::temp_dir().join(format!("modtriage_scan_empty_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();

        let scanner = Scanner::new(make_http());
        let req = ScanRequest {
            directory: dir.clone(),
            source_ids: vec![],
            rules: RuleSet::default(),
            client_list: None,
            recheck: false,
            only_files: None,
            concurrency: 3,
            retries: 2,
            overrides: vec![],
        };

        let progress: ProgressFn = Arc::new(|_| {});
        let on_row: RowFn = Arc::new(|_, _, _| {});
        let cancel: CancelFn = Arc::new(|| false);

        let outcome = scanner
            .run(req, progress, on_row, cancel, 空日志())
            .await
            .unwrap();
        assert_eq!(outcome.summary.total, 0);
        assert!(!outcome.cancelled);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn 取消后立即返回() {
        let dir = std::env::temp_dir().join(format!("modtriage_cancel_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.jar"), b"not a real jar").unwrap();

        let scanner = Scanner::new(make_http());
        let req = ScanRequest {
            directory: dir.clone(),
            source_ids: vec![],
            rules: RuleSet::default(),
            client_list: None,
            recheck: false,
            only_files: None,
            concurrency: 3,
            retries: 0,
            overrides: vec![],
        };

        let progress: ProgressFn = Arc::new(|_| {});
        let on_row: RowFn = Arc::new(|_, _, _| {});
        // 一开始就要求取消
        let cancel: CancelFn = Arc::new(|| true);

        let outcome = scanner
            .run(req, progress, on_row, cancel, 空日志())
            .await
            .unwrap();
        assert!(outcome.cancelled);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn 并行读之后推送下标仍然严格递增() {
        // 这条钉的是「并行只压缩等待时间，不改变界面看到的顺序」。
        //
        // 并行读一旦把推送也搬到线程池里，前端就会收到乱序的 `index`，
        // 而 store 是按 `live[p.index] = profile` 落位的——乱序会让某些行
        // 永久留成空位（`filter(Boolean)` 把它们滤掉，表现为「扫描完了但少了几行」）。
        // 这种缺陷在类型与构建里都看不出来，只能在推送顺序上钉。
        let dir = std::env::temp_dir().join(format!("modtriage_order_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();

        // 造 80 个（跨两个批次）名字刻意乱序的假 jar：读失败也要参与排序，
        // 因为「读不出来的档案」同样要按原下标推送。
        let mut names: Vec<String> = (0..80).map(|i| format!("mod-{i:03}.jar")).collect();
        names.reverse();
        for name in &names {
            std::fs::write(dir.join(name), b"junk").unwrap();
        }

        let scanner = Scanner::new(make_http());
        let req = ScanRequest {
            directory: dir.clone(),
            source_ids: vec![],
            rules: RuleSet::default(),
            client_list: None,
            recheck: false,
            only_files: None,
            concurrency: 3,
            retries: 0,
            overrides: vec![],
        };

        let seen = Arc::new(std::sync::Mutex::new(Vec::<usize>::new()));
        let seen_cb = Arc::clone(&seen);
        let progress: ProgressFn = Arc::new(|_| {});
        let on_row: RowFn = Arc::new(move |index, _, _| {
            seen_cb.lock().unwrap().push(index);
        });
        let cancel: CancelFn = Arc::new(|| false);

        let outcome = scanner
            .run(req, progress, on_row, cancel, 空日志())
            .await
            .unwrap();

        let indices = seen.lock().unwrap().clone();
        assert_eq!(indices.len(), 80, "每个 jar 都应推送一次");
        assert_eq!(
            indices,
            (0..80).collect::<Vec<usize>>(),
            "推送下标必须严格递增；乱序会让前端按 index 落位时留下空洞"
        );
        assert_eq!(outcome.summary.total, 80);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 批次起点覆盖全集且不越界() {
        // `batch_starts` 的边界：空输入不能产出 0（否则 `jars[0..]` 越界 panic），
        // 正好整除时不能多出一个空批。
        assert_eq!(batch_starts(0).collect::<Vec<_>>(), Vec::<usize>::new());
        assert_eq!(batch_starts(1).collect::<Vec<_>>(), vec![0]);
        assert_eq!(
            batch_starts(READ_BATCH * 2).collect::<Vec<_>>(),
            vec![0, READ_BATCH]
        );
        assert_eq!(
            batch_starts(READ_BATCH * 2 + 1).collect::<Vec<_>>(),
            vec![0, READ_BATCH, READ_BATCH * 2]
        );
        // 最后一个起点必须 < total，否则 `chunk = &jars[start..end]` 会越界
        for total in [1usize, 7, READ_BATCH, READ_BATCH + 1, 100] {
            let starts: Vec<usize> = batch_starts(total).collect();
            assert!(starts.iter().all(|&s| s < total), "起点必须落在范围内");
            assert_eq!(starts.len(), total.div_ceil(READ_BATCH), "批次数必须正好");
        }
    }

    #[tokio::test]
    async fn 逐条推送回调被调用() {
        let dir = std::env::temp_dir().join(format!("modtriage_rows_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.jar"), b"junk").unwrap();
        std::fs::write(dir.join("b.jar"), b"junk").unwrap();

        let scanner = Scanner::new(make_http());
        let req = ScanRequest {
            directory: dir.clone(),
            source_ids: vec![],
            rules: RuleSet::default(),
            client_list: None,
            recheck: false,
            only_files: None,
            concurrency: 3,
            retries: 0,
            overrides: vec![],
        };

        let count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count_cb = Arc::clone(&count);

        let progress: ProgressFn = Arc::new(|_| {});
        let on_row: RowFn = Arc::new(move |_, _, _| {
            count_cb.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        });
        let cancel: CancelFn = Arc::new(|| false);

        let outcome = scanner
            .run(req, progress, on_row, cancel, 空日志())
            .await
            .unwrap();
        assert_eq!(outcome.summary.total, 2);
        assert_eq!(
            count.load(std::sync::atomic::Ordering::SeqCst),
            2,
            "每个模组都应推送一次"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
