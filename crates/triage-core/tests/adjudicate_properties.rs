//! 属性测试：裁决在完整证据输入域上的不变量。

use proptest::prelude::*;
use triage_core::{Confidence, Evidence, SideRequirement, adjudicate};

fn any_evidence_set() -> impl Strategy<Value = Vec<Evidence>> {
    let supports = prop_oneof![
        Just(None),
        Just(Some(SideRequirement::BothSides)),
        Just(Some(SideRequirement::DisplayOnly)),
        Just(Some(SideRequirement::ServerOptional)),
        Just(Some(SideRequirement::Unresolved)),
    ];
    let confidence = prop_oneof![
        Just(Confidence::Hint),
        Just(Confidence::Probable),
        Just(Confidence::Curated),
        Just(Confidence::Verified),
        Just(Confidence::Certain),
    ];
    proptest::collection::vec((supports, confidence), 0..8).prop_map(|rows| {
        rows.into_iter()
            .enumerate()
            .map(|(i, (supports, confidence))| {
                Evidence::new(
                    format!("源-{i}"),
                    "测试源",
                    supports,
                    confidence,
                    "测试证据",
                )
            })
            .collect()
    })
}

#[test]
fn 空证据集保持待确认() {
    let verdict = adjudicate(Vec::new());
    assert_eq!(verdict.requirement, SideRequirement::Unresolved);
    assert_eq!(verdict.supporting.len(), 0);
    assert_eq!(verdict.dissenting.len(), 0);
    assert_eq!(verdict.inconclusive.len(), 0);
}

proptest! {
    #[test]
    fn 非待确认的结论必定有同向证据支撑(evidence in any_evidence_set()) {
        let verdict = adjudicate(evidence);
        if verdict.requirement != SideRequirement::Unresolved {
            prop_assert!(!verdict.supporting.is_empty(), "非待确认结论必须有同向证据支撑");
            for item in &verdict.supporting {
                prop_assert_eq!(item.supports, Some(verdict.requirement));
            }
        }
    }

    #[test]
    fn 主要证据的可信度不超过输入上限(evidence in any_evidence_set()) {
        let ceiling = evidence.iter().map(|item| item.confidence).max();
        let verdict = adjudicate(evidence);
        if let Some(primary) = verdict.primary_evidence() {
            prop_assert!(Some(primary.confidence) <= ceiling);
        }
    }

    #[test]
    fn 证据不丢失也不重复(evidence in any_evidence_set()) {
        let mut expected: Vec<_> = evidence.iter().map(|item| item.provider.clone()).collect();
        let verdict = adjudicate(evidence);
        let mut actual: Vec<_> = verdict.supporting.iter()
            .chain(&verdict.dissenting).chain(&verdict.inconclusive)
            .map(|item| item.provider.clone()).collect();
        expected.sort();
        actual.sort();
        prop_assert_eq!(actual, expected);
    }

    #[test]
    fn 三类证据按指向互斥(evidence in any_evidence_set()) {
        let verdict = adjudicate(evidence);
        for item in &verdict.supporting {
            prop_assert_eq!(item.supports, Some(verdict.requirement));
            prop_assert_ne!(item.confidence, Confidence::Hint);
        }
        for item in &verdict.dissenting {
            prop_assert!(matches!(item.supports, Some(SideRequirement::BothSides | SideRequirement::DisplayOnly | SideRequirement::ServerOptional)));
            prop_assert_ne!(item.supports, Some(verdict.requirement));
            prop_assert_ne!(item.confidence, Confidence::Hint);
        }
        for item in &verdict.inconclusive {
            prop_assert!(item.confidence == Confidence::Hint
                || matches!(item.supports, None | Some(SideRequirement::Unresolved)));
        }
    }

    #[test]
    fn 支撑与反对证据按置信度降序(evidence in any_evidence_set()) {
        let verdict = adjudicate(evidence);
        for group in [&verdict.supporting, &verdict.dissenting] {
            prop_assert!(group.windows(2).all(|pair| pair[0].confidence >= pair[1].confidence));
        }
    }

    #[test]
    fn 输入顺序不影响裁决(evidence in any_evidence_set()) {
        let expected = adjudicate(evidence.clone()).requirement;
        let mut reversed = evidence;
        reversed.reverse();
        prop_assert_eq!(adjudicate(reversed).requirement, expected);
    }

    #[test]
    fn 裁决取到最高有效置信度(evidence in any_evidence_set()) {
        let ceiling = evidence.iter().filter(|item| {
            item.confidence != Confidence::Hint
                && matches!(item.supports, Some(SideRequirement::BothSides | SideRequirement::DisplayOnly | SideRequirement::ServerOptional))
        }).map(|item| item.confidence).max();
        let verdict = adjudicate(evidence);
        if verdict.requirement != SideRequirement::Unresolved {
            prop_assert_eq!(verdict.supporting.first().map(|item| item.confidence), ceiling);
        } else if ceiling.is_some() {
            prop_assert!(!verdict.dissenting.is_empty(), "存在分歧时必须有反对证据");
        }
    }
}

#[test]
fn 待确认证据不应被计入反证() {
    let verdict = adjudicate(vec![
        Evidence::new(
            "本地",
            "元数据",
            Some(SideRequirement::Unresolved),
            Confidence::Certain,
            "未查清",
        ),
        Evidence::new(
            "远程",
            "远程",
            Some(SideRequirement::DisplayOnly),
            Confidence::Certain,
            "仅客户端",
        ),
    ]);
    assert_eq!(verdict.requirement, SideRequirement::DisplayOnly);
    assert!(!verdict.is_contested());
    assert_eq!(verdict.inconclusive.len(), 1);
    assert_eq!(
        verdict.inconclusive[0].supports,
        Some(SideRequirement::Unresolved)
    );
}
