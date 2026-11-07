//! 本地判定：只看 jar 元数据，不联网。
//!
//! 这是整条判定链的第一层，也是最省成本的一层——大部分模组在这里
//! 就能定论，不需要发任何网络请求。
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
    /// Forge 依赖块里**出现**指定 side 值（存在即命中）。
    ///
    /// ⚠ 只对「平台依赖说 SERVER」有意义：那表示本模组要求平台在服务端
    /// 装配它，等价于「本模组要在服务端跑」。
    DependencySide {
        /// 要匹配的 side 值原文，如 `CLIENT`、`SERVER`
        side: String,
    },
    /// **全部**平台依赖都声明了同一个 side。
    ///
    /// ⚠ 与 [`Trigger::DependencySide`] 的区别是本项目最要紧的一处语义修正：
    /// `[[dependencies.X]] side=` 描述的是**被依赖方**要在哪一侧，不是
    /// **声明它的这个模组**属于哪一侧。所以：
    ///
    /// - `side="BOTH"` 对本模组属于哪一侧**零信息**（`minecraft` 依赖几乎
    ///   恒写 `BOTH`），据此判「两端都要」是错的；
    /// - 只有「**所有**平台依赖都说 CLIENT」才推得出「本模组只在客户端」。
    ///
    /// 实测（20 个真实 jar）：12 个模组的平台依赖含 `BOTH`，其中 4 个
    /// 官方明确「服务端不支持」（betterf3 / oculus / sodium / embeddium_extra）。
    DependencySidesAll {
        /// 要匹配的 side 值原文，如 `CLIENT`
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
/// `main` 与 `server` 必须分开：`main` 只表示「有通用初始化入口」，
/// 客户端模组也常声明它（Sodium 就是典型），据此判成服务端必需会大面积误判。
/// 只有显式写了 `server` 入口，才说明服务端确实要装配它。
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
    /// **只来自平台依赖**（forge / neoforge / minecraft）的 side 值，如 `CLIENT`。
    ///
    /// ⚠ 这里绝不能塞「全部依赖的 side」。Forge 的
    /// `[[dependencies.X]] side=` 说的是**被依赖方**要在哪一侧，不是
    /// 声明它的模组属于哪一侧。一个服务端必需的模组完全可以顺带声明
    /// 一个 `side = "CLIENT"` 的客户端可选依赖；把那个 CLIENT 当成它
    /// 自己的属性，就会把它判成「仅客户端」——本项目最怕的漏装。
    ///
    /// ⚠ 同时注意：即便只看平台依赖，`BOTH` 也**零信息量**。
    /// `minecraft` 依赖几乎恒写 `BOTH`，它只说明「原版两端都有」。
    /// 判定只看两件事：出现 `SERVER`（本模组要在服务端跑）、
    /// 以及**全部都是 `CLIENT`**（本模组只在客户端）。
    pub dependency_sides: Vec<String>,
    /// Fabric/Quilt 的 environment 原文
    pub environment: Option<String>,
    /// 元数据里声明的入口点名，如 `net.fabricmc.api.ClientModInitializer`
    pub entrypoints: Vec<String>,
    /// Forge/NeoForge 的 `displayTest` 原文。
    ///
    /// `IGNORE_SERVER_VERSION` 的含义是「客户端与服务端版本不同也照常连接」，
    /// 社区普遍用它标记「服务端装不装无所谓」的纯客户端模组。
    /// 覆盖率不高（实测 20 个样本里只有 1 个），只能当辅助信号。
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
        // 平台依赖的三条规则。顺序是刻意的：
        // `SERVER` 排在最前，`CLIENT` 在最后。理由是本项目的不对称代价——
        // 漏装会让服务端启动直接崩，多装只占几百 KB。
        //
        // ⚠ **`BOTH` 不是一条规则，这是本轮修掉的真实缺陷。**
        // `[[dependencies.X]] side=` 描述的是**被依赖方**要在哪一侧，
        // 不是声明它的模组属于哪一侧。`minecraft` 依赖几乎恒写 `BOTH`
        // （实测 20 个真实 jar 里 7 个含 `minecraft:BOTH`），于是旧规则
        // `dep-side-both` 把 12/20 个模组一律判成「两端都要」，
        // 其中 4 个官方明确「服务端不支持」（betterf3 / oculus /
        // sodium / embeddium_extra）。
        //
        // 更糟的是它的置信度是 `Certain`，而 `scanner` 只对「待确认」的
        // 条目做远程查询——**一旦误判，就再也不会去问 MC百科 / Modrinth**。
        // 用户看到的「本地写着 BOTH、MC百科写着服务端不能装」正是这么来的。
        //
        // 现在的判据只有两条，且都真正表达「本模组属于哪一侧」：
        //   - 出现 `SERVER` 平台依赖 → 本模组要在服务端装配；
        //   - **全部**平台依赖都是 `CLIENT` → 本模组只在客户端。
        // 其余情况（含只有 `BOTH`、或没写 side）一律不构成结论。
        Rule {
            id: "dep-side-server".into(),
            description: "平台依赖声明 side=SERVER，服务端确实需要它".into(),
            when: Trigger::DependencySide {
                side: "SERVER".into(),
            },
            verdict: SideRequirement::BothSides,
            enabled: true,
        },
        Rule {
            id: "dep-side-all-client".into(),
            description: "全部平台依赖都声明 side=CLIENT，说明本模组只要求客户端".into(),
            when: Trigger::DependencySidesAll {
                side: "CLIENT".into(),
            },
            verdict: SideRequirement::DisplayOnly,
            enabled: true,
        },
        // displayTest 的覆盖率很低（实测 20 个样本只有 1 个），所以只作辅助：
        // 它在「平台依赖全 CLIENT」之后、`environment` 之前，
        // 因为它是作者显式写的，比 environment 的默认值可信。
        Rule {
            id: "display-test-ignore-server".into(),
            description: "元数据声明 displayTest=IGNORE_SERVER_VERSION，服务端版本不参与校验"
                .into(),
            when: Trigger::DisplayTestEquals {
                value: "IGNORE_SERVER_VERSION".into(),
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
            id: "env-both".into(),
            description: "environment 声明为 * 表示两端都用".into(),
            when: Trigger::EnvironmentEquals { value: "*".into() },
            verdict: SideRequirement::BothSides,
            enabled: true,
        },
        Rule {
            id: "server-entrypoint".into(),
            description: "入口点里出现 server，说明服务端有装配需求".into(),
            when: Trigger::EntrypointShape {
                shape: EntrypointShape::HasServerEntry,
            },
            verdict: SideRequirement::BothSides,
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
/// 注意这里对「只声明客户端入口点」的处理：**不直接判为仅客户端**。
/// 很多模组的入口点声明不全，一个只有 client 入口的模组，服务端可能
/// 仍需要它来注册内容。这里给出 `DisplayOnly` 但置信度只到 `Probable`，
/// 后续联网环节可以推翻它。
pub fn evaluate(input: &LocalInput, rules: &RuleSet) -> LocalOutcome {
    let shape = classify_entrypoints(&input.entrypoints, &rules.client_entrypoint_hints);

    for rule in rules.rules.iter().filter(|r| r.enabled) {
        if !matches(&rule.when, input, shape) {
            continue;
        }

        // 「仅客户端入口」这条不构成确定证据，降一档置信度，
        // 让远程来源有机会覆盖它。
        let confidence = if rule.when_entrypoint_only() {
            Confidence::Probable
        } else {
            Confidence::Certain
        };

        let rationale = build_rationale(rule, input, shape);
        let evidence = Evidence::new(
            "local-metadata",
            "本地元数据",
            Some(rule.verdict),
            confidence,
            rationale,
        );

        return LocalOutcome {
            rule_id: Some(rule.id.clone()),
            verdict: rule.verdict,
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

impl Rule {
    /// 这条规则是否基于「入口点只声明了客户端」这一较弱信号。
    fn when_entrypoint_only(&self) -> bool {
        matches!(
            self.when,
            Trigger::EntrypointShape {
                shape: EntrypointShape::ClientOnly
            }
        )
    }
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
        // 「全部都是」而不是「存在一个」：只要有一条平台依赖说的是别的
        // 一侧，就不能推「本模组只在客户端」。空集合也不算命中——
        // 没有平台依赖时这个信号本身就不存在。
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
            // 显式的 server 入口才说明服务端要装；main 只算「通用初始化」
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
    fn 依赖side优先于环境() {
        let rules = RuleSet::default();
        let input = LocalInput {
            loader: Loader::Forge,
            dependency_sides: vec!["SERVER".into()],
            ..Default::default()
        };
        let out = evaluate(&input, &rules);
        assert_eq!(out.verdict, SideRequirement::BothSides);
        assert_eq!(out.rule_id.as_deref(), Some("dep-side-server"));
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
    fn 显式_server_入口判为两端都需要() {
        let rules = RuleSet::default();
        let input = LocalInput {
            loader: Loader::Forge,
            entrypoints: vec!["server".into()],
            ..Default::default()
        };
        let out = evaluate(&input, &rules);
        assert_eq!(out.verdict, SideRequirement::BothSides);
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
    fn 规则顺序即优先级() {
        // 同时有 CLIENT 与 SERVER 的平台依赖时，SERVER 必须胜出：
        // 只要有一个平台依赖要求服务端，就不能判成仅客户端。
        let rules = RuleSet::default();
        let input = LocalInput {
            loader: Loader::Forge,
            dependency_sides: vec!["CLIENT".into(), "SERVER".into()],
            ..Default::default()
        };
        let out = evaluate(&input, &rules);
        assert_eq!(
            out.rule_id.as_deref(),
            Some("dep-side-server"),
            "同时存在 CLIENT 与 SERVER 时必须保留到服务端"
        );
        assert_eq!(out.verdict, SideRequirement::BothSides);
    }

    #[test]
    fn 只有客户端平台依赖时才判仅客户端() {
        let rules = RuleSet::default();
        let input = LocalInput {
            loader: Loader::Forge,
            dependency_sides: vec!["CLIENT".into()],
            ..Default::default()
        };
        let out = evaluate(&input, &rules);
        assert_eq!(out.rule_id.as_deref(), Some("dep-side-all-client"));
        assert_eq!(out.verdict, SideRequirement::DisplayOnly);
    }

    /// ⚠ 本轮修掉的真实缺陷：`side="BOTH"` 曾被当成「本模组两端都要」。
    ///
    /// `[[dependencies.X]] side=` 描述的是**被依赖方**要在哪一侧。
    /// `minecraft` 依赖几乎恒写 `BOTH`，它只说明「原版两端都有」，
    /// 对本模组属于哪一侧**零信息**。
    ///
    /// 实测反例（20 个真实 jar 里 4 个）：betterf3 只有 `minecraft:BOTH`、
    /// oculus 只有 `forge:BOTH`、sodium 只有 `neoforge:BOTH`，
    /// 三者官方都明确「服务端不支持」。
    #[test]
    fn 平台依赖写_both_不构成结论() {
        let rules = RuleSet::default();
        for sides in [
            vec!["BOTH".to_string()],
            vec!["BOTH".to_string(), "BOTH".to_string()],
        ] {
            let input = LocalInput {
                loader: Loader::NeoForge,
                dependency_sides: sides.clone(),
                ..Default::default()
            };
            let out = evaluate(&input, &rules);
            assert_eq!(
                out.verdict,
                SideRequirement::Unresolved,
                "平台依赖只有 BOTH（{sides:?}）时不能给出任何结论——\
                 这是「本地写 BOTH、MC百科写服务端不能装」的根因"
            );
        }
    }

    /// `BOTH` 与 `CLIENT` 混在一起时也不能判仅客户端：
    /// 有一条平台依赖说的是别的方向，就说明「全 CLIENT」不成立。
    #[test]
    fn 混合_both_与_client_不判仅客户端() {
        let rules = RuleSet::default();
        let input = LocalInput {
            loader: Loader::NeoForge,
            dependency_sides: vec!["BOTH".into(), "CLIENT".into()],
            ..Default::default()
        };
        let out = evaluate(&input, &rules);
        assert_eq!(
            out.verdict,
            SideRequirement::Unresolved,
            "不是「全部 CLIENT」就不能判仅客户端"
        );
    }

    #[test]
    fn 平台依赖全是_client_判仅客户端() {
        let rules = RuleSet::default();
        let input = LocalInput {
            loader: Loader::NeoForge,
            dependency_sides: vec!["CLIENT".into(), "CLIENT".into()],
            ..Default::default()
        };
        let out = evaluate(&input, &rules);
        assert_eq!(out.rule_id.as_deref(), Some("dep-side-all-client"));
        assert_eq!(out.verdict, SideRequirement::DisplayOnly);
    }

    /// 空集合不能被 `all()` 的真空真骗过去。
    #[test]
    fn 没有平台依赖时不算全部_client() {
        let rules = RuleSet::default();
        let input = LocalInput {
            loader: Loader::NeoForge,
            dependency_sides: Vec::new(),
            ..Default::default()
        };
        let out = evaluate(&input, &rules);
        assert_ne!(out.rule_id.as_deref(), Some("dep-side-all-client"));
    }

    #[test]
    fn display_test_忽略服务端版本判为仅客户端() {
        let rules = RuleSet::default();
        let input = LocalInput {
            loader: Loader::NeoForge,
            display_test: Some("IGNORE_SERVER_VERSION".into()),
            ..Default::default()
        };
        let out = evaluate(&input, &rules);
        assert_eq!(out.rule_id.as_deref(), Some("display-test-ignore-server"));
        assert_eq!(out.verdict, SideRequirement::DisplayOnly);
    }

    /// `MATCH_VERSION`（默认值）不能被当成仅客户端。
    #[test]
    fn display_test_默认值不构成结论() {
        let rules = RuleSet::default();
        let input = LocalInput {
            loader: Loader::NeoForge,
            display_test: Some("MATCH_VERSION".into()),
            ..Default::default()
        };
        let out = evaluate(&input, &rules);
        assert_ne!(out.rule_id.as_deref(), Some("display-test-ignore-server"));
    }

    /// `SERVER` 优先于 `displayTest`：两者同时出现时按「服务端确实需要」处理，
    /// 理由是不对称代价（漏装会崩，多装只占空间）。
    #[test]
    fn server_依赖优先于_display_test() {
        let rules = RuleSet::default();
        let input = LocalInput {
            loader: Loader::NeoForge,
            dependency_sides: vec!["SERVER".into()],
            display_test: Some("IGNORE_SERVER_VERSION".into()),
            ..Default::default()
        };
        let out = evaluate(&input, &rules);
        assert_eq!(out.rule_id.as_deref(), Some("dep-side-server"));
        assert_eq!(out.verdict, SideRequirement::BothSides);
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
