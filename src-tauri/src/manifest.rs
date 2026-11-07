//! 服务端产出的账本：记录「这一次生成往目录里放了什么」。
//!
//! 解决的问题很具体：用户拿生成好的服务端包开了几天，`world/`、`ops.json`、
//! `server.properties` 全被改过。再次生成到同一目录时，程序必须知道
//! **哪些是本工具产的、哪些是用户的**，否则一次清理就会删掉存档。
//!
//! 三道保守闸门，都是「宁可少删、不可多删」：
//!
//! 1. **没有账本就不动**：目录里没有 `manifest.json` 说明不是我们生成的，
//!    这时任何删除都是猜。
//! 2. **账本读不出来就不动**：不理解的账本不能拿来当删除依据。
//! 3. **本轮一个文件都没产出就不动**：那说明这次是坏运行而不是空整合包，
//!    照着它删会把整个包清空。
//!
//! 这一轮**只做「写清单 + 保护」，不做删除**（prune）。删除分两步走：
//! 先把账本与保护跑稳，再开删除。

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
            generated_at: now_rfc3339(),
        }
    }

    /// 落盘到服务端目录。
    pub fn write_to(&self, out_dir: &Path) -> std::io::Result<()> {
        let path = out_dir.join(MANIFEST_NAME);
        let text = serde_json::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        std::fs::write(path, text)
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

/// 用户数据保护名单：这些路径**永不删除**，即使它们出现在旧账本里。
///
/// 判据是「用户会往里写东西」。世界、日志、被封玩家、白名单、运维名单
/// 都是开服期间被服务端自己改的文件，删掉等于删用户的数据。
///
/// 目录项以 `/` 结尾，表示整个子树。
///
/// ⚠ 当前这一轮**还没开删除**（prune），所以这份名单与下面的
/// `is_protected` / `stale_files` 暂时没有调用点。刻意保留而不是删掉：
/// 它们是下一轮开删除时的唯一防线，而且已有单测守着。
/// 真要删除时，**必须先读这几个函数的注释**再动手。
#[allow(dead_code)]
const PROTECTED_PREFIXES: &[&str] = &[
    "world/",
    "world_nether/",
    "world_the_end/",
    "logs/",
    "crash-reports/",
    "backups/",
];

/// 单个文件级别的保护名单。
#[allow(dead_code)]
const PROTECTED_FILES: &[&str] = &[
    "banned-ips.json",
    "banned-players.json",
    "ops.json",
    "whitelist.json",
    "usercache.json",
    "server.properties",
    "eula.txt",
    "user_jvm_args.txt",
    "variables.txt",
    MANIFEST_NAME,
];

/// 这个相对路径是否受保护（永不自动删除）。
#[allow(dead_code)]
pub fn is_protected(rel: &str) -> bool {
    let normalized = rel.replace('\\', "/");
    let lower = normalized.to_lowercase();

    if PROTECTED_PREFIXES
        .iter()
        .any(|p| lower == p.trim_end_matches('/') || lower.starts_with(p))
    {
        return true;
    }

    // 只比最后一段：服务端根下的 ops.json 与子目录里的同名文件都该保护
    if let Some(name) = lower.rsplit('/').next()
        && PROTECTED_FILES.iter().any(|f| f.eq_ignore_ascii_case(name))
    {
        return true;
    }

    false
}

/// 上一版产出、这一版不再需要的文件（候选删除集）。
///
/// 三道闸门全部保留，任一条不满足就返回空：
/// - 没有旧账本 → 空
/// - 本轮产出为空 → 空
/// - 受保护的路径 → 不列入
///
/// ⚠ 当前轮次**还没开删除**，本函数没有调用点。留着是因为下一轮开 prune
/// 时它是唯一的候选集来源，且已有单测覆盖「产出为空返回空」这条护栏。
#[allow(dead_code)]
pub fn stale_files(previous: &Manifest, current: &BTreeMap<String, String>) -> Vec<String> {
    if current.is_empty() {
        // 一个文件都没产出说明这次是坏运行，不是「空整合包」
        return Vec::new();
    }

    let mut out: Vec<String> = Vec::new();
    for rel in previous.files.keys() {
        if current.contains_key(rel) {
            continue;
        }
        if is_protected(rel) {
            continue;
        }
        out.push(rel.clone());
    }
    out.sort();
    out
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
        let Some(new_hash) = fingerprint_one(&path) else {
            continue;
        };
        if &new_hash != old_hash {
            out.push(rel.clone());
        }
    }
    out.sort();
    out
}

/// 只读文件头部算指纹。返回 `None` 表示读不到（权限、占用、不是普通文件）。
///
/// ⚠ 抽出来的理由不只是复用：`user_modified` 原来也用
/// `std::fs::read(&path)` 读整个文件，与 `fingerprint_files` 是同一个
/// 「读 100% 只为算 4KB」的问题。两处各写一遍就必然漏修一处
/// （memory.md 踩坑 29 记过同型事故）。
fn fingerprint_one(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let file = std::fs::File::open(path).ok()?;
    let mut head = Vec::with_capacity(HASH_HEAD_BYTES);
    // 文件不足 4KB 时 `take` 自然读到 EOF
    let mut reader = std::io::Read::take(file, HASH_HEAD_BYTES as u64);
    std::io::Read::read_to_end(&mut reader, &mut head).ok()?;
    Some(hash_bytes(&head, meta.len()))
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
pub fn fingerprint_files(out_dir: &Path, rels: &[PathBuf]) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for rel in rels {
        let Ok(relative) = rel.strip_prefix(out_dir) else {
            continue;
        };
        let Some(hash) = fingerprint_one(rel) else {
            continue;
        };
        let key = relative.to_string_lossy().replace('\\', "/");
        map.insert(key, hash);
    }
    map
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
    const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

    let mut hash = FNV_OFFSET;
    // 只看前 4 KB：jar 与配置文件的差异几乎总在头部（清单、时间戳、属性）
    for byte in head.iter().take(HASH_HEAD_BYTES) {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    // 混进总长度，避免「前 4 KB 相同但被截断」的文件被判为一致
    format!("{hash:016x}-{total_len}")
}

/// 当前时间，RFC 3339。不引 chrono 只为这一个字段。
fn now_rfc3339() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};

    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());

    // 只做 UTC 的时/分/秒换算。日期用「自 1970 的天数」直算，
    // 不做月份与闰年——账本里的时间戳只用于展示「什么时候生成的」。
    let days = secs / 86_400;
    let time = secs % 86_400;
    let (y, m, d) = civil_from_days(days as i64);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        time / 3600,
        (time % 3600) / 60,
        time % 60
    )
}

/// 从「1970-01-01 起的天数」还原年月日（Howard Hinnant 的 civil_from_days）。
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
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

        assert_eq!(fingerprint_one(&a), fingerprint_one(&b));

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

        assert_ne!(fingerprint_one(&a), fingerprint_one(&b));

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 目录与不存在的路径都返回 `None`，不 panic。
    #[test]
    fn 非普通文件返回none() {
        let dir = temp_dir("fingerprint_none");
        assert!(fingerprint_one(&dir).is_none(), "目录不该算出指纹");
        assert!(
            fingerprint_one(&dir.join("不存在.txt")).is_none(),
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
    fn 世界与运维数据受保护() {
        for path in [
            "world/level.dat",
            "world_nether/DIM-1/region/r.0.0.mca",
            "logs/latest.log",
            "crash-reports/crash-1.txt",
            "ops.json",
            "server.properties",
            "whitelist.json",
            "eula.txt",
            "user_jvm_args.txt",
        ] {
            assert!(is_protected(path), "{path} 必须受保护");
        }
    }

    #[test]
    fn 程序自己放的模组不受保护() {
        for path in ["mods/create.jar", "config/foo.toml", "libraries/x.jar"] {
            assert!(!is_protected(path), "{path} 不该受保护");
        }
    }

    #[test]
    fn 本轮产出为空时拒绝列出待删文件() {
        let prev = Manifest::new("1.20.1", "Forge", None, files(&[("mods/a.jar", "h")]));
        let stale = stale_files(&prev, &BTreeMap::new());
        assert!(
            stale.is_empty(),
            "一个文件都没产出说明是坏运行，照着旧账本删会清空整个包"
        );
    }

    #[test]
    fn 待删清单排除受保护文件() {
        let prev = Manifest::new(
            "1.20.1",
            "Forge",
            None,
            files(&[
                ("mods/old.jar", "h1"),
                ("world/level.dat", "h2"),
                ("ops.json", "h3"),
            ]),
        );
        let current = files(&[("mods/new.jar", "h4")]);
        let stale = stale_files(&prev, &current);

        assert_eq!(stale, vec!["mods/old.jar".to_string()]);
        assert!(!stale.iter().any(|p| p.contains("world")));
        assert!(!stale.iter().any(|p| p == "ops.json"));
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
            ),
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

        let map = fingerprint_files(
            &dir,
            &[
                dir.join("mods/a.jar"),
                dir.join("mods/b.jar"),
                dir.join("mods/c.jar"),
            ],
        );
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

        let map = fingerprint_files(&dir, &[dir.join("mods/a.jar")]);
        assert!(
            map.contains_key("mods/a.jar"),
            "账本要能跨机器搬，路径不能带反斜杠：{:?}",
            map.keys()
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 时间戳换算正确() {
        // 1970-01-01 是第 0 天
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        // 2026-11-02 距 1970-01-01 是 20759 天（用日期减法核过，不是估算）
        assert_eq!(civil_from_days(20_759), (2026, 11, 2));
        // 闰日附近：2024-02-29 是第 19782 天
        assert_eq!(civil_from_days(19_782), (2024, 2, 29));
    }
}
