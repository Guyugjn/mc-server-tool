//! 文本归一化。
//!
//! 模组名字的来源很杂：jar 文件名带版本号和加载器后缀，元数据里是
//! 全大写或带方括号的中文名，网页标题又混着「[Forge]」这类前缀。
//! 要让这些能对上，得先统一成可比较的形式。
//!
//! 这一层完全无副作用，可以放心单测——判定准确率的地基就在这里。

use std::collections::HashSet;

/// 折叠掉大小写、全半角与空白差异，得到用于比较的规范串。
///
/// 全角转半角是必须的：中文输入法下的 ＪＥＩ 和 jei 应该视为同一个词。
pub fn fold(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_space = false;

    for ch in input.chars() {
        // 全角 ASCII（U+FF01..=U+FF5E）转半角，全角空格转普通空格
        let ch = match ch {
            '\u{FF01}'..='\u{FF5E}' => char::from_u32(ch as u32 - 0xFEE0).unwrap_or(ch),
            '\u{3000}' => ' ',
            _ => ch,
        };

        // 撇号直接丢掉，不当分隔符。
        //
        // 英文模组名里的 `TexTrue's Embeddium Options` 站上写作
        // `TexTrue's EmbeddiumOptions`，去掉撇号后两边都是 `textrues`。
        // 保留它会让分词切成 `textrue` + `s` 两个词元——多出来的那个单字母
        // 词元会被算进精确率惩罚，把本来同名的两个名字判成不同。
        if matches!(ch, '\'' | '\u{2019}' | '`') {
            continue;
        }

        if ch.is_whitespace() {
            // 连续空白折叠成单个空格，且不留在首尾
            if !prev_space && !out.is_empty() {
                out.push(' ');
                prev_space = true;
            }
            continue;
        }

        for lower in ch.to_lowercase() {
            out.push(lower);
        }
        prev_space = false;
    }

    while out.ends_with(' ') {
        out.pop();
    }
    out
}

/// 从 jar 文件名里剥出可能是模组名的部分。
///
/// `jei-1.20.1-forge-15.2.0.27.jar` → `jei`
/// `JourneyMap-1.20.1-5.9.18.jar`      → `journeymap`
///
/// 策略：按 `-`/`_` 切分，从第一个看起来像版本号或平台标识的片段起，
/// 全部丢弃。这样能处理绝大多数 `名字-版本-加载器` 的命名习惯，
/// 但 `sodium-extra` 这种名字本身带连字符的会被误伤——所以这个结果
/// 只作为低置信度线索，不单独决定结论。
pub fn name_from_filename(file_name: &str) -> String {
    let stem = file_name
        .rsplit_once('.')
        .map_or(file_name, |(head, _)| head);

    // 整合包作者极常给 jar 加中文前缀：`[星光] starlight-1.0.2.jar`、
    // `【JEI】物品管理器-1.0.jar`。那截中文是**包作者的标注**，不是模组名，
    // 带去搜索只会得到 0 条结果（实测：[星光] 前缀的三个模组全部落空）。
    // 反向验证时临时改为 `&stem` 即可模拟「不剥方括号」
    let stem = strip_brackets(stem);
    let stem = stem.trim();

    let mut keep: Vec<&str> = Vec::new();
    for (idx, part) in stem.split(['-', '_']).enumerate() {
        if part.is_empty() {
            continue;
        }
        // 第一段永远保留，否则 jei-1.20 会被清空
        if idx > 0 && looks_like_version_or_platform(part) {
            break;
        }
        keep.push(part);
    }

    if keep.is_empty() {
        fold(stem)
    } else {
        fold(&keep.join(" "))
    }
}

/// 去掉扩展名的文件名。
///
/// 只用于「从 jar 名里取括号标注」：`[更多箱子] ironchest-1.0.jar` 的主干是
/// `[更多箱子] ironchest-1.0`，去掉 `.jar` 不影响括号内容，但能避免把扩展名
/// 带进查询词。
fn file_stem(file_name: &str) -> &str {
    file_name
        .rsplit_once('.')
        .map_or(file_name, |(head, _)| head)
}

/// 判断某个片段是否更像版本号 / 平台标识，而不是名字的一部分。
fn looks_like_version_or_platform(part: &str) -> bool {
    const PLATFORM_WORDS: &[&str] = &[
        "fabric",
        "forge",
        "neoforge",
        "quilt",
        "common",
        "mod",
        "mc",
        "release",
        "beta",
        "alpha",
        "universal",
        "sources",
        "dev",
        "api",
    ];

    let lower = part.to_ascii_lowercase();
    if PLATFORM_WORDS.contains(&lower.as_str()) {
        return true;
    }

    // 平台词后面直接跟版本：`mc1.18.2`、`forge.546ae87`、`neoforge-5.1.0`。
    //
    // 这类片段在整合包里极常见（`starlight-1.0.2+forge.546ae87.jar` 的第二段
    // 就是 `1.0.2+forge.546ae87`）。旧的判定只看「整段全是数字和点」，
    // 于是它们被当成模组名的一部分保留下来，查询词里带着一串版本号发出去，
    // 站点上 100% 查不到。判据取「平台词 + 紧邻的非字母」——
    // `forged` 这种真词的后缀是字母，不会被误伤。
    for word in PLATFORM_WORDS {
        if let Some(rest) = lower.strip_prefix(word)
            && !rest.is_empty()
            && !rest.starts_with(|c: char| c.is_ascii_alphabetic())
        {
            return true;
        }
    }

    // 纯数字、或以数字开头的一律视为版本号。
    //
    // 模组名极少以数字开头，而版本号几乎总是：`1.20.1`、`15.2.0.27`、
    // `2x`、`1+`、`0.1.1+mc1.18.2`、`1.2.14`。
    // 旧判定要求「数字 + 仅由 .x+_ 组成」，于是 `0.1.1+mc1.18.2`
    // 因为含字母而落选，整串被当成名字保留——这正是查询词被污染的源头。
    if part.starts_with(|c: char| c.is_ascii_digit()) {
        return true;
    }

    // `v1`、`v2.3`
    if lower.starts_with('v')
        && lower.len() > 1
        && lower[1..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_digit())
    {
        return true;
    }

    false
}

/// 取出方括号/书名号里的内容。
///
/// 中文模组名常见 `[机械动力] Create` 这种写法，方括号里往往是中文译名，
/// 括号外是原名——两边都能当查询词用。
pub fn bracket_contents(input: &str) -> Vec<String> {
    let pairs = [
        ('【', '】'),
        ('[', ']'),
        ('（', '）'),
        ('(', ')'),
        ('「', '」'),
    ];
    let mut found = Vec::new();
    let chars: Vec<char> = input.chars().collect();

    for (open, close) in pairs {
        let mut depth_open: Option<usize> = None;
        for (i, &c) in chars.iter().enumerate() {
            if c == open && depth_open.is_none() {
                depth_open = Some(i);
            } else if c == close
                && let Some(start) = depth_open.take()
                && i > start + 1
            {
                let inner: String = chars[start + 1..i].iter().collect();
                let trimmed = inner.trim();
                if !trimmed.is_empty() {
                    found.push(trimmed.to_string());
                }
            }
        }
    }

    found
}

/// 去掉所有括号及其内容，只留括号外的文字。
pub fn strip_brackets(input: &str) -> String {
    let pairs = [
        ('【', '】'),
        ('[', ']'),
        ('（', '）'),
        ('(', ')'),
        ('「', '」'),
    ];
    let mut out = String::with_capacity(input.len());
    let mut depth = 0usize;

    for ch in input.chars() {
        let is_open = pairs.iter().any(|(o, _)| *o == ch);
        let is_close = pairs.iter().any(|(_, c)| *c == ch);

        if is_open {
            depth += 1;
            continue;
        }
        if is_close {
            depth = depth.saturating_sub(1);
            continue;
        }
        if depth == 0 {
            out.push(ch);
        }
    }

    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 把查询词切成用于比对的词元。
///
/// 拉丁词按非字母数字切分；CJK 不切——按字切会把「机械动力」拆成四个
/// 毫无意义的单字，反而降低匹配质量。CJK 串整体保留为一个词元。
pub fn tokens(input: &str) -> Vec<String> {
    let folded = fold(input);
    let mut out: Vec<String> = Vec::new();
    let mut latin = String::new();
    let mut cjk = String::new();

    let flush_latin = |buf: &mut String, out: &mut Vec<String>| {
        if !buf.is_empty() {
            out.push(std::mem::take(buf));
        }
    };
    let flush_cjk = |buf: &mut String, out: &mut Vec<String>| {
        if !buf.is_empty() {
            out.push(std::mem::take(buf));
        }
    };

    for ch in folded.chars() {
        if is_cjk(ch) {
            flush_latin(&mut latin, &mut out);
            cjk.push(ch);
        } else if ch.is_alphanumeric() {
            flush_cjk(&mut cjk, &mut out);
            latin.push(ch);
        } else {
            flush_latin(&mut latin, &mut out);
            flush_cjk(&mut cjk, &mut out);
        }
    }
    flush_latin(&mut latin, &mut out);
    flush_cjk(&mut cjk, &mut out);

    out.retain(|t| !t.is_empty());
    out
}

fn is_cjk(ch: char) -> bool {
    matches!(ch as u32,
        0x3400..=0x4DBF   // 扩展 A
        | 0x4E00..=0x9FFF // 基本区
        | 0xF900..=0xFAFF // 兼容汉字
        | 0x3040..=0x30FF // 日文假名
        | 0xAC00..=0xD7AF // 谚文
    )
}

/// 模组名里常见的占位符，这些值不该拿去搜索。
///
/// 老模板工程会留 `Example Mod`、`unknown`、`Mod Name Here` 这类默认值，
/// 拿去查网页会命中一堆无关结果。
pub fn is_placeholder(value: &str) -> bool {
    const PLACEHOLDERS: &[&str] = &[
        "unknown",
        "example",
        "example mod",
        "unnamed",
        "todo",
        "tbd",
        "mod",
        "mod name",
        "mod name here",
        "your mod",
        "modid",
        "null",
        "none",
        "n/a",
        "sample",
        "test",
        "test mod",
    ];
    let folded = fold(value);
    if folded.is_empty() {
        return true;
    }
    PLACEHOLDERS.contains(&folded.as_str())
}

/// 过于宽泛的词，单独作为查询词会淹没在噪音里。
pub fn is_too_generic(value: &str) -> bool {
    const GENERIC: &[&str] = &[
        "minecraft",
        "mc",
        "mod",
        "mods",
        "forge",
        "fabric",
        "neoforge",
        "quilt",
        "core",
        "api",
        "lib",
        "library",
        "util",
        "utils",
        "common",
        "client",
        "server",
        "main",
        "plugin",
        "data",
        "config",
    ];
    let folded = fold(value);
    GENERIC.contains(&folded.as_str())
}

/// 识别解码替代字符或仅由问号和空格组成的损坏文本。
pub fn has_damaged_text(value: &str) -> bool {
    value.contains('\u{fffd}')
        || (value.chars().filter(|&ch| matches!(ch, '?' | '？')).count() >= 3
            && value
                .chars()
                .all(|ch| ch.is_whitespace() || matches!(ch, '?' | '？')))
}

/// 综合判断一个候选查询词是否值得发出去。
pub fn is_searchable(value: &str) -> bool {
    let folded = fold(value);
    let chars: Vec<char> = folded.chars().collect();

    if chars.len() < 2 {
        return false;
    }
    if is_placeholder(value) || has_damaged_text(value) {
        return false;
    }
    // 纯数字、纯标点没有查询价值
    if !folded.chars().any(|c| c.is_alphabetic() || is_cjk(c)) {
        return false;
    }

    // 全部由泛词组成时也没有价值。`mystery mod` 这种名字里
    // 只有 mystery 有信息量，但若整个候选是 `mod` 或 `mod client`
    // 就纯粹是噪音，查出去只会命中一堆无关结果。
    let all_tokens = tokens(value);
    if !all_tokens.is_empty() && all_tokens.iter().all(|t| is_too_generic(t)) {
        return false;
    }

    true
}

/// 生成用于查询的候选词，按优先级排序、去重。
///
/// 元数据中的名字和模组 ID 优先于文件名标注及推断；查询词不是身份凭据。
/// 整合包作者会给 jar 改名（`[星光] starlight-1.0.2+forge.546ae87.jar`），
/// 而站点收录的是模组原名。拿改过的文件名去搜索，命中的概率接近于零，
/// 还会白花请求；而元数据里的 `display_name` / `mod_id` 是模组作者自己写的，
/// 才是站上真正存在的那个名字。
///
/// 调用方按顺序在各自的预算内尝试，并按来源的身份与歧义规则处理结果。
pub fn query_candidates(
    display_name: &str,
    mod_id: &str,
    file_name: &str,
    extra_aliases: &[String],
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut seen = HashSet::new();
    let mut push = |value: &str| {
        let trimmed = value.trim();
        if is_searchable(trimmed) && seen.insert(fold(trimmed)) {
            out.push(trimmed.to_string());
        }
    };

    // ① 显示名的**可搜索形态**：去掉版本号、去掉末尾的 API / Lib 这类通用后缀。
    //
    // 实测依据：`Cloth Config v4 API` 在 MC百科 上搜到 0 条，
    // 而同一个条目的名字是 `ClothConfig API`、`Cloth Config` 都能搜到 1 条。
    // `v4` 是版本号，它不是名字的一部分，却足以让整条查询落空。
    let display_search = search_form(display_name);
    push(&display_search);

    // ② 显示名原文，以及去掉方括号装饰后的形态
    push(&strip_brackets(display_name));
    push(display_name);

    // ③ 项目 ID 与分隔符变体都要保留，站点可能只识别其中一种写法。
    push(&mod_id.replace(['_', '-'], " "));
    push(mod_id);

    // ④ 方括号里的译名：国内条目常用「[钫] Francium」这种写法，中文名反而是主名
    for inner in bracket_contents(display_name) {
        push(&inner);
    }

    // ⑤ 文件名方括号里的标注。
    //
    // 中文整合包作者习惯把译名写进 jar 名：`[更多箱子] ironchest-1.20.1.jar`、
    // `【机械动力】create-0.5.jar`。这个中文名往往正是国内站点收录时用的标题，
    // 而 `name_from_filename` 会**主动剥掉括号**（因为它对「猜模组名」是噪音），
    // 于是最有价值的那一截从来没被发出去过——这是「手动能搜到、软件搜不到」
    // 最常见的原因。
    //
    // 排在元数据名和模组 ID 之后，避免多个文件名标注占满查询预算。
    for inner in bracket_contents(file_stem(file_name)) {
        push(&inner);
    }

    // ⑥ 文件名推断。不作为独立的身份凭据。
    push(&name_from_filename(file_name));

    // ⑦ 首字母缩写。中文社区普遍用 AE2 / IC2 / RS 这类简称称呼模组，
    //    而站点标题里通常只有全名，两边对不上。只从**元数据名**生成缩写：
    //    文件名是包作者改的，从它推缩写会造出大量无意义的字母组合。
    for source in [display_name, &display_search] {
        for acronym in acronym_candidates(source) {
            push(&acronym);
        }
    }

    for alias in extra_aliases {
        push(alias);
        for inner in bracket_contents(alias) {
            push(&inner);
        }
    }

    out
}

/// 末尾可以被安全丢掉的通用后缀。
///
/// 只收「几乎不区分模组」的那几个：站点标题常写 `ClothConfig API`、
/// `FerriteCore`，而元数据里写 `Cloth Config v4 API`。丢掉这一截能让两者对上。
///
/// ⚠ 刻意**不含** `core` / `config` / `client` / `server`：
/// 它们会区分模组（`Sodium` 与 `Sodium Core` 是两个东西，
/// `Cloth Config` 去掉 `config` 就只剩 `cloth`）。收进来会增加误配。
const GENERIC_SUFFIX: &[&str] = &["api", "lib", "library", "mod", "mods"];

/// 把一个名字整理成「更适合拿去搜的形态」。
///
/// 去掉方括号装饰、版本号词元（`v4`、`1.20.1`、`2`）与末尾的通用后缀。
/// `Cloth Config v4 API` → `Cloth Config`
///
/// 保留原始大小写：查询词会原样出现在给用户看的说明里（「试过「JEI」…」），
/// 全小写会让那句提示显得像个内部标识而不是模组名。
pub fn search_form(input: &str) -> String {
    let stripped = strip_brackets(input);
    // 先把分隔符归一成空格：`cloth_config` 与 `Cloth Config` 要能剥出同一个形态
    let normalized = stripped.replace(['_', '-'], " ");
    let mut parts: Vec<String> = normalized
        .split_whitespace()
        .filter(|w| !looks_like_version_token(&fold(w)))
        .map(std::string::ToString::to_string)
        .collect();

    // 只从**末尾**剥通用后缀：`Create: API` 里的 API 不是结尾也可能有意义，
    // 但「结尾的 API/Lib」几乎总是后缀。
    //
    // ⚠ 剥完必须还剩 **至少 2 个字符**，否则不剥。
    // 否则 `X` / `K` 这种单字母模组名会被剥成单字母，
    // 与任何「X 什么什么」都判成同一个（实测 `x` vs `x mod` 判 Fuzzy）。
    while parts.len() > 1
        && parts
            .last()
            .is_some_and(|t| GENERIC_SUFFIX.contains(&fold(t).as_str()))
    {
        let kept = parts[..parts.len() - 1].concat();
        if kept.chars().count() < MIN_SEARCHABLE_STEM {
            break;
        }
        parts.pop();
    }

    if parts.is_empty() {
        stripped.trim().to_string()
    } else {
        parts.join(" ")
    }
}

/// 剥掉通用后缀之后，名字本体至少要保留这么多字符。
///
/// 取 2：单字符名字没有区分度，剥不剥都一样；而 `ae`、`rs`、`jei`
/// 这类缩写必须留住，不能被当成后缀的一部分。
const MIN_SEARCHABLE_STEM: usize = 2;

/// 一个词元是不是版本号（`v4`、`1.20.1`、`2`、`0.1.1+mc1.18.2`）。
fn looks_like_version_token(token: &str) -> bool {
    if token.chars().all(|c| c.is_ascii_digit()) {
        return true;
    }
    if let Some(rest) = token.strip_prefix('v')
        && rest.chars().next().is_some_and(|c| c.is_ascii_digit())
    {
        return true;
    }
    token.starts_with(|c: char| c.is_ascii_digit())
}

/// 覆盖率：`expected` 里的词有多少比例出现在 `actual` 里。
///
/// 单向度量，回答「查询词是否都被候选覆盖」。**不要**用它判断
/// 「这两个名字是不是同一个模组」——`sodium` 对 `Sodium Extra` 的
/// 覆盖率是 1.0，但它们是两个不同的模组。
pub fn word_coverage(expected: &[String], actual: &str) -> f64 {
    if expected.is_empty() {
        return 0.0;
    }
    let actual_tokens = tokens(actual);
    if actual_tokens.is_empty() {
        return 0.0;
    }

    let mut hit = 0usize;
    for want in expected {
        let want_tokens = tokens(want);
        if want_tokens.is_empty() {
            continue;
        }
        // 期望词的所有词元都出现，才算这个词被覆盖
        if want_tokens
            .iter()
            .all(|t| actual_tokens.iter().any(|a| a == t))
        {
            hit += 1;
        }
    }

    // 用除法而非整数运算，避免小样本被截断成 0
    hit as f64 / expected.len() as f64
}

/// 双向匹配度（F1）：同时惩罚「查询词没被覆盖」和「候选里有冗余词」。
///
/// 这是判断「两个名字指不指同一个模组」的正确度量。
/// 单向覆盖率会让 `sodium` 命中 `Sodium Extra`、`mystery mod` 命中
/// `Mystery Tasks Mod`——后者多出来的词完全没被计入惩罚。
///
/// `sodium` vs `Sodium Extra`：精确率 1.0、召回率 0.5 → F1 ≈ 0.67
/// `sodium` vs `Sodium`：     精确率 1.0、召回率 1.0 → F1 = 1.0
pub fn match_score(query: &str, candidate: &str) -> f64 {
    let q = tokens(query);
    let c = tokens(candidate);
    if q.is_empty() || c.is_empty() {
        return 0.0;
    }

    // 查询词中有多少出现在候选里
    let recall_hits = q.iter().filter(|t| c.iter().any(|x| x == *t)).count();
    // 候选词中有多少出现在查询里
    let precision_hits = c.iter().filter(|t| q.iter().any(|x| x == *t)).count();

    let recall = recall_hits as f64 / q.len() as f64;
    let precision = precision_hits as f64 / c.len() as f64;

    if recall + precision == 0.0 {
        0.0
    } else {
        2.0 * precision * recall / (precision + recall)
    }
}

/// 判定两个名字是否足以认为是同一个模组。
///
/// 分级而不是一刀切：
/// - 规范化后完全相同 → `Exact`
/// - 双向匹配度够高 → `Fuzzy`
/// - 否则 → `None`，宁可不匹配也不误配
pub fn name_relation(query: &str, candidate: &str) -> NameMatch {
    let q = fold(query);
    let c = fold(candidate);

    if q.is_empty() || c.is_empty() {
        return NameMatch::None;
    }
    if q == c {
        return NameMatch::Exact;
    }
    // slug 风格：连字符与空格等价
    if q.replace(['-', '_'], " ") == c.replace(['-', '_'], " ") {
        return NameMatch::Exact;
    }
    // 连写与分隔：站点标题常把空格吃掉（`ClothConfig API`、`EmbeddiumOptions`），
    // 而元数据里带分隔符（`cloth_config`、`TexTrue's Embeddium Options`）。
    // 折叠掉所有分隔符再比一次，这是同一类名字的两种写法。
    let q_compact = compact(&q);
    let c_compact = compact(&c);
    if !q_compact.is_empty() && q_compact == c_compact {
        return NameMatch::Exact;
    }
    // 通用后缀差异：`Cloth Config` ↔ `ClothConfig API`。
    // 只在**两侧都剥过**之后相同才算命中，且不升到 Exact——
    // 后缀毕竟是被丢掉的信息，留一档余地给别的来源反驳。
    // 分隔符与大小写都要一起折叠（`cloth_config` 与 `ClothConfig`）。
    //
    // ⚠ 只对「剥过之后仍然**有区分度**」的名字生效。判据两条：
    //   1. 剥完剩至少 3 个字符（`Create API` → `create` 是 6 个，够长）；
    //   2. **至少一侧真的剥掉了后缀**。两侧本来就没有后缀时，
    //      这个分支等于把「Fuzzy 阈值」降到了「完全相同」，
    //      那会与后面的 `match_score >= 0.9` 重复，没有收益。
    // 更重要的是：这个分支的存在是为了救「站点标题带 API / Lib 后缀」，
    // 不是为了放宽「Create ↔ Create: Neapolitan」这类**真的不同**的模组。
    let q_form = search_form(query);
    let c_form = search_form(candidate);
    let q_stripped = fold(&q_form) != fold(&strip_brackets(query));
    let c_stripped = fold(&c_form) != fold(&strip_brackets(candidate));
    let q_core = compact(&fold(&q_form));
    let c_core = compact(&fold(&c_form));
    if (q_stripped || c_stripped)
        && !q_core.is_empty()
        && q_core == c_core
        && q_core.chars().count() >= MIN_DISTINCTIVE_LEN
    {
        return NameMatch::Fuzzy;
    }
    // 中文名按整串比较，不做词元匹配。
    // 原因是中文没有空格分词：`机械动力` 与 `机械动力：附加` 的
    // 词元集合完全相同（冒号被当作分隔符丢掉了），词元法会把
    // 这两个不同的模组判成同一个。
    //
    // 这里用「短的一侧必须是长的一侧的完整开头，且长的一侧没有
    // 附加语义」来判断。单纯前缀匹配不够——`机械动力：附加` 是
    // 另一个模组，不是 `机械动力` 的别名。所以只接受长度差在
    // 2 个字以内的情况（覆盖「有」「无」这类修饰，但不覆盖副标题）。
    if is_cjk_str(&q) || is_cjk_str(&c) {
        let (short, long) = if q.chars().count() <= c.chars().count() {
            (q.as_str(), c.as_str())
        } else {
            (c.as_str(), q.as_str())
        };
        let diff = long.chars().count() - short.chars().count();
        return if long.starts_with(short) && diff <= 2 {
            NameMatch::Fuzzy
        } else {
            NameMatch::None
        };
    }

    if match_score(query, candidate) >= 0.9 {
        return NameMatch::Fuzzy;
    }
    NameMatch::None
}

/// 去掉所有分隔符后的紧凑形态，用于「连写 vs 带空格」的比对。
fn compact(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric() || is_cjk(*c))
        .collect()
}

/// 「剥掉后缀之后还算不算同一个名字」的最小长度门槛。
///
/// 取 3：`Create`（6 个字）够长，而 `X`、`K`、`AE` 这类 1–2 字的名字
/// 没有区分度——拿它们做后缀匹配等于把所有「X 什么什么」都算成同一个模组。
/// 站上搜 `X` 有 30 条结果、搜 `Create` 也有 30 条，这类通用词一旦误配，
/// 拿到的「运行环境」是别的模组的，会以 `Certain` 的置信度把结论定反。
const MIN_DISTINCTIVE_LEN: usize = 3;

/// 是否以中日韩文字为主。
fn is_cjk_str(s: &str) -> bool {
    let mut cjk = 0usize;
    let mut total = 0usize;
    for ch in s.chars() {
        if ch.is_whitespace() {
            continue;
        }
        total += 1;
        if is_cjk(ch) {
            cjk += 1;
        }
    }
    total > 0 && cjk * 2 >= total
}

/// 名字匹配的强度。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum NameMatch {
    /// 两个名字看不出关系，不该据此建立任何关联
    None,
    /// 名字相近但不完全相同，需要降一档置信度
    Fuzzy,
    /// 规范化后完全相同
    Exact,
}

/// 提取首字母缩写候选。`Applied Energistics 2` → `ae2`、`ae`（含编号的优先）。
///
/// 中文社区大量使用缩写（AE2、IC2、RS），这条路径能救回很多
/// 全名对不上的情况。
pub fn acronym_candidates(input: &str) -> Vec<String> {
    let trimmed = input.trim_end();
    let stem = trimmed.trim_end_matches(|ch: char| ch.is_ascii_digit());
    let digits = &trimmed[stem.len()..];
    let mut initials = stem
        .split(|c: char| !c.is_alphanumeric() && !is_cjk(c))
        .filter_map(|word| word.chars().next());
    let (Some(first), Some(second)) = (initials.next(), initials.next()) else {
        return Vec::new();
    };
    let initials = [first, second]
        .into_iter()
        .chain(initials)
        .collect::<String>()
        .to_lowercase();
    if digits.is_empty() {
        vec![initials]
    } else {
        let numbered = format!("{initials}{digits}");
        vec![numbered, initials]
    }
}

// ── 展示用截断 ──

/// 按字符（而不是字节）截断，超出部分以省略号结尾。
///
/// 用于把项目描述、查询词这类来自站点的自由文本压到界面上放得下的长度。
/// 按字符数而不是字节数计：一个汉字占 3 字节、一个 emoji 占 4 字节，
/// 按字节切会切出半个字符，界面直接显示成乱码。
///
/// 恰好等于上限时原样返回，不补省略号——`机械动力`（4 个字）配 4 字上限
/// 不该看起来像被截过。上限为 0 时非空文本只剩一个省略号。
pub fn truncate_chars(input: &str, max_chars: usize) -> String {
    // `char_indices().nth(n)` 给出第 n+1 个字符的字节位置；它存在就说明
    // 输入比上限长。按字节位置切片不会切断任何字符。
    match input.char_indices().nth(max_chars) {
        Some((cut, _)) => format!("{}…", &input[..cut]),
        None => input.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 折叠全角与空白() {
        assert_eq!(fold("ＪＥＩ　Mod"), "jei mod");
        assert_eq!(fold("  Sodium  "), "sodium");
        assert_eq!(fold("机械  动力"), "机械 动力");
    }

    #[test]
    fn 从文件名剥离版本号() {
        assert_eq!(name_from_filename("jei-1.20.1-forge-15.2.0.27.jar"), "jei");
        assert_eq!(name_from_filename("Sodium-0.5.8.jar"), "sodium");
        assert_eq!(
            name_from_filename("journeymap-1.20.1-5.9.18.jar"),
            "journeymap"
        );
        // 名字本身带连字符时，非版本号片段会被保留：
        // sodium-extra 是另一个模组，不能和 sodium 混为一谈
        assert_eq!(name_from_filename("sodium-extra-0.5.8.jar"), "sodium extra");
    }

    /// ⚠ 真实整合包文件名回归：作者会加中文前缀、版本号里带平台后缀。
    ///
    /// 2026-11-05 用真实 21 个模组实测，旧实现在这些名字上产出了
    /// `[星光] starlight 1.0.2+forge.546ae87`、`canary mc1.18.2`、
    /// `embeddium 0.3.18+mc1.18.2` 这类查询词——站点上全部 0 结果。
    #[test]
    fn 从真实整合包文件名剥出干净的模组名() {
        // 方括号里是包作者的标注，不是模组名
        assert_eq!(
            name_from_filename("[星光] starlight-1.0.2+forge.546ae87.jar"),
            "starlight"
        );
        assert_eq!(
            name_from_filename("[钫] francium-1.18.2-1.0.1.jar"),
            "francium"
        );
        assert_eq!(name_from_filename("canary-mc1.18.2-0.3.3.jar"), "canary");
        assert_eq!(name_from_filename("pluto-mc1.18.2-0.0.6.jar"), "pluto");
        assert_eq!(
            name_from_filename("embeddium-0.3.18+mc1.18.2.jar"),
            "embeddium"
        );
        assert_eq!(
            name_from_filename("[现代化修复] modernfix-forge-5.18.0+mc1.18.2.jar"),
            "modernfix"
        );
        // 版本号里带 `v` 前缀与纯版本段
        assert_eq!(
            name_from_filename("embeddiumplus-1.18.2-v1.2.14.jar"),
            "embeddiumplus"
        );
    }

    #[test]
    fn 提取方括号内容() {
        assert_eq!(bracket_contents("[机械动力] Create"), vec!["机械动力"]);
        assert_eq!(bracket_contents("【JEI】物品管理器"), vec!["JEI"]);
        assert_eq!(bracket_contents("Create"), [] as [&str; 0]);
    }

    #[test]
    fn 剥离方括号() {
        assert_eq!(strip_brackets("[机械动力] Create"), "Create");
        assert_eq!(strip_brackets("【JEI】物品管理器"), "物品管理器");
    }

    /// 全角括号必须配全角右括号。
    ///
    /// 曾经这里写成 `('（', ')')`：左括号是全角 U+FF08，右括号却是半角 U+0029。
    /// 后果是 `（机械动力）` 永远匹配不上——`strip_brackets` 里 depth 一直停在 1，
    /// 后面所有文字都被当成「括号内容」吃掉；`bracket_contents` 也取不到译名。
    /// 国内模组名大量使用全角括号，这一条会白丢一整类查询词。
    #[test]
    fn 全角括号成对处理() {
        // 取内容
        assert_eq!(bracket_contents("（机械动力）Create"), vec!["机械动力"]);
        // 剥内容
        assert_eq!(strip_brackets("（机械动力）Create"), "Create");
        // 与方括号混用
        assert_eq!(
            strip_brackets("【JEI】（物品管理）Just Enough Items"),
            "Just Enough Items"
        );
    }

    #[test]
    fn 分词保留中文整体() {
        assert_eq!(tokens("Create Mod"), vec!["create", "mod"]);
        assert_eq!(tokens("机械动力 Create"), vec!["机械动力", "create"]);
        // 中文不按字切分
        assert!(!tokens("机械动力").contains(&"机".to_string()));
    }

    #[test]
    fn 识别占位符与泛词() {
        assert!(is_placeholder("Example Mod"));
        assert!(is_placeholder("unknown"));
        assert!(is_placeholder(""));
        assert!(!is_placeholder("Create"));

        assert!(is_too_generic("minecraft"));
        assert!(is_too_generic("Forge"));
        assert!(!is_too_generic("Sodium"));
    }

    #[test]
    fn 全是泛词的候选不可搜索() {
        // 纯泛词组合没有信息量，查出去只会命中噪音
        assert!(!is_searchable("mod"));
        assert!(!is_searchable("mod client"));
        assert!(!is_searchable("minecraft forge"));
        // 有一个实词就够了
        assert!(is_searchable("mystery mod"));
        assert!(is_searchable("Sodium"));
    }

    #[test]
    fn 查询候选剔除纯泛词组合() {
        // 文件名推断出 "mod client" 时不该把它当查询词
        let c = query_candidates("mod", "mod", "mod-client-1.0.jar", &[]);
        assert!(
            c.iter()
                .all(|s| fold(s) != "mod" && fold(s) != "mod client"),
            "不应产出纯泛词候选，实际得到：{c:?}"
        );
    }

    #[test]
    fn 查询候选去重且按可信度排序() {
        let c = query_candidates("JEI", "jei", "jei-1.20.1-forge-15.2.0.27.jar", &[]);
        assert_eq!(c.first().map(String::as_str), Some("JEI"));
        // 文件名推出来的 jei 与显示名重复，应被去重
        assert_eq!(c.iter().filter(|s| fold(s) == "jei").count(), 1);
    }

    #[test]
    fn 文件昵称不能挤掉预算内的真实模组标识() {
        let c = query_candidates(
            "Nebula Physics v2 API",
            "nebularig",
            "[标签甲][标签乙][标签丙][标签丁] pack-copy-1.0.jar",
            &[],
        );
        assert_eq!(
            c.iter().take(4).map(String::as_str).collect::<Vec<_>>(),
            [
                "Nebula Physics",
                "Nebula Physics v2 API",
                "nebularig",
                "标签甲"
            ]
        );
    }

    #[test]
    fn 显示名的多个括号别名排在主身份之后() {
        let c = query_candidates("[别名甲][别名乙] Nebula Rig", "nebularig", "copy.jar", &[]);
        assert_eq!(
            c.iter().take(4).map(String::as_str).collect::<Vec<_>>(),
            [
                "Nebula Rig",
                "[别名甲][别名乙] Nebula Rig",
                "nebularig",
                "别名甲"
            ]
        );
    }

    /// ⚠ **查询词里绝不能出现文件名中的版本号。**
    ///
    /// 2026-11-05 用真实 21 个模组实测：旧实现在三个模组上把改名后的
    /// 完整文件名当查询词发了出去（`[星光] starlight 1.0.2+forge.546ae87`
    /// 等），站点上全部 0 结果。整合包作者改过的名字不是模组名。
    ///
    /// 但**方括号里的中文译名要保留**：`[更多箱子] ironchest.jar` 里的
    /// 「更多箱子」往往是国内站点收录时用的标题，正是最该发的查询词。
    /// 旧实现把它连同版本号一起剥掉了，于是中文整合包里大量模组
    /// 「手动能搜到、软件搜不到」。区别在于：整串带版本号的标注是噪音，
    /// 括号里那一截中文是名字。
    #[test]
    fn 查询候选剔除版本号但保留方括号中文名() {
        let c = query_candidates(
            "Starlight",
            "starlight",
            "[星光] starlight-1.0.2+forge.546ae87.jar",
            &[],
        );
        // 元数据里的名字仍然排第一
        assert_eq!(c.first().map(String::as_str), Some("Starlight"));
        // 版本号与加载器标记不得进入任何查询词
        for q in &c {
            assert!(
                !q.contains("1.0.2") && !q.contains("forge") && !q.contains("546ae87"),
                "查询词不该带版本号或加载器标记，实际：{c:?}"
            );
        }
        // 括号里的中文译名必须出现，且是独立的候选（不是与英文粘在一起）
        assert!(
            c.iter().any(|q| q == "星光"),
            "方括号里的中文译名应当作为独立查询词，实际：{c:?}"
        );
    }

    /// 中文整合包最常见的形态：中文译名在方括号里，英文名在后。
    #[test]
    fn 中文方括号译名成为候选() {
        let c = query_candidates(
            "Iron Chests",
            "ironchest",
            "[更多箱子] ironchest-1.20.1.jar",
            &[],
        );
        assert!(
            c.iter().any(|q| q == "更多箱子"),
            "「更多箱子」是站上真正用的标题，必须被发出去，实际：{c:?}"
        );
    }

    /// 缩写候选：中文社区常用 AE2 / IC2 这类简称。
    #[test]
    fn 缩写成为候选() {
        let c = query_candidates(
            "Applied Energistics 2",
            "appliedenergistics2",
            "appliedenergistics2-15.0.jar",
            &[],
        );
        assert!(
            c.iter().any(|q| fold(q) == "ae2"),
            "应产出 ae2 这类社区常用缩写，实际：{c:?}"
        );
    }

    /// 元数据里的名字优先于文件名推断——文件名是包作者改过的，可信度最低。
    #[test]
    fn 元数据名字排在文件名推断之前() {
        let c = query_candidates(
            "EntityCulling",
            "entityculling",
            "[实体渲染机制优化] entityculling-forge-1.6.1-mc1.18.2.jar",
            &[],
        );
        assert_eq!(c.first().map(String::as_str), Some("EntityCulling"));
    }

    /// ⚠ 真实数据回归：`Cloth Config v4 API` 在站点上 0 结果，
    /// 而 `Cloth Config` 能搜到 `ClothConfig API`。
    /// `v4` 是版本号，所以**第一个**候选必须是不带版本号的形态。
    ///
    /// 原文 `Cloth Config v4 API` 仍留在候选里（第二个），因为它确实是
    /// 模组自己的 display_name，站点上有时候就是按那个名字收的——
    /// 只是不能让它排在第一位，占掉仅有的三次尝试机会。
    #[test]
    fn 查询候选把去版本号的形态排在最前() {
        let c = query_candidates(
            "Cloth Config v4 API",
            "cloth_config",
            "cloth-config-6.5.133-forge.jar",
            &[],
        );
        assert_eq!(c.first().map(String::as_str), Some("Cloth Config"));
        assert!(
            c.iter().any(|q| q == "cloth_config"),
            "分隔符形态也要有，实际：{c:?}"
        );
    }

    #[test]
    fn 搜索形态剥掉通用后缀与版本号() {
        assert_eq!(search_form("Cloth Config v4 API"), "Cloth Config");
        assert_eq!(search_form("FerriteCore"), "FerriteCore");
        // 只剩一个词时不能把整串剥空
        assert_eq!(search_form("API"), "API");
        // 中间的词不动
        assert_eq!(search_form("Create API Addon"), "Create API Addon");
    }

    /// ⚠ 单字母 / 极短名字不能被后缀剥离削成更短。
    ///
    /// 实测缺陷：`X Mod` → `X`、`K Lib` → `K`，于是与任何「X 什么什么」
    /// 都判成同一个模组。站上搜 `X` 有 **30 条**结果（x-hp、X-Enchantment、
    /// X光与超级工具…），一旦误配，拿到的「运行环境」是别的模组的。
    #[test]
    fn 剥后缀不能让名字退化得太短() {
        // 剥完只剩 1 个字符 → 不剥
        assert_eq!(search_form("X Mod"), "X Mod");
        assert_eq!(search_form("K Lib"), "K Lib");
        // 正常的名字照常剥
        assert_eq!(search_form("Cloth Config API"), "Cloth Config");
        assert_eq!(search_form("JourneyMap Lib"), "JourneyMap");
    }

    /// ⚠ 短名不能因为「剥完后相等」就被判成同一个模组。
    ///
    /// 实测缺陷：`x` vs `x mod`、`k` vs `k lib` 都判成 Fuzzy。
    ///
    /// `ae2` vs `ae2 api` **仍然会命中**，这是刻意的取舍：`ae2` 是 3 个字符，
    /// 达到了区分度门槛，而站上确实有「AE2 API」这类附属条目。
    /// 真要连它一起挡掉，就得把门槛提到 4——但那样 `AE2`、`RS`、`JEI`
    /// 这些社区通用缩写都会失去后缀容错，收益为负。
    #[test]
    fn 短名不做后缀等价() {
        assert_eq!(name_relation("x", "x mod"), NameMatch::None);
        assert_eq!(name_relation("k", "k lib"), NameMatch::None);
    }

    /// ⚠ 后缀等价只用于「站点标题带 API/Lib 后缀」这一种情况。
    ///
    /// 实测风险：`Create API` 剥成 `Create` 之后，与 `Create` 判成同一个。
    /// 而 `Create` 在站上是 **30 条**通用结果（Create: Neapolitan、
    /// Create: Oxidized、Create: Magics…），这些是**不同的模组**。
    ///
    /// 真正的判据是「至少一侧本来就带后缀」：
    /// `Create` 本身没被剥（`q_stripped == false`），`Create: Neapolitan`
    /// 也没被剥（没有后缀），所以这个分支不该命中——它确实没有。
    #[test]
    fn 后缀等价不放大通用模组名() {
        assert_eq!(
            name_relation("create", "create: neapolitan"),
            NameMatch::None
        );
        assert_eq!(name_relation("create", "create api"), NameMatch::Fuzzy);
        // 两侧本来都没后缀时，这个分支不参与
        assert_eq!(name_relation("sodium", "sodium extra"), NameMatch::None);
    }

    #[test]
    fn 覆盖率计算() {
        let expected = vec!["create".to_string(), "mod".to_string()];
        assert!((word_coverage(&expected, "Create Mod") - 1.0).abs() < 1e-9);
        assert!((word_coverage(&expected, "Create") - 0.5).abs() < 1e-9);
        // 空输入不算匹配成功。这里断言的是「函数返回的正好是字面量 0.0」，
        // 不是「数值近似为 0」——所以要精确比较，用 total_cmp 表达这个意图，
        // 也避开 clippy 对 float 直接 == 的告警（那种写法确实容易埋坑，
        // 但只对「算出来的浮点数」成立，对常量返回值不成立）。
        assert!(word_coverage(&expected, "").total_cmp(&0.0).is_eq());
        assert!(word_coverage(&[], "anything").total_cmp(&0.0).is_eq());
    }

    #[test]
    fn 双向匹配度惩罚冗余词() {
        // 完全相同 → 1.0
        assert!((match_score("sodium", "sodium") - 1.0).abs() < 1e-9);
        // 候选多出一个词 → 明显下降
        let extra = match_score("sodium", "sodium extra");
        assert!(extra < 0.8, "Sodium Extra 不该和 Sodium 同分，实际 {extra}");
        // 查询多出一个词同样下降
        let longer = match_score("sodium extra", "sodium");
        assert!(longer < 0.8);
    }

    #[test]
    fn 名称关系判定() {
        use NameMatch::*;
        assert_eq!(name_relation("sodium", "sodium"), Exact);
        assert_eq!(name_relation("Sodium", "sodium"), Exact);
        // 连字符与空格等价
        assert_eq!(name_relation("sodium-extra", "sodium extra"), Exact);
        // 不同模组
        assert_eq!(name_relation("sodium", "sodium extra"), None);
        assert_eq!(name_relation("mystery mod", "mystery tasks mod"), None);
        // 中文
        assert_eq!(name_relation("机械动力", "机械动力"), Exact);
        assert_eq!(name_relation("机械动力", "机械动力：附加"), None);
    }

    /// ⚠ 真实数据回归：站点标题会把空格吃掉。
    ///
    /// 实测对照：
    ///   `cloth_config`  ↔ 站上「ClothConfig API」
    ///   `textrues_embeddium_options` ↔ 站上「TexTrue's EmbeddiumOptions」
    /// 旧实现要求分隔符逐字一致，于是「明明收录了」判成「未收录」。
    #[test]
    fn 分隔符与连写差异不影响同名判定() {
        use NameMatch::*;
        // 下划线 ↔ 连写
        assert_eq!(name_relation("cloth_config", "ClothConfig API"), Fuzzy);
        // 撇号 + 空格 ↔ 连写
        assert_eq!(
            name_relation("TexTrue's Embeddium Options", "TexTrue's EmbeddiumOptions"),
            Exact
        );
        // 驼峰与下划线在紧凑形态下相等
        assert_eq!(name_relation("ferrite_core", "FerriteCore"), Exact);
        // 但不能因此把不同的模组并为一体
        assert_eq!(name_relation("sodium", "sodium extra"), None);
        assert_eq!(name_relation("cloth_config", "cloth config plus"), None);
    }

    /// 撇号不该被当成词元分隔符。
    ///
    /// `TexTrue's` 若切成 `textrue` + `s`，多出的单字母词元会被算进
    /// 精确率惩罚，把本来同名的两个名字判成不同。
    #[test]
    fn 撇号不切分词元() {
        assert_eq!(
            tokens("TexTrue's Embeddium Options"),
            vec!["textrues", "embeddium", "options"]
        );
    }

    /// ⚠「剥完后仍然有区分度」这条门槛必须有测试守着。
    ///
    /// 早先门槛是 `>= 3` 但没有测试：把它改成 `>= 0` 全套测试照样全绿。
    /// 那样 `rs`（2 字符）与 `rs api` 就会被判成同一个模组。
    #[test]
    fn 剥完后太短的名字不做后缀等价() {
        // 2 字符的名字不够区分，不能靠剥后缀判同一
        assert_eq!(name_relation("rs", "rs api"), NameMatch::None);
        assert_eq!(name_relation("ae", "ae lib"), NameMatch::None);
        // 3 字符起才允许
        assert_eq!(name_relation("jei", "jei api"), NameMatch::Fuzzy);
    }

    #[test]
    fn 空值不构成匹配() {
        use NameMatch::*;
        assert_eq!(name_relation("", "anything"), None);
        assert_eq!(name_relation("anything", ""), None);
        // 空输入返回的是常量 0.0，精确比较而非近似比较
        assert!(match_score("", "x").total_cmp(&0.0).is_eq());
        assert!(match_score("x", "").total_cmp(&0.0).is_eq());
    }

    #[test]
    fn 缩写候选() {
        let c = acronym_candidates("Applied Energistics 2");
        assert!(c.contains(&"ae2".to_string()));
        // 单词不产生缩写
        assert_eq!(acronym_candidates("Create"), [] as [String; 0]);
    }

    #[test]
    fn 缩写保留完整数字且不重复编号() {
        assert_eq!(acronym_candidates("Nebula Physics 20"), ["np20", "np"]);
        assert_eq!(acronym_candidates("Nebula Physics20"), ["np20", "np"]);
        assert_eq!(acronym_candidates("Nebula Physics 20 "), ["np20", "np"]);
        assert_eq!(acronym_candidates("Nebula Physics v20"), ["npv20", "npv"]);
    }

    /// 截断的边界只有两条：恰好等长原样返回，超出才补省略号。
    ///
    /// 四个来源原先各写一份这个函数，其中两份的写法还不一样；这里把
    /// 中文、全角、emoji 与「上限为 0」都钉住，任何一处实现漂移都会失败。
    #[test]
    fn 按字符截断并在超出时补省略号() {
        // 恰好等长：原样返回，不补省略号
        assert_eq!(truncate_chars("机械动力", 4), "机械动力");
        assert_eq!(truncate_chars("", 4), "");
        // 超出：保留前 N 个字符 + 一个省略号
        assert_eq!(truncate_chars("机械动力扩展", 4), "机械动力…");
        assert_eq!(truncate_chars("机械动力扩展", 3), "机械动…");
        // 全角字符与 ASCII 都按「字符」计数，不按字节
        assert_eq!(truncate_chars("ＪＥＩ　物品", 4), "ＪＥＩ　…");
        assert_eq!(truncate_chars("sodium-extra", 6), "sodium…");
        // 上限为 0：非空文本只剩省略号
        assert_eq!(truncate_chars("机械", 0), "…");
        assert_eq!(truncate_chars("", 0), "");
        // 四字节字符不会被切出半个
        assert_eq!(truncate_chars("🐛 模组", 2), "🐛 …");
    }
}
