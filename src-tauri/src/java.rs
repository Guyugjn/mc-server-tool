//! Java 运行时发现。
//!
//! 找 Java 有两条路，缺一不可：
//!
//! **一、列出常见位置**。注册表、官方启动器的 runtime 目录、常见安装路径、
//! PATH。这条路快，能覆盖绝大多数情况。
//!
//! **二、调 `java -version` 验证**。光看路径不可靠——目录里可能是
//! 空的、版本对不上、或者是 32 位的。必须实际跑一次拿真实版本号。
//!
//! 找不到时返回空列表，由界面引导用户手选。**不自动下载**：
//! 下载几百 MB 的运行时是个重操作，且用户可能已经有自己的版本管理方案。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::proc;

/// 创建一个不弹窗、且吞掉输入输出的子进程命令。
///
/// 走 `crate::proc::hidden_output`：`java -version` 是控制台程序，
/// 不加隐藏标志会在屏幕上闪黑框。所有外部进程调用都统一从那里走。
fn hidden_command(program: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
    proc::hidden_output(program)
}

/// 一个可用的 Java 运行时。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JavaRuntime {
    pub path: String,
    /// 完整版本号，如 `21.0.5`
    pub version: String,
    /// 主版本号，21
    pub major: u32,
    /// `64` 或 `32`
    pub arch: String,
    /// 发行商，能从输出里认出来就填
    pub vendor: String,
    /// 发现途径：`registry` / `launcher` / `path` / `scan` / `manual`
    pub source: String,
}

/// 判断 `java -version` 的输出里的主版本号。
///
/// 输出形如：
/// ```text
/// openjdk version "21.0.5" 2024-10-15 LTS
/// OpenJDK Runtime Environment Microsoft-10547727 (build 21.0.5+11-LTS)
/// ```
/// 或者老版本：
/// ```text
/// java version "1.8.0_401"
/// ```
/// 1.8 这种要映射成 8。
fn parse_major(output: &str) -> Option<u32> {
    // 找引号里的版本号
    let start = output.find('"')? + 1;
    let rest = &output[start..];
    let end = rest.find('"')?;
    let ver = &rest[..end];

    let mut parts = ver.split('.');
    let first: u32 = parts.next()?.parse().ok()?;

    // 1.8.0_401 → 8
    if first == 1 {
        return parts.next()?.parse().ok();
    }
    Some(first)
}

/// 从输出里提取完整版本号。
fn parse_full_version(output: &str) -> Option<String> {
    let start = output.find('"')? + 1;
    let rest = &output[start..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

/// 从输出里猜发行商。
fn parse_vendor(output: &str) -> String {
    let lower = output.to_lowercase();

    if lower.contains("temurin") || lower.contains("adoptium") {
        return "Temurin".into();
    }
    if lower.contains("graalvm") {
        return "GraalVM".into();
    }
    if lower.contains("zulu") {
        return "Zulu".into();
    }
    if lower.contains("corretto") {
        return "Corretto".into();
    }
    if lower.contains("microsoft") {
        return "Microsoft".into();
    }
    if lower.contains("openjdk") {
        return "OpenJDK".into();
    }
    if lower.contains("java(tm)") {
        return "Oracle".into();
    }
    "未知".into()
}

/// 从输出里判断 64/32 位。
fn parse_arch(output: &str) -> String {
    if output.contains("64-Bit") || output.contains("64-bit") {
        "64".into()
    } else if output.contains("32-Bit") || output.contains("32-bit") || output.contains("Client VM")
    {
        "32".into()
    } else {
        "未知".into()
    }
}

/// 验证一个 java 可执行文件，拿到真实版本信息。
///
/// 会实际启动一次进程。这也是唯一的可信判据：
/// 目录里躺着一个叫 `java.exe` 的文件不代表它能跑。
pub fn inspect(java_exe: &Path, source: &str) -> Option<JavaRuntime> {
    if !java_exe.is_file() {
        return None;
    }

    // `java -version` 把版本信息输出到 stderr，不是 stdout。这是历史遗留行为
    let mut child = hidden_command(java_exe).arg("-version").spawn().ok()?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let output = child.wait_with_output().ok()?;

    if !output.status.success() {
        return None;
    }

    let text = if output.stderr.is_empty() {
        String::from_utf8_lossy(&output.stdout).to_string()
    } else {
        String::from_utf8_lossy(&output.stderr).to_string()
    };

    let major = parse_major(&text)?;
    let version = parse_full_version(&text).unwrap_or_else(|| major.to_string());

    Some(JavaRuntime {
        path: java_exe.display().to_string(),
        version,
        major,
        arch: parse_arch(&text),
        vendor: parse_vendor(&text),
        source: source.into(),
    })
}

/// 候选 java 路径的收集。
///
/// 这只是「可能的位置」，每个都要经过 `inspect` 验证。
fn candidate_paths() -> Vec<(PathBuf, &'static str)> {
    let mut out = Vec::new();

    // 1. PATH 里的 java
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let exe = dir.join(if cfg!(windows) { "java.exe" } else { "java" });
            if exe.is_file() {
                out.push((exe, "path"));
            }
        }
    }

    // 2. JAVA_HOME
    if let Ok(home) = std::env::var("JAVA_HOME") {
        let exe =
            PathBuf::from(home)
                .join("bin")
                .join(if cfg!(windows) { "java.exe" } else { "java" });
        out.push((exe, "path"));
    }

    #[cfg(windows)]
    {
        out.extend(windows_candidates());
    }

    out
}

#[cfg(windows)]
fn windows_candidates() -> Vec<(PathBuf, &'static str)> {
    // 常见安装根目录
    let roots = [
        r"C:\Program Files\Java",
        r"C:\Program Files\Eclipse Adoptium",
        r"C:\Program Files\Microsoft",
        r"C:\Program Files\Zulu",
        r"C:\Program Files\Amazon Corretto",
        r"C:\Program Files\BellSoft",
        r"C:\Program Files\GraalVM",
        r"C:\Program Files (x86)\Java",
    ];

    let mut dirs: Vec<PathBuf> = Vec::new();

    // 注册表里登记的 JDK
    let reg = registry_java_homes();

    let mut out: Vec<(PathBuf, &'static str)> = reg
        .iter()
        .map(|h| (h.join("bin").join("java.exe"), "registry"))
        .collect();

    for root in roots {
        let root = PathBuf::from(root);
        if !root.is_dir() {
            continue;
        }
        if let Ok(entries) = std::fs::read_dir(&root) {
            for e in entries.flatten() {
                let p = e.path();
                if p.is_dir() {
                    dirs.push(p);
                }
            }
        }
    }

    // 官方启动器下载的运行时
    if let Some(local) = std::env::var_os("APPDATA").map(PathBuf::from) {
        let runtime = local.join(".minecraft").join("runtime");
        if runtime.is_dir()
            && let Ok(entries) = std::fs::read_dir(&runtime)
        {
            for e in entries.flatten() {
                // 结构是 runtime/java-runtime-xxx/windows-x64/java-runtime-xxx/bin/java.exe
                let base = e.path();
                if let Ok(sub) = std::fs::read_dir(&base) {
                    for s in sub.flatten() {
                        if let Ok(subsub) = std::fs::read_dir(s.path()) {
                            for ss in subsub.flatten() {
                                let inner = ss.path().join("bin").join("java.exe");
                                if inner.is_file() {
                                    out.push((inner, "launcher"));
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    for d in dirs {
        out.push((d.join("bin").join("java.exe"), "scan"));
    }

    out
}

#[cfg(windows)]
fn registry_java_homes() -> Vec<PathBuf> {
    let mut homes = Vec::new();

    // 用 reg query 而不是 winreg crate：零依赖，够用
    for key in [
        r"HKLM\SOFTWARE\JavaSoft\JDK",
        r"HKLM\SOFTWARE\JavaSoft\Java Development Kit",
        r"HKLM\SOFTWARE\Eclipse Adoptium\JDK",
        r"HKLM\SOFTWARE\Microsoft\JDK",
    ] {
        let Ok(output) = hidden_command("reg").args(["query", key, "/s"]).output() else {
            continue;
        };
        if !output.status.success() {
            continue;
        }

        let text = String::from_utf8_lossy(&output.stdout);
        for line in text.lines() {
            // 找 JavaHome 这一行
            let trimmed = line.trim();
            if trimmed.starts_with("JavaHome")
                && let Some(value) = trimmed.split("REG_SZ").nth(1)
            {
                let home = value.trim();
                if !home.is_empty() {
                    homes.push(PathBuf::from(home));
                }
            }
        }
    }

    homes
}

/// 找出系统里所有可用的 Java。
///
/// 结果**按主版本号降序**，高的在前——用户通常想要新版。
/// 同一路径只保留一条，同一主版本只保留一个（避免列出十几个
/// 打不开的重复项）。
///
/// **普通发现复用缓存。** 探测要跑十几次 `java -version`，每次几十到几百毫秒，
/// 而且用户每次切进「生成服务端」页都会触发一次。缓存之后第二次是纯内存读取。
/// 用户主动点「重新扫描」时走 `discover_fresh`。
pub fn discover() -> Vec<JavaRuntime> {
    cached_discovery(&JAVA_CACHE, false, scan_all)
}

/// 重新探测并替换同一份缓存，之后的自动选择能看到新安装或卸载的 Java。
pub fn discover_fresh() -> Vec<JavaRuntime> {
    cached_discovery(&JAVA_CACHE, true, scan_all)
}

type DiscoveryCache = std::sync::Mutex<Option<Vec<JavaRuntime>>>;
static JAVA_CACHE: DiscoveryCache = std::sync::Mutex::new(None);

fn cached_discovery(
    cache: &DiscoveryCache,
    force: bool,
    scan: impl FnOnce() -> Vec<JavaRuntime>,
) -> Vec<JavaRuntime> {
    let mut value = cache
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if force || value.is_none() {
        *value = Some(scan());
    }
    value.as_deref().unwrap_or_default().to_vec()
}

/// 实际执行探测。
fn scan_all() -> Vec<JavaRuntime> {
    let mut seen_path = std::collections::HashSet::new();
    let mut found: Vec<JavaRuntime> = Vec::new();

    for (path, source) in candidate_paths() {
        // 先规整路径，避免反斜杠/正斜杠差异导致同一个文件被算两次
        let Ok(canonical) = path.canonicalize() else {
            continue;
        };
        if !seen_path.insert(canonical.display().to_string().to_lowercase()) {
            continue;
        }

        if let Some(rt) = inspect(&path, source) {
            found.push(rt);
        }
    }

    // 按主版本降序；同版本优先 64 位
    let arch_rank = |arch: &str| match arch {
        "64" => 0,
        "32" => 1,
        _ => 2,
    };
    found.sort_by(|a, b| {
        b.major
            .cmp(&a.major)
            .then_with(|| arch_rank(&a.arch).cmp(&arch_rank(&b.arch)))
            .then_with(|| a.path.cmp(&b.path))
    });

    // 同一主版本只留一个，避免列表噪音
    let mut seen_major = std::collections::HashSet::new();
    found.retain(|rt| seen_major.insert(rt.major));

    found
}

/// 按模组要求挑选合适的 Java。
///
/// 优先精确匹配主版本，其次用更高的版本（Minecraft 服务端通常向后兼容），
/// 但不会用更低的——21 的模组跑在 17 上必然失败。
pub fn pick_for(major: u32, runtimes: &[JavaRuntime]) -> Option<&JavaRuntime> {
    runtimes
        .iter()
        .filter(|r| r.arch == "64")
        .min_by_key(|r| {
            // 优先等于要求版本，其次是最小的够用版本。
            // 写成 match 而不是 if-else 链：这里比较的是「主版本与要求的关系」，
            // match 让三个分支互斥这件事在类型层面就成立
            // （Ord::cmp 只有三种可能），也避免 if 链漏写 else 时静默落到末分支。
            match r.major.cmp(&major) {
                std::cmp::Ordering::Equal => (0, 0),
                std::cmp::Ordering::Greater => (1, r.major - major),
                std::cmp::Ordering::Less => (2, major - r.major),
            }
        })
        .filter(|r| r.major >= major)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 强制发现后自动选择使用新结果且空集也能替换旧值() {
        let cache = DiscoveryCache::default();
        let scan = |major: u32| {
            vec![JavaRuntime {
                path: "示例".into(),
                version: major.to_string(),
                major,
                arch: "64".into(),
                vendor: "测试".into(),
                source: "path".into(),
            }]
        };
        assert_eq!(cached_discovery(&cache, false, || scan(17))[0].major, 17);
        assert_eq!(cached_discovery(&cache, true, || scan(25))[0].major, 25);
        let current = cached_discovery(&cache, false, || panic!("普通发现不应再次执行"));
        assert_eq!(pick_for(25, &current).unwrap().major, 25);
        assert!(cached_discovery(&cache, true, Vec::new).is_empty());
        assert!(cached_discovery(&cache, false, || panic!("空集也是有效缓存")).is_empty());
    }

    #[test]
    fn 解析新版版号() {
        let out = r#"openjdk version "21.0.5" 2024-10-15 LTS
OpenJDK Runtime Environment Microsoft-10547727 (build 21.0.5+11-LTS)"#;
        assert_eq!(parse_major(out), Some(21));
        assert_eq!(parse_full_version(out).as_deref(), Some("21.0.5"));
    }

    #[test]
    fn 解析_1_8_映射成_8() {
        let out = r#"java version "1.8.0_401"
Java(TM) SE Runtime Environment (build 1.8.0_401-b10)"#;
        assert_eq!(parse_major(out), Some(8), "1.8 应映射成主版本 8");
        assert_eq!(parse_full_version(out).as_deref(), Some("1.8.0_401"));
    }

    #[test]
    fn 解析_17() {
        let out = r#"openjdk version "17.0.9" 2023-10-17"#;
        assert_eq!(parse_major(out), Some(17));
    }

    #[test]
    fn 无版本输出返回_none() {
        assert_eq!(parse_major("这不是 java 的输出"), None);
        assert_eq!(parse_major(""), None);
    }

    #[test]
    fn 识别_64_位() {
        assert_eq!(parse_arch("OpenJDK 64-Bit Server VM"), "64");
        assert_eq!(parse_arch("OpenJDK Client VM (32-bit)"), "32");
        assert_eq!(parse_arch("openjdk version \"17.0.1\""), "未知");
    }

    #[test]
    fn 识别发行商() {
        assert_eq!(parse_vendor("Eclipse Temurin"), "Temurin");
        assert_eq!(parse_vendor("OpenJDK Runtime"), "OpenJDK");
        assert_eq!(parse_vendor("Java(TM) SE"), "Oracle");
        assert_eq!(parse_vendor("GraalVM CE"), "GraalVM");
        assert_eq!(parse_vendor("乱七八糟"), "未知");
    }

    #[test]
    fn 不存在的路径返回_none() {
        assert!(inspect(Path::new("C:/绝对不存在的/java.exe"), "manual").is_none());
    }

    #[test]
    fn 挑版本优先精确匹配() {
        let rts = vec![
            JavaRuntime {
                path: "a".into(),
                version: "17".into(),
                major: 17,
                arch: "64".into(),
                vendor: "x".into(),
                source: "t".into(),
            },
            JavaRuntime {
                path: "b".into(),
                version: "21".into(),
                major: 21,
                arch: "64".into(),
                vendor: "x".into(),
                source: "t".into(),
            },
            JavaRuntime {
                path: "c".into(),
                version: "25".into(),
                major: 25,
                arch: "64".into(),
                vendor: "x".into(),
                source: "t".into(),
            },
        ];

        assert_eq!(pick_for(21, &rts).unwrap().path, "b");
        // 要求 18 时，最小的够用版本是 21
        assert_eq!(pick_for(18, &rts).unwrap().path, "b");
        // 要求 26 时没有够用的
        assert!(pick_for(26, &rts).is_none());
    }

    #[test]
    fn 挑版本跳过_32_位() {
        let rts = vec![JavaRuntime {
            path: "only32".into(),
            version: "21".into(),
            major: 21,
            arch: "32".into(),
            vendor: "x".into(),
            source: "t".into(),
        }];
        assert!(pick_for(21, &rts).is_none(), "32 位不该被选给现代服务端");
    }

    #[test]
    fn 发现结果按版本降序且去重() {
        // 只验证排序逻辑，不依赖本机装了哪些 Java
        let mut found = vec![
            JavaRuntime {
                path: "a".into(),
                version: "17".into(),
                major: 17,
                arch: "64".into(),
                vendor: "x".into(),
                source: "t".into(),
            },
            JavaRuntime {
                path: "b".into(),
                version: "21".into(),
                major: 21,
                arch: "64".into(),
                vendor: "x".into(),
                source: "t".into(),
            },
            JavaRuntime {
                path: "c".into(),
                version: "21".into(),
                major: 21,
                arch: "64".into(),
                vendor: "x".into(),
                source: "t".into(),
            },
        ];
        found.sort_by(|a, b| b.major.cmp(&a.major).then_with(|| a.path.cmp(&b.path)));

        let mut seen = std::collections::HashSet::new();
        found.retain(|r| seen.insert(r.major));

        assert_eq!(found.len(), 2);
        assert_eq!(found[0].major, 21);
        assert_eq!(found[1].major, 17);
    }
}
