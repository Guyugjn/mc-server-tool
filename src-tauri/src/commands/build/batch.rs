//! 分配服务端批次并保留本轮诊断入口。

use crate::data_dir::{OutputCategory, output_parent};
use std::path::{Path, PathBuf};

pub(super) struct BuildBatch {
    pub(super) root: PathBuf,
    pub(super) server: PathBuf,
}

impl BuildBatch {
    pub(super) fn allocate(data: &Path, client: &Path, run_id: u64) -> Result<Self, String> {
        let target = OutputCategory::Servers.path(data);
        let resolved_target = crate::path_probe::resolve_path(&target)?;
        let resolved_client = crate::path_probe::resolve_path(client)?;
        let resolved_mods = crate::path_probe::resolve_path(&client.join("mods"))?;
        if [&resolved_client, &resolved_mods]
            .into_iter()
            .any(|source| crate::path_probe::contains_path(source, &resolved_target))
        {
            return Err("程序数据中的服务端输出位置与客户端实例或原始模组目录重叠。请将程序及其数据放到实例之外后重试。".into());
        }
        let parent = output_parent(data, OutputCategory::Servers)?;
        let timestamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        for attempt in 0..1000 {
            let root = parent.join(format!(
                "批次-{timestamp}-{}-{run_id}-{attempt}",
                std::process::id()
            ));
            let server = root.join("服务端");
            if let Some(error) = super::out_dir_overlaps_client(&root, client) {
                return Err(error);
            }
            super::validate_build_real_paths(&root, client)?;
            match std::fs::create_dir(&root) {
                Ok(()) => return Ok(Self { root, server }),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => {
                    return Err(format!("无法创建服务端批次 {}：{error}", root.display()));
                }
            }
        }
        Err("无法分配新的服务端批次：同名目录过多。".into())
    }
}

pub(super) fn regular_file(path: &Path) -> bool {
    crate::path_safety::reject_link_ancestors(path).is_ok()
        && std::fs::symlink_metadata(path)
            .is_ok_and(|meta| meta.is_file() && !crate::path_safety::is_link_or_reparse(&meta))
}

pub(super) fn output_folder(path: &Path) -> Option<String> {
    if crate::path_safety::reject_link_ancestors(path).is_err() {
        return None;
    }
    std::fs::symlink_metadata(path)
        .is_ok_and(|meta| meta.is_dir() && !crate::path_safety::is_link_or_reparse(&meta))
        .then(|| path.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 服务端批次重试不覆盖失败现场且固定在便携输出根下() {
        let fixture = tempfile::tempdir().unwrap();
        let data = fixture.path().join("data");
        let client = fixture.path().join("客户端");
        std::fs::create_dir(&data).unwrap();
        std::fs::create_dir_all(client.join("mods")).unwrap();

        let first = BuildBatch::allocate(&data, &client, 42).unwrap();
        std::fs::create_dir(&first.server).unwrap();
        std::fs::write(first.server.join("失败记录.txt"), b"first").unwrap();
        let retry = BuildBatch::allocate(&data, &client, 42).unwrap();
        assert_ne!(first.root, retry.root);
        for batch in [&first, &retry] {
            assert_eq!(
                batch.root.parent(),
                Some(data.join("输出/服务端").as_path())
            );
            assert_eq!(batch.server.parent(), Some(batch.root.as_path()));
        }
        assert_eq!(
            std::fs::read(first.server.join("失败记录.txt")).unwrap(),
            b"first"
        );
        assert!(std::fs::read_dir(retry.root).unwrap().next().is_none());
    }

    #[test]
    fn 服务端输出父层不能写入客户端实例() {
        let fixture = tempfile::tempdir().unwrap();
        let client = fixture.path().join("客户端");
        let data = client.join("data");
        std::fs::create_dir_all(&data).unwrap();
        assert!(BuildBatch::allocate(&data, &client, 55).is_err());
        assert!(!data.join("输出").exists());
    }
}
