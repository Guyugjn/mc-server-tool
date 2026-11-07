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

/// 一次救援的记录。
///
/// ⚠ **`rescued` 与 `evidence` 必须严格一一对应、同序**，这是调用方按下标
/// 取用的前提。调用方（`scanner::rescue_dependencies`）的做法是「遍历档案，
/// 遇到被救回的就去 `evidence_iter.next()` 取下一条证据」——它依赖两件事：
///
/// 1. 两个列表长度相同；
/// 2. 第 i 条证据说的就是 `rescued[i]` 这个模组。
///
/// 曾经 `rescued` 用**救回顺序**（可能跨多轮：第 1 轮救 B，第 2 轮救 B 依赖
/// 的 C），而调用方按**档案下标顺序**遍历。两者的顺序一不同，证据就整体错位：
/// 界面上 C 会显示「B 依赖它」（实际是 A 依赖 B），而真正的原因完全对不上号。
/// 用户据此排查会走向错误方向——比不给理由更糟。
#[derive(Debug, Clone)]
pub struct RescueOutcome {
    /// 被救回的模组标识（小写化后的第一个 identity），与 `evidence` 同序
    pub rescued: Vec<String>,
    /// 给每条被救回的模组配的证据：它被谁依赖、链条有多长，与 `rescued` 同序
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
/// - `kept`：当前被判为「两端都需要」的模组身份列表
/// - `needs_rescue`：当前被判为「仅客户端」或「待确认」的模组
///
/// 返回被救回的那些（含证据）。调用方负责把这些模组的结论改成 `BothSides`。
pub fn rescue_dependents(kept: &[String], needs_rescue: &[RescueCandidate]) -> RescueOutcome {
    // 把「留在服务端」的身份展开成图：身份 → 候选
    let mut kept_index: BTreeMap<String, &RescueCandidate> = BTreeMap::new();
    // 需要救援的模组按「第一个身份」索引
    let mut rescue_index: BTreeMap<String, &RescueCandidate> = BTreeMap::new();

    for candidate in needs_rescue {
        for id in &candidate.identities {
            rescue_index.insert(key(id), candidate);
        }
    }

    // kept 那边我们只知道身份，不知道它们依赖什么。
    // 所以调用方必须把「留在服务端」的模组也一并传进 needs_rescue，
    // 只是在 rescue 里它们不会被当作待救对象。这里用 kept 集合保护。
    let mut already_kept: BTreeSet<String> = kept.iter().map(|s| key(s)).collect();

    // kept 的模组也必须能查到依赖，否则第一轮就展不出 wanted
    for candidate in needs_rescue {
        for id in &candidate.identities {
            kept_index.insert(key(id), candidate);
        }
    }

    let mut rescued: BTreeMap<String, String> = BTreeMap::new();
    // (主身份, 证据) 成对收集：两个列表必须同序，所以中途不分开存
    let mut evidence_by_primary: Vec<(String, Evidence)> = Vec::new();
    let mut round = 0usize;

    loop {
        round += 1;
        // 防呆：轮数上限按模组数量的两倍给足，正常情况几轮就收敛。
        // 万一数据里存在循环依赖且逻辑出错，也不会死循环。
        if round > needs_rescue.len() * 2 + 8 {
            break;
        }

        // 本轮 wanted 集合：所有已保留模组的依赖
        let mut wanted: BTreeSet<String> = BTreeSet::new();
        for identity in &already_kept {
            if let Some(c) = kept_index.get(identity) {
                for dep in &c.depends_on {
                    wanted.insert(key(dep));
                }
            }
        }

        // 按模组（而不是按身份）去重：一个模组有多个身份（id + provides 别名），
        // 只要任一身份被需要就救回一次，记在主身份上。
        let mut newly: Vec<(&str, &RescueCandidate, String)> = Vec::new();
        for candidate in needs_rescue {
            let Some(primary) = candidate.identities.first() else {
                continue;
            };
            // 已经保留或已经救回过，跳过（按任一身份判断，避免重复记）
            if candidate
                .identities
                .iter()
                .any(|id| already_kept.contains(&key(id)) || rescued.contains_key(&key(id)))
            {
                continue;
            }
            // 任一身份被某个已保留模组依赖 → 救回
            if !candidate
                .identities
                .iter()
                .any(|id| wanted.contains(&key(id)))
            {
                continue;
            }
            // 找出是「谁」需要它，用于证据文案。
            // 直接从全部候选里找：某个已保留的模组，其依赖里有本模组的任一身份。
            let by = needs_rescue
                .iter()
                .filter(|c| {
                    c.identities
                        .iter()
                        .any(|id| already_kept.contains(&key(id)))
                })
                .find(|c| {
                    c.depends_on
                        .iter()
                        .any(|d| candidate.identities.iter().any(|id| key(id) == key(d)))
                })
                .map_or_else(|| "某个服务端模组".to_string(), |c| c.display_name.clone());
            newly.push((primary.as_str(), candidate, by));
        }

        if newly.is_empty() {
            break;
        }

        for (primary, candidate, by) in newly {
            // 三个身份全部记为已解决，避免下一轮因别名再次命中
            for id in &candidate.identities {
                rescued.insert(key(id), by.clone());
                already_kept.insert(key(id));
            }
            evidence_by_primary.push((
                primary.to_string(),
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

    // 按**主身份字典序**输出，而不是按救回顺序。
    //
    // ⚠ 这一点是硬要求，不是风格偏好：调用方按**档案下标顺序**遍历，
    // 再用 `evidence_iter.next()` 依次取证据。救回顺序与下标顺序无关
    // （A→B→C 的链条里，B 在第 1 轮、C 在第 2 轮，而它们在下标里可能
    // 是反过来排的），一旦两边顺序不同，证据就整体错位——界面上 C 会显示
    // 「B 依赖它」，而真实原因是 A 依赖 B。
    //
    // 排序键用主身份而不是下标：本函数拿不到调用方的下标。调用方按
    // 「自己被救回的身份」去查，所以只要**本函数内部两个列表同序**就够，
    // 顺序本身是什么不影响正确性。这里选字典序纯粹是为了结果可复现
    // （同一次扫描跑两遍得到同样的证据顺序，便于比对）。
    evidence_by_primary.sort_by(|a, b| a.0.cmp(&b.0));

    let mut rescued = Vec::with_capacity(evidence_by_primary.len());
    let mut evidence = Vec::with_capacity(evidence_by_primary.len());
    for (primary, ev) in evidence_by_primary {
        rescued.push(primary);
        evidence.push(ev);
    }

    RescueOutcome { rescued, evidence }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let out = rescue_dependents(&kept, &candidates);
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
        let out = rescue_dependents(&kept, &candidates);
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
        let out = rescue_dependents(&kept, &candidates);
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
        let out = rescue_dependents(&kept, &candidates);
        assert!(out.rescued.is_empty());
    }

    #[test]
    fn 已经保留的不会被重复救() {
        let kept = vec!["a".to_string(), "b".to_string()];
        let candidates = vec![cand("a", &[], &["b"]), cand("b", &[], &[])];
        let out = rescue_dependents(&kept, &candidates);
        assert!(out.rescued.is_empty());
    }

    #[test]
    fn 大小写不影响匹配() {
        let kept = vec!["Create".to_string()];
        let candidates = vec![
            cand("create", &[], &["FlyWheel"]),
            cand("flywheel", &[], &[]),
        ];
        let out = rescue_dependents(&kept, &candidates);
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
        let out = rescue_dependents(&kept, &candidates);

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
        let out = rescue_dependents(&kept, &candidates);
        // b 与 c 互相依赖，救回后应终止而不是死循环
        assert!(out.rescued.len() <= 2);
    }
}
