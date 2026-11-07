//! 损坏 JSON 的抢救。
//!
//! 早期模组的 `mcmod.info` 往往是手写的，会混进 Windows 路径风格的
//! 反斜杠（`C:\mods`）或裸控制字符，导致 `serde_json` 直接拒绝。
//! 这类文件数量不少，直接放弃会让大量老模组落入「待确认」。
//!
//! 做法是：先把非法转义和不可见字符去掉再解析。这会改变文本内容，
//! 但对于「取一个名字出来查一下」这个用途，损失可以接受。

/// 尝试解析 JSON，失败时先清洗再重试一次。
pub fn parse_lenient(raw: &str) -> Option<serde_json::Value> {
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(raw) {
        return Some(v);
    }

    let cleaned = sanitize(raw);
    if cleaned != raw
        && let Ok(v) = serde_json::from_str::<serde_json::Value>(&cleaned)
    {
        return Some(v);
    }
    None
}

/// 清洗非法字符。
///
/// 保留合法的 JSON 转义序列（`\" \\ \/ \b \f \n \r \t \uXXXX`），
/// 其余反斜杠直接删除——它们几乎都是没转义的路径分隔符。
pub fn sanitize(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();

    while let Some(ch) = chars.next() {
        match ch {
            '\\' => {
                // 合法转义，原样保留两字符。
                // 用 if let + or-模式直接列出合法转义字符：这只有一个「命中就干活」
                // 的分支，没有 else 要做的事，match 的 `_ => {}` 纯属占位。
                if let Some('"' | '\\' | '/' | 'b' | 'f' | 'n' | 'r' | 't' | 'u') =
                    chars.peek().copied()
                {
                    out.push('\\');
                    out.push(chars.next().unwrap_or_default());
                }
                // 非法转义：什么都不做，即丢掉反斜杠、保留后面的字符
            }
            // 控制字符会让解析器报错，去掉（保留制表与换行，它们在字符串外是合法空白）
            c if (c as u32) < 0x20 && c != '\t' && c != '\n' && c != '\r' => {}
            '\u{7f}' => {}
            c => out.push(c),
        }
    }

    out
}

/// 去掉 UTF-8 BOM。Windows 记事本保存的 JSON 常带 BOM。
pub fn strip_bom(raw: &str) -> &str {
    raw.strip_prefix('\u{feff}').unwrap_or(raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 正常_json直接通过() {
        let v = parse_lenient(r#"{"name":"JEI"}"#).unwrap();
        assert_eq!(v["name"], "JEI");
    }

    #[test]
    fn 修复未转义的路径反斜杠() {
        let broken = r#"{"desc":"位于 C:\mods 目录"}"#;
        let v = parse_lenient(broken).expect("应能修复");
        assert!(v["desc"].as_str().unwrap().contains("mods"));
    }

    #[test]
    fn 保留合法转义() {
        let ok = r#"{"desc":"第一行\n第二行"}"#;
        let v = parse_lenient(ok).unwrap();
        assert!(v["desc"].as_str().unwrap().contains('\n'));
    }

    #[test]
    fn 去掉控制字符() {
        let dirty = "{\"name\":\"A\u{0001}B\"}";
        let v = parse_lenient(dirty).expect("应能修复");
        assert_eq!(v["name"], "AB");
    }

    #[test]
    fn 完全无法解析时返回_none() {
        assert!(parse_lenient("这不是 json").is_none());
        assert!(parse_lenient("").is_none());
    }

    #[test]
    fn 剥离_bom() {
        assert_eq!(strip_bom("\u{feff}{}"), "{}");
        assert_eq!(strip_bom("{}"), "{}");
    }
}
