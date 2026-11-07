//! 属性测试：`adjudicate` 的证据聚合不变量。
//!
//! 与同目录的 `properties.rs` 分工不同：那边测的是**文本归一化**这条前置链，
//! 这边测的是**证据聚合**这条收口链。`adjudicate` 是判定链上最后一个
//! 做决定的地方——前面所有数据源、所有规则产出的都只是 `Evidence`，
//! 只有这里会把它变成一个用户会照着操作的结论。
//!
//! 为什么这类函数适合属性测试：证据集合的输入空间是
//! 「来源条数 × 指向分类 × 置信度 × 策略」的组合，手写用例只能覆盖
//! 作者想到的几种搭配。而这里的每条不变量都必须对**任意**组合成立；
//! 失败时 proptest 会自动缩减到最小反例，直接指出是哪几条证据把结论带偏了。
//!
//! ⚠ 关于「结论不会比证据更可信」这条：`Verdict` **没有** confidence 字段
//! （见 `model.rs`，它只有 `requirement` 与三类证据列表）。所以这条性质
//! 只能以等价形式表达：结论必须有同向证据支撑，且支撑它的那条主要证据
//! 可信度不高于输入证据的可信度上限。给 `Verdict` 凭空加一个 confidence
//! 字段是改产品语义，不是补测试。
//!
//! ⚠ 本文件不读文件、不连网络：`triage-core` 不含任何 IO，测试也不例外。
//!
//! ## 关于 `Some(SideRequirement::Unresolved)` 这个取值
//!
//! `Evidence.supports` 的类型是 `Option<SideRequirement>`，因此
//! `Some(Unresolved)` 在**类型上合法**，而 `crates/triage-core/src/rules.rs`
//! 的 `evaluate()` 确实会产出它：默认规则表里 `main-entrypoint`、
//! `unknown-loader`、`fallback` 三条规则的 `verdict` 都是 `Unresolved`，
//! 命中后经 `Some(rule.verdict)` 构造证据，再由 `src-tauri/src/scanner.rs`
//! 送进 `adjudicate`。所以这不是可以忽略的退化输入。
//!
//! **该取值与 `None` 在裁决中等价**，两者都表示「这条证据不指向任何分类」，
//! 都由 `adjudicate.rs` 的 `points_to_requirement` 统一归一成 `None`，
//! 于是都落进 `inconclusive`。这个归一只有一处实现，三条路径
//! （两条选胜者 + 划分循环）共用它。
//!
//! 因此本文件**所有**不变量都在**完整输入域**上断言，生成器包含
//! `Some(Unresolved)`，没有为它开任何子域。
//!
//! > 这条等价关系曾经不成立：`pick_by_confidence` 把 `Some(Unresolved)`
//! > 当正常候选，而 `pick_conservative` 把它当 `None` 忽略，于是同一个
//! > 证据集在两条策略下被分到不同的桶；更糟的是划分循环里的
//! > `Some(_) => dissenting.push(e)` 会把「没查清」推进**反证**，
//! > 界面打出「来源之间存在分歧」，而实际上没有任何来源反对。
//! > 本文件的属性测试把它抓了出来，修复后由末尾那条
//! > `待确认证据不应被计入反证` 守着（回归测试，不是属性测试：
//! > 属性测试断言「形状」，那条断言**一个具体取值该进哪个桶**，是业务语义）。

use proptest::prelude::*;
use triage_core::{Confidence, Evidence, Policy, SideRequirement, adjudicate};

/// 生成任意「指向分类」取值，**包含** `Some(Unresolved)`。
///
/// 为什么必须包含它：类型允许、`rules.rs` 也确实会产出它（见文件头说明）。
/// 只按「当前调用方怎么写」生成输入，等于把测试绑在调用方的现状上——
/// 将来某个来源一旦开始产出它，测试早就替它开了绿灯。
fn any_supports() -> impl Strategy<Value = Option<SideRequirement>> {
    prop_oneof![
        Just(None),
        Just(Some(SideRequirement::BothSides)),
        Just(Some(SideRequirement::DisplayOnly)),
        Just(Some(SideRequirement::Unresolved)),
    ]
}

/// 生成三档置信度。
///
/// 三档都要覆盖：`Certain` 是保守策略的触发条件，`Hint` 是
/// `HighestConfidenceWins` 下必须输给别人的那一档。漏掉任何一档，
/// 就会漏掉「跨档比较」这一类最容易写错的路径。
fn any_confidence() -> impl Strategy<Value = Confidence> {
    prop_oneof![
        Just(Confidence::Hint),
        Just(Confidence::Probable),
        Just(Confidence::Certain),
    ]
}

/// 生成任意裁决策略。
fn any_policy() -> impl Strategy<Value = Policy> {
    prop_oneof![
        Just(Policy::HighestConfidenceWins),
        Just(Policy::PreferServerWhenConfident),
    ]
}

/// 按给定的「指向分类」生成器造一个证据集合（0 到 7 条）。
///
/// `provider` 用下标编号，保证**每条证据的身份唯一**：
/// 守恒类断言要按身份比对「进去的是这几条、出来还是这几条」，
/// 若允许重名，条数对得上也可能掩盖「A 被丢了、B 被复制了一份」。
fn evidence_set_with(
    supports: impl Strategy<Value = Option<SideRequirement>> + 'static,
) -> impl Strategy<Value = Vec<Evidence>> {
    proptest::collection::vec((supports, any_confidence()), 0..8).prop_map(|rows| {
        rows.into_iter()
            .enumerate()
            .map(|(i, (supports, confidence))| {
                Evidence::new(
                    format!("源-{i}"),
                    format!("来源 {i}"),
                    supports,
                    confidence,
                    format!("理由 {i}"),
                )
            })
            .collect()
    })
}

/// 完整输入域的证据集合（含 `Some(Unresolved)`）。
///
/// 现在**所有**不变量都跑在这个全域上：缺陷修好后，「一条证据指向什么」
/// 收敛成了 `adjudicate.rs` 的 `points_to_requirement` 一处实现，
/// 划分形状类的不变量也就不再需要缩范围了。
fn any_evidence_set() -> impl Strategy<Value = Vec<Evidence>> {
    evidence_set_with(any_supports())
}

proptest! {
    /// 空证据集在**两种策略**下都必须给出「待确认」，且三类证据全空。
    ///
    /// 为什么重要：`Unresolved` 的语义是「没查清」，而「一条证据都没有」
    /// 是最彻底的没查清。若这里返回了 `BothSides` 或 `DisplayOnly`，
    /// 就意味着程序能在零依据的情况下凭空分类，而用户会照着这个结论
    /// 往服务端搬文件。
    ///
    /// 这条也顺带钉死两种策略在空输入上的行为一致：保守策略只是
    /// 「更愿意相信服务端证据」，不是「没有证据也要装」。
    #[test]
    fn 空证据集在两种策略下都待确认(policy in any_policy()) {
        let verdict = adjudicate(Vec::new(), policy);

        prop_assert_eq!(
            verdict.requirement,
            SideRequirement::Unresolved,
            "策略 {:?} 下空证据集给出了结论",
            policy
        );
        prop_assert!(verdict.supporting.is_empty(), "空输入的支撑证据应为空");
        prop_assert!(verdict.dissenting.is_empty(), "空输入的反对证据应为空");
        prop_assert!(verdict.inconclusive.is_empty(), "空输入的无结论证据应为空");
    }

    /// 结论非「待确认」时，必须有同向证据支撑，且结论不会落在三分类之外。
    ///
    /// 为什么重要：用户点开一条结论，看到的就是 `supporting` 这份列表。
    /// 若结论是 `BothSides` 而 `supporting` 为空，界面展开后是一片空白——
    /// 程序下了一个断言，却拿不出任何支撑它的话。这比给不出结论更糟：
    /// 待确认至少诚实，空支撑的结论是在冒充「有依据」。
    ///
    /// 后半段（「三分类之外」）本来由类型系统保证，这里仍然断言一次，
    /// 是为了给「给 `SideRequirement` 加第四类」这件事留一道显式关卡：
    /// 加变体时先让这条测试变红，提醒同步前端契约
    /// （参照 `loader_contract.rs` 对 `Loader` 的做法）。
    #[test]
    fn 非待确认的结论必定有同向证据支撑(
        evidence in any_evidence_set(),
        policy in any_policy(),
    ) {
        let input_len = evidence.len();
        let verdict = adjudicate(evidence, policy);

        prop_assert!(
            matches!(
                verdict.requirement,
                SideRequirement::BothSides
                    | SideRequirement::DisplayOnly
                    | SideRequirement::Unresolved
            ),
            "出现三分类之外的结论: {:?}",
            verdict.requirement
        );

        if verdict.requirement != SideRequirement::Unresolved {
            prop_assert!(
                !verdict.supporting.is_empty(),
                "结论 {:?} 没有任何同向证据支撑（输入 {} 条）",
                verdict.requirement,
                input_len
            );
            for e in &verdict.supporting {
                prop_assert_eq!(
                    e.supports,
                    Some(verdict.requirement),
                    "支撑列表里混进了不同向的证据: {:?}",
                    e.provider
                );
            }
        }
    }

    /// 结论所依据的那条主要证据，可信度不得超过输入证据的可信度上限。
    ///
    /// 为什么重要：`Verdict` 没有自己的 confidence 字段，界面上展示的
    /// 「这个结论有多可信」完全由 `primary_evidence()` 那条证据代为表达。
    /// 一旦主要证据的可信度高于输入里的任何一条，就等于聚合层**凭空提升**
    /// 了可信度——用户看到「确定」，而实际上所有来源都只是「推测」。
    /// 这是比结论本身出错更隐蔽的一类错误：结论可能是对的，依据却是编的。
    #[test]
    fn 主要证据的可信度不超过输入上限(
        evidence in any_evidence_set(),
        policy in any_policy(),
    ) {
        let ceiling = evidence.iter().map(|e| e.confidence).max();
        let verdict = adjudicate(evidence, policy);

        if let Some(primary) = verdict.primary_evidence() {
            let ceiling = ceiling.expect("有主要证据就必然有输入证据");
            prop_assert!(
                primary.confidence <= ceiling,
                "主要证据可信度 {:?} 高于输入上限 {:?}（来源 {}）",
                primary.confidence,
                ceiling,
                primary.provider
            );
        }
    }

    /// 证据守恒：三类证据合起来必须**恰好**是输入的那几条，不丢也不重复。
    ///
    /// 为什么重要：这是「保留反证」这条设计的守门测试。项目曾经有过
    /// 「首个来源给出任意分类证据就 break」的写法，后果是较弱的
    /// 「仅客户端」能屏蔽后面权威的「两端都需要」，而且反证永远是空的。
    /// 那种实现下，条数守恒**依然成立**（因为它压根没收集完），
    /// 所以这里按 `provider` 身份逐条比对，而不是只数个数：
    /// 只数个数的话，「丢了一条支撑 + 复制了一条无结论」也能凑出正确总数。
    #[test]
    fn 证据不丢失也不重复(
        evidence in any_evidence_set(),
        policy in any_policy(),
    ) {
        let mut expected: Vec<String> = evidence.iter().map(|e| e.provider.clone()).collect();
        let verdict = adjudicate(evidence, policy);

        let mut actual: Vec<String> = verdict
            .supporting
            .iter()
            .chain(&verdict.dissenting)
            .chain(&verdict.inconclusive)
            .map(|e| e.provider.clone())
            .collect();

        prop_assert_eq!(
            actual.len(),
            expected.len(),
            "三类证据合计 {} 条，输入 {} 条",
            actual.len(),
            expected.len()
        );

        expected.sort();
        actual.sort();
        prop_assert_eq!(
            actual,
            expected,
            "证据身份不一致：进去的和出来的不是同一批（策略 {:?}）",
            policy
        );
    }

    /// 三类证据按指向严格互斥：支撑同向、反对异向、无结论不指向任何分类。
    ///
    /// 为什么重要：界面上「矛盾」这个标记直接由 `dissenting` 是否非空决定
    /// （`Verdict::is_contested`，见 `ResultsTable.tsx` 与 `report.rs`）。
    /// 如果一条证据同时被算进支撑和反对，或者反向证据被错放进
    /// `inconclusive`，那么「有来源互相矛盾」这件事就会静默消失——
    /// 而这恰恰是用户最需要看到的一类信号。
    ///
    /// ⚠ `inconclusive` 的判据是「**不指向任何分类**」，而不是「`supports == None`」。
    /// `Some(Unresolved)` 与 `None` 在裁决里等价（由 `adjudicate.rs` 的
    /// `points_to_requirement` 统一），两者都该落在这里。把它写成
    /// `e.supports == None` 会漏掉「没查清」这一类，而那正是本文件最初
    /// 抓到的那个缺陷的形态。
    #[test]
    fn 三类证据按指向互斥(
        evidence in any_evidence_set(),
        policy in any_policy(),
    ) {
        let verdict = adjudicate(evidence, policy);
        let winner = verdict.requirement;

        for e in &verdict.supporting {
            prop_assert_eq!(
                e.supports,
                Some(winner),
                "支撑列表里出现了不指向结论的证据: {:?}",
                e.provider
            );
        }
        for e in &verdict.dissenting {
            prop_assert!(
                matches!(
                    e.supports,
                    Some(
                        SideRequirement::BothSides | SideRequirement::DisplayOnly
                    )
                ) && e.supports != Some(winner),
                "反对列表里出现了指向结论或不指向任何分类的证据: {:?}",
                e.provider
            );
            // 「反对」必须是真的反对：Hint 不参与裁决，也就不该被算成某一方的票
            prop_assert!(
                e.confidence != Confidence::Hint,
                "Hint 级证据不该出现在反对列表里（它不参与裁决）: {:?}",
                e.provider
            );
        }
        for e in &verdict.inconclusive {
            // 无结论列表里允许两类：不指向任何分类的（None/Unresolved），
            // 以及 **Hint 级**证据——后者可能指向某个分类，但它不参与裁决，
            // 所以归入「没结论」而不是「反对」。
            let acceptable = matches!(
                e.supports,
                None | Some(SideRequirement::Unresolved)
            ) || e.confidence == Confidence::Hint;
            prop_assert!(
                acceptable,
                "无结论列表里出现了非 Hint 且指向某个分类的证据: {:?}（supports={:?}，confidence={:?}）",
                e.provider,
                e.supports,
                e.confidence
            );
        }
    }

    /// 支撑与反对两类证据都必须按置信度**降序**排列。
    ///
    /// 为什么重要：这是纯展示顺序，但界面靠它「一眼看出主要依据」。
    /// 顺序错了不会让结论出错，只会让人读错重点：列表第一条被当成
    /// 主要理由，而它其实是全表最弱的一条。这类错误不会被任何
    /// 功能测试发现——功能是对的，呈现是骗人的。
    #[test]
    fn 支撑与反对证据按置信度降序(
        evidence in any_evidence_set(),
        policy in any_policy(),
    ) {
        let verdict = adjudicate(evidence, policy);

        for group in [&verdict.supporting, &verdict.dissenting] {
            for pair in group.windows(2) {
                prop_assert!(
                    pair[0].confidence >= pair[1].confidence,
                    "排序被破坏: {:?}（{:?}）排在 {:?}（{:?}）之前",
                    pair[0].provider,
                    pair[0].confidence,
                    pair[1].provider,
                    pair[1].confidence
                );
            }
        }
    }

    /// 保守策略下，只要存在「确定的双端证据」，结论就必须是 `BothSides`。
    ///
    /// 为什么重要：这是整个产品最核心的一条取舍——误判代价不对称。
    /// 把需要服务端的模组判成「仅客户端」，服务端启动会因缺少注册内容
    /// 直接失败，用户开不了服；反过来只是多装一个用不上的模组，占几百 KB。
    /// 所以「有确定的服务端证据就采信」不是启发式，是硬承诺。
    /// 这条测试把它钉死：任何人想给保守策略加一个「但如果有更强的
    /// 仅客户端证据就例外」的聪明分支，这里会立刻变红。
    #[test]
    fn 保守策略下确定的双端证据必定胜出(
        mut evidence in any_evidence_set(),
        position in 0usize..8,
    ) {
        // 把一条「确定的双端证据」插进任意位置，验证它不受位置影响
        let anchor = Evidence::new(
            "锚点",
            "锚点来源",
            Some(SideRequirement::BothSides),
            Confidence::Certain,
            "锚点理由",
        );
        let at = position.min(evidence.len());
        evidence.insert(at, anchor);

        let verdict = adjudicate(evidence, Policy::PreferServerWhenConfident);

        prop_assert_eq!(
            verdict.requirement,
            SideRequirement::BothSides,
            "保守策略下确定的双端证据（插在第 {} 位）没能胜出",
            at
        );
    }

    /// 最高置信度策略下，排序后的首条支撑证据必须取到全局最高置信度。
    ///
    /// 为什么重要：`HighestConfidenceWins` 的语义是「最强的证据说了算」。
    /// 若首条支撑证据不是最强的那条，说明要么选胜者的循环比错了档
    /// （`<=` 写成 `<` 会变成后者覆盖前者），要么排序键写反了。
    /// 两种写法都能让大部分用例照样通过，只有跨档组合才会暴露。
    ///
    /// ⚠ 天花板只算**参与裁决**的证据。两类不算：
    /// - `Some(Unresolved)` 的意思是「这条证据没能查清」，它不指向任何分类；
    /// - `Confidence::Hint` 是「仅供展示，不参与裁决」的提示。
    ///
    /// 把它们算进天花板会让这条断言要求「支撑证据必须达到一个
    /// 根本不参与裁决的置信度」，那是不可能满足的。
    #[test]
    fn 最高置信度策略取到全局最高置信度(
        evidence in any_evidence_set(),
    ) {
        let ceiling = evidence
            .iter()
            .filter(|e| {
                matches!(
                    e.supports,
                    Some(
                        SideRequirement::BothSides | SideRequirement::DisplayOnly
                    )
                ) && e.confidence != Confidence::Hint
            })
            .map(|e| e.confidence)
            .max();

        let verdict = adjudicate(evidence, Policy::HighestConfidenceWins);

        match ceiling {
            // 一条参与裁决且有明确指向的证据都没有 ⇒ 只能是待确认
            None => prop_assert_eq!(verdict.requirement, SideRequirement::Unresolved),
            Some(ceiling) => {
                let first = verdict
                    .supporting
                    .first()
                    .expect("有参与裁决且有指向的证据时必然产生支撑证据");
                prop_assert_eq!(
                    first.confidence,
                    ceiling,
                    "首条支撑证据 {:?} 不是全局最高置信度 {:?}",
                    first.confidence,
                    ceiling
                );
            }
        }
    }

    /// 两种策略得出相同结论时，证据的三类划分必须完全一致。
    ///
    /// 为什么重要：划分只应该取决于「谁赢了」，不应该取决于「用什么策略
    /// 赢的」。若将来有人在划分循环里塞进策略相关的过滤（比如保守策略下
    /// 偷偷丢掉弱反证），就会出现「同一份证据、同一个结论、界面依据不同」
    /// 的怪象——而用户看不出这是策略差异，只会觉得程序前后不一致。
    ///
    /// 这条在**完整输入域**上断言（含 `Some(Unresolved)`）。它能覆盖全域，
    /// 前提是「一条证据指向什么」这个判断只有一处实现
    /// （`adjudicate.rs` 的 `points_to_requirement`）：只要两条策略共用它，
    /// 结论相同时划分必然相同。反过来说，这条测试红了就说明
    /// 有人把某个判断复制成了两份，而两份迟早会走岔。
    #[test]
    fn 结论相同时两类策略的划分一致(
        evidence in any_evidence_set(),
    ) {
        let conservative = adjudicate(evidence.clone(), Policy::PreferServerWhenConfident);
        let by_confidence = adjudicate(evidence, Policy::HighestConfidenceWins);

        // 用 if 而不是 prop_assume!：这条性质本身就是条件性的
        // （「结论相同时」），两种策略给出不同结论是**合法**的差异，
        // 不该被记成「假设失败」。用 prop_assume 会把合法输入算成拒绝，
        // 拒绝率一高，proptest 会以「用例不足」失败——那是假报警。
        if conservative.requirement != by_confidence.requirement {
            return Ok(());
        }

        let names = |group: &[Evidence]| -> Vec<String> {
            group.iter().map(|e| e.provider.clone()).collect()
        };

        prop_assert_eq!(
            names(&conservative.supporting),
            names(&by_confidence.supporting),
            "结论相同但支撑证据划分不同"
        );
        prop_assert_eq!(
            names(&conservative.dissenting),
            names(&by_confidence.dissenting),
            "结论相同但反对证据划分不同"
        );
        prop_assert_eq!(
            names(&conservative.inconclusive),
            names(&by_confidence.inconclusive),
            "结论相同但无结论证据划分不同"
        );
    }
}

/// `Some(SideRequirement::Unresolved)` 的证据**不得**被算进「反证」。
///
/// ## 这条测试在钉什么
///
/// `Evidence.supports` 的类型允许 `Some(Unresolved)`，而
/// `rules.rs::evaluate()` 确实会产出它（`main-entrypoint` / `unknown-loader` /
/// `fallback` 三条规则的 verdict 都是 `Unresolved`）。这类证据的语义是
/// **「这条来源查过了，但没有给出结论」**——它和 `None` 是同一件事的两种写法，
/// 都表示「没查清」，不表示「反对某个结论」。
///
/// ## 这条测试的来历（它抓到过一个真实缺陷）
///
/// 它最初是标了 `#[ignore]` 的「已知缺陷」测试。当时的实现里，
/// `adjudicate` 的两条选胜者路径对 `Some(Unresolved)` 处理不一致：
///
/// - `pick_conservative` 把它当 `None` 忽略；
/// - `pick_by_confidence` 把它当正常候选，于是 `winner` 可能是 `Unresolved`。
///
/// 而一旦 `winner` 是别的分类，划分循环里的 `Some(_) => dissenting.push(e)`
/// 就会把「没查清」的证据推进 `dissenting`。后果是 `is_contested()` 返回 true，
/// 界面与报告打出「来源之间存在分歧」——但实际没有任何来源反对这个结论，
/// 只是有一个来源没查清。
///
/// 修法是把「这条证据是否指向某个具体分类」收敛成一个函数
/// （`adjudicate.rs` 的 `points_to_requirement`），三条路径共用它，
/// 于是 `Some(Unresolved)` 与 `None` 在裁决里彻底等价。
///
/// ## 为什么保留这条测试（而不是修完就删）
///
/// 它是**回归测试**：将来有人「顺手」把划分循环改回直接匹配 `e.supports`，
/// 或者给 `points_to_requirement` 加一个「Unresolved 也算一种指向」的分支，
/// 这条会立刻红。属性测试覆盖不到这个语义——属性测试断言的是「形状」，
/// 而这条断言的是**一个具体取值应该归到哪个桶**，那是业务语义。
#[test]
fn 待确认证据不应被计入反证() {
    let local = Evidence::new(
        "local-metadata",
        "本地元数据",
        Some(SideRequirement::Unresolved),
        Confidence::Certain,
        "元数据没有给出可用依据",
    );
    let remote = Evidence::new(
        "modrinth",
        "Modrinth",
        Some(SideRequirement::DisplayOnly),
        Confidence::Certain,
        "仅客户端",
    );

    let verdict = adjudicate(vec![local, remote], Policy::PreferServerWhenConfident);

    assert_eq!(verdict.requirement, SideRequirement::DisplayOnly);

    // 「没查清」不等于「反对」。这条证据应该落在 inconclusive。
    let offending: Vec<&Evidence> = verdict
        .dissenting
        .iter()
        .filter(|e| e.supports == Some(SideRequirement::Unresolved))
        .collect();
    assert!(
        offending.is_empty(),
        "「待确认」证据被计入了反证：{:?}",
        offending.iter().map(|e| &e.provider).collect::<Vec<_>>()
    );
    assert!(
        !verdict.is_contested(),
        "没有任何来源反对该结论，却被标成「来源之间存在分歧」"
    );
    // 守恒：它必须出现在 inconclusive 里，不能凭空消失
    assert_eq!(
        verdict.inconclusive.len(),
        1,
        "「待确认」证据应当落在 inconclusive，且不丢失"
    );
    assert_eq!(
        verdict.inconclusive[0].supports,
        Some(SideRequirement::Unresolved)
    );
}
