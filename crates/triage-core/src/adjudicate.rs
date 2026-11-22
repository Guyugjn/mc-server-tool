//! 证据聚合：把多条证据裁决成一个结论。
//!
//! 这是与「每个数据源轮流尝试、命中第一个就用」的做法的关键区别。
//! 轮流尝试的问题是：先查到的弱证据会挡住后面更强的证据。
//! 聚合的做法是收集完再裁决，且明确记录反证。

use crate::model::{Confidence, Evidence, SideRequirement, Verdict};

/// 一条证据是否**指向某个具体分类**。
///
/// 选取最高可信度与证据分桶共用这一判断。
/// `Some(Unresolved)` 与 `None` 都不指向具体分类，不参与投票，
/// 并归入 `inconclusive`。
fn points_to_requirement(supports: Option<SideRequirement>) -> Option<SideRequirement> {
    supports.filter(|side| *side != SideRequirement::Unresolved)
}

/// 把证据集合裁决成结论。
pub fn adjudicate(evidence: Vec<Evidence>) -> Verdict {
    let winner = pick_by_confidence(&evidence);

    let Some(winner) = winner else {
        // 存在冲突时保留两边的证据，并通过反证列表让现有界面显示分歧。
        let mut dissenting = Vec::new();
        let mut inconclusive = Vec::new();
        for e in evidence {
            if e.confidence != Confidence::Hint && points_to_requirement(e.supports).is_some() {
                dissenting.push(e);
            } else {
                inconclusive.push(e);
            }
        }
        dissenting.sort_by_key(|e| std::cmp::Reverse(e.confidence));
        return Verdict {
            requirement: SideRequirement::Unresolved,
            supporting: Vec::new(),
            dissenting,
            inconclusive,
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
        // 与选取最高可信度时跳过 Hint 保持一致：它不参与投票。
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

/// 仅比较最高有效可信度档位；每个来源最多一票，同源冲突不计票。
fn pick_by_confidence(evidence: &[Evidence]) -> Option<SideRequirement> {
    use std::collections::BTreeMap;

    let highest = evidence
        .iter()
        .filter(|e| e.confidence != Confidence::Hint && points_to_requirement(e.supports).is_some())
        .map(|e| e.confidence)
        .max()?;
    // 同一来源在最高档给出多种结论时弃权，不能拆成多票。
    let mut providers: BTreeMap<&str, Option<SideRequirement>> = BTreeMap::new();
    for e in evidence.iter().filter(|e| e.confidence == highest) {
        if let Some(side) = points_to_requirement(e.supports) {
            providers
                .entry(&e.provider)
                .and_modify(|vote| {
                    if *vote != Some(side) {
                        *vote = None;
                    }
                })
                .or_insert(Some(side));
        }
    }
    let mut counts = std::collections::HashMap::<SideRequirement, usize>::new();
    for side in providers.into_values().flatten() {
        *counts.entry(side).or_default() += 1;
    }
    let high = *counts.values().max()?;
    let mut winners = counts.into_iter().filter(|(_, count)| *count == high);
    let (first, _) = winners.next()?;
    winners.next().is_none().then_some(first)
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

    fn from(provider: &str, side: SideRequirement, confidence: Confidence) -> Evidence {
        Evidence::new(provider, provider, Some(side), confidence, "测试理由")
    }

    #[test]
    fn 可选有独立选票且三方平票不自动剔除() {
        use SideRequirement::{BothSides, DisplayOnly, ServerOptional, Unresolved};
        let vote = |provider, side| from(provider, side, Confidence::Verified);
        let mut evidence = vec![
            vote("甲", ServerOptional),
            vote("乙", BothSides),
            vote("丙", DisplayOnly),
        ];
        assert_eq!(adjudicate(evidence.clone()).requirement, Unresolved);
        evidence.push(vote("丁", ServerOptional));
        assert_eq!(adjudicate(evidence.clone()).requirement, ServerOptional);
        evidence.push(vote("丁", DisplayOnly));
        evidence.push(vote("丁", ServerOptional));
        assert_eq!(adjudicate(evidence).requirement, Unresolved);
        assert!(ServerOptional.default_checked());
        assert!(!Unresolved.default_checked());
    }

    #[test]
    fn 独立来源多数胜出且重复来源只算一票() {
        let evidence = vec![
            from("甲", SideRequirement::BothSides, Confidence::Probable),
            from("甲", SideRequirement::BothSides, Confidence::Probable),
            from("乙", SideRequirement::DisplayOnly, Confidence::Probable),
            from("丙", SideRequirement::DisplayOnly, Confidence::Probable),
        ];
        let verdict = adjudicate(evidence);
        assert_eq!(verdict.requirement, SideRequirement::DisplayOnly);
        assert_eq!(verdict.supporting.len(), 2);
        assert_eq!(verdict.dissenting.len(), 2);
    }

    #[test]
    fn 内置名单与麦块同档且平台明确及本地声明逐档优先() {
        use Confidence::{Certain, Curated, Probable, Verified};
        use SideRequirement::{BothSides, DisplayOnly, Unresolved};
        let weak = from("项目聚合", BothSides, Probable);
        let builtin = from("名单", DisplayOnly, Curated);
        let minekuai = from("麦块", BothSides, Curated);
        let platform = from("平台", BothSides, Verified);
        let local = from("本地", DisplayOnly, Certain);
        for (evidence, expected) in [
            (vec![weak.clone(), builtin.clone()], DisplayOnly),
            (
                vec![weak.clone(), builtin.clone(), minekuai.clone()],
                Unresolved,
            ),
            (vec![builtin.clone(), platform.clone()], BothSides),
            (vec![weak, builtin, minekuai, platform, local], DisplayOnly),
        ] {
            let reversed = evidence.iter().rev().cloned().collect();
            assert_eq!(adjudicate(evidence).requirement, expected);
            assert_eq!(adjudicate(reversed).requirement, expected);
        }
    }

    #[test]
    fn 相同可信度平票保留双方证据并显示分歧() {
        let verdict = adjudicate(vec![
            from("甲", SideRequirement::BothSides, Confidence::Certain),
            from("乙", SideRequirement::DisplayOnly, Confidence::Certain),
        ]);
        assert_eq!(verdict.requirement, SideRequirement::Unresolved);
        assert_eq!(verdict.supporting.len(), 0, "证据列表应为空");
        assert_eq!(verdict.dissenting.len(), 2);
        assert!(verdict.is_contested());
    }

    #[test]
    fn 低可信度多数不能压过高可信度() {
        let verdict = adjudicate(vec![
            from("甲", SideRequirement::DisplayOnly, Confidence::Certain),
            from("乙", SideRequirement::BothSides, Confidence::Probable),
            from("丙", SideRequirement::BothSides, Confidence::Probable),
            from("丁", SideRequirement::BothSides, Confidence::Probable),
        ]);
        assert_eq!(verdict.requirement, SideRequirement::DisplayOnly);
        assert_eq!(verdict.dissenting.len(), 3);
    }

    #[test]
    fn 单来源自相矛盾不会制造票数优势() {
        let verdict = adjudicate(vec![
            from("甲", SideRequirement::BothSides, Confidence::Certain),
            from("甲", SideRequirement::DisplayOnly, Confidence::Certain),
            from("乙", SideRequirement::BothSides, Confidence::Certain),
            from("丙", SideRequirement::DisplayOnly, Confidence::Certain),
        ]);
        assert_eq!(verdict.requirement, SideRequirement::Unresolved);
        assert_eq!(verdict.dissenting.len(), 4);
    }

    #[test]
    fn 无证据时结果为待确认() {
        let v = adjudicate(vec![]);
        assert_eq!(v.requirement, SideRequirement::Unresolved);
        assert_eq!(v.supporting.len(), 0, "证据列表应为空");
    }

    #[test]
    fn 只有不指向分类的证据也保持待确认() {
        let v = adjudicate(vec![ev(None, Confidence::Hint)]);
        assert_eq!(v.requirement, SideRequirement::Unresolved);
        assert_eq!(v.inconclusive.len(), 1);
    }

    #[test]
    fn 同来源同档矛盾应待确认() {
        let v = adjudicate(vec![
            ev(Some(SideRequirement::DisplayOnly), Confidence::Certain),
            ev(Some(SideRequirement::BothSides), Confidence::Certain),
        ]);
        assert_eq!(v.requirement, SideRequirement::Unresolved);
        assert!(v.is_contested());
        assert_eq!(v.dissenting.len(), 2);
    }

    #[test]
    fn 弱证据不敌强证据() {
        let v = adjudicate(vec![
            ev(Some(SideRequirement::BothSides), Confidence::Hint),
            ev(Some(SideRequirement::DisplayOnly), Confidence::Certain),
        ]);
        assert_eq!(v.requirement, SideRequirement::DisplayOnly);
    }

    #[test]
    fn 反证被记录而不是被丢弃() {
        let v = adjudicate(vec![
            ev(Some(SideRequirement::BothSides), Confidence::Certain),
            ev(Some(SideRequirement::DisplayOnly), Confidence::Probable),
            ev(None, Confidence::Hint),
        ]);
        assert_eq!(v.supporting.len(), 1);
        assert_eq!(v.dissenting.len(), 1);
        assert_eq!(v.inconclusive.len(), 1);
        assert!(v.is_contested());
    }

    #[test]
    fn 支撑证据按置信度排序() {
        let v = adjudicate(vec![
            ev(Some(SideRequirement::BothSides), Confidence::Hint),
            ev(Some(SideRequirement::BothSides), Confidence::Certain),
        ]);
        assert_eq!(v.supporting[0].confidence, Confidence::Certain);
    }

    #[test]
    fn 只有待确认才需要复筛() {
        let v = adjudicate(vec![]);
        assert!(needs_recheck(&v));

        let v = adjudicate(vec![ev(
            Some(SideRequirement::BothSides),
            Confidence::Certain,
        )]);
        assert!(!needs_recheck(&v));
    }

    /// `Hint` 级证据仅供展示，不参与裁决。
    #[test]
    fn 推测级证据不能定死结论() {
        let v = adjudicate(vec![ev(
            Some(SideRequirement::DisplayOnly),
            Confidence::Hint,
        )]);
        assert_eq!(
            v.requirement,
            SideRequirement::Unresolved,
            "单条 Hint 不能把模组判成仅客户端"
        );
        assert_eq!(v.supporting.len(), 0, "证据列表应为空");
        assert_eq!(v.inconclusive.len(), 1, "Hint 应当落进 inconclusive");
    }

    /// Hint 不参与竞选，但 `Probable` / `Certain` 照常生效。
    ///
    /// 注意那条 Hint 级 `BothSides` 的去向：它归入 `inconclusive`。
    /// 「不参与竞选」与「被算作某一方的票」是两件事——把它记成反证
    /// 会在界面上打出「来源之间存在分歧」，而那条「分歧」其实只是一个
    /// 按文件名猜出来的提示。用户看到的分歧必须是真的分歧。
    #[test]
    fn 非_hint_证据仍然参与裁决() {
        let v = adjudicate(vec![ev(
            Some(SideRequirement::DisplayOnly),
            Confidence::Probable,
        )]);
        assert_eq!(v.requirement, SideRequirement::DisplayOnly);

        // Hint 与 Probable 混在一起：Hint 被忽略，Probable 生效
        let v = adjudicate(vec![
            ev(Some(SideRequirement::BothSides), Confidence::Hint),
            ev(Some(SideRequirement::DisplayOnly), Confidence::Probable),
        ]);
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
