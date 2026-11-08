//! 本地判定：只看 jar 元数据，不联网。
//!
//! 这是整条判定链的第一层，只对具有明确侧别声明的模组给出结论。
//!
//! 规则本身是数据而不是代码（见 [`RuleSet`]），理由有两个：
//! 一是社区约定会变（新的加载器、新的字段），改配置比改代码快；
//! 二是判定依据需要能被用户看见和调整，藏在 if-else 里的规则做不到这点。

use serde::{Deserialize, Serialize};

use crate::{
    model::{Confidence, Evidence, Loader, SideRequirement},
    text,
};

/// 一条本地规则。
///
/// 规则按列表顺序求值，第一条命中的决定结论。这个「顺序即优先级」
/// 的设计让规则表可读——从上到下读一遍就知道程序先信什么。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Rule {
    /// 规则标识，出现在证据里便于追溯
    pub id: String,
    /// 这条规则的通俗说明，会出现在证据里让用户看懂「为什么这么判」
    pub description: String,
    /// 触发条件
    pub when: Trigger,
    /// 命中后给出的分类结论
    pub verdict: SideRequirement,
    /// 是否启用；配置里可以单独关掉某条
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_true() -> bool {
    true
}

/// 触发条件的类型。
///
/// 用手写枚举而不是通用表达式引擎：规则总量有限，枚举能让编译器
/// 检查完整性，也避免引入一个迷你 DSL 带来的解析成本和安全隐患。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Trigger {
    /// 元数据里 `clientSideOnly` 之类的布尔字段为真
    FlagSet {
        /// 字段名，Fabric 系是 `clientSideOnly`，Quilt 是 `client_side_only`
        field: String,
    },
    /// 依赖条目中出现指定 side；此值只限定依赖关系生效的环境。
    DependencySide {
        /// 要匹配的 side 值原文
        side: String,
    },
    /// 所有平台依赖的 side 均匹配；不能据此确定声明者的服务端用途。
    DependencySidesAll {
        /// 要匹配的 side 值原文
        side: String,
    },
    /// Forge/NeoForge 的 `[[mods]] displayTest` 字段等于指定值。
    DisplayTestEquals {
        /// 要匹配的值，如 `IGNORE_SERVER_VERSION`
        value: String,
    },
    /// Fabric/Quilt 的 `environment` 字段等于指定值
    EnvironmentEquals {
        /// 要匹配的 environment 值，如 `client`、`*`
        value: String,
    },
    /// 入口点列表落在某个特征上
    EntrypointShape {
        /// 期望的入口点形态
        shape: EntrypointShape,
    },
    /// 加载器是某一类
    LoaderIs {
        /// 要匹配的加载器
        loader: Loader,
    },
    /// 兜底：前面都没命中
    Always,
}

/// 入口点的形态分类。
///
/// `main` 只表示通用初始化；入口字符串含 `server` 是较弱的服务端线索，
/// 不能保证该字符串一定是加载器认可的服务端入口。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EntrypointShape {
    /// 只声明了客户端入口
    ClientOnly,
    /// 出现了显式的 server 入口
    HasServerEntry,
    /// 只有 main 入口，两端都可能，本地无法定论
    HasMainEntry,
    /// 有入口点声明，但看不出倾向
    Ambiguous,
    /// 完全没有入口点声明
    Absent,
}

/// 判定所需的输入：从 jar 元数据里提取出来的、与规则相关的部分。
///
/// 刻意做成独立结构而不是直接吃 `ModProfile`：这样本地判定不依赖
/// 上层的完整模型，测试时构造起来也简单。
#[derive(Debug, Clone, Default)]
pub struct LocalInput {
    /// 已判定出的加载器
    pub loader: Loader,
    /// 元数据里的布尔标记，如 `clientSideOnly = true`
    pub flags: Vec<String>,
    /// 平台依赖的 side 值；描述依赖条件，不决定声明者的用途。
    pub dependency_sides: Vec<String>,
    /// Fabric/Quilt 的 environment 原文
    pub environment: Option<String>,
    /// 元数据里声明的入口点名，如 `net.fabricmc.api.ClientModInitializer`
    pub entrypoints: Vec<String>,
    /// Forge/NeoForge 的 `displayTest` 原文。
    ///
    /// 该字段描述连接时的版本检查，不决定服务端是否需要此模组。
    pub display_test: Option<String>,
}

/// 规则表。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuleSet {
    /// 有序规则列表，第一条命中的生效
    pub rules: Vec<Rule>,
    /// 判定为「仅客户端」的入口点提示词。新出现的客户端模组名可以加进来。
    #[serde(default = "default_client_hints")]
    pub client_entrypoint_hints: Vec<String>,
}

fn default_client_hints() -> Vec<String> {
    // 这几个是社区里公认只在客户端起作用的入口名词。
    // 列表可扩展是重点——写死在这的只有最稳的几个。
    vec![
        "client".into(),
        "jei".into(),
        "rei".into(),
        "emi".into(),
        "journeymap".into(),
        "xaeros".into(),
        "sodium".into(),
        "iris".into(),
        "modmenu".into(),
    ]
}

impl Default for RuleSet {
    fn default() -> Self {
        Self {
            rules: default_rules(),
            client_entrypoint_hints: default_client_hints(),
        }
    }
}

/// 出厂默认规则。
///
/// 顺序即优先级。前两条是元数据的直接声明，最可信；后面是推断，
/// 越往下越弱。最后一条兜底永远是「待确认」而不是任何一个确定结论。
fn default_rules() -> Vec<Rule> {
    vec![
        Rule {
            id: "declared-client-side".into(),
            description: "元数据直接声明了仅客户端".into(),
            when: Trigger::FlagSet {
                field: "clientSideOnly".into(),
            },
            verdict: SideRequirement::DisplayOnly,
            enabled: true,
        },
        Rule {
            id: "env-client".into(),
            description: "environment 声明为 client".into(),
            when: Trigger::EnvironmentEquals {
                value: "client".into(),
            },
            verdict: SideRequirement::DisplayOnly,
            enabled: true,
        },
        Rule {
            id: "env-server".into(),
            description: "environment 声明为 server".into(),
            when: Trigger::EnvironmentEquals {
                value: "server".into(),
            },
            verdict: SideRequirement::BothSides,
            enabled: true,
        },
        Rule {
            id: "server-entrypoint".into(),
            description: "入口点包含 server，可作为服务端用途的弱线索".into(),
            when: Trigger::EntrypointShape {
                shape: EntrypointShape::HasServerEntry,
            },
            verdict: SideRequirement::Unresolved,
            enabled: true,
        },
        Rule {
            id: "main-entrypoint".into(),
            description: "只有 main 入口，客户端模组也常这样写，本地无法定论".into(),
            when: Trigger::EntrypointShape {
                shape: EntrypointShape::HasMainEntry,
            },
            verdict: SideRequirement::Unresolved,
            enabled: true,
        },
        Rule {
            id: "unknown-loader".into(),
            description: "无法识别加载器，元数据不足以判断".into(),
            when: Trigger::LoaderIs {
                loader: Loader::Unknown,
            },
            verdict: SideRequirement::Unresolved,
            enabled: true,
        },
        Rule {
            id: "fallback".into(),
            description: "元数据没有给出可用依据".into(),
            when: Trigger::Always,
            verdict: SideRequirement::Unresolved,
            enabled: true,
        },
    ]
}

/// 本地判定的结果。
pub struct LocalOutcome {
    /// 命中的规则；`None` 表示规则表里没启用任何兜底，理论上不该发生
    pub rule_id: Option<String>,
    /// 本地判定给出的分类结论
    pub verdict: SideRequirement,
    /// 可直接展示的证据（含理由与置信度）
    pub evidence: Evidence,
}

/// 执行本地判定。
///
/// 依赖侧别、版本检查和通用加载环境不能确定服务端用途。
/// 显式客户端或服务端环境声明可用于判定，入口点推断仅作较低置信度证据。
pub fn evaluate(input: &LocalInput, rules: &RuleSet) -> LocalOutcome {
    let shape = classify_entrypoints(&input.entrypoints, &rules.client_entrypoint_hints);

    for rule in rules.rules.iter().filter(|r| r.enabled) {
        if is_obsolete_builtin(rule) || !matches(&rule.when, input, shape) {
            continue;
        }

        let verdict = if rule.id == "server-entrypoint" {
            SideRequirement::Unresolved
        } else {
            rule.verdict
        };
        let confidence = match (&rule.when, verdict) {
            (_, SideRequirement::Unresolved) => Confidence::Hint,
            (Trigger::EntrypointShape { .. }, _) => Confidence::Probable,
            _ => Confidence::Certain,
        };

        let rationale = build_rationale(rule, input, shape);
        let evidence = Evidence::new(
            "local-metadata",
            "本地元数据",
            Some(verdict),
            confidence,
            rationale,
        );

        return LocalOutcome {
            rule_id: Some(rule.id.clone()),
            verdict,
            evidence,
        };
    }

    // 规则表为空或全被禁用时的保守出口
    LocalOutcome {
        rule_id: None,
        verdict: SideRequirement::Unresolved,
        evidence: Evidence::new(
            "local-metadata",
            "本地元数据",
            None,
            Confidence::Hint,
            "未启用任何本地判定规则",
        ),
    }
}

fn is_obsolete_builtin(rule: &Rule) -> bool {
    matches!(
        rule.id.as_str(),
        "dep-side-server"
            | "dep-side-all-client"
            | "dep-side-both"
            | "display-test-ignore-server"
            | "env-both"
    )
}

fn matches(trigger: &Trigger, input: &LocalInput, shape: EntrypointShape) -> bool {
    match trigger {
        Trigger::FlagSet { field } => {
            let want = text::fold(field);
            input.flags.iter().any(|f| text::fold(f) == want)
        }
        Trigger::DependencySide { side } => {
            let want = text::fold(side);
            input.dependency_sides.iter().any(|s| text::fold(s) == want)
        }
        // 空依赖列表不匹配。
        Trigger::DependencySidesAll { side } => {
            let want = text::fold(side);
            !input.dependency_sides.is_empty()
                && input.dependency_sides.iter().all(|s| text::fold(s) == want)
        }
        Trigger::DisplayTestEquals { value } => input
            .display_test
            .as_deref()
            .map(text::fold)
            .is_some_and(|v| v == text::fold(value)),
        Trigger::EnvironmentEquals { value } => input
            .environment
            .as_deref()
            .map(text::fold)
            .is_some_and(|env| env == text::fold(value)),
        Trigger::EntrypointShape { shape: want } => *want == shape,
        Trigger::LoaderIs { loader } => input.loader == *loader,
        Trigger::Always => true,
    }
}

/// 把入口点列表归成一个形态。
pub fn classify_entrypoints(entrypoints: &[String], hints: &[String]) -> EntrypointShape {
    if entrypoints.is_empty() {
        return EntrypointShape::Absent;
    }

    let mut saw_client_signal = false;
    let mut saw_server_signal = false;
    let mut saw_main_signal = false;

    for ep in entrypoints {
        for token in text::tokens(ep) {
            // 名称中的 server 只提供弱线索；main 表示通用初始化。
            if token == "server" {
                saw_server_signal = true;
            }
            if token == "main" {
                saw_main_signal = true;
            }
            // 提示词表可扩展，用 fold 比较以兼容大小写与全角
            if hints.iter().any(|h| text::fold(h) == token) {
                saw_client_signal = true;
            }
        }
    }

    if saw_server_signal {
        EntrypointShape::HasServerEntry
    } else if saw_client_signal && !saw_main_signal {
        EntrypointShape::ClientOnly
    } else if saw_main_signal {
        // 有 main 但没 server：客户端模组也常这么写，本地不足以定论
        EntrypointShape::HasMainEntry
    } else if saw_client_signal {
        EntrypointShape::ClientOnly
    } else {
        EntrypointShape::Ambiguous
    }
}

fn build_rationale(rule: &Rule, input: &LocalInput, shape: EntrypointShape) -> String {
    match &rule.when {
        Trigger::FlagSet { field } => format!("元数据声明 {field}"),
        Trigger::DependencySide { side } => format!("依赖块声明 side={side}"),
        Trigger::DependencySidesAll { side } => {
            let listed = input.dependency_sides.join("、");
            format!("全部平台依赖都声明 side={side}（{listed}）")
        }
        Trigger::DisplayTestEquals { value } => format!("元数据声明 displayTest={value}"),
        Trigger::EnvironmentEquals { value } => {
            format!("元数据 environment={value}")
        }
        Trigger::EntrypointShape { shape: want } => match want {
            EntrypointShape::HasServerEntry => {
                let listed = input.entrypoints.join("、");
                format!("入口点含 server：{listed}")
            }
            EntrypointShape::HasMainEntry => {
                let listed = input.entrypoints.join("、");
                format!("只有 main 入口（{listed}），本地无法判断服务端是否必需")
            }
            EntrypointShape::ClientOnly => {
                let listed = input.entrypoints.join("、");
                format!("仅声明客户端入口点（{listed}），服务端可能仍需要")
            }
            EntrypointShape::Ambiguous => "入口点无法判断倾向".into(),
            EntrypointShape::Absent => "元数据没有声明入口点".into(),
        },
        Trigger::LoaderIs { loader } => {
            format!("加载器识别为 {}", loader.label())
        }
        Trigger::Always => match shape {
            EntrypointShape::Ambiguous => "入口点信息不足，本地无法定论".into(),
            _ => "本地元数据不足，无法定论".into(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fabric_client() -> LocalInput {
        LocalInput {
            loader: Loader::Fabric,
            environment: Some("client".into()),
            entrypoints: vec!["client".into()],
            ..Default::default()
        }
    }

    #[test]
    fn 声明的环境优先于入口点推断() {
        let rules = RuleSet::default();
        let out = evaluate(&fabric_client(), &rules);
        assert_eq!(out.verdict, SideRequirement::DisplayOnly);
        assert_eq!(out.rule_id.as_deref(), Some("env-client"));
        assert_eq!(out.evidence.confidence, Confidence::Certain);
    }

    #[test]
    fn 仅客户端入口不当作确定结论() {
        let rules = RuleSet::default();
        let input = LocalInput {
            loader: Loader::Fabric,
            entrypoints: vec!["jei".into()],
            ..Default::default()
        };
        let out = evaluate(&input, &rules);
        // 默认规则表里没有「仅客户端入口」这条硬规则，会落到兜底
        assert_eq!(out.verdict, SideRequirement::Unresolved);
    }

    #[test]
    fn 入口点形态分类() {
        let hints = default_client_hints();
        // 显式 server 入口才算服务端必需
        assert_eq!(
            classify_entrypoints(&["server".into()], &hints),
            EntrypointShape::HasServerEntry
        );
        // main 只表示通用初始化，不能据此判服务端必需
        assert_eq!(
            classify_entrypoints(&["main".into()], &hints),
            EntrypointShape::HasMainEntry
        );
        assert_eq!(
            classify_entrypoints(&["client".into()], &hints),
            EntrypointShape::ClientOnly
        );
        assert_eq!(
            classify_entrypoints(&["init".into()], &hints),
            EntrypointShape::Ambiguous
        );
        assert_eq!(classify_entrypoints(&[], &hints), EntrypointShape::Absent);
    }

    #[test]
    fn 只有_main_入口时不判为服务端必需() {
        // 这是实际踩到的坑：Sodium 只声明 main，曾被误判成两端都需要
        let rules = RuleSet::default();
        let input = LocalInput {
            loader: Loader::Fabric,
            entrypoints: vec!["main".into()],
            ..Default::default()
        };
        let out = evaluate(&input, &rules);
        assert_eq!(
            out.verdict,
            SideRequirement::Unresolved,
            "只有 main 入口时必须交给人，不能判成服务端必需"
        );
    }

    #[test]
    fn server_入口只提供待确认提示() {
        let rules = RuleSet::default();
        let input = LocalInput {
            loader: Loader::Forge,
            entrypoints: vec!["server".into()],
            ..Default::default()
        };
        let out = evaluate(&input, &rules);
        assert_eq!(out.verdict, SideRequirement::Unresolved);
        assert_eq!(out.evidence.confidence, Confidence::Hint);
        assert_eq!(out.rule_id.as_deref(), Some("server-entrypoint"));
    }

    #[test]
    fn 未知加载器落到兜底且不猜测() {
        let rules = RuleSet::default();
        let input = LocalInput {
            loader: Loader::Unknown,
            ..Default::default()
        };
        let out = evaluate(&input, &rules);
        assert_eq!(out.verdict, SideRequirement::Unresolved);
    }

    #[test]
    fn 模糊元数据不能决定服务端用途() {
        for sides in [
            vec![],
            vec!["CLIENT"],
            vec!["SERVER"],
            vec!["BOTH"],
            vec!["CLIENT", "SERVER"],
        ] {
            for display in [None, Some("IGNORE_SERVER_VERSION"), Some("MATCH_VERSION")] {
                let input = LocalInput {
                    loader: Loader::NeoForge,
                    dependency_sides: sides.iter().map(ToString::to_string).collect(),
                    display_test: display.map(str::to_string),
                    environment: Some("*".into()),
                    ..Default::default()
                };
                let out = evaluate(&input, &RuleSet::default());
                assert_eq!(
                    out.verdict,
                    SideRequirement::Unresolved,
                    "{sides:?} {display:?}"
                );
                assert_eq!(out.evidence.confidence, Confidence::Hint);
            }
        }
    }

    #[test]
    fn 旧配置的模糊规则不会遮挡明确声明() {
        let mut rules = RuleSet::default();
        for (id, when, verdict) in [
            (
                "dep-side-server",
                Trigger::DependencySide {
                    side: "SERVER".into(),
                },
                SideRequirement::BothSides,
            ),
            (
                "dep-side-all-client",
                Trigger::DependencySidesAll {
                    side: "CLIENT".into(),
                },
                SideRequirement::DisplayOnly,
            ),
            (
                "display-test-ignore-server",
                Trigger::DisplayTestEquals {
                    value: "IGNORE_SERVER_VERSION".into(),
                },
                SideRequirement::DisplayOnly,
            ),
            (
                "env-both",
                Trigger::EnvironmentEquals { value: "*".into() },
                SideRequirement::BothSides,
            ),
        ] {
            rules.rules.insert(
                0,
                Rule {
                    id: id.into(),
                    description: String::new(),
                    when,
                    verdict,
                    enabled: true,
                },
            );
        }
        let input = LocalInput {
            loader: Loader::Fabric,
            dependency_sides: vec!["SERVER".into(), "CLIENT".into()],
            display_test: Some("IGNORE_SERVER_VERSION".into()),
            environment: Some("client".into()),
            ..Default::default()
        };
        let out = evaluate(&input, &rules);
        assert_eq!(out.rule_id.as_deref(), Some("env-client"));
        assert_eq!(out.verdict, SideRequirement::DisplayOnly);
        assert_eq!(out.evidence.confidence, Confidence::Certain);
    }

    #[test]
    fn 用户自定义依赖侧别规则仍然生效() {
        let mut rules = RuleSet::default();
        rules.rules.insert(
            0,
            Rule {
                id: "用户自定义".into(),
                description: "用户规则".into(),
                when: Trigger::DependencySide {
                    side: "SERVER".into(),
                },
                verdict: SideRequirement::BothSides,
                enabled: true,
            },
        );
        let input = LocalInput {
            dependency_sides: vec!["SERVER".into()],
            ..Default::default()
        };
        assert_eq!(
            evaluate(&input, &rules).rule_id.as_deref(),
            Some("用户自定义")
        );
    }

    #[test]
    fn 明确服务端环境与服务端入口保留判定() {
        let input = LocalInput {
            loader: Loader::Fabric,
            environment: Some("server".into()),
            ..Default::default()
        };
        let out = evaluate(&input, &RuleSet::default());
        assert_eq!(out.verdict, SideRequirement::BothSides);
        assert_eq!(out.evidence.confidence, Confidence::Certain);
        let entry = LocalInput {
            loader: Loader::Fabric,
            entrypoints: vec!["server".into()],
            ..Default::default()
        };
        let mut rules = RuleSet::default();
        rules
            .rules
            .iter_mut()
            .find(|r| r.id == "server-entrypoint")
            .unwrap()
            .verdict = SideRequirement::BothSides;
        let old = evaluate(&entry, &rules);
        assert_eq!(old.verdict, SideRequirement::Unresolved);
        assert_eq!(old.evidence.confidence, Confidence::Hint);
        rules
            .rules
            .iter_mut()
            .find(|r| r.id == "server-entrypoint")
            .unwrap()
            .id = "自定义入口规则".into();
        let custom = evaluate(&entry, &rules);
        assert_eq!(custom.verdict, SideRequirement::BothSides);
        assert_eq!(custom.evidence.confidence, Confidence::Probable);
    }

    #[test]
    fn 停用规则后行为改变() {
        let mut rules = RuleSet::default();
        for r in &mut rules.rules {
            if r.id == "env-client" {
                r.enabled = false;
            }
        }
        let out = evaluate(&fabric_client(), &rules);
        assert_ne!(out.rule_id.as_deref(), Some("env-client"));
    }
}
