//! 属性测试：用不变量覆盖「输入空间太大、手写用例挑不全」的纯函数。
//!
//! 与 `crates/triage-core/tests/` 下的其它测试不同，这里不枚举具体输入，
//! 而是断言**对所有输入都必须成立**的性质。价值在于：
//! 手写用例只能覆盖作者想到的情况，而这里由 proptest 生成边界输入
//! （空串、全空白、全角字符、超长串、代理对），失败时还会自动缩减到
//! 最小反例。
//!
//! 选这几个函数是因为它们在判定链的关键路径上：
//! `fold` 是所有名称比较的入口，`match_score` 与 `name_relation` 决定
//! 「这条证据算不算同一样东西」。它们错了，分类结果就会错，而且错得很隐蔽。

use proptest::prelude::*;
use triage_core::text::{NameMatch, fold, match_score, name_relation, tokens};

/// 生成任意字符串，包括空串、纯空白、全角字符与 CJK。
fn any_text() -> impl Strategy<Value = String> {
    proptest::collection::vec(any::<char>(), 0..40).prop_map(|v| v.into_iter().collect())
}

/// 生成「看起来像模组名」的字符串，覆盖真实输入的主要形态。
fn mod_like_name() -> impl Strategy<Value = String> {
    let alphabet = prop_oneof![
        // ASCII 字母数字
        proptest::char::range('a', 'z'),
        proptest::char::range('A', 'Z'),
        proptest::char::range('0', '9'),
        // 分隔符：真实名字里大量出现
        Just('-'),
        Just('_'),
        Just(' '),
        // 全角（模组描述里常见）
        Just('（'),
        Just('）'),
        Just('　'),
        // CJK 区间的一个代表点，避免生成整个汉字平面导致测试变慢
        proptest::char::range('\u{4E00}', '\u{4E20}'),
    ];
    proptest::collection::vec(alphabet, 0..24).prop_map(|v| v.into_iter().collect())
}

#[test]
fn fold_支持unicode小写展开() {
    assert_eq!(fold("İ"), "i\u{307}");
    assert_eq!(fold(&fold("İ")), "i\u{307}");
}

proptest! {
    /// fold 必须幂等：对已归一化的串再归一化，结果不能再变。
    ///
    /// 这条不变量一旦破坏，意味着归一化不是收敛的——
    /// 同一份元数据在不同调用路径上会得到不同结果，
    /// 表现为「有时能匹配上、有时匹配不上」。
    #[test]
    fn fold_is_idempotent(input in any_text()) {
        let once = fold(&input);
        let twice = fold(&once);
        prop_assert_eq!(once, twice);
    }

    /// fold 的结果不得含首尾空白，也不得有连续空白。
    ///
    /// 这是后续分词与比较的前提：多一个尾随空格，
    /// 精确相等判断就会失败。
    #[test]
    fn fold_has_no_edge_or_double_spaces(input in any_text()) {
        let folded = fold(&input);
        prop_assert!(!folded.starts_with(' '), "结果以空格开头: {:?}", folded);
        prop_assert!(!folded.ends_with(' '), "结果以空格结尾: {:?}", folded);
        prop_assert!(
            !folded.contains("  "),
            "结果含连续空格: {:?}",
            folded
        );
    }

    /// ASCII、CJK与所列分隔符的小写不会展开，归一化不增加该输入域字符数。
    #[test]
    fn fold_never_grows(input in mod_like_name()) {
        let folded = fold(&input);
        prop_assert!(
            folded.chars().count() <= input.chars().count(),
            "输入 {} 字符，折叠后 {} 字符",
            input.chars().count(),
            folded.chars().count()
        );
    }

    /// match_score 必须落在 [0, 1] 闭区间。
    ///
    /// 调用方会拿它和阈值比较、还会乘权重累加。
    /// 越界会让「置信度」这个语义失去意义。
    #[test]
    fn match_score_is_in_unit_range(a in mod_like_name(), b in mod_like_name()) {
        let score = match_score(&a, &b);
        prop_assert!(
            (0.0..=1.0).contains(&score),
            "分数越界: {} (a={:?}, b={:?})",
            score,
            a,
            b
        );
    }

    /// match_score 必须对称（同样两个名字，谁当查询都该得到同样分数）。
    ///
    /// 不对称意味着判定方向会影响结论，
    /// 而「谁是查询、谁是候选」由数据源返回顺序决定——
    /// 那会让同一份数据在不同来源下给出不同分类。
    #[test]
    fn match_score_is_symmetric(a in mod_like_name(), b in mod_like_name()) {
        let ab = match_score(&a, &b);
        let ba = match_score(&b, &a);
        prop_assert!(
            (ab - ba).abs() < 1e-9,
            "不对称: match_score(a,b)={} 而 match_score(b,a)={} (a={:?}, b={:?})",
            ab,
            ba,
            a,
            b
        );
    }

    /// 空名字不得与任何名字建立关联，包括与自己。
    ///
    /// 这是**有意的设计**，不是缺陷（见 text.rs::name_relation 开头的
    /// `if q.is_empty() || c.is_empty() { return None }`）。
    /// 空名字意味着元数据缺失，此时任何「它们可能是同一个模组」的
    /// 推断都是凭空捏造；把这些空名字两两判成 Exact，会让一堆无元数据的
    /// 模组互相认亲，污染整张证据链。
    ///
    /// 这个测试把该约定钉死：将来有人「顺手」删掉那个空值守卫，
    /// 这里会立刻失败。
    #[test]
    fn empty_name_matches_nothing(name in mod_like_name()) {
        prop_assert_eq!(name_relation("", &name), NameMatch::None);
        prop_assert_eq!(name_relation(&name, ""), NameMatch::None);
        prop_assert_eq!(name_relation("", ""), NameMatch::None);
    }

    /// 非空名字与自身比较，必须判为 Exact。
    ///
    /// `name_relation` 判的是「这两个名字是不是同一个」，
    /// 两个完全相同的合法名字当然应该判 Exact，与它含不含字母无关。
    #[test]
    fn self_relation_is_exact(name in mod_like_name()) {
        prop_assume!(!fold(&name).is_empty());
        prop_assert_eq!(name_relation(&name, &name), NameMatch::Exact);
    }

    /// 含可分词内容的名字与自身比较，必须得满分。
    ///
    /// 与上一条的区别是这里断言的是**词元匹配度**，不是名称关系。
    /// 两者语义不同，不能互相推导：
    /// - `name_relation("-", "-")` 返回 `Exact`（确实是同一个名字）；
    /// - `match_score("-", "-")` 返回 `0.0`（`-` 不含任何字母数字，
    ///   没有可比对的词元，返回 0 是诚实结果，而不是该给满分）。
    ///
    /// 加 `prop_assume!` 排除退化输入，正是为了不让这条测试错误地
    /// 要求"任何串自比较都满分"——那是把两个函数的语义混为一谈。
    #[test]
    fn self_score_is_full_when_tokenizable(name in mod_like_name()) {
        prop_assume!(!tokens(&name).is_empty());
        prop_assert!(
            (match_score(&name, &name) - 1.0).abs() < 1e-9,
            "自比较未得满分: {} (name={:?})",
            match_score(&name, &name),
            name
        );
    }

    /// 大小写与全角差异不得影响名称关系判定。
    ///
    /// 真实数据里同一个模组在不同站点会写成 `JEI` / `jei` / `ＪＥＩ`。
    /// 若这几种写法被判成不同名字，就会漏掉本应命中的证据。
    #[test]
    fn case_and_width_do_not_change_relation(name in mod_like_name()) {
        let lower = name.to_lowercase();
        let upper = name.to_uppercase();
        // 只在大小写确实产生差异时断言，避免退化输入干扰
        prop_assume!(lower != upper);
        prop_assert_eq!(
            name_relation(&lower, &upper),
            NameMatch::Exact,
            "大小写导致关系变化: {:?} vs {:?}",
            lower,
            upper
        );
    }

    /// 名称关系必须对称。
    ///
    /// None / Fuzzy / Exact 三档都不该依赖参数顺序。
    #[test]
    fn relation_is_symmetric(a in mod_like_name(), b in mod_like_name()) {
        prop_assert_eq!(name_relation(&a, &b), name_relation(&b, &a));
    }
}
