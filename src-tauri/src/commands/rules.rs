//! 判定规则只读展示。

use serde::Serialize;
use triage_core::{SideRequirement, rules::RuleSet};

/// 让 `RuleSet` 的默认值可以从前端查询。
///
/// **保留这个命令名是为了兼容前端已有的包装**（`bridge.ts` 的 `defaultRules()`
/// 调的就是 `default_rules`）。它返回的是**渲染好的** [`RuleSetView`]，
/// 与 [`rule_set_view`] 完全等价——两个命令共用同一个实现，
/// 不存在「哪个是新的、哪个是旧的」的行为差异。
///
/// 为什么返回形状从 `RuleSet` 变成了 `RuleSetView`：`RuleSet` 里的 `when`
/// 是带参枚举（`FlagSet { field }` / `EntrypointShape { shape }` / ...），
/// 前端要渲染它就得把后端的判定语义复制一份，必然漂移。
/// 所以渲染在 Rust 侧做，前端只负责排版。
#[tauri::command]
pub fn default_rules() -> RuleSetView {
    rule_set_view()
}

/* ───────────────────────── 判定规则（只读展示） ───────────────────────── */

/// 判定规则表的前端表示。
///
/// 只读：文档已确定不提供开关、排序、恢复默认——没有可改的东西，
/// 规则本身在配置里，改它需要编辑 config.json。
#[derive(Serialize)]
pub struct RuleSetView {
    /// 按优先级排好的规则行（`order` 从 1 起）
    pub rows: Vec<RuleRow>,
    /// 用于识别「仅客户端入口」的词表
    pub client_entrypoint_hints: Vec<String>,
}

/// 规则表里的一行。
#[derive(Serialize)]
pub struct RuleRow {
    /// 序号，1 起。顺序即优先级，第一条命中即生效
    pub order: usize,
    pub id: String,
    pub description: String,
    /// 触发条件的中文短语，由后端渲染
    pub condition: String,
    /// 结论的中文短语，如「仅客户端」
    pub verdict: String,
    /// 结论对应的语义值，供前端着色
    pub requirement: SideRequirement,
}

/// 把内置规则表渲染成前端可直接展示的形状。
///
/// 数据来源是 `RuleSet::default()`，**不是前端硬编码的列表**：
/// 后端新增一条规则时，这一页必须自动出现。
///
/// 与 [`default_rules`] 等价，后者是兼容前端现有包装保留的别名。
#[tauri::command]
pub fn rule_set_view() -> RuleSetView {
    let rules = RuleSet::default();

    let rows = rules
        .rules
        .iter()
        .enumerate()
        .map(|(i, rule)| RuleRow {
            order: i + 1,
            id: rule.id.clone(),
            description: rule.description.clone(),
            condition: render_condition(&rule.when),
            verdict: verdict_label(rule.verdict).to_string(),
            requirement: rule.verdict,
        })
        .collect();

    RuleSetView {
        rows,
        client_entrypoint_hints: rules.client_entrypoint_hints.clone(),
    }
}

/// 结论的中文短语。
///
/// 与 `SideRequirement::label()` 一致，但**单独写一份**而不是直接调它：
/// 前者是「分类名」，会出现在表格、CSV、报告里，改它会影响导出格式；
/// 这里是「规则页的结论列」，将来如果要写成「仅客户端（不装服务端）」
/// 这种更适合规则页的措辞，不该连带改掉导出。
pub(super) fn verdict_label(requirement: SideRequirement) -> &'static str {
    match requirement {
        SideRequirement::BothSides => "两端都需要",
        SideRequirement::DisplayOnly => "仅客户端",
        SideRequirement::ServerOptional => "服务端可选",
        SideRequirement::Unresolved => "待确认",
    }
}

/// 把一条触发条件渲染成中文短语。
///
/// **兜底返回 `id` 本身，绝不 panic**：规则表是配置的一部分，用户可以手改
/// config.json 塞进任意 `when`。渲染函数如果 `unwrap` 或 `unreachable!()`，
/// 一次手改就能让整个规则页打不开——而用户改配置时最需要看到的恰恰是这一页。
pub(super) fn render_condition(trigger: &triage_core::rules::Trigger) -> String {
    use triage_core::rules::{EntrypointShape, Trigger};

    match trigger {
        Trigger::FlagSet { field } => {
            format!("元数据声明 {field}")
        }
        Trigger::DependencySide { side } => {
            format!("依赖块 side={side}")
        }
        // 与上一条的差别对用户很关键：上一条是「存在一条 side=X」，
        // 这一条是「**全部**平台依赖都是 side=X」。后者才是「本模组只在
        // 客户端」的判据，前者只对 SERVER 有意义。
        Trigger::DependencySidesAll { side } => {
            format!("全部平台依赖 side={side}")
        }
        Trigger::DisplayTestEquals { value } => {
            format!("元数据声明 displayTest={value}")
        }
        Trigger::EnvironmentEquals { value } => {
            format!("environment 声明 {value}")
        }
        Trigger::EntrypointShape { shape } => match shape {
            EntrypointShape::ClientOnly => "只有客户端入口".to_string(),
            EntrypointShape::HasServerEntry => "入口点含 server".to_string(),
            EntrypointShape::HasMainEntry => "只有 main 入口".to_string(),
            EntrypointShape::Ambiguous => "入口点无法判断倾向".to_string(),
            EntrypointShape::Absent => "没有声明入口点".to_string(),
        },
        Trigger::LoaderIs { loader } => {
            format!("加载器识别为 {}", loader.label())
        }
        Trigger::Always => "以上都不匹配".to_string(),
    }
}
