//! 响应内容的语义判据，供网络缓存、退避与来源重试共用。

/// MC百科搜索是否返回软限流文案，而不是真正的无结果页。
///
/// 此类页面仍返回 HTTP 200，结构完整，只把结果区替换成提示。
/// 只匹配站点的两种明确文案，不单独匹配过于通用的「请稍后再试」。
/// 调用方负责限定站点；本文案判断不受通用挑战页嗅探的长度上限影响。
pub fn looks_like_mcmod_soft_limit(body: &str) -> bool {
    body.contains("搜索太频繁") || body.contains("搜索过于频繁")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 两种搜索软限流文案均可识别() {
        for body in [
            "<p class=\"warning\">搜索太频繁，请稍后再试。</p>",
            "<p class=\"warning\">搜索过于频繁</p>",
        ] {
            assert!(looks_like_mcmod_soft_limit(body), "应识别：{body}");
        }
    }

    #[test]
    fn 正常无结果及通用提示不属于搜索软限流() {
        for body in [
            "<div class=\"search-result-list\">Canary</div>",
            "没有找到与查询词有关的内容，请教度娘",
            "请稍后再试",
            "安全验证",
            "访问过于频繁",
        ] {
            assert!(!looks_like_mcmod_soft_limit(body), "不应误判：{body}");
        }
    }

    #[test]
    fn 长页面的软限流文案仍然可识别() {
        let body = format!("{}搜索过于频繁", "x".repeat(64 * 1024));
        assert!(looks_like_mcmod_soft_limit(&body));
    }
}
