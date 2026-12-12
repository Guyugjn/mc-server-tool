//! 模组分类的领域核心：模型、归一化、本地规则、证据裁决。
//!
//! 这个 crate 不含任何 IO——不读文件、不发请求。所有需要副作用的东西
//! 都在上层 crate 里。这样做的直接好处是核心逻辑可以纯函数测试，
//! 不需要准备 jar 样本或打桩网络。

#![warn(missing_docs)]

pub mod adjudicate;
pub mod dependency;
pub mod fingerprint;
pub mod model;
pub mod preflight;
pub mod rescue;
pub mod rules;
pub mod text;
pub mod time;

pub use adjudicate::{adjudicate, needs_recheck};
pub use model::{
    Confidence, Evidence, EvidenceKind, Loader, ModProfile, ScanStage, ScanSummary,
    SideRequirement, Verdict,
};
pub use rescue::{RescueCandidate, RescueOutcome, rescue_dependents};
pub use rules::{LocalInput, LocalOutcome, RuleSet, evaluate};

/// 应用版本号。单一来源：Cargo.toml。
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// 产品的展示名。技术标识用 `modtriage`，界面与文档统一用这个中文名。
pub const PRODUCT_NAME: &str = "MC服务器工具";

/// 将摘要字节编码为连续的小写十六进制，不计算摘要。
pub fn digest_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut text = String::with_capacity(bytes.len().saturating_mul(2));
    for &byte in bytes {
        text.push(char::from(HEX[usize::from(byte >> 4)]));
        text.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    text
}

#[cfg(test)]
mod tests {
    #[test]
    fn 摘要编码保留前导零并统一小写() {
        assert_eq!(super::digest_hex(&[0, 1, 15, 16, 171, 255]), "00010f10abff");
        assert_eq!(super::digest_hex(&[]), "");
    }
}
