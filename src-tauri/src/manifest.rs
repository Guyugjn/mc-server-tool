//! 服务端产出的账本：记录「这一次生成往目录里放了什么」。
//!
//! 解决的问题很具体：用户拿生成好的服务端包开了几天，`world/`、`ops.json`、
//! `server.properties` 全被改过。再次生成到同一目录时，程序必须知道
//! **哪些是本工具产的、哪些是用户的**，否则一次清理就会删掉存档。
//!
//! 本模块只记录产出、比较版本并识别内容变化，不根据账本自动删除文件。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// 账本文件名。位置固定为服务端目录根下。
pub const MANIFEST_NAME: &str = "manifest.json";

/// 当前账本格式版本。字段含义变化时加一，旧账本按「读不懂就不动」处理。
const MANIFEST_VERSION: u32 = 1;

/// 一份服务端包的账本。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    /// 账本格式版本
    pub version: u32,
    /// 本次生成的产出版本三元组，用于判断「是不是换了一个版本」
    pub minecraft_version: String,
    pub loader: String,
    pub loader_version: Option<String>,
    /// 本程序写入的文件相对路径 → 内容指纹。
    ///
    /// 用相对路径（统一正斜杠）而不是绝对路径：包会被拷到别的机器上，
    /// 绝对路径一换就全对不上了。
    pub files: BTreeMap<String, String>,
    /// 生成时间（RFC 3339）。只用于展示，不参与判断
    pub generated_at: String,
    /// 此次初始生成中，经用户确认纳入服务端的待确认文件数。旧账本不推测。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub included_unresolved: Option<usize>,
    /// 非空时清单不完整；相对路径下的一个文件或整个目录未能核验。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unverified: Vec<UnverifiedItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct UnverifiedItem {
    pub path: String,
    pub reason: UnverifiedReason,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum UnverifiedReason {
    DirectoryRead,
    DirectoryEntry,
    FileMetadata,
    FileFingerprint,
    PathEncoding,
}

impl UnverifiedItem {
    pub(crate) fn at(root: &Path, path: &Path, reason: UnverifiedReason) -> Self {
        let relative = path.strip_prefix(root).ok();
        let text = relative.map_or_else(String::new, |path| {
            path.to_string_lossy().replace('\\', "/")
        });
        Self {
            path: if text.is_empty() { ".".into() } else { text },
            reason,
        }
    }
}

impl Manifest {
    /// 新建一份账本。
    pub fn new(
        minecraft_version: &str,
        loader: &str,
        loader_version: Option<&str>,
        files: BTreeMap<String, String>,
    ) -> Self {
        Self {
            version: MANIFEST_VERSION,
            minecraft_version: minecraft_version.to_string(),
            loader: loader.to_string(),
            loader_version: loader_version.map(str::to_string),
            files,
            generated_at: triage_config::now_iso8601(),
            included_unresolved: None,
            unverified: Vec::new(),
        }
    }

    /// 落盘到服务端目录。
    pub fn write_to(&self, out_dir: &Path) -> std::io::Result<()> {
        let path = out_dir.join(MANIFEST_NAME);
        let text = serde_json::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        // 账本是「这些文件被改过吗」的唯一依据：写到一半中断会让读取侧
        // 把半个文件当成「没有账本」，所以按同仓其它持久化路径的做法
        // 先写唯一暂存文件、落盘、再改名发布。
        let mut staged = crate::path_safety::StagedFile::create(&path, ".writing")?;
        staged.write_all(text.as_bytes())?;
        staged.publish(&path, crate::path_safety::PublishMode::Replace)
    }

    /// 从服务端目录读账本。
    ///
    /// 三条失败路径一律返回 `None`（=「当没有账本」）：
    /// 文件不存在、JSON 坏了、版本不认识。
    /// 调用方据此走「不删任何东西」的保守路径。
    pub fn read_from(out_dir: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(out_dir.join(MANIFEST_NAME)).ok()?;
        let parsed: Manifest = serde_json::from_str(&text).ok()?;
        if parsed.version != MANIFEST_VERSION {
            return None;
        }
        Some(parsed)
    }
}

/// 两次生成之间的版本差异。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VersionChange {
    /// 版本完全一致
    Same,
    /// 换了 Minecraft 版本 / 加载器 / 加载器版本
    Changed {
        /// 人读的差异描述，例如「Minecraft 1.20.1 → 1.21.1」
        detail: String,
    },
    /// 上一次没有账本，无从比较
    Unknown,
}

impl VersionChange {
    /// 是否需要向用户确认。
    pub fn needs_confirm(&self) -> bool {
        matches!(self, VersionChange::Changed { .. })
    }
}

/// 比对新旧账本的版本三元组。
///
/// 这里**不自动清空重装**。SPC 的做法是脚本里删旧装新，那是危险的：
/// 用户可能只是想在同一个目录里留着一份旧版本服务端对照。
/// 正确的做法是告诉用户「版本变了」，让他自己决定要不要换个空目录。
pub fn compare_versions(
    previous: Option<&Manifest>,
    minecraft_version: &str,
    loader: &str,
    loader_version: Option<&str>,
) -> VersionChange {
    let Some(prev) = previous else {
        return VersionChange::Unknown;
    };

    let mut diffs: Vec<String> = Vec::new();

    if prev.minecraft_version != minecraft_version {
        diffs.push(format!(
            "Minecraft {} → {}",
            prev.minecraft_version, minecraft_version
        ));
    }

    if prev.loader != loader {
        diffs.push(format!("加载器 {} → {}", prev.loader, loader));
    }

    let prev_lv = prev.loader_version.as_deref().unwrap_or("未知");
    let new_lv = loader_version.unwrap_or("未知");
    if prev_lv != new_lv {
        diffs.push(format!("加载器版本 {prev_lv} → {new_lv}"));
    }

    if diffs.is_empty() {
        VersionChange::Same
    } else {
        VersionChange::Changed {
            detail: diffs.join("；"),
        }
    }
}

/// 用户改过的文件：旧账本记过、内容指纹变了。
///
/// 这不是用来删的，而是用来**告诉用户**「这些文件你动过」——
/// 重新生成时它们会被覆盖，用户该知道自己失去了什么。
pub fn user_modified(previous: &Manifest, out_dir: &Path) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (rel, old_hash) in &previous.files {
        let path = out_dir.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
        if !path.is_file() {
            continue;
        }
        // 与 `fingerprint_files` 走同一条读取路径，两处才会得到可比的指纹
        let Ok(new_hash) = fingerprint_one(&path) else {
            continue;
        };
        if &new_hash != old_hash {
            out.push(rel.clone());
        }
    }
    out.sort();
    out
}

/// 只读文件头部算指纹，明确返回读取失败。
///
/// ⚠ 抽出来的理由不只是复用：`user_modified` 原来也用
/// `std::fs::read(&path)` 读整个文件，与 `fingerprint_files` 是同一个
/// 「读整个文件只为算头部指纹」的问题。统一入口可避免重复实现偏离。
fn fingerprint_one(path: &Path) -> std::io::Result<String> {
    crate::path_safety::reject_link_ancestors(path).map_err(std::io::Error::other)?;
    let meta = std::fs::symlink_metadata(path)?;
    if !meta.is_file() || crate::path_safety::is_link_or_reparse(&meta) {
        return Err(std::io::Error::other("不是普通文件"));
    }
    let file = std::fs::File::open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || crate::path_safety::is_link_or_reparse(&meta) {
        return Err(std::io::Error::other("不是普通文件"));
    }
    let mut head = Vec::with_capacity(HASH_HEAD_BYTES);
    // 文件不足 4KB 时 `take` 自然读到 EOF
    let mut reader = std::io::Read::take(file, HASH_HEAD_BYTES as u64);
    std::io::Read::read_to_end(&mut reader, &mut head)?;
    Ok(hash_bytes(&head, meta.len()))
}

/// 给一组文件算内容指纹。
///
/// 用文件大小 + 前 4 KB 的 FNV-1a 折叠成一个短串。**刻意不用密码学哈希**：
/// 账本只需要回答「变了没有」，而 sha2 会把每次生成的 CPU 成本拉高一截，
/// 对一个只处理几百个 jar 的桌面工具不值得。
///
/// ⚠⚠ **只读前 4 KB，不读整个文件。** ⚠⚠
///
/// 原来是 `std::fs::read(rel)` —— 把整个文件读进内存，而 `hash_bytes`
/// 只用前 4096 字节。Forge/NeoForge 服务端的 `libraries/` 常有几千个 jar、
/// 几百 MB：**读了 100% 的数据只为算 4KB**。构建末尾会因此卡住几十秒到
/// 几分钟，界面停在「打包/完成」之间没有任何进度。
///
/// 现在用 `File::open` + `Read::take(4096)`，读盘量从「文件总大小」
/// 降到「每个文件 4 KB」。长度仍然取 `metadata().len()`，
/// 所以「前 4 KB 相同但被截断」的文件依然能被区分（见 `hash_bytes`）。
pub fn fingerprint_files(
    out_dir: &Path,
    rels: &[PathBuf],
) -> (BTreeMap<String, String>, Vec<UnverifiedItem>) {
    let mut map = BTreeMap::new();
    let mut unverified = Vec::new();
    for rel in rels {
        let Some(relative) = rel.strip_prefix(out_dir).ok().and_then(Path::to_str) else {
            unverified.push(UnverifiedItem::at(
                out_dir,
                rel,
                UnverifiedReason::PathEncoding,
            ));
            continue;
        };
        match fingerprint_one(rel) {
            Ok(hash) => {
                map.insert(relative.replace('\\', "/"), hash);
            }
            Err(_) => unverified.push(UnverifiedItem::at(
                out_dir,
                rel,
                UnverifiedReason::FileFingerprint,
            )),
        }
    }
    (map, unverified)
}

/// 指纹只看文件头部多少字节。
///
/// 4096 是经验值：jar 与配置文件的差异几乎总在头部（清单、时间戳、属性）。
const HASH_HEAD_BYTES: usize = 4096;

/// 计算一个文件的短指纹。
///
/// `total_len` 是**文件真实长度**，由调用方从 `metadata` 取。
/// 早期版本用 `bytes.len()`——那时 `bytes` 是整个文件，两者相等；
/// 现在只传头部切片，必须显式传入真实长度，否则「前 4 KB 相同、
/// 后面被截断」的两个文件会被判成一致。
fn hash_bytes(head: &[u8], total_len: u64) -> String {
    // 与扫描身份、缓存和壁纸共用稳定算法，保留既有账本格式。
    let hash = triage_core::fingerprint::fingerprint(&head[..head.len().min(HASH_HEAD_BYTES)]);
    // 混进总长度，避免「前 4 KB 相同但被截断」的文件被判为一致
    format!("{hash:016x}-{total_len}")
}

pub(crate) fn fingerprint_bytes(bytes: &[u8]) -> String {
    hash_bytes(bytes, bytes.len() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "modtriage_manifest_{}_{}_{}",
            tag,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn files(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect()
    }

    /* ─────────── 指纹：只读头部 + 长度参与判定 ─────────── */

    /// 大文件只读头部，但**长度必须参与指纹**。
    ///
    /// 这条同时守两件事：
    /// 1. 性能修复没有改变语义——同样内容得到同样指纹；
    /// 2. 「前 4 KB 相同、后面被截断」的两个文件**不能**被判成一致。
    ///
    /// 第 2 条是这次改动的风险点：原来 `hash_bytes(&bytes)` 里
    /// `bytes` 是整个文件，`bytes.len()` 天然是真实长度；现在只传头部切片，
    /// 长度必须由调用方从 `metadata` 显式传入，漏传就会静默退化成
    /// 「只看前 4KB」——一个被截断的文件永远不会被发现。
    #[test]
    fn 前缀相同但长度不同的文件指纹不同() {
        let dir = temp_dir("fingerprint_len");

        // 两个文件前 4 KB 完全一样，只是后者多了一截
        let head = vec![b'x'; HASH_HEAD_BYTES];
        let mut longer = head.clone();
        longer.extend_from_slice(b"tail");

        let short = dir.join("short.bin");
        let long = dir.join("long.bin");
        std::fs::write(&short, &head).unwrap();
        std::fs::write(&long, &longer).unwrap();

        let h1 = fingerprint_one(&short).expect("应能算出指纹");
        let h2 = fingerprint_one(&long).expect("应能算出指纹");

        assert_ne!(
            h1, h2,
            "前 4KB 相同但长度不同，指纹必须不同——否则被截断的文件永远发现不了"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 同样的内容必须得到同样的指纹（性能优化不能改变语义）。
    #[test]
    fn 相同内容指纹稳定() {
        let dir = temp_dir("fingerprint_stable");
        let a = dir.join("a.txt");
        let b = dir.join("b.txt");
        std::fs::write(&a, b"hello world").unwrap();
        std::fs::write(&b, b"hello world").unwrap();

        assert_eq!(fingerprint_one(&a).unwrap(), fingerprint_one(&b).unwrap());

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 内容不同（即使长度相同）必须得到不同指纹。
    #[test]
    fn 内容不同指纹不同() {
        let dir = temp_dir("fingerprint_diff");
        let a = dir.join("a.txt");
        let b = dir.join("b.txt");
        std::fs::write(&a, b"aaaa").unwrap();
        std::fs::write(&b, b"bbbb").unwrap();

        assert_ne!(fingerprint_one(&a).unwrap(), fingerprint_one(&b).unwrap());

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 目录与不存在的路径都返回错误。
    #[test]
    fn 非普通文件返回错误() {
        let dir = temp_dir("fingerprint_none");
        assert!(fingerprint_one(&dir).is_err(), "目录不该算出指纹");
        assert!(
            fingerprint_one(&dir.join("不存在.txt")).is_err(),
            "不存在的文件不该算出指纹"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 账本可以落盘再读回() {
        let dir = temp_dir("roundtrip");
        let m = Manifest::new(
            "1.20.1",
            "Forge",
            Some("47.2.0"),
            files(&[("mods/a.jar", "h1"), ("server.properties", "h2")]),
        );
        m.write_to(&dir).unwrap();

        let back = Manifest::read_from(&dir).expect("应当能读回");
        assert_eq!(back.minecraft_version, "1.20.1");
        assert_eq!(back.loader, "Forge");
        assert_eq!(back.files.len(), 2);
        assert!(back.generated_at.ends_with('Z'));
        assert_eq!(back.included_unresolved, None, "旧账本不能被解释为零个");
        let mut current = back;
        current.included_unresolved = Some(2);
        current.write_to(&dir).unwrap();
        assert_eq!(
            Manifest::read_from(&dir).unwrap().included_unresolved,
            Some(2)
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 账本损坏时当作没有() {
        let dir = temp_dir("broken");
        std::fs::write(dir.join(MANIFEST_NAME), "{ 这不是 json").unwrap();
        assert!(
            Manifest::read_from(&dir).is_none(),
            "读不出来的账本不能拿来当删除依据"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 不认识版本的账本当作没有() {
        let dir = temp_dir("futurever");
        std::fs::write(
            dir.join(MANIFEST_NAME),
            r#"{"version":999,"minecraft_version":"1.20.1","loader":"Forge","loader_version":null,"files":{},"generated_at":"2026-01-01T00:00:00Z"}"#,
        )
        .unwrap();
        assert!(Manifest::read_from(&dir).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 版本一致时不要求确认() {
        let prev = Manifest::new("1.20.1", "Forge", Some("47.2.0"), files(&[]));
        let change = compare_versions(Some(&prev), "1.20.1", "Forge", Some("47.2.0"));
        assert_eq!(change, VersionChange::Same);
        assert!(!change.needs_confirm());
    }

    #[test]
    fn 换了_minecraft_版本要确认() {
        let prev = Manifest::new("1.20.1", "Forge", Some("47.2.0"), files(&[]));
        let change = compare_versions(Some(&prev), "1.21.1", "Forge", Some("47.2.0"));
        assert!(change.needs_confirm());
        match change {
            VersionChange::Changed { detail } => {
                assert!(detail.contains("1.20.1"));
                assert!(detail.contains("1.21.1"));
            }
            other => panic!("应当是 Changed，实际 {other:?}"),
        }
    }

    #[test]
    fn 没有旧账本时是未知而不是相同() {
        let change = compare_versions(None, "1.20.1", "Forge", None);
        assert_eq!(change, VersionChange::Unknown);
        assert!(
            !change.needs_confirm(),
            "第一次生成不该弹「版本变了」的确认"
        );
    }

    #[test]
    fn 用户改过的文件能被识别出来() {
        let dir = temp_dir("modified");
        std::fs::create_dir_all(dir.join("mods")).unwrap();
        std::fs::write(dir.join("mods/keep.jar"), b"original content").unwrap();
        std::fs::write(dir.join("mods/changed.jar"), b"original").unwrap();

        // 先按原样算一份账本
        let m = Manifest::new(
            "1.20.1",
            "Forge",
            None,
            fingerprint_files(
                &dir,
                &[dir.join("mods/keep.jar"), dir.join("mods/changed.jar")],
            )
            .0,
        );

        // 用户改了一个
        std::fs::write(dir.join("mods/changed.jar"), b"user edited this").unwrap();

        let modified = user_modified(&m, &dir);
        assert_eq!(modified, vec!["mods/changed.jar".to_string()]);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 指纹能分辨内容与长度() {
        let dir = temp_dir("hash");
        std::fs::create_dir_all(dir.join("mods")).unwrap();
        std::fs::write(dir.join("mods/a.jar"), b"aaaa").unwrap();
        std::fs::write(dir.join("mods/b.jar"), b"bbbb").unwrap();
        std::fs::write(dir.join("mods/c.jar"), b"aaaa-longer").unwrap();

        let (map, failures) = fingerprint_files(
            &dir,
            &[
                dir.join("mods/a.jar"),
                dir.join("mods/b.jar"),
                dir.join("mods/c.jar"),
            ],
        );
        assert_eq!(failures, Vec::<UnverifiedItem>::new());
        let a = map.get("mods/a.jar").unwrap();
        let b = map.get("mods/b.jar").unwrap();
        let c = map.get("mods/c.jar").unwrap();

        assert_ne!(a, b, "内容不同必须指纹不同");
        assert_ne!(a, c, "长度不同必须指纹不同");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 相对路径统一用正斜杠() {
        let dir = temp_dir("slash");
        std::fs::create_dir_all(dir.join("mods")).unwrap();
        std::fs::write(dir.join("mods/a.jar"), b"x").unwrap();

        let (map, failures) = fingerprint_files(&dir, &[dir.join("mods/a.jar")]);
        assert_eq!(failures, Vec::<UnverifiedItem>::new());
        assert!(
            map.contains_key("mods/a.jar"),
            "账本要能跨机器搬，路径不能带反斜杠：{:?}",
            map.keys()
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 文件无法读取时仍保留正常清单项与相对缺项() {
        let dir = tempfile::tempdir().unwrap();
        let available = dir.path().join("server.properties");
        let unverified = dir.path().join("辅助配置.txt");
        std::fs::write(&available, b"motd=demo").unwrap();
        std::fs::write(&unverified, b"demo").unwrap();
        // 模拟枚举后、打开前文件已被外部移除。
        std::fs::remove_file(&unverified).unwrap();
        let (files, missing) = fingerprint_files(dir.path(), &[available, unverified]);
        let mut manifest = Manifest::new("1.21.1", "NeoForge", None, files);
        manifest.unverified = missing;
        manifest.write_to(dir.path()).unwrap();
        let saved = Manifest::read_from(dir.path()).unwrap();
        assert!(saved.files.contains_key("server.properties"));
        assert_eq!(
            saved.unverified,
            &[UnverifiedItem {
                path: "辅助配置.txt".into(),
                reason: UnverifiedReason::FileFingerprint
            }]
        );
    }
}
