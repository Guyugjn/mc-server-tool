//! 各加载器的元数据探测器。
//!
//! 每个探测器只认识一种格式，判断与解析都在自己内部完成。
//! 新增加载器只需在这里加一个模块并注册到 [`default_probes`]，
//! 不需要改动读取 jar 的代码，也不需要改动其他探测器。

pub mod fabric;
pub mod forge;
mod json_fields;
pub mod legacy;
pub mod quilt;

use crate::Probe;

pub fn forge_probe() -> forge::ForgeProbe {
    forge::ForgeProbe::forge()
}

pub fn neoforge_probe() -> forge::ForgeProbe {
    forge::ForgeProbe::neoforge()
}

/// 出厂探测器列表。
///
/// 信息量相同时按此顺序择优；现代 Forge 系的双描述符身份优先规则见
/// [`crate::read_jar`]，不依赖探测顺序。
pub fn default_probes() -> Vec<Box<dyn Probe>> {
    vec![
        Box::new(neoforge_probe()),
        Box::new(forge_probe()),
        Box::new(fabric::FabricProbe),
        Box::new(quilt::QuiltProbe),
        Box::new(legacy::LegacyForgeProbe),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 注册表顺序_neoforge_先于_forge() {
        let probes = default_probes();
        let names: Vec<&str> = probes.iter().map(|p| p.name()).collect();
        let neo = names.iter().position(|n| *n == "neoforge").unwrap();
        let forge = names.iter().position(|n| *n == "forge").unwrap();
        assert!(neo < forge, "默认探测顺序应保持 NeoForge 排在 Forge 之前");
    }

    #[test]
    fn 每个探测器的入口路径唯一() {
        let probes = default_probes();
        let mut paths: Vec<&str> = probes.iter().map(|p| p.entry_path()).collect();
        let total = paths.len();
        paths.sort_unstable();
        paths.dedup();
        assert_eq!(paths.len(), total, "探测器的入口路径不能重复");
    }
}
