//! 跨工具链稳定的非加密短指纹。
//!
//! 输入始终是调用方明确编码的字节；不使用标准库 `Hash` 的平台相关编码。
//! 此指纹只用于本地标识和缓存命名，不能用于验证下载内容的可信性。

/// 使用标准 64 位 FNV-1a 计算字节指纹。
///
/// 算法、偏移基数和乘数固定；同一字节序列在不同平台和 Rust 版本上结果一致。
/// 多字段输入的分隔、长度编码与文件名版本前缀由调用方定义。
pub fn fingerprint(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 标准向量固定算法口径() {
        for (bytes, expected) in [
            (&b""[..], 0xcbf2_9ce4_8422_2325),
            (&b"a"[..], 0xaf63_dc4c_8601_ec8c),
            (&b"foobar"[..], 0x8594_4171_f739_67e8),
        ] {
            assert_eq!(fingerprint(bytes), expected);
        }
    }

    #[test]
    fn 中文按原始字节计算且区分边界() {
        assert_eq!(fingerprint("中文".as_bytes()), 0x514d_cc99_d8ca_dec5);
        assert_ne!(fingerprint(b"a\0bc"), fingerprint(b"ab\0c"));
    }
}
