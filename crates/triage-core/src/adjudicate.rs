//! 证据聚合：把多条证据裁决成一个结论。
//!
//! 这是与「每个数据源轮流尝试、命中第一个就用」的做法的关键区别。
//! 轮流尝试的问题是：先查到的弱证据会挡住后面更强的证据。
//! 聚合的做法是收集完再裁决，且明确记录反证。

use crate::model::{Confidence, Evidence, SideRequirement, Verdict};

/// 裁决策略。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Policy {
    /// 最高置信度优先；同分时先到者胜（先到的通常是更权威的接口）
    HighestConfidenceWins,
    /// 只要有任何确定证据支持「两端都需要」，就采信它
    ///
    /// 这是保守取向：宁可多装一个模组，也不要漏装导致服务端崩。
    #[default]
    PreferServerWhenConfident,
}

/// 一条证据是否**指向某个具体分类**。
///
/// ⚠ 这个判断必须只有一处实现，且两条选胜者路径与后面的划分循环
/// 都要用它。历史上这里出过一个真实缺陷：
/// `pick_by_confidence` 把 `Some(Unresolved)` 当正常候选，
/// 而 `pick_conservative` 把它当 `None` 忽略，于是同一个证据集
/// 在两条策略下被划分到不同的桶里；更糟的是划分循环里
/// `Some(_) => dissenting.push(e)` 会把「没查清」推进**反证**——
/// 界面上打出「来源之间存在分歧」，而实际上没有任何来源反对。
///
/// 语义上的依据很直接：`Unresolved` 的意思是「这条证据没能查清」，
/// 它既不支持任何一个分类，也不反对任何一个分类。
/// 它和 `None`（「这条证据本身不指向分类」）的区别只在**措辞**上，
/// 在裁决里必须同等对待——两者都进 `inconclusive`。
fn points_to_requirement(supports: Option<SideRequirement>) -> Option<SideRequirement> {
    match supports {
        Some(SideRequirement::BothSides) => Some(SideRequirement::BothSides),
        Some(SideRequirement::DisplayOnly) => Some(SideRequirement::DisplayOnly),
        // 「没查清」与「无所指」在裁决里等价：都不指向任何分类
        Some(SideRequirement::Unresolved) | None => None,
    }
}

/// 把证据集合裁决成结论。
pub fn adjudicate(evidence: Vec<Evidence>, policy: Policy) -> Verdict {
    // 先按策略选出胜出的分类
    let winner = match policy {
        Policy::HighestConfidenceWins => pick_by_confidence(&evidence),
        Policy::PreferServerWhenConfident => pick_conservative(&evidence),
    };

    let Some(winner) = winner else {
        // 没有任何证据指向某个分类
        return Verdict {
            requirement: SideRequirement::Unresolved,
            supporting: Vec::new(),
            dissenting: Vec::new(),
            inconclusive: evidence,
        };
    };

    let mut supporting = Vec::new();
    let mut dissenting = Vec::new();
    let mut inconclusive = Vec::new();

    for e in evidence {
        // ⚠ `Hint` 一律进 `inconclusive`，即使它指向某个分类。
        //
        // 语义上它确实「指向」了，但它不参与裁决——把它记成 `dissenting`
        // 会在界面上打出「来源之间存在分歧」，而那条「分歧」其实只是
        // 一个按文件名猜出来的提示。用户看到的分歧必须是真的分歧。
        //
        // 这条与 `pick_conservative` / `pick_by_confidence` 里跳过 Hint
        // 是同一件事的两面：既然它不参与竞选，它也不该被算作某一方的票。
        if e.confidence == Confidence::Hint {
            inconclusive.push(e);
            continue;
        }
        // ⚠ 这里必须走 `points_to_requirement` 而不是直接匹配 `e.supports`。
        // 直接写 `Some(_) => dissenting.push(e)` 会把 `Some(Unresolved)`
        // 算成反证——见上面那个函数的注释。
        match points_to_requirement(e.supports) {
            Some(s) if s == winner => supporting.push(e),
            Some(_) => dissenting.push(e),
            None => inconclusive.push(e),
        }
    }

    // 支撑证据按置信度降序，界面上一眼能看出主要依据。
    // 用 Reverse 包一层而不是 sort_by(|a, b| b.cmp(a))：降序意图写在键上，
    // 一眼能看出这是「高的在前」，而不是要靠读闭包里谁减谁来推断。
    supporting.sort_by_key(|e| std::cmp::Reverse(e.confidence));
    dissenting.sort_by_key(|e| std::cmp::Reverse(e.confidence));

    Verdict {
        requirement: winner,
        supporting,
        dissenting,
        inconclusive,
    }
}

/// 最高置信度胜出；同置信度时保留先到的。
///
/// ⚠ `Confidence::Hint` 不参与竞选：`model.rs` 对它的定义是「仅供展示，
/// 不参与裁决」。这里必须与 [`pick_conservative`] 保持一致——
/// 两处对同一条 Hint 给出相反结论的话，「Hint 是否参与」这件事就没有
/// 唯一答案了，而它的后果是漏装方向（见 `pick_conservative` 的说明）。
fn pick_by_confidence(evidence: &[Evidence]) -> Option<SideRequirement> {
    let mut best: Option<(Confidence, SideRequirement)> = None;
    for e in evidence {
        // 「没查清」不参与竞选：它不指向任何分类
        let Some(supports) = points_to_requirement(e.supports) else {
            continue;
        };
        // 「推测」也不参与竞选：它是提示，不是证据
        if e.confidence == Confidence::Hint {
            continue;
        }
        match best {
            Some((c, _)) if e.confidence <= c => {}
            _ => best = Some((e.confidence, supports)),
        }
    }
    best.map(|(_, s)| s)
}

/// 保守取向：确定的「两端都需要」优先于「仅客户端」。
///
/// 理由是不对称代价。把需要服务端的模组判成仅客户端，服务端启动会因
/// 缺失注册内容而失败，用户直接无法开服；反之只是多装了一个用不上的
/// 模组，占几百 KB。所以有确定的服务端证据就采信。
///
/// ## ⚠ `Confidence::Hint` 不参与裁决
///
/// `model.rs` 对 `Hint` 的定义是「仅供展示，不参与裁决：比如从文件名猜
/// 出来的东西」。这里必须真的兑现那句话：
///
/// - `Hint` 级证据**不参与竞选**，全部归入 `inconclusive`；
/// - 尤其不能让它单独把模组定成 `DisplayOnly`——那是**漏装方向**：
///   一条「文件名看着像客户端模组」的猜测就能把一个库模组剔出服务端包，
///   而依赖它的模组会在装载时抛 `NoClassDefFoundError`。
///
/// 曾经的实现对 `DisplayOnly` 分支完全不看置信度，于是单条
/// `DisplayOnly(Hint)` 就能产出确定结论，且两条策略（本函数与
/// [`pick_by_confidence`]）对同一输入给出**相反**结果。
fn pick_conservative(evidence: &[Evidence]) -> Option<SideRequirement> {
    let mut saw_display_only = false;
    let mut saw_both_sides_weak = false;

    for e in evidence {
        // `Hint` 只是提示，不参与竞选（与 `model.rs` 的契约一致）
        if e.confidence == Confidence::Hint {
            continue;
        }
        match (points_to_requirement(e.supports), e.confidence) {
            (Some(SideRequirement::BothSides), Confidence::Certain) => {
                return Some(SideRequirement::BothSides);
            }
            (Some(SideRequirement::BothSides), _) => saw_both_sides_weak = true,
            (Some(SideRequirement::DisplayOnly), _) => saw_display_only = true,
            // 「没查清」与「无所指」在这里都不参与竞选
            (Some(SideRequirement::Unresolved) | None, _) => {}
        }
    }

    // 有较弱的「两端都需要」证据也算数——同样是保守取向
    if saw_both_sides_weak {
        return Some(SideRequirement::BothSides);
    }
    if saw_display_only {
        return Some(SideRequirement::DisplayOnly);
    }
    None
}

/// 是否需要二次筛查。
///
/// 只对待确认的条目重跑：已经确定的条目再查一遍没有收益，只会浪费
/// 请求配额。这个判断放在这里而不是调用方，是为了让「要不要复筛」
/// 成为聚合逻辑的一部分，有单测覆盖。
pub fn needs_recheck(verdict: &Verdict) -> bool {
    verdict.requirement == SideRequirement::Unresolved
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(supports: Option<SideRequirement>, confidence: Confidence) -> Evidence {
        Evidence::new("t", "测试源", supports, confidence, "测试理由")
    }

    #[test]
    fn 无证据时结果为待确认() {
        let v = adjudicate(vec![], Policy::default());
        assert_eq!(v.requirement, SideRequirement::Unresolved);
        assert!(v.supporting.is_empty());
    }

    #[test]
    fn 只有不指向分类的证据也保持待确认() {
        let v = adjudicate(vec![ev(None, Confidence::Hint)], Policy::default());
        assert_eq!(v.requirement, SideRequirement::Unresolved);
        assert_eq!(v.inconclusive.len(), 1);
    }

    #[test]
    fn 保守策略下确定的服务端证据胜出() {
        let v = adjudicate(
            vec![
                ev(Some(SideRequirement::DisplayOnly), Confidence::Certain),
                ev(Some(SideRequirement::BothSides), Confidence::Certain),
            ],
            Policy::PreferServerWhenConfident,
        );
        assert_eq!(v.requirement, SideRequirement::BothSides);
        assert!(v.is_contested());
        assert_eq!(v.dissenting.len(), 1);
    }

    #[test]
    fn 最高置信度策略下弱证据不敌强证据() {
        let v = adjudicate(
            vec![
                ev(Some(SideRequirement::BothSides), Confidence::Hint),
                ev(Some(SideRequirement::DisplayOnly), Confidence::Certain),
            ],
            Policy::HighestConfidenceWins,
        );
        assert_eq!(v.requirement, SideRequirement::DisplayOnly);
    }

    #[test]
    fn 反证被记录而不是被丢弃() {
        let v = adjudicate(
            vec![
                ev(Some(SideRequirement::BothSides), Confidence::Certain),
                ev(Some(SideRequirement::DisplayOnly), Confidence::Probable),
                ev(None, Confidence::Hint),
            ],
            Policy::default(),
        );
        assert_eq!(v.supporting.len(), 1);
        assert_eq!(v.dissenting.len(), 1);
        assert_eq!(v.inconclusive.len(), 1);
        assert!(v.is_contested());
    }

    #[test]
    fn 支撑证据按置信度排序() {
        let v = adjudicate(
            vec![
                ev(Some(SideRequirement::BothSides), Confidence::Hint),
                ev(Some(SideRequirement::BothSides), Confidence::Certain),
            ],
            Policy::default(),
        );
        assert_eq!(v.supporting[0].confidence, Confidence::Certain);
    }

    #[test]
    fn 只有待确认才需要复筛() {
        let v = adjudicate(vec![], Policy::default());
        assert!(needs_recheck(&v));

        let v = adjudicate(
            vec![ev(Some(SideRequirement::BothSides), Confidence::Certain)],
            Policy::default(),
        );
        assert!(!needs_recheck(&v));
    }

    /// `Hint` 级证据不参与裁决——这是 `model.rs` 写明的契约。
    ///
    /// 曾经 `pick_conservative` 对 `DisplayOnly` 分支完全不看置信度，
    /// 于是单条 `DisplayOnly(Hint)` 就产出确定结论。那是**漏装方向**：
    /// 一条「文件名看着像客户端模组」的猜测就能把库模组剔出服务端包。
    #[test]
    fn 推测级证据不能定死结论() {
        let v = adjudicate(
            vec![ev(Some(SideRequirement::DisplayOnly), Confidence::Hint)],
            Policy::default(),
        );
        assert_eq!(
            v.requirement,
            SideRequirement::Unresolved,
            "单条 Hint 不能把模组判成仅客户端"
        );
        assert!(v.supporting.is_empty());
        assert_eq!(v.inconclusive.len(), 1, "Hint 应当落进 inconclusive");
    }

    /// 两条策略对同一条 Hint 输入必须给出一致结论（都是「没定论」）。
    #[test]
    fn 两条策略对_hint_输入结论一致() {
        let evidence = vec![ev(Some(SideRequirement::DisplayOnly), Confidence::Hint)];
        let conservative = adjudicate(evidence.clone(), Policy::PreferServerWhenConfident);
        let by_confidence = adjudicate(evidence, Policy::HighestConfidenceWins);
        assert_eq!(
            conservative.requirement, by_confidence.requirement,
            "两条策略对同一输入给出相反结论，说明 Hint 是否参与这件事在两处实现里不一致"
        );
        assert_eq!(conservative.requirement, SideRequirement::Unresolved);
    }

    /// Hint 不参与竞选，但 `Probable` / `Certain` 照常生效。
    ///
    /// 注意那条 Hint 级 `BothSides` 的去向：它归入 `inconclusive`。
    /// 「不参与竞选」与「被算作某一方的票」是两件事——把它记成反证
    /// 会在界面上打出「来源之间存在分歧」，而那条「分歧」其实只是一个
    /// 按文件名猜出来的提示。用户看到的分歧必须是真的分歧。
    #[test]
    fn 非_hint_证据仍然参与裁决() {
        let v = adjudicate(
            vec![ev(Some(SideRequirement::DisplayOnly), Confidence::Probable)],
            Policy::default(),
        );
        assert_eq!(v.requirement, SideRequirement::DisplayOnly);

        // Hint 与 Probable 混在一起：Hint 被忽略，Probable 生效
        let v = adjudicate(
            vec![
                ev(Some(SideRequirement::BothSides), Confidence::Hint),
                ev(Some(SideRequirement::DisplayOnly), Confidence::Probable),
            ],
            Policy::default(),
        );
        assert_eq!(
            v.requirement,
            SideRequirement::DisplayOnly,
            "Hint 级的 BothSides 不该压过 Probable 级的 DisplayOnly"
        );
        assert_eq!(v.supporting.len(), 1, "Probable 那条是支撑证据");
        assert_eq!(
            v.dissenting.len(),
            0,
            "Hint 不算反证——它不参与裁决，也就不是某一方的票"
        );
        assert_eq!(v.inconclusive.len(), 1, "那条 Hint 要落进 inconclusive");
    }
}
