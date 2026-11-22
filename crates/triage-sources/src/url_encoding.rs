//! 按站点既有约定编码查询值与路径段。

use std::fmt::Write as _;

fn encode(input: &str, space_as_plus: bool) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(char::from(byte));
            }
            b' ' if space_as_plus => out.push('+'),
            _ => write!(&mut out, "%{byte:02X}").expect("写入字符串不会失败"),
        }
    }
    out
}

pub(crate) fn percent_query(input: &str) -> String {
    encode(input, false)
}
pub(crate) fn form_query(input: &str) -> String {
    encode(input, true)
}
/// Modrinth 既有路径约定保留空格转加号，不与百分号查询入口混用。
pub(crate) fn modrinth_path_segment(input: &str) -> String {
    encode(input, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn 中文与保留字符保持站点原有空格语义() {
        let input = "中 文+%/-_.~";
        assert_eq!(percent_query(input), "%E4%B8%AD%20%E6%96%87%2B%25%2F-_.~");
        assert_eq!(form_query(input), "%E4%B8%AD+%E6%96%87%2B%25%2F-_.~");
        assert_eq!(modrinth_path_segment(input), form_query(input));
    }
}
