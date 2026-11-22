//! 跨工具链稳定的非加密短指纹。
//!
//! 输入始终是调用方明确编码的字节；不使用标准库 `Hash` 的平台相关编码。
//! FNV-1a 用于本地标识，MurmurHash2 用于 CurseForge 文件索引，两者均不是安全校验。

/// 使用标准 64 位 FNV-1a 计算字节指纹。
///
/// 算法、偏移基数和乘数固定；同一字节序列在不同平台和 Rust 版本上结果一致。
/// 多字段输入的分隔、长度编码与文件名版本前缀由调用方定义。
pub fn fingerprint(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// CurseForge 仅排除这四种 ASCII 空白；例如纵向制表不应被排除。
pub const fn curseforge_significant(byte: u8) -> bool {
    !matches!(byte, b'\t' | b'\n' | b'\r' | b' ')
}

/// 使用 seed=1 的 MurmurHash2；协议要求先知道剔除空白后的总字节数。
pub struct CurseForgeFingerprint {
    hash: u32,
    word: u32,
    shift: u32,
}

impl CurseForgeFingerprint {
    const MULTIPLIER: u32 = 0x5bd1_e995;

    /// 以过滤后的字节数初始化；计算时仍应传入原始文件字节。
    pub fn new(significant_bytes: u32) -> Self {
        Self {
            hash: 1 ^ significant_bytes,
            word: 0,
            shift: 0,
        }
    }

    /// 传入原始文件字节，跨缓冲区保留未满 4 字节的小端字。
    pub fn update(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            if !curseforge_significant(byte) {
                continue;
            }
            self.word |= u32::from(byte) << self.shift;
            self.shift += 8;
            if self.shift == 32 {
                let word = self.word.wrapping_mul(Self::MULTIPLIER);
                self.hash = self.hash.wrapping_mul(Self::MULTIPLIER)
                    ^ (word ^ (word >> 24)).wrapping_mul(Self::MULTIPLIER);
                self.shift = 0;
                self.word = 0;
            }
        }
    }

    /// 合并未满整字的尾部并生成协议使用的无符号指纹。
    pub fn finish(self) -> u32 {
        let mut h = self.hash;
        if self.shift != 0 {
            h = (h ^ self.word).wrapping_mul(Self::MULTIPLIER);
        }
        h = (h ^ (h >> 13)).wrapping_mul(Self::MULTIPLIER);
        h ^ (h >> 15)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 官方指纹分块与非整字尾部向量() {
        for (bytes, expected) in [
            (&b""[..], 1_540_447_798),
            (b"a", 626_045_324),
            (b"ab", 1_692_487_918),
            (b"abc", 1_621_425_345),
            (b"abcd", 3_376_380_438),
            (b"hello world", 2_824_650_221),
            (b"a\tb\nc\rd ", 3_376_380_438),
            (b"a\x0bb", 2_097_322_662),
        ] {
            for width in 1..=6 {
                let mut hash = CurseForgeFingerprint::new(
                    bytes.iter().filter(|&&b| curseforge_significant(b)).count() as u32,
                );
                for chunk in bytes.chunks(width) {
                    hash.update(chunk);
                }
                assert_eq!(hash.finish(), expected);
            }
        }
    }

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
