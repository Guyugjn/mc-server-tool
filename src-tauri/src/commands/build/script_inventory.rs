//! 只登记本轮从客户端复制出的独立脚本；既有文件和重复落点不取得旁置权限。
use std::{collections::BTreeMap, path::Path};

#[derive(Default)]
pub(super) struct Inventory {
    files: BTreeMap<String, Option<String>>,
    overflow: bool,
}

pub(super) fn key(root: &Path, file: &Path) -> Option<String> {
    let path = file
        .strip_prefix(root)
        .ok()?
        .to_str()?
        .replace(std::path::MAIN_SEPARATOR, "/");
    (file.extension().is_some_and(|ext| ext == "js")
        && path.len() <= 512
        && (path.starts_with("kubejs/startup_scripts/")
            || path.starts_with("kubejs/server_scripts/")))
    .then_some(path)
}

impl Inventory {
    pub(super) fn track(&mut self, name: String, digest: Option<String>) {
        if self.files.len() >= 4096 {
            self.overflow = true;
            return;
        }
        self.files
            .entry(name)
            .and_modify(|old| *old = None)
            .or_insert(digest);
    }
    pub(super) fn merge(&mut self, other: Self) {
        self.overflow |= other.overflow;
        for (name, digest) in other.files {
            self.track(name, digest);
        }
    }
    pub(super) fn digest(&self, name: &str) -> Result<&str, String> {
        if self.overflow {
            return Err("脚本数量超限，不生成脚本旁置计划。".into());
        }
        self.files
            .get(name)
            .and_then(Option::as_deref)
            .ok_or_else(|| "脚本不属于本轮新生成且唯一的复制产物，仅报告位置，不予移动。".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn 仅本轮唯一复制的脚本可绑定() {
        let root = Path::new("服务端");
        assert!(key(root, &root.join("kubejs/client_scripts/a.js")).is_none());
        let name = key(root, &root.join("kubejs/server_scripts/a.js")).unwrap();
        let mut scripts = Inventory::default();
        scripts.track(name.clone(), Some("摘要".into()));
        assert_eq!(scripts.digest(&name).unwrap(), "摘要");
        let mut second = Inventory::default();
        second.track(name.clone(), None);
        scripts.merge(second);
        assert!(scripts.digest(&name).is_err());
    }
}
