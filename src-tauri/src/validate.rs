//! IPC 输入校验。
//!
//! 前端传进来的每一个路径、URL、数值都要在 Rust 侧重新校验一遍。
//! 理由不是「不信任自己的前端」，而是三条现实约束：
//!
//! 1. **WebView 里的 JS 可以被替换**。Tauri 的 IPC 是命令通道，任何能在
//!    WebView 上下文执行代码的东西（被注入的第三方脚本、调试器、
//!    被篡改的构建产物）都能直接 `invoke` 命令。前端校验是 UX，
//!    后端校验才是边界。
//! 2. **`#[tauri::command]` 的类型只保证「形状对」**。`path: String`
//!    能接住任意字符串，包括 `\\?\C:\Windows\System32`。
//! 3. **错误必须可读**。校验失败返回中文并指明**哪一条**不通过——
//!    否则用户只会看到「打开失败」，而不知道该改什么。
//!
//! ## 口径：`open_path` 不做根目录白名单（用户已拍板）
//!
//! 曾经考虑过「只允许打开数据目录与扫描目录下的路径」，但那会让三个
//! 真实功能失效：打开日志文件、打开构建产物（在用户选的任意输出目录里）、
//! 打开外部链接。那属于功能退化，不是安全加固。
//!
//! 所以这里选择**形状校验**：必须是绝对路径、不能是 UNC、不能是设备路径、
//! 不能是系统关键目录。这四条挡的是「误操作与低级注入」，
//! 而「用户主动打开自己电脑上的某个文件」本来就是他要的能力。

use std::path::{Component, Path, PathBuf};

/// 路径校验的失败原因。
///
/// 单独成类型而不是直接返回 `String`：测试要能精确断言「是哪一条规则拒的」，
/// 只比字符串的话，改一个字文案测试就红了，而那并不代表行为变了。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathError {
    /// 空字符串或只有空白
    Empty,
    /// 不是绝对路径
    NotAbsolute(String),
    /// UNC 路径（`\\server\share`）
    Unc(String),
    /// Windows 设备路径（`\\?\` / `\\.\`）
    Device(String),
    /// 系统关键目录
    SystemDir { path: String, matched: String },
    /// 路径里含 NUL 等无法用于文件系统的字符
    InvalidChar(String),
}

impl PathError {
    /// 渲染成给用户看的中文错误。
    ///
    /// 每一条都写清「哪条规则不通过」与「下一步怎么办」：
    /// 只说「路径非法」等于让用户去猜，而这类错误往往发生在
    /// 他刚点了一个按钮之后，最需要知道的就是为什么。
    pub fn message(&self) -> String {
        match self {
            Self::Empty => "路径为空。下一步：请重新选择文件或目录。".to_string(),
            Self::NotAbsolute(p) => format!(
                "该路径不是绝对路径：{p}。下一步：请选择完整路径（例如 D:\\整合包\\mods）。"
            ),
            Self::Unc(p) => format!(
                "不支持网络共享路径（\\\\服务器\\共享）：{p}。下一步：请先将文件复制到本机磁盘，或映射为盘符后重试。"
            ),
            Self::Device(p) => format!(
                "不支持 Windows 设备路径（\\\\?\\ 或 \\\\.\\ 开头）：{p}。下一步：请改用普通路径。"
            ),
            Self::SystemDir { path, matched } => {
                format!("已阻止打开系统关键目录（{matched}）：{path}。这是为了避免误操作系统文件。")
            }
            Self::InvalidChar(p) => format!("该路径包含无法使用的字符：{p}。下一步：请更换路径。"),
        }
    }
}

/// 系统关键目录的路径分量（小写）。
///
/// 不绑定盘符：Windows 可以装在任意盘，按 `c:\...` 字面匹配会漏掉
/// `D:\Windows`。比较前会先按 Windows 规则去掉每个分量末尾的点和空格，
/// 避免 `Windows.`、`Program Files ` 这样的别名绕过。
///
/// 盘符根单独处理（`C:\` 这种形态），不在这张表里。
const SYSTEM_DIR_COMPONENTS: &[&[&str]] = &[
    &["windows", "system32"],
    &["windows", "syswow64"],
    &["windows"],
    &["program files (x86)"],
    &["program files"],
    &["programdata"],
];

/// 校验一个「要打开」的路径。
///
/// 允许 `https://` / `http://` 链接：`open_path` 本来就是「用系统默认方式打开
/// 目录、文件或网址」，把网址挡掉会让「打开项目主页」这类功能消失。
///
/// 返回规范化后的路径（去掉了末尾分隔符），调用方可以直接用。
pub fn openable_path(raw: &str) -> Result<String, PathError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(PathError::Empty);
    }

    // NUL 在任何平台上都不能出现在路径里；提前拒掉，免得下层报出
    // 一个「文件名、目录名或卷标语法不正确」这种看不懂的系统错误。
    if trimmed.contains('\0') {
        return Err(PathError::InvalidChar(trimmed.to_string()));
    }

    // 网址：只放行 http/https。
    //
    // **刻意不检查「是否是个合法 URL」**：这里不是 URL 解析器，
    // 真正的把关在系统默认浏览器那边。这里只挡掉 `file://` 之类的
    // 其它 scheme——它们绕过了下面所有路径规则。
    if let Some(rest) = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
    {
        if rest.is_empty() {
            return Err(PathError::NotAbsolute(trimmed.to_string()));
        }
        return Ok(trimmed.to_string());
    }

    // 其它 scheme（`file://`、`javascript:`、`ms-settings:` ...）一律拒绝。
    //
    // 判据是「看起来像 scheme 且不像盘符」：盘符是单个字母加冒号（`C:`），
    // 而 scheme 至少两个字符。这样 `C:\x` 不会被误判成 scheme。
    if let Some(colon) = trimmed.find(':') {
        let head = &trimmed[..colon];
        if head.len() > 1
            && head
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
        {
            return Err(PathError::NotAbsolute(trimmed.to_string()));
        }
    }

    let path = Path::new(trimmed);

    // ── 设备路径与 UNC 必须在「是否绝对」之前判 ──
    //
    // `\\?\C:\x` 与 `\\server\share` 在 Windows 上都被认为是绝对路径，
    // 所以顺序反了就会漏掉它们。
    //
    // ## 为什么整段用 `cfg!(windows)` 包起来
    //
    // UNC 与设备路径都是 **Windows 概念**。非 Windows 上 `//server/share`
    // 是一个完全合法的绝对路径（POSIX 说 `//` 是实现定义的，主流实现
    // 等同于 `/`），把它判成 UNC 会误杀真实路径。
    //
    // 那非 Windows 上是不是就少了防护？没有：
    // - `\\server\share` 在 Unix 上不是绝对路径，会落到下面的
    //   `NotAbsolute`（结论同样是拒绝，只是原因不同）；
    // - `\\?\C:\x` 同理。
    //
    // 所以两个平台的**结论一致**（都拒绝），只有错误原因不同——
    // 而错误消息要说清真实原因，所以这里按平台分开写，不做「一视同仁」。
    if cfg!(windows) {
        if trimmed.starts_with(r"\\?\") || trimmed.starts_with(r"\\.\") {
            return Err(PathError::Device(trimmed.to_string()));
        }
        // UNC 有两种写法：`\\server\share` 与 `//server/share`。
        // Win32 两条都接受，只挡反斜杠形式等于留了一个口子。
        if trimmed.starts_with(r"\\") || trimmed.starts_with("//") {
            return Err(PathError::Unc(trimmed.to_string()));
        }
    }

    if !path.is_absolute() {
        return Err(PathError::NotAbsolute(trimmed.to_string()));
    }

    // 系统关键目录：按 Windows 规则规范化每个分量后再比较，且不绑定盘符。
    // 只把「根目录下可能代表系统目录的 8.3 短名」视为风险；用户目录本身
    // 使用短名（如 CI 的 RUNNER~1）是正常路径，不能整条拒绝。
    let segments = segments_for_compare(path);
    if cfg!(windows)
        && segments
            .first()
            .is_some_and(|segment| is_system_short_alias(segment))
    {
        return Err(PathError::SystemDir {
            path: trimmed.to_string(),
            matched: "Windows 8.3 短名路径".to_string(),
        });
    }
    for prefix in SYSTEM_DIR_COMPONENTS {
        if segments.len() >= prefix.len()
            && prefix
                .iter()
                .zip(&segments)
                .all(|(expected, actual)| *expected == actual)
        {
            return Err(PathError::SystemDir {
                path: trimmed.to_string(),
                matched: prefix.join(r"\"),
            });
        }
    }

    // 盘符根（`C:\`）单独拦：它不是「系统目录」，但打开它没有意义，
    // 而且它是「用户在对话框里点错」的典型落点。
    if is_drive_root(path) {
        return Err(PathError::SystemDir {
            path: trimmed.to_string(),
            matched: "磁盘根目录".to_string(),
        });
    }

    Ok(trimmed.to_string())
}

/// 校验一个「要定位」的路径（`reveal_in_explorer` 用）。
///
/// 与 [`openable_path`] 的区别只有一条：**不接受网址**。
/// 「在资源管理器里定位一个网址」没有意义，放行只会让下游
/// 传一个不存在的路径给 `explorer /select`，然后失败得莫名其妙。
pub fn revealable_path(raw: &str) -> Result<String, PathError> {
    let value = openable_path(raw)?;
    if value.starts_with("http://") || value.starts_with("https://") {
        return Err(PathError::NotAbsolute(value));
    }
    Ok(value)
}

/// 校验一个「必须是已存在的目录」的路径。
///
/// 用于扫描目录、客户端实例根目录这类「后续所有操作都基于它」的输入。
/// 不存在就早早拒绝，比让扫描跑到一半才发现目录没了要好得多。
pub fn existing_dir(raw: &str) -> Result<PathBuf, String> {
    let value = openable_path(raw).map_err(|e| e.message())?;
    let path = PathBuf::from(&value);

    if !path.is_dir() {
        return Err(format!(
            "该目录不存在，或不是目录：{value}。下一步：请确认路径拼写，或重新选择目录。"
        ));
    }

    Ok(path)
}

/// 校验一个「必须是已存在的文件」的路径。
pub fn existing_file(raw: &str) -> Result<PathBuf, String> {
    let value = openable_path(raw).map_err(|e| e.message())?;
    let path = PathBuf::from(&value);

    if !path.is_file() {
        return Err(format!(
            "该文件不存在：{value}。下一步：请确认路径拼写，或重新选择文件。"
        ));
    }

    Ok(path)
}

/// 把路径拆成用于比较的分量：按 Windows 规则去掉末尾点和空格、小写，
/// 处理 `.` 与 `..`，并忽略盘符。
///
/// **不用 `canonicalize`**：它会解析符号链接、要求路径存在，
/// 而这里要判断的恰恰是「即使不存在，这个路径是不是指向系统目录」——
/// 用户完全可能传一个不存在的 `C:\Windows\xxx` 进来。
fn segments_for_compare(path: &Path) -> Vec<String> {
    let raw = path.display().to_string().replace('/', r"\");
    let mut segments: Vec<String> = Vec::new();
    let mut first = true;
    for part in raw.split('\\') {
        if part.is_empty() {
            continue;
        }
        if first {
            first = false;
            let bytes = part.as_bytes();
            if bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
                continue;
            }
        }
        if part == "." {
            continue;
        }
        if part == ".." {
            segments.pop();
            continue;
        }
        // Windows 会忽略路径分量末尾的点与空格。
        let trimmed = part.trim_end_matches([' ', '.']);
        if trimmed.is_empty() {
            continue;
        }
        segments.push(trimmed.to_ascii_lowercase());
    }
    segments
}

/// 判断根目录分量是否是可能指向系统目录的 8.3 短名。
///
/// `PROGRA~1`、`WINDOW~1` 这类短名的前缀来自系统目录名，必须拒绝；
/// `RUNNER~1` 这类用户目录短名不属于系统目录，放行。
fn is_system_short_alias(part: &str) -> bool {
    let base = part.split('.').next().unwrap_or(part);
    let Some((prefix, digits)) = base.rsplit_once('~') else {
        return false;
    };
    if prefix.is_empty() || digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    SYSTEM_DIR_COMPONENTS
        .iter()
        .any(|group| group.iter().any(|name| name.starts_with(prefix)))
}

/// 判断是不是盘符根（`C:\` 或 `C:`）。
fn is_drive_root(path: &Path) -> bool {
    let mut comps = path.components();
    let Some(Component::Prefix(_)) = comps.next() else {
        return false;
    };
    // 前缀之后只剩 RootDir（或什么都不剩）
    matches!(comps.next(), None | Some(Component::RootDir)) && comps.next().is_none()
}

/// 把 f64 夹进区间。数值型 IPC 参数统一走这里。
///
/// ## 三种非有限值的语义各不相同，不能一视同仁
///
/// | 输入 | 结果 | 理由 |
/// |---|---|---|
/// | `NaN` | `min`（下界） | NaN 与任何值都无法比较，夹取没有意义。回落到**确定值**而不是透传——透传会让它进 CSS 变量（`rgb(8 8 13 / NaN)` 是非法值，整条声明被丢弃，表现为「调了没反应」） |
/// | `+∞` | `max`（上界） | 正无穷**比任何有限值都大**，语义上就是「超出上界」，应当夹到上界 |
/// | `-∞` | `min`（下界） | 负无穷比任何有限值都小，应当夹到下界 |
///
/// 曾经这里写成「非有限值一律回落下界」，那会让 `+∞` 变成 0.0——
/// 也就是「用户把滑杆拉到最大，结果变成了最小」。这类错误在界面上
/// 表现为「滑杆方向反了」，极难归因到夹取函数。
///
/// 顺带一提：`f64::clamp` 本身对 `±∞` 就是正确的（`INFINITY.clamp(0,1) == 1.0`），
/// 只有 `NaN` 会原样返回。所以这里只对 `NaN` 特判，其余交给 `clamp`。
pub fn clamp_f64(value: f64, min: f64, max: f64) -> f64 {
    if value.is_nan() {
        return min;
    }
    value.clamp(min, max)
}

/// 把 u64 夹进区间。
pub fn clamp_u64(value: u64, min: u64, max: u64) -> u64 {
    value.clamp(min, max)
}

#[cfg(test)]
mod tests {
    use super::*;

    /* ── 正常路径必须放行（不能因为加固把功能做没了） ── */

    /// Windows 绝对路径（带盘符）在任何平台上都必须是「绝对」。
    ///
    /// 注意这里**只断言盘符形态**：`/home/user/mods` 在 Windows 上
    /// 不是绝对路径（没有盘符），在 Unix 上才是。那种平台差异由
    /// `路径绝对性按平台判定` 单独守，不要混进这条里——
    /// 混在一起的结果是「测试在 Windows 上红、在 Linux 上绿」，
    /// 而 CI 跑的是哪个平台决定了它是否被发现。
    #[test]
    fn 放行带盘符的绝对路径() {
        assert!(openable_path(r"D:\整合包\mods").is_ok());
        assert!(openable_path(r"C:\Users\某人\Desktop\a.jar").is_ok());
    }

    /// 路径的「绝对性」按平台判定，测试期望也跟着平台走。
    ///
    /// ## 为什么这样定（而不是「只支持 Windows 路径」）
    ///
    /// 这个项目**有跨平台代码路径**：`commands.rs` 里
    /// `reveal_in_explorer` / `open_path` 都有 `#[cfg(target_os = "macos")]`
    /// 与 `#[cfg(all(unix, not(target_os = "macos")))]` 分支，
    /// 说明「在别的平台上也能用」是被认真考虑过的。
    ///
    /// 如果校验只接受 Windows 形态，那些平台上**所有路径都会被拒**——
    /// 打开目录、定位文件、选背景图全部失效，而编译器不会有任何意见。
    /// 所以正确做法是：用 `Path::is_absolute()` 这个**平台感知**的判据，
    /// 让每个平台按自己的规则判断。
    ///
    /// 测试因此必须分平台断言，否则「Windows 上绿、Linux 上红」这类
    /// 假失败会掩盖真正的问题。
    #[test]
    fn 路径绝对性按平台判定() {
        if cfg!(windows) {
            // Windows：`/home/user/mods` 没有盘符，不是绝对路径
            assert!(
                matches!(
                    openable_path("/home/user/mods"),
                    Err(PathError::NotAbsolute(_))
                ),
                "Windows 上 /home/user/mods 没有盘符，必须判为相对路径"
            );
            assert!(openable_path(r"D:\整合包\mods").is_ok());
        } else {
            // Unix：`/home/user/mods` 是标准绝对路径，必须放行
            assert!(
                openable_path("/home/user/mods").is_ok(),
                "Unix 上 /home/user/mods 是合法绝对路径，不能误杀"
            );
            // Unix 上反斜杠不是分隔符，`D:\x` 只是一段普通文件名 → 相对路径
            assert!(matches!(
                openable_path(r"D:\整合包\mods"),
                Err(PathError::NotAbsolute(_))
            ));
        }
    }

    #[test]
    fn 放行_http_与_https_链接() {
        assert_eq!(
            openable_path("https://www.mcmod.cn/class/1.html").unwrap(),
            "https://www.mcmod.cn/class/1.html"
        );
        assert!(openable_path("http://localhost:5273").is_ok());
    }

    #[test]
    fn 前后空白被裁掉() {
        assert_eq!(
            openable_path("  D:\\整合包\\mods  ").unwrap(),
            r"D:\整合包\mods"
        );
    }

    /* ── 每一条拒绝规则都要有测试 ── */

    #[test]
    fn 拒绝空路径() {
        assert_eq!(openable_path(""), Err(PathError::Empty));
        assert_eq!(openable_path("   "), Err(PathError::Empty));
    }

    #[test]
    fn 拒绝相对路径() {
        assert!(matches!(
            openable_path("mods/a.jar"),
            Err(PathError::NotAbsolute(_))
        ));
        assert!(matches!(
            openable_path(r".\mods"),
            Err(PathError::NotAbsolute(_))
        ));
        if cfg!(windows) {
            // 只有盘符没有分隔符，属于「盘符相对路径」，不是绝对路径
            assert!(matches!(
                openable_path("C:a.jar"),
                Err(PathError::NotAbsolute(_))
            ));
        }
    }

    /// UNC 的两种写法都必须挡住。
    ///
    /// `\\server\share` 与 `//server/share` 在 Win32 上是**同一个东西**，
    /// 只挡反斜杠形式等于留了一个口子。这条测试就是为那个口子写的：
    /// 实现最初只匹配 `\\`，于是正斜杠写法直接漏了过去。
    #[test]
    fn 拒绝_unc_路径的两种写法() {
        if !cfg!(windows) {
            // UNC 是 Windows 概念。Unix 上 `//server/share` 是合法绝对路径
            // （POSIX 说 `//` 实现定义，主流实现等同 `/`），
            // 把它判成 UNC 是误杀。这条分支不是「跳过测试」，是**正确的期望**。
            return;
        }

        assert!(
            matches!(
                openable_path(r"\\服务器\共享\a.jar"),
                Err(PathError::Unc(_))
            ),
            "反斜杠 UNC 必须被拒"
        );
        assert!(
            matches!(
                openable_path("//server/share/a.jar"),
                Err(PathError::Unc(_))
            ),
            "正斜杠 UNC 同样必须被拒——Win32 接受这种写法，只挡反斜杠等于留口子"
        );
    }

    #[test]
    fn 拒绝设备路径() {
        if !cfg!(windows) {
            // 设备路径同样是 Windows 概念，Unix 上会落到 NotAbsolute，
            // 结论一致（拒绝）但原因不同——按平台断言才不会被假失败干扰。
            return;
        }

        assert!(matches!(
            openable_path(r"\\?\C:\Windows\System32\cmd.exe"),
            Err(PathError::Device(_))
        ));
        assert!(matches!(
            openable_path(r"\\.\PhysicalDrive0"),
            Err(PathError::Device(_))
        ));
    }

    #[test]
    fn 拒绝系统关键目录() {
        // 系统目录名单本身是 Windows 的，但 `normalize_for_compare` 与
        // 名单比较在别的平台上只会「匹配不到」，不会误判——所以这条
        // 可以在所有平台跑，只是非 Windows 上它验证的是「不会误报」。
        for p in [
            r"C:\Windows",
            r"C:\Windows\System32",
            r"C:\Windows\System32\drivers\etc\hosts",
            r"C:\Program Files",
            r"C:\Program Files\SomeApp",
            r"C:\Program Files (x86)\x",
            r"C:\ProgramData",
        ] {
            if cfg!(windows) {
                assert!(
                    matches!(openable_path(p), Err(PathError::SystemDir { .. })),
                    "应当拒绝：{p}"
                );
            } else {
                // 非 Windows 上这些不是绝对路径，会在更早的一步被拒。
                // 断言「被拒」而不是具体原因，避免把平台差异写死进测试。
                assert!(openable_path(p).is_err(), "非 Windows 上也应当拒绝：{p}");
            }
        }
    }

    /// 大小写与分隔符变体不能绕过系统目录检查。
    ///
    /// 这是「校验必须与真实语义对齐」的典型：Windows 路径大小写不敏感，
    /// 若按字面比较，`c:\windows\system32` 就能溜过去。
    #[test]
    fn 系统目录检查不受大小写与分隔符影响() {
        for p in [
            r"c:\windows\system32",
            r"C:/Windows/System32",
            r"C:\WINDOWS\SYSTEM32",
            r"c:\Windows\System32\\",
        ] {
            if cfg!(windows) {
                assert!(
                    matches!(openable_path(p), Err(PathError::SystemDir { .. })),
                    "大小写/分隔符变体必须被同样拒绝：{p}"
                );
            } else {
                assert!(openable_path(p).is_err(), "非 Windows 上也应当拒绝：{p}");
            }
        }
    }

    #[test]
    fn 拒绝磁盘根目录() {
        if !cfg!(windows) {
            return;
        }
        assert!(matches!(
            openable_path(r"C:\"),
            Err(PathError::SystemDir { .. })
        ));
    }

    /// 名字相近但不是系统目录的必须放行。
    ///
    /// 防的是「用 starts_with 做前缀匹配」这种写法：
    /// `C:\WindowsApps` 不是 `C:\Windows`，`C:\Program Files 备份`
    /// 也不是 `C:\Program Files`。
    #[test]
    fn 名字相近的普通目录不被误杀() {
        assert!(
            openable_path(r"C:\WindowsApps\myapp").is_ok(),
            "C:\\WindowsApps 不是 C:\\Windows 的子目录"
        );
        assert!(
            openable_path(r"D:\Program Files 备份").is_ok(),
            "盘符不同就不该命中"
        );
    }

    #[test]
    fn 系统目录检查拒绝尾点空格短名和非系统盘() {
        if !cfg!(windows) {
            return;
        }
        for p in [
            r"C:\Windows.\System32\drivers\etc\hosts",
            r"C:\Windows \System32\drivers\etc\hosts",
            r"D:\Windows\System32\drivers\etc\hosts",
            r"C:\PROGRA~1\SomeApp\a.txt",
            r"C:\Windows\..\Windows\System32\drivers\etc\hosts",
        ] {
            assert!(
                matches!(openable_path(p), Err(PathError::SystemDir { .. })),
                "Windows 路径别名/短名必须被拒绝：{p}"
            );
        }
    }

    #[test]
    fn 用户目录短名不被误判为系统目录() {
        if !cfg!(windows) {
            return;
        }
        assert!(
            openable_path(r"C:\Users\RUNNER~1\AppData\Local\Temp\payload.exe").is_ok(),
            "用户目录的 8.3 短名是正常路径，不能整条拒绝"
        );
        assert!(openable_path(r"D:\work\RUNNER~1\data\file.txt").is_ok());
        assert!(
            matches!(
                openable_path(r"C:\WINDOW~1\System32\cmd.exe"),
                Err(PathError::SystemDir { .. })
            ),
            "可能指向系统目录的根级短名仍必须拒绝"
        );
    }

    #[test]
    fn 拒绝其它_scheme() {
        for p in [
            "file:///C:/Windows/win.ini",
            "javascript:alert(1)",
            "ms-settings:privacy",
            "vscode://open",
        ] {
            assert!(
                matches!(openable_path(p), Err(PathError::NotAbsolute(_))),
                "应当拒绝非 http(s) scheme：{p}"
            );
        }
    }

    #[test]
    fn 拒绝含_nul_的路径() {
        assert!(matches!(
            openable_path("D:\\a\0b"),
            Err(PathError::InvalidChar(_))
        ));
    }

    /* ── revealable_path：不接受网址 ── */

    #[test]
    fn 定位命令不接受网址() {
        assert!(revealable_path("https://example.com").is_err());
        assert!(revealable_path(r"D:\整合包\mods\a.jar").is_ok());
    }

    /* ── 存在性校验 ── */

    #[test]
    fn 存在的目录通过_不存在则报错() {
        let dir = std::env::temp_dir().join(format!("modtriage_val_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let ok = existing_dir(&dir.display().to_string());
        assert!(ok.is_ok(), "存在的目录应当通过：{:?}", ok.err());

        let missing = dir.join("不存在");
        let err = existing_dir(&missing.display().to_string()).unwrap_err();
        assert!(err.contains("不存在"), "错误应当说清原因，实际：{err}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 文件路径不能当目录用() {
        let dir = std::env::temp_dir().join(format!("modtriage_val2_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.txt");
        std::fs::write(&file, b"x").unwrap();

        assert!(existing_dir(&file.display().to_string()).is_err());
        assert!(existing_file(&file.display().to_string()).is_ok());

        let _ = std::fs::remove_dir_all(&dir);
    }

    /* ── 数值与枚举 ── */

    /// 三种非有限值的语义各不相同，逐个断言。
    ///
    /// | 输入 | 期望 |
    /// |---|---|
    /// | `NaN` | 下界（无法比较，回落到确定值） |
    /// | `+∞` | 上界（比任何有限值都大） |
    /// | `-∞` | 下界（比任何有限值都小） |
    ///
    /// 曾经实现写成「非有限值一律回落下界」，于是 `+∞` 变成 0.0——
    /// 界面上表现为「滑杆拉到最大反而变成最小」。这条测试就是钉住那个坑。
    #[test]
    fn 数值夹取区分三种非有限值() {
        // 常规夹取
        assert!((clamp_f64(2.0, 0.0, 1.0) - 1.0).abs() < f64::EPSILON);
        assert!((clamp_f64(-1.0, 0.0, 1.0) - 0.0).abs() < f64::EPSILON);
        assert!((clamp_f64(0.4, 0.0, 1.0) - 0.4).abs() < f64::EPSILON);

        // NaN：无法比较，回落到下界
        assert!(
            (clamp_f64(f64::NAN, 0.0, 1.0) - 0.0).abs() < f64::EPSILON,
            "NaN 应当回落到下界，而不是透传（透传会让 CSS 变量变成非法值）"
        );

        // +∞：比任何有限值都大 → 夹到上界
        assert!(
            (clamp_f64(f64::INFINITY, 0.0, 1.0) - 1.0).abs() < f64::EPSILON,
            "正无穷应当夹到上界；若返回 0.0，界面上就是「拉满反而最小」"
        );

        // -∞：比任何有限值都小 → 夹到下界
        assert!(
            (clamp_f64(f64::NEG_INFINITY, 0.0, 1.0) - 0.0).abs() < f64::EPSILON,
            "负无穷应当夹到下界"
        );

        assert_eq!(clamp_u64(0, 1, 90), 1);
        assert_eq!(clamp_u64(u64::MAX, 1, 90), 90);
        assert_eq!(clamp_u64(30, 1, 90), 30);
    }

    /* ── 错误消息必须是中文且指明原因 ── */

    #[test]
    fn 错误消息是中文且指明具体原因() {
        let cases = [
            PathError::Empty,
            PathError::NotAbsolute("x".into()),
            PathError::Unc(r"\\a\b".into()),
            PathError::Device(r"\\?\C:\x".into()),
            PathError::SystemDir {
                path: r"C:\Windows".into(),
                matched: r"c:\windows".into(),
            },
            PathError::InvalidChar("a\0".into()),
        ];

        for e in cases {
            let msg = e.message();
            assert!(
                msg.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)),
                "错误消息必须是中文，实际：{msg}"
            );
            // 每条都要给出下一步，而不是只说「失败」
            assert!(
                msg.contains("下一步") || msg.contains("避免误操作"),
                "错误消息应当说明怎么办，实际：{msg}"
            );
        }
    }
}
