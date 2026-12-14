//! 数据目录：**强制放在 exe 同目录**，并探测该目录里已有什么。
//!
//! ── 为什么从 `%APPDATA%` 改成 exe 同目录 ──
//!
//! 原实现按 Tauri 的惯例放在 `dirs::data_dir()/identifier`（Windows 上是
//! `%APPDATA%\dev.modtriage.app\`）。对便携工具来说这个位置有三个实际问题：
//!
//! 1. **用户找不到**。用户想知道程序数据的存放位置，
//!    得先知道 `%APPDATA%` 是什么。
//! 2. **换机器时数据留在原地**。绿色软件拷走 exe 就该能带走一切。
//! 3. **删不干净**。删了 exe 之后 `%APPDATA%` 里还留着一坨，
//!    下次装回来又是旧状态。
//!
//! 所以改成：`<exe 所在目录>\data\`。配置、缓存、日志和背景数据都在该目录下。
//!
//! ── ⚠⚠ 强制策略的代价，必须说清楚 ⚠⚠ ──
//!
//! 用户明确要求「写不进去就报错，不要偷偷改地方」。这条的直接后果：
//!
//! | exe 位置 | 结果 |
//! |---|---|
//! | 桌面 / D 盘 / U 盘 | 正常 |
//! | `C:\Program Files\` | **启动失败**（需要管理员权限才能写） |
//! | 只读介质（光盘、只读挂载） | **启动失败** |
//! | 系统目录 | **启动失败** |
//!
//! 这是刻意的取舍：静默回落到别处会让用户「以为数据在这儿、其实在那儿」，
//! 而那种困惑比一个明确的错误弹窗难查得多。错误信息里必须写清
//! 「把 exe 挪到一个你能写的文件夹」。
//!
//! ── 探测周围有什么 ──
//!
//! 用户还要求「检测同目录有没有东西」。意义是：exe 很可能被丢在桌面、
//! 下载文件夹这类地方，周围一堆无关文件。启动时如实报告「这个目录里
//! 除了我们还有 N 个文件 / M 个子目录」，用户就知道自己把程序放哪儿了，
//! 而不是先怀疑「是不是它把我别的东西弄乱了」。

use std::path::{Path, PathBuf};

/// 数据子目录名。放在 exe 旁边而不是散落在 exe 同层，理由：
///
/// - exe 同层往往已经有一堆别的东西（桌面上尤其如此），
///   我们的文件混进去就分不清哪些能删；
/// - 整个子树可以一次性拷走或删掉；
/// - 用户看到 exe 旁边一个 `data`，一眼就知道「数据在这儿」。
pub const DATA_DIR_NAME: &str = "data";

const OUTPUT_DIR_NAME: &str = "输出";

#[derive(Clone, Copy)]
pub(crate) enum OutputCategory {
    #[cfg(test)]
    Classification,
    Servers,
    Reports,
    Logs,
}

impl OutputCategory {
    pub(crate) fn path(self, data: &Path) -> PathBuf {
        data.join(OUTPUT_DIR_NAME).join(match self {
            #[cfg(test)]
            Self::Classification => "分类模组",
            Self::Servers => "服务端",
            Self::Reports => "分类报告",
            Self::Logs => "分类日志",
        })
    }
}

/// 创建固定输出层级，拒绝文件和重解析点，不回退到其他位置。
fn ensure_output_dir(path: &Path) -> Result<(), String> {
    crate::path_safety::reject_link_ancestors(path)?;
    match std::fs::create_dir(path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(format!("无法创建输出目录 {}：{error}", path.display())),
    }
    let meta = std::fs::symlink_metadata(path)
        .map_err(|error| format!("无法检查输出目录 {}：{error}", path.display()))?;
    if !meta.is_dir() || crate::path_safety::is_link_or_reparse(&meta) {
        return Err(format!("输出位置不是普通目录：{}", path.display()));
    }
    Ok(())
}

pub(crate) fn output_root(data: &Path) -> Result<PathBuf, String> {
    let root = data.join(OUTPUT_DIR_NAME);
    ensure_output_dir(&root)?;
    Ok(root)
}

pub(crate) fn output_parent(data: &Path, category: OutputCategory) -> Result<PathBuf, String> {
    output_root(data)?;
    let path = category.path(data);
    ensure_output_dir(&path)?;
    Ok(path)
}

/// 数据目录探测失败的原因。每一种都要能直接告诉用户「怎么办」。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DataDirError {
    /// 拿不到 exe 自身的路径（极罕见：进程被以奇怪方式启动）
    NoExePath(String),
    /// exe 所在目录建不出 `data\` 子目录
    CreateFailed { dir: PathBuf, reason: String },
    /// 目录建出来了，但写不进文件（只读、权限不足、被占满）
    NotWritable { dir: PathBuf, reason: String },
}

impl DataDirError {
    /// 给用户看的中文说明。
    ///
    /// ⚠ 必须包含**具体路径**与**下一步动作**：
    /// 「数据目录不可写」这种话用户无法行动，而
    /// 「把 exe 挪到 D 盘任意文件夹」是可以立刻做的。
    pub fn user_message(&self) -> String {
        match self {
            Self::NoExePath(e) => format!(
                "无法获取程序自身的路径（{e}）。\n\
                 这通常说明程序不是正常启动的。\n\
                 下一步：重新双击 exe 启动；若仍然失败，请将 exe 移到其他文件夹后重试。"
            ),
            Self::CreateFailed { dir, reason } => format!(
                "无法在程序所在目录创建数据目录。\n\
                 位置：{}\n\
                 原因：{reason}\n\
                 下一步：将 exe 移到有写入权限的文件夹（如桌面或任意磁盘目录）后重新启动。\
                 程序不会将数据写入其他位置。",
                dir.display()
            ),
            Self::NotWritable { dir, reason } => format!(
                "程序所在目录不可写。\n\
                 位置：{}\n\
                 原因：{reason}\n\
                 下一步：将 exe 移到有写入权限的文件夹（如桌面或任意磁盘目录）后重新启动。\
                 程序不会将数据写入其他位置。",
                dir.display()
            ),
        }
    }
}

/// exe 所在目录。拿不到时返回 `NoExePath`。
///
/// ⚠ 用 `current_exe()` 而不是 `args[0]`：后者可能是相对路径、
/// 也可能是被 shell 改写过的形式（比如从「开始」菜单启动时是完整路径，
/// 但从命令行 `./x.exe` 启动时是相对路径）。`current_exe()` 给的是
/// 操作系统记录的绝对路径，是唯一可信来源。
pub fn exe_dir() -> Result<PathBuf, DataDirError> {
    let exe = std::env::current_exe().map_err(|e| DataDirError::NoExePath(e.to_string()))?;
    // `current_exe` 在某些平台上可能返回带符号链接的路径，
    // 但它的父目录一定是我们关心的那个（exe 实际所在处）。
    exe.parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| DataDirError::NoExePath(format!("{} 没有父目录", exe.display())))
}

/// 数据目录的完整路径（不检查是否可写）。
pub fn data_dir_path() -> Result<PathBuf, DataDirError> {
    Ok(exe_dir()?.join(DATA_DIR_NAME))
}

/// 准备数据目录：建出来 + 验证可写。
///
/// 两步都要做，缺一不可：
/// - 只建不验：`create_dir_all` 成功但当目录是只读时，
///   后续写 config 才会失败，而那时错误出现在「保存配置」这种地方，
///   用户完全看不出是启动环境的问题；
/// - 只验不建：目录还不存在，探测写不进去。
pub fn prepare_data_dir() -> Result<PathBuf, DataDirError> {
    let dir = data_dir_path()?;

    std::fs::create_dir_all(&dir).map_err(|e| DataDirError::CreateFailed {
        dir: dir.clone(),
        reason: e.to_string(),
    })?;

    verify_writable(&dir).map_err(|e| DataDirError::NotWritable {
        dir: dir.clone(),
        reason: e.to_string(),
    })?;
    Ok(dir)
}

/// 实写验证目录权限，只操作本次独占创建的临时句柄。
pub(crate) fn verify_writable(dir: &Path) -> std::io::Result<()> {
    use std::io::Write;
    let mut probe = tempfile::tempfile_in(dir)?;
    probe.write_all(b"probe")?;
    probe.sync_all()
}

/* ───────────────────────── 目录环境探测 ───────────────────────── */

/// 目录里「像是我们的数据」的条目。
///
/// 判定方式：名字在已知清单里，或者是已知的子目录。
/// ⚠ 不用「凡是 data 目录里的都算」——那等于什么都没筛，
/// 因为整个目录本来就是我们的。这里要回答的是
/// 「**这个 data 目录里有什么**」，用于首次启动时的说明。
pub const KNOWN_ENTRIES: &[&str] = &[
    "config.json",
    "last-result.json",
    ".window-state.json",
    "cache",
    "logs",
    "background",
    "整合包",
    "整合包下载",
    OUTPUT_DIR_NAME,
    "client-list.json",
];

/// 一条目录项。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DirEntryInfo {
    pub name: String,
    pub is_dir: bool,
    /// 数据目录条目的已统计字节数；程序同层目录不计算大小。
    pub size: u64,
    pub size_incomplete: bool,
}

/// 目录环境探测结果。首次启动的提示框与设置页都读它。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DirReport {
    /// exe 所在目录
    pub exe_dir: String,
    /// 数据目录
    pub data_dir: String,
    /// 数据目录里**属于我们的**条目
    pub known: Vec<DirEntryInfo>,
    /// 数据目录里**不属于我们**的条目（用户自己放进去的）
    pub unknown: Vec<DirEntryInfo>,
    /// exe 同层、但我们没创建过的条目（桌面上常见的那些东西）
    pub sibling: Vec<DirEntryInfo>,
    /// `sibling` 是否因为数量过多被截断
    pub sibling_truncated: bool,
    /// 数据目录是否已存在（false = 首次运行）
    pub data_dir_existed: bool,
    /// 数据目录总占用字节（递归）
    pub total_bytes: u64,
    /// 为真时 `total_bytes` 只代表已统计的下界。
    pub total_bytes_incomplete: bool,
    /// 数据根目录的条目列表可能不完整。
    pub data_entries_incomplete: bool,
}

/// 同级目录最多报告多少条。桌面可能有几百个文件，全列进弹窗没有意义。
const SIBLING_LIMIT: usize = 20;
const ROOT_ENTRY_LIMIT: usize = 4_096;
const DESCENDANT_LIMIT: usize = 20_000;
const DIR_DEPTH_LIMIT: usize = 32;

/// 探测失败不返回错误，返回一个**字段尽量填上**的报告。
///
/// 理由：这是给用户看的说明性信息，不是程序运行的前提。
/// 读不到某个子目录时不该让整个功能失败——弹窗里少一行，
/// 比弹出一个「探测失败」的错误框有用得多。
pub fn probe(data_dir: &Path, exe_dir: &Path) -> DirReport {
    probe_with_budget(data_dir, exe_dir, ROOT_ENTRY_LIMIT, DESCENDANT_LIMIT)
}

fn probe_with_budget(
    data_dir: &Path,
    exe_dir: &Path,
    root_limit: usize,
    descendants: usize,
) -> DirReport {
    let mut report = DirReport {
        exe_dir: exe_dir.display().to_string(),
        data_dir: data_dir.display().to_string(),
        known: Vec::new(),
        unknown: Vec::new(),
        sibling: Vec::new(),
        sibling_truncated: false,
        data_dir_existed: data_dir.exists(),
        total_bytes: 0,
        total_bytes_incomplete: false,
        data_entries_incomplete: false,
    };
    let (sibling, sibling_truncated) = read_siblings(exe_dir);
    report.sibling = sibling;
    report.sibling_truncated = sibling_truncated;
    read_data_entries(&mut report, data_dir, root_limit, descendants);
    report
}

fn directories_first(a: &DirEntryInfo, b: &DirEntryInfo) -> std::cmp::Ordering {
    b.is_dir
        .cmp(&a.is_dir)
        .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        .then_with(|| a.name.cmp(&b.name))
}

/// 把数据目录里的条目分成「我们的」与「不是我们的」两类。
fn read_data_entries(report: &mut DirReport, dir: &Path, root_limit: usize, mut remaining: usize) {
    let rd = match std::fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(error) => {
            report.data_entries_incomplete =
                report.data_dir_existed || error.kind() != std::io::ErrorKind::NotFound;
            report.total_bytes_incomplete = report.data_entries_incomplete;
            return;
        }
    };

    for (index, entry) in rd.enumerate() {
        if index == root_limit {
            report.data_entries_incomplete = true;
            break;
        }
        let Ok(entry) = entry else {
            report.data_entries_incomplete = true;
            continue;
        };
        let name = entry.file_name().to_string_lossy().to_string();
        let (is_dir, size, size_incomplete) = match entry.metadata() {
            Ok(meta) if meta.is_dir() => {
                let (size, incomplete) = if crate::path_safety::is_link_or_reparse(&meta) {
                    (0, true)
                } else {
                    dir_size(&entry.path(), 1, &mut remaining)
                };
                (true, size, incomplete)
            }
            Ok(meta) => (false, meta.len(), false),
            Err(_) => (entry.file_type().is_ok_and(|kind| kind.is_dir()), 0, true),
        };
        report.total_bytes = report.total_bytes.saturating_add(size);
        report.total_bytes_incomplete |= size_incomplete;

        let is_known = KNOWN_ENTRIES.iter().any(|k| k.eq_ignore_ascii_case(&name));
        let info = DirEntryInfo {
            name,
            is_dir,
            size,
            size_incomplete,
        };
        if is_known {
            report.known.push(info);
        } else {
            report.unknown.push(info);
        }
    }

    report.total_bytes_incomplete |= report.data_entries_incomplete;
    report.known.sort_by(directories_first);
    report.unknown.sort_by(directories_first);
}

/// exe 同层里**不是我们创建过**的条目。
///
/// 排除 `data` 自己（那是我们的），其余全部报告——
/// 包括用户自己的文件。这正是用户想要的「同目录有没有东西」。
fn read_siblings(exe_dir: &Path) -> (Vec<DirEntryInfo>, bool) {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(exe_dir) else {
        return (out, true);
    };

    let mut truncated = false;
    for (index, entry) in rd.enumerate() {
        if index == ROOT_ENTRY_LIMIT {
            truncated = true;
            break;
        }
        let Ok(entry) = entry else {
            truncated = true;
            continue;
        };
        let name = entry.file_name().to_string_lossy().to_string();
        if name == DATA_DIR_NAME {
            continue;
        }
        // 不跳过 exe 自己：用户看到「除了 data 还有 1 个文件（就是程序本身）」
        // 反而更清楚。跳过会让「只放了 exe」看起来和「空的」一样。
        // 同层目录不递归算大小：桌面上的文件夹可能是几十 GB，
        // 递归统计会让启动卡住好几秒，而这里只是「告知有哪些东西」。
        let (is_dir, size, size_incomplete) = match entry.metadata() {
            Ok(meta) if meta.is_dir() => (true, 0, false),
            Ok(meta) => (false, meta.len(), false),
            Err(_) => (entry.file_type().is_ok_and(|kind| kind.is_dir()), 0, true),
        };
        out.push(DirEntryInfo {
            name,
            is_dir,
            size,
            size_incomplete,
        });
    }

    out.sort_by(directories_first);
    truncated |= out.len() > SIBLING_LIMIT;
    out.truncate(SIBLING_LIMIT);
    (out, truncated)
}

/// 各子目录共享一个条目预算；深度限制同时约束递归栈和打开的目录句柄数。
fn dir_size(dir: &Path, depth: usize, remaining: &mut usize) -> (u64, bool) {
    if depth > DIR_DEPTH_LIMIT || *remaining == 0 {
        return (0, true);
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return (0, true);
    };
    let mut sum = 0_u64;
    let mut incomplete = false;
    for entry in rd {
        if *remaining == 0 {
            return (sum, true);
        }
        *remaining -= 1;
        let Ok((entry, meta)) = entry.and_then(|entry| entry.metadata().map(|meta| (entry, meta)))
        else {
            incomplete = true;
            continue;
        };
        if meta.is_dir() {
            if crate::path_safety::is_link_or_reparse(&meta) {
                incomplete = true;
                continue;
            }
            let (size, partial) = dir_size(&entry.path(), depth + 1, remaining);
            sum = sum.saturating_add(size);
            incomplete |= partial;
        } else {
            sum = sum.saturating_add(meta.len());
        }
    }
    (sum, incomplete)
}

/* ───────────────────────── 首次启动标记 ───────────────────────── */

/// 标记文件：记录「已经给用户提示过数据位置了」。
///
/// ⚠ 用独立文件而不是塞进 `config.json`：
/// 配置可能被用户手工编辑、也可能因为损坏而重建。
/// 如果标记在配置里，配置一重建就会重新弹窗——
/// 而「每次重建配置都弹一次」正是用户说的「之后不再烦」要避免的。
pub const SEEN_MARKER: &str = ".data-location-seen";

/// 是否已经提示过。
pub fn has_seen_data_location(data_dir: &Path) -> bool {
    data_dir.join(SEEN_MARKER).exists()
}

/// 记下「已经提示过」。写失败不算错误：最多下次再弹一次。
pub fn mark_data_location_seen(data_dir: &Path) {
    let _ = std::fs::write(data_dir.join(SEEN_MARKER), b"1");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 用临时目录做隔离，不碰真实 exe 目录。
    fn tmp(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("mcservertool-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("建临时目录失败");
        dir
    }

    #[test]
    fn 自动输出路径固定且遇已有文件不覆盖() {
        let root = tempfile::tempdir().unwrap();
        let data = root.path().join(DATA_DIR_NAME);
        std::fs::create_dir(&data).unwrap();
        let reports = output_parent(&data, OutputCategory::Reports).unwrap();
        assert_eq!(reports, data.join("输出/分类报告"));
        assert_eq!(output_root(&data).unwrap(), data.join("输出"));
        let log = OutputCategory::Logs.path(&data);
        std::fs::write(&log, b"existing").unwrap();
        assert!(output_parent(&data, OutputCategory::Logs).is_err());
        assert_eq!(std::fs::read(log).unwrap(), b"existing");
    }

    #[cfg(unix)]
    #[test]
    fn 自动输出拒绝链接目录() {
        let root = tempfile::tempdir().unwrap();
        let data = root.path().join(DATA_DIR_NAME);
        let unrelated = root.path().join("其他目录");
        std::fs::create_dir(&data).unwrap();
        std::fs::create_dir(&unrelated).unwrap();
        std::os::unix::fs::symlink(&unrelated, data.join(OUTPUT_DIR_NAME)).unwrap();
        assert!(output_parent(&data, OutputCategory::Servers).is_err());
        assert!(std::fs::read_dir(unrelated).unwrap().next().is_none());
    }

    #[test]
    fn 数据目录是exe同层的data子目录() {
        // 不依赖真实 exe，直接验路径拼接规则
        let exe_dir = Path::new("D:/somewhere/tool");
        assert_eq!(
            exe_dir.join(DATA_DIR_NAME),
            Path::new("D:/somewhere/tool/data")
        );
    }

    #[test]
    fn 能建出数据目录并验证可写() {
        let root = tmp("prepare");
        let dir = root.join(DATA_DIR_NAME);
        std::fs::create_dir_all(&dir).unwrap();

        let existing = [dir.join(".write-probe"), dir.join(".write-test")];
        for file in &existing {
            std::fs::write(file, "已有资料").unwrap();
        }
        verify_writable(&dir).unwrap();
        for file in &existing {
            assert_eq!(std::fs::read_to_string(file).unwrap(), "已有资料");
        }
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), existing.len());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn 探测能把已知条目与未知条目分开() {
        let root = tmp("split");
        let data = root.join(DATA_DIR_NAME);
        std::fs::create_dir_all(&data).unwrap();

        std::fs::write(data.join("config.json"), b"{}").unwrap();
        std::fs::create_dir_all(data.join("cache")).unwrap();
        std::fs::write(data.join("用户自己放的.txt"), b"hi").unwrap();

        let report = probe(&data, &root);
        let known_names: Vec<_> = report.known.iter().map(|e| e.name.as_str()).collect();
        let unknown_names: Vec<_> = report.unknown.iter().map(|e| e.name.as_str()).collect();

        assert!(known_names.contains(&"config.json"), "config.json 应算已知");
        assert!(known_names.contains(&"cache"), "cache 应算已知");
        assert!(
            unknown_names.contains(&"用户自己放的.txt"),
            "用户自己放的文件应算未知，实际已知={known_names:?} 未知={unknown_names:?}"
        );
        assert!(report.data_dir_existed, "目录存在时应报 true");
        assert!(report.total_bytes > 0, "总占用应当大于 0");
        assert!(!report.total_bytes_incomplete);
        assert!(!report.data_entries_incomplete);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn 后代条目共享预算且根目录仍列出所有已读取条目() {
        let root = tempfile::tempdir().unwrap();
        let data = root.path().join(DATA_DIR_NAME);
        for name in ["cache", "logs"] {
            let folder = data.join(name);
            std::fs::create_dir_all(&folder).unwrap();
            for n in 0..3 {
                std::fs::write(folder.join(n.to_string()), b"12").unwrap();
            }
        }
        std::fs::write(data.join("config.json"), b"{}\n").unwrap();
        let full = probe_with_budget(&data, root.path(), 3, 6);
        assert_eq!(full.total_bytes, 15);
        assert!(!full.total_bytes_incomplete);
        assert!(!full.data_entries_incomplete);

        let partial = probe_with_budget(&data, root.path(), 3, 4);
        assert_eq!(partial.total_bytes, 11);
        assert!(partial.total_bytes_incomplete);
        assert!(!partial.data_entries_incomplete);
        assert_eq!(
            partial
                .known
                .iter()
                .filter(|entry| entry.size_incomplete)
                .count(),
            1
        );

        let partial = probe_with_budget(&data, root.path(), 2, 100);
        assert!(partial.data_entries_incomplete);
        assert!(partial.total_bytes_incomplete);
        assert_eq!(partial.known.len(), 2);
        assert!(partial.total_bytes < full.total_bytes);
    }

    #[test]
    fn 到达目录深度上限后仍保留已统计的字节() {
        let root = tempfile::tempdir().unwrap();
        let data = root.path().join(DATA_DIR_NAME);
        let mut folder = data.join("cache");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("已统计"), b"12").unwrap();
        for _ in 0..DIR_DEPTH_LIMIT {
            folder.push("a");
        }
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("超过深度"), b"1234").unwrap();
        let report = probe(&data, root.path());
        assert!(report.total_bytes_incomplete);
        assert!(report.known[0].size_incomplete);
        assert_eq!(report.total_bytes, 2);
    }

    #[test]
    fn 探测会把exe同层的其他东西报出来() {
        let root = tmp("sibling");
        let data = root.join(DATA_DIR_NAME);
        std::fs::create_dir_all(&data).unwrap();

        std::fs::write(root.join("工具.exe"), b"x").unwrap();
        std::fs::write(root.join("别的文件.zip"), b"yy").unwrap();
        std::fs::create_dir_all(root.join("别人的文件夹")).unwrap();

        let report = probe(&data, &root);
        let names: Vec<_> = report.sibling.iter().map(|e| e.name.as_str()).collect();

        assert!(
            names.contains(&"工具.exe"),
            "应当报告 exe 本身，实际 {names:?}"
        );
        assert!(
            names.contains(&"别的文件.zip"),
            "应当报告周边文件，实际 {names:?}"
        );
        assert!(
            names.contains(&"别人的文件夹"),
            "应当报告周边目录，实际 {names:?}"
        );
        assert!(
            !names.contains(&DATA_DIR_NAME),
            "data 目录自己不该出现在 sibling 里"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn 首次启动标记写入后能被读到() {
        let root = tmp("marker");
        let data = root.join(DATA_DIR_NAME);
        std::fs::create_dir_all(&data).unwrap();

        assert!(!has_seen_data_location(&data), "新建目录不应已标记");
        mark_data_location_seen(&data);
        assert!(has_seen_data_location(&data), "标记后应当读到");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn 目录不存在时探测不panic且报首次运行() {
        let root = tmp("missing");
        let data = root.join("不存在的目录");

        let report = probe(&data, &root);
        assert!(!report.data_dir_existed, "不存在时应报首次运行");
        assert_eq!(report.known.len(), 0, "目录为空时不该报告已知条目");
        assert_eq!(report.total_bytes, 0);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn 目录不存在时写标记不panic() {
        // 写不进去就静默忽略——最多下次再弹一次，不该让程序挂掉
        let root = tmp("marker-fail");
        let data = root.join("不存在");
        mark_data_location_seen(&data);
        assert!(!has_seen_data_location(&data));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn 各类错误的提示都带路径与下一步() {
        // 这条守的是「用户拿到错误提示后能自己解决」。
        // 只要有一条只写「出错了」而不给动作，用户就只能来问人。
        let cases = [
            DataDirError::NoExePath("test".into()),
            DataDirError::CreateFailed {
                dir: PathBuf::from("C:/Program Files/tool/data"),
                reason: "拒绝访问".into(),
            },
            DataDirError::NotWritable {
                dir: PathBuf::from("C:/Program Files/tool/data"),
                reason: "拒绝访问".into(),
            },
        ];
        for e in cases {
            let msg = e.user_message();
            assert!(msg.contains("下一步"), "错误提示缺少下一步动作：{msg}");
        }
        // 带路径的两种必须把路径打出来，否则用户不知道该挪哪个文件夹
        for e in [
            DataDirError::CreateFailed {
                dir: PathBuf::from("C:/Program Files/tool/data"),
                reason: "拒绝访问".into(),
            },
            DataDirError::NotWritable {
                dir: PathBuf::from("C:/Program Files/tool/data"),
                reason: "拒绝访问".into(),
            },
        ] {
            assert!(
                e.user_message().contains("C:/Program Files/tool/data"),
                "错误提示必须包含具体路径"
            );
        }
    }

    #[test]
    fn 已知条目清单不含通配() {
        // 这条防的是「把 * 之类的东西塞进清单」，那等于没筛。
        for k in KNOWN_ENTRIES {
            assert!(!k.contains('*'), "已知条目清单不该有通配符：{k}");
            assert_ne!(*k, "", "已知条目清单不该有空串");
        }
    }
}
