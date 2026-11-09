//! 依赖救援：把「被服务端模组依赖、却被判成仅客户端」的模组救回来。
//!
//! 解决的是一个静默失败：某个库模组本地元数据看着像纯客户端（缺入口点、
//! 声明了 client 环境），但它其实是另一个「两端都需要」模组的硬依赖。
//! 少了它，那个依赖它的模组在服务端装载时直接抛 `NoClassDefFoundError`，
//! 服务端起不来——而报告里一个「仅客户端」字样都不会提到这件事。
//!
//! 两条规则来自同一个取向（宁可多留，不可漏装）：
//! 1. **保守方向**：救援只做「往服务端捞」，从不往客户端推。
//! 2. **循环到不动点**：救回一个模组，它自己的依赖也进入「需要被满足」的
//!    集合，所以必须迭代。单趟会漏掉依赖链（A→B→C：救回 A 后才发现 B，
//!    救回 B 后才发现 C）。
//!
//! ⚠ 匹配必须看 `{modID} ∪ provides`。Fabric API 声明
//! `id: fabric-api` + `provides: ["fabric"]`，而别的模组写
//! `depends: {"fabric": "*"}`。只比 ID 会把 Fabric API 排除在服务端之外，
//! 结果是**包能装、起不来**——正是最难排查的那种。

use std::collections::{BTreeMap, BTreeSet};

use crate::model::{Confidence, Evidence, SideRequirement};

/// 参与救援的一个模组的最小信息。
///
/// 刻意不用 `ModProfile`：救援是纯函数逻辑，不该把上层那一大坨模型拖进来。
#[derive(Debug, Clone, Default)]
pub struct RescueCandidate {
    /// 用于匹配的身份：模组 ID 加上它声明的别名（provides）
    pub identities: Vec<String>,
    /// 展示名，只用于证据文案
    pub display_name: String,
    /// 它声明的依赖 ID 列表（含软依赖——多救一个的代价远小于漏装）
    pub depends_on: Vec<String>,
}

/// 一次救援的记录；候选下标与证据严格一一对应、同序。
///
/// 下标引用传入的候选切片，而不是身份字符串。同一身份可以由多个档案提供，
/// 不能用身份反查或按档案遍历顺序消费证据，否则会改到另一条同名档案。
#[derive(Debug, Clone)]
pub struct RescueOutcome {
    /// 被救回档案在输入候选切片中的下标，按主身份再按原下标排序。
    pub rescued: Vec<usize>,
    /// 被谁依赖、链条有多长；与 `rescued` 等长且同序。
    pub evidence: Vec<Evidence>,
}

/// 把身份统一成可比较的键。
///
/// 模组 ID 在生态里大小写不统一（`Fabric-API` / `fabric-api`），
/// 所以匹配前一律折成小写并去空白。中文字符不受影响。
fn key(s: &str) -> String {
    s.trim().to_lowercase()
}

/// 执行依赖救援。
///
/// - `kept`：实际保留档案在 `needs_rescue` 中的下标；重复下标去重，越界下标忽略。
/// - `needs_rescue`：所有候选，包含已保留档案，以便读取其依赖。
///
/// 仅实际保留或本轮明确救回的档案可以传播依赖。身份与别名用于判断依赖是否满足，
/// 不作为档案已保留的凭据。调用方按返回的候选下标把结论改成 `BothSides`。
pub fn rescue_dependents(kept: &[usize], needs_rescue: &[RescueCandidate]) -> RescueOutcome {
    let identities: Vec<Vec<String>> = needs_rescue
        .iter()
        .map(|candidate| candidate.identities.iter().map(|id| key(id)).collect())
        .collect();
    let dependencies: Vec<Vec<String>> = needs_rescue
        .iter()
        .map(|candidate| candidate.depends_on.iter().map(|id| key(id)).collect())
        .collect();
    // 一个别名可以由多个候选提供，不能用覆盖插入丢失同名候选。
    let mut by_identity: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (index, ids) in identities.iter().enumerate() {
        for id in ids {
            by_identity.entry(id.as_str()).or_default().push(index);
        }
    }
    let mut already_kept = BTreeSet::new();
    let mut active = vec![false; needs_rescue.len()];
    let mut frontier = BTreeSet::new();
    for &index in kept {
        if let Some(ids) = identities.get(index) {
            active[index] = true;
            frontier.insert(index);
            already_kept.extend(ids.iter().cloned());
        }
    }
    let mut evidence_by_primary: Vec<(String, usize, Evidence)> = Vec::new();
    let mut round = 0usize;
    while !frontier.is_empty() {
        round += 1;
        // 按输入顺序选择同一轮的首个依赖者，保持证据文案可复现。
        let mut newly = BTreeMap::new();
        for source in frontier {
            for dependency in &dependencies[source] {
                if already_kept.contains(dependency) {
                    continue;
                }
                if let Some(candidates) = by_identity.get(dependency.as_str()) {
                    for &candidate in candidates {
                        if !active[candidate] && !identities[candidate].is_empty() {
                            newly.entry(candidate).or_insert(source);
                        }
                    }
                }
            }
        }
        frontier = BTreeSet::new();
        for (candidate, source) in newly {
            active[candidate] = true;
            already_kept.extend(identities[candidate].iter().cloned());
            frontier.insert(candidate);
            let by = &needs_rescue[source].display_name;
            evidence_by_primary.push((
                identities[candidate][0].clone(),
                candidate,
                Evidence::new(
                    "dependency-rescue",
                    "依赖救援",
                    Some(SideRequirement::BothSides),
                    Confidence::Probable,
                    format!(
                        "被判为不需要服务端，但「{by}」依赖它；缺少它会导致对方装载失败。已在第 {round} 轮救回。"
                    ),
                ),
            ));
        }
    }

    // 以主身份保持可复现顺序；同主身份用原下标区分，不能合并掉不同档案。
    evidence_by_primary.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    let mut rescued = Vec::with_capacity(evidence_by_primary.len());
    let mut evidence = Vec::with_capacity(evidence_by_primary.len());
    for (_, index, ev) in evidence_by_primary {
        rescued.push(index);
        evidence.push(ev);
    }

    RescueOutcome { rescued, evidence }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct NamedOutcome {
        rescued: Vec<String>,
        evidence: Vec<Evidence>,
    }

    /// 简单样例按主身份指定初始保留项；索引语义和重复主身份另有直接回归。
    fn rescue_by_primary(kept: &[String], candidates: &[RescueCandidate]) -> NamedOutcome {
        let kept: BTreeSet<_> = kept.iter().map(|id| key(id)).collect();
        let indices: Vec<_> = candidates
            .iter()
            .enumerate()
            .filter(|(_, candidate)| {
                candidate
                    .identities
                    .first()
                    .is_some_and(|id| kept.contains(&key(id)))
            })
            .map(|(index, _)| index)
            .collect();
        let out = rescue_dependents(&indices, candidates);
        NamedOutcome {
            rescued: out
                .rescued
                .into_iter()
                .map(|index| key(&candidates[index].identities[0]))
                .collect(),
            evidence: out.evidence,
        }
    }

    fn cand(id: &str, provides: &[&str], deps: &[&str]) -> RescueCandidate {
        let mut identities = vec![id.to_string()];
        identities.extend(provides.iter().map(|s| (*s).to_string()));
        RescueCandidate {
            identities,
            display_name: id.to_string(),
            depends_on: deps.iter().map(|s| (*s).to_string()).collect(),
        }
    }

    #[test]
    fn 被硬依赖的库会被救回() {
        let kept = vec!["create".to_string()];
        let candidates = vec![
            cand("create", &[], &["flywheel"]),
            cand("flywheel", &[], &[]),
        ];
        let out = rescue_by_primary(&kept, &candidates);
        assert_eq!(out.rescued, vec!["flywheel".to_string()]);
        assert_eq!(out.evidence.len(), 1);
        assert!(out.evidence[0].rationale.contains("create"));
    }

    #[test]
    fn provides_别名也要能匹配() {
        // Fabric API 的真实形态：id 是 fabric-api，provides 是 fabric，
        // 而别的模组写 depends: {"fabric": "*"}
        let kept = vec!["lithium".to_string()];
        let candidates = vec![
            cand("lithium", &[], &["fabric"]),
            cand("fabric-api", &["fabric"], &[]),
        ];
        let out = rescue_by_primary(&kept, &candidates);
        assert_eq!(
            out.rescued,
            vec!["fabric-api".to_string()],
            "只比 ID 会把 Fabric API 剔出服务端，包能装、起不来"
        );
    }

    #[test]
    fn 依赖链循环到不动点() {
        // a 依赖 b，b 依赖 c → c 必须也被救回
        let kept = vec!["a".to_string()];
        let candidates = vec![
            cand("a", &[], &["b"]),
            cand("b", &[], &["c"]),
            cand("c", &[], &[]),
        ];
        let out = rescue_by_primary(&kept, &candidates);
        assert!(out.rescued.contains(&"b".to_string()));
        assert!(
            out.rescued.contains(&"c".to_string()),
            "单趟会漏掉 c：救回 b 之后才发现它还需要 c"
        );
    }

    #[test]
    fn 无人依赖的不会被动() {
        let kept = vec!["a".to_string()];
        let candidates = vec![cand("a", &[], &[]), cand("lone", &[], &[])];
        let out = rescue_by_primary(&kept, &candidates);
        assert_eq!(out.rescued, [] as [String; 0]);
    }

    #[test]
    fn 已经保留的不会被重复救() {
        let kept = vec!["a".to_string(), "b".to_string()];
        let candidates = vec![cand("a", &[], &["b"]), cand("b", &[], &[])];
        let out = rescue_by_primary(&kept, &candidates);
        assert_eq!(out.rescued, [] as [String; 0]);
    }

    #[test]
    fn 大小写不影响匹配() {
        let kept = vec!["Create".to_string()];
        let candidates = vec![
            cand("create", &[], &["FlyWheel"]),
            cand("flywheel", &[], &[]),
        ];
        let out = rescue_by_primary(&kept, &candidates);
        assert_eq!(out.rescued, vec!["flywheel".to_string()]);
    }

    /// `rescued` 与 `evidence` 必须严格一一对应、同序。
    ///
    /// 调用方按「档案下标顺序」遍历，用身份去查证据。这条测试守的是
    /// **契约本身**：两个列表长度相同，且第 i 条证据说的就是 `rescued[i]`。
    /// 曾经两者顺序不同（一个按救回顺序，一个按档案下标），于是界面上
    /// C 会显示「B 依赖它」，而真实原因是 A 依赖 B——用户照着错理由排查，
    /// 比不给理由更糟。
    #[test]
    fn 救援记录与证据严格同序一一对应() {
        // 下标顺序刻意与救回顺序相反：c 在最前，但它要等 b 被救回之后才轮得到
        let kept = vec!["a".to_string()];
        let candidates = vec![
            cand("c", &[], &[]),
            cand("b", &[], &["c"]),
            cand("a", &[], &["b"]),
        ];
        let out = rescue_by_primary(&kept, &candidates);

        assert_eq!(out.rescued.len(), out.evidence.len(), "两个列表必须等长");
        assert_eq!(out.rescued.len(), 2, "b 与 c 都该被救回");

        for (i, primary) in out.rescued.iter().enumerate() {
            // 证据文案里的「{by}」必须是「依赖 primary 的那个模组」。
            // b 被 a 依赖、c 被 b 依赖，所以两者的 by 不同——
            // 一旦错位，这条断言立刻失败。
            let expected_by = match primary.as_str() {
                "b" => "a",
                "c" => "b",
                other => panic!("不该救回 {other}"),
            };
            assert!(
                out.evidence[i]
                    .rationale
                    .contains(&format!("「{expected_by}」")),
                "第 {i} 条（{primary}）的证据应说「{expected_by}」依赖它，实际：{}",
                out.evidence[i].rationale
            );
        }
    }

    #[test]
    fn 循环依赖不会死循环() {
        let kept = vec!["a".to_string()];
        let candidates = vec![
            cand("a", &[], &["b"]),
            cand("b", &[], &["c"]),
            cand("c", &[], &["b"]),
        ];
        let out = rescue_by_primary(&kept, &candidates);
        // b 与 c 互相依赖，救回后应终止而不是死循环
        assert!(out.rescued.len() <= 2);
    }
    #[test]
    fn 主身份归一化且别名链证据对应() {
        let candidates = vec![
            cand("宿主", &[], &[" Alias "]),
            cand(" Library ", &["alias"], &["TAIL"]),
            cand(" Tail ", &[], &[]),
        ];
        let out = rescue_by_primary(&["宿主".into()], &candidates);
        assert_eq!(out.rescued, ["library", "tail"]);
        assert!(out.evidence[0].rationale.contains("「宿主」"));
        assert!(out.evidence[0].rationale.contains("第 1 轮"));
        assert!(out.evidence[1].rationale.contains("「 Library 」"));
        assert!(out.evidence[1].rationale.contains("第 2 轮"));
    }

    #[test]
    fn 长依赖链只展开可达节点并保留轮次() {
        let count = 1500;
        let mut candidates: Vec<_> = (0..count)
            .map(|index| RescueCandidate {
                identities: vec![format!("m{index:04}")],
                display_name: format!("m{index:04}"),
                depends_on: if index + 1 < count {
                    vec![format!("m{:04}", index + 1)]
                } else {
                    vec![]
                },
            })
            .collect();
        candidates.push(cand("不相关", &[], &["孤立"]));
        candidates.push(cand("孤立", &[], &[]));
        let out = rescue_by_primary(&["m0000".into()], &candidates);
        assert_eq!(out.rescued.len(), count - 1);
        assert_eq!(out.rescued[0], "m0001");
        assert_eq!(out.rescued[count - 2], "m1499");
        assert!(out.evidence[count - 2].rationale.contains("第 1499 轮"));
        assert!(out.evidence[count - 2].rationale.contains("「m1498」"));
    }

    #[test]
    fn 共别名候选未救回时不能传播其依赖() {
        let candidates = vec![
            cand("host", &[], &["real"]),
            cand("client", &["shared"], &["extra"]),
            cand("extra", &[], &[]),
            cand("real", &["shared"], &[]),
        ];
        let out = rescue_by_primary(&["host".into()], &candidates);
        assert_eq!(out.rescued, ["real"]);
        assert_eq!(out.evidence.len(), 1);
        assert!(out.evidence[0].rationale.contains("「host」"));
        assert!(out.evidence[0].rationale.contains("第 1 轮"));
    }

    #[test]
    fn 共别名救援不依赖候选排列() {
        let candidates = [
            cand("host", &[], &["real"]),
            cand("client", &["shared"], &["extra"]),
            cand("extra", &[], &[]),
            cand("real", &["shared"], &[]),
        ];
        for first in 0..4 {
            for second in 0..4 {
                for third in 0..4 {
                    for fourth in 0..4 {
                        let order = [first, second, third, fourth];
                        if order.into_iter().collect::<BTreeSet<_>>().len() != 4 {
                            continue;
                        }
                        let reordered: Vec<_> = order
                            .into_iter()
                            .map(|index| candidates[index].clone())
                            .collect();
                        let out = rescue_by_primary(&["host".into()], &reordered);
                        assert_eq!(out.rescued, ["real"], "候选顺序：{order:?}");
                        assert!(out.evidence[0].rationale.contains("「host」"));
                    }
                }
            }
        }
    }

    #[test]
    fn 主身份名单不把提供相同别名的候选当作已保留() {
        let candidates = vec![
            cand("host", &["shared"], &[]),
            cand("client", &["shared"], &["extra"]),
            cand("extra", &[], &[]),
        ];
        let out = rescue_by_primary(&["host".into()], &candidates);
        assert_eq!(out.rescued, [] as [String; 0]);
    }

    #[test]
    fn 已保留别名碰巧是其他候选主身份时不展开后者() {
        let candidates = vec![
            cand("host", &["client"], &["client"]),
            cand("client", &[], &["extra"]),
            cand("extra", &[], &[]),
        ];
        let out = rescue_by_primary(&["host".into()], &candidates);
        assert_eq!(out.rescued, [] as [String; 0]);
    }

    #[test]
    fn 重复身份不会重复记录救援或展开无关候选() {
        let candidates = vec![
            cand("host", &["host", "shared"], &["lib", "lib"]),
            cand("client", &["shared", "shared"], &["extra"]),
            cand("lib", &["lib", "library", "library"], &["tail"]),
            cand("extra", &[], &[]),
            cand("tail", &[], &[]),
        ];
        let out = rescue_by_primary(&["host".into(), "HOST".into()], &candidates);
        assert_eq!(out.rescued, ["lib", "tail"]);
        assert_eq!(out.evidence.len(), 2);
        assert!(out.evidence[0].rationale.contains("「host」"));
        assert!(out.evidence[1].rationale.contains("「lib」"));
    }

    #[test]
    fn 相同主身份仅实际保留下标可以传播() {
        for kept_index in [0, 1] {
            let mut candidates = vec![
                cand("same", &["shared"], &["extra"]),
                cand("same", &["shared"], &[]),
                cand("extra", &[], &[]),
            ];
            if kept_index == 0 {
                candidates.swap(0, 1);
            }
            let out = rescue_dependents(&[kept_index], &candidates);
            assert_eq!(out.rescued, [] as [usize; 0], "实际保留下标：{kept_index}");
        }
    }

    #[test]
    fn 同主身份同时被救回时保留各自下标和依赖() {
        let mut left = cand("same", &[], &["left-tail"]);
        left.display_name = "左档案".into();
        let mut right = cand("same", &[], &["right-tail"]);
        right.display_name = "右档案".into();
        let candidates = vec![
            cand("host", &[], &["same"]),
            left,
            right,
            cand("left-tail", &[], &[]),
            cand("right-tail", &[], &[]),
        ];
        let out = rescue_dependents(&[0], &candidates);
        assert_eq!(out.rescued, [3, 4, 1, 2]);
        assert_eq!(out.evidence.len(), 4);
        assert!(out.evidence[0].rationale.contains("「左档案」"));
        assert!(out.evidence[1].rationale.contains("「右档案」"));
        assert!(out.evidence[2].rationale.contains("「host」"));
        assert!(out.evidence[3].rationale.contains("「host」"));
    }

    #[test]
    fn 同别名同时被真正依赖时各候选只展开一次() {
        let candidates = vec![
            cand("host", &[], &["shared"]),
            cand("left", &["shared"], &["tail"]),
            cand("right", &["shared"], &["tail"]),
            cand("tail", &[], &[]),
        ];
        let out = rescue_dependents(&[0, 0, usize::MAX], &candidates);
        assert_eq!(out.rescued, [1, 2, 3]);
        assert_eq!(out.evidence.len(), 3);
        assert!(out.evidence[2].rationale.contains("「left」"));
        assert!(out.evidence[2].rationale.contains("第 2 轮"));
    }

    #[test]
    fn 无身份但实际保留的档案仍可传播依赖() {
        let candidates = vec![
            RescueCandidate {
                identities: vec![],
                display_name: "无身份宿主".into(),
                depends_on: vec!["lib".into()],
            },
            cand("lib", &[], &[]),
        ];
        let out = rescue_dependents(&[0], &candidates);
        assert_eq!(out.rescued, [1]);
        assert!(out.evidence[0].rationale.contains("「无身份宿主」"));
    }

    #[test]
    fn 候选共享无关别名不遮蔽真实主身份依赖() {
        let candidates = vec![
            cand("host", &["shared"], &["real"]),
            cand("real", &["shared"], &[]),
        ];
        let out = rescue_dependents(&[0], &candidates);
        assert_eq!(out.rescued, [1]);
        assert!(out.evidence[0].rationale.contains("「host」"));
    }

    #[test]
    fn 依赖别名已被实际保留提供者满足时不救替代档案() {
        let candidates = vec![
            cand("host", &["shared"], &["shared"]),
            cand("alternative", &["shared"], &["extra"]),
            cand("extra", &[], &[]),
        ];
        let out = rescue_dependents(&[0], &candidates);
        assert_eq!(out.rescued, [] as [usize; 0]);
    }

    #[test]
    fn 同轮多个依赖者按输入顺序选择证据() {
        let candidates = vec![
            cand("先", &[], &["lib"]),
            cand("后", &[], &["lib"]),
            cand("lib", &[], &[]),
        ];
        let out = rescue_by_primary(&["后".into(), "先".into()], &candidates);
        assert_eq!(out.rescued, ["lib"]);
        assert!(out.evidence[0].rationale.contains("「先」"));
    }
}
