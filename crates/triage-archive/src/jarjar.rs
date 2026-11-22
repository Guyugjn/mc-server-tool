//! 无外层描述符的 Forge 系 JarJar 容器：只收集索引所列内包真实声明的提供者。

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read, Seek};

use serde::Deserialize;
use triage_core::dependency::BundledMod;
use zip::{ZipArchive, result::ZipError};

use crate::{Probe, limited::open_with_budget, sanitize::strip_bom};

const INDEX: &str = "META-INF/jarjar/metadata.json";
const MAX_ITEMS: usize = 32;
const MAX_INDEX: u64 = 64 * 1024;
const MAX_NESTED: u64 = 8 * 1024 * 1024;
const MAX_DESCRIPTOR: u64 = 128 * 1024;
const TOTAL: u64 = 24 * 1024 * 1024;

#[derive(Deserialize)]
struct Index {
    jars: Vec<Item>,
}

#[derive(Deserialize)]
struct Item {
    path: String,
    identifier: Identifier,
    version: Version,
}

#[derive(Deserialize)]
struct Identifier {
    // 无组坐标合法；坐标只验证索引结构，从不用于构造模组身份。
    #[serde(rename = "group")]
    _group: String,
    artifact: String,
}

#[derive(Deserialize)]
struct Version {
    range: String,
    #[serde(rename = "artifactVersion")]
    artifact_version: String,
}

impl Item {
    fn valid(&self) -> bool {
        let Some(path) = self.path.strip_prefix("META-INF/jarjar/") else {
            return false;
        };
        std::path::Path::new(path)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("jar"))
            && self.path.len() <= 512
            && !path
                .chars()
                .any(|c| c == '\\' || c == ':' || c.is_control())
            && path.split('/').all(|s| !matches!(s, "" | "." | ".."))
            && [
                &self.identifier.artifact,
                &self.version.range,
                &self.version.artifact_version,
            ]
            .iter()
            .all(|s| !s.trim().is_empty())
    }
}

/// 按精确路径读取；压缩输入和解压输出均受单项界限约束，按两者较大值扣除累计预算。
fn bytes<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    path: &str,
    max: u64,
    left: &mut u64,
) -> Result<Option<Vec<u8>>, &'static str> {
    let mut entry = match archive.by_name(path) {
        Ok(entry) => entry,
        Err(ZipError::FileNotFound) => return Ok(None),
        Err(_) => return Err("条目无法打开"),
    };
    let size = entry.size();
    let cost = size.max(entry.compressed_size());
    if cost > max.min(*left) {
        return Err("条目体积超过预算");
    }
    let mut data = Vec::new();
    entry
        .by_ref()
        .take(size + 1)
        .read_to_end(&mut data)
        .map_err(|_| "条目读取失败")?;
    if data.len() as u64 != size {
        return Err("条目实际长度与声明不符");
    }
    *left -= cost;
    Ok(Some(data))
}

type Identities = BTreeMap<String, String>;

fn valid_id(id: &str) -> bool {
    (2..=64).contains(&id.len())
        && id.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && id
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
}

/// 同一个内包如果具有两套 TOML，必须对身份、版本达成一致，不能自动挑一套。
fn inner(
    data: Vec<u8>,
    probes: &[Box<dyn Probe>],
    left: &mut u64,
) -> Result<Option<(String, Identities)>, &'static str> {
    // 目录预检读取预算之和至多 2×总内包字节 + 每项 512 KiB，包含反复寻址。
    let read_limit = data.len() as u64 * 2 + 512 * 1024;
    let mut archive =
        open_with_budget(Cursor::new(data), read_limit).map_err(|_| "内包目录不可验证或超限")?;
    let mut found: Option<(String, Identities)> = None;
    for probe in probes.iter().filter(|p| {
        matches!(
            p.entry_path(),
            "META-INF/neoforge.mods.toml" | "META-INF/mods.toml"
        )
    }) {
        let Some(raw) = bytes(&mut archive, probe.entry_path(), MAX_DESCRIPTOR, left)? else {
            continue;
        };
        let text = std::str::from_utf8(&raw).map_err(|_| "内层描述符编码无效")?;
        let meta = probe.parse(strip_bom(text)).ok_or("内层描述符无法解析")?;
        let mut ids = BTreeMap::new();
        for (id, version) in std::iter::once((meta.mod_id, meta.version))
            .chain(meta.bundled_mods.into_iter().map(|m| (m.mod_id, m.version)))
        {
            if !valid_id(&id) || ids.insert(id, version).is_some() {
                return Err("内层提供者身份无效或重复");
            }
        }
        if let Some((_, previous)) = &found {
            if *previous != ids {
                return Err("不同加载器描述符的提供者不一致");
            }
        } else {
            found = Some((probe.entry_path().to_owned(), ids));
        }
    }
    Ok(found)
}

pub(super) fn providers<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    probes: &[Box<dyn Probe>],
) -> Result<Option<(String, Vec<BundledMod>)>, &'static str> {
    let mut left = TOTAL;
    let Some(raw) = bytes(archive, INDEX, MAX_INDEX, &mut left)? else {
        return Ok(None);
    };
    let index: Index = serde_json::from_slice(&raw).map_err(|_| "索引格式无效")?;
    if index.jars.len() > MAX_ITEMS {
        return Err("索引条目过多");
    }
    let mut paths = BTreeSet::new();
    let mut result = BTreeMap::new();
    let mut origin = None;
    for item in &index.jars {
        if !item.valid() || !paths.insert(&item.path) {
            return Err("索引路径、坐标无效或重复");
        }
        let data =
            bytes(archive, &item.path, MAX_NESTED, &mut left)?.ok_or("索引引用的内包缺失")?;
        let Some((descriptor, ids)) = inner(data, probes, &mut left)? else {
            continue;
        };
        origin.get_or_insert_with(|| format!("{}!/{descriptor}", item.path));
        for (id, version) in ids {
            if result.insert(id, version).is_some() {
                return Err("多个内包声明相同提供者");
            }
        }
    }
    Ok(origin.map(|origin| {
        (
            origin,
            result
                .into_iter()
                .map(|(mod_id, version)| BundledMod { mod_id, version })
                .collect(),
        )
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn 多项共享剩余额度并允许精确边界() {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for path in ["first", "second"] {
            zip.start_file(
                path,
                zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Stored),
            )
            .unwrap();
            zip.write_all(&[0; 8]).unwrap();
        }
        let mut archive = crate::open_limited_archive(zip.finish().unwrap()).unwrap();
        for (mut left, valid) in [(15, false), (16, true)] {
            assert_eq!(
                bytes(&mut archive, "first", 8, &mut left)
                    .unwrap()
                    .unwrap()
                    .len(),
                8
            );
            assert_eq!(bytes(&mut archive, "second", 8, &mut left).is_ok(), valid);
        }
        assert!(bytes(&mut archive, "first", 7, &mut 16).is_err());
    }
}
