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
use std::process::Stdio;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt};

use crate::proc;

/// 创建一个不弹窗、且吞掉输入输出的子进程命令。
///
/// 走 `crate::proc::hidden_output`：`java -version` 是控制台程序，
/// 不加隐藏标志会在屏幕上闪黑框。所有外部进程调用都统一从那里走。
#[cfg(windows)]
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

const PROBE_LIMIT: Duration = Duration::from_secs(5);
const PROBE_OUTPUT_LIMIT: u64 = 64 * 1024;

/// 这个路径看起来是不是 Java 可执行文件。
///
/// 只做「启动前」的廉价判定：文件名必须是 `java` 或 `java.exe`（大小写不敏感）。
/// 目的不是证明它一定是 Java，而是把「执行任意本地程序」收窄成
/// 「执行一个自称 java 的程序」——`cmd.exe`、`notepad.exe` 这类目标
/// 在进程启动之前就会被拒掉。真正的版本判定仍由 [`inspect`] 完成。
pub(crate) fn looks_like_java_executable(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            name.eq_ignore_ascii_case("java") || name.eq_ignore_ascii_case("java.exe")
        })
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum JavaProbeError {
    #[error("Java 版本检测超时")]
    Timeout,
    #[error("Java 版本命令未正常退出或未返回有效版本信息")]
    Invalid,
    #[error("无法读取 Java 可执行文件信息：{0}")]
    Metadata(#[source] std::io::Error),
    #[error("无法启动 Java 版本检测进程：{0}")]
    Spawn(#[source] std::io::Error),
    #[error("无法读取 Java 版本检测进程的状态：{0}")]
    Wait(#[source] std::io::Error),
    #[error("无法读取 Java 版本检测进程的输出：{0}")]
    Read(#[source] std::io::Error),
    #[error("Java 版本检测进程的输出超过上限")]
    OutputLimit,
}

impl JavaProbeError {
    pub(crate) fn user_message(&self, path: &Path) -> String {
        let advice = match self {
            Self::Timeout => {
                "请确认 Java 未被安全软件或网络磁盘延迟，等待片刻后重试；超时不能用于判断 Java 是否有效。"
            }
            Self::Invalid => {
                "请选择 JDK 安装目录下的 bin/java 可执行文件，或先在系统终端确认它能正常显示版本。"
            }
            Self::Metadata(_)
            | Self::Spawn(_)
            | Self::Wait(_)
            | Self::Read(_)
            | Self::OutputLimit => "请确认 Java 文件可运行、权限正常且未被其他程序阻止，再重试。",
        };
        format!("{self}：{}。{advice}", path.display())
    }
}

/// 验证一个 Java 可执行文件，不运行启动脚本或下载运行时。
///
/// 注意：调用方若是「用户手动指定的路径」，必须先过
/// [`looks_like_java_executable`]，不要把任意二进制交给本函数——它在
/// 校验输出之前就已经把进程启动了。
pub(crate) async fn inspect(java_exe: &Path, source: &str) -> Result<JavaRuntime, JavaProbeError> {
    let metadata = tokio::fs::metadata(java_exe)
        .await
        .map_err(JavaProbeError::Metadata)?;
    if !metadata.is_file() {
        return Err(JavaProbeError::Invalid);
    }
    let mut command = proc::hidden_tokio(java_exe);
    command.arg("-version");
    let (stdout, stderr) = run_version_command(&mut command, PROBE_LIMIT).await?;
    // 装配发行版通常写标准错误，但允许只向标准输出报告版本。
    let text = String::from_utf8_lossy(if stderr.is_empty() { &stdout } else { &stderr });
    let version_line = text
        .lines()
        .map(str::trim_start)
        .find(|line| line.starts_with("openjdk version \"") || line.starts_with("java version \""))
        .ok_or(JavaProbeError::Invalid)?;
    let major = parse_major(version_line).ok_or(JavaProbeError::Invalid)?;
    let version = parse_full_version(version_line).ok_or(JavaProbeError::Invalid)?;

    Ok(JavaRuntime {
        path: java_exe.display().to_string(),
        version,
        major,
        arch: parse_arch(&text),
        vendor: parse_vendor(&text),
        source: source.into(),
    })
}

async fn read_version_stream(stream: impl AsyncRead + Unpin) -> Result<Vec<u8>, JavaProbeError> {
    let mut bytes = Vec::new();
    stream
        .take(PROBE_OUTPUT_LIMIT + 1)
        .read_to_end(&mut bytes)
        .await
        .map_err(JavaProbeError::Read)?;
    if bytes.len() as u64 > PROBE_OUTPUT_LIMIT {
        return Err(JavaProbeError::OutputLimit);
    }
    Ok(bytes)
}

async fn run_version_command(
    command: &mut tokio::process::Command,
    limit: Duration,
) -> Result<(Vec<u8>, Vec<u8>), JavaProbeError> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(JavaProbeError::Spawn)?;
    let missing_pipe = || JavaProbeError::Read(std::io::Error::other("未取得检测进程的输出管道"));
    let stdout = child.stdout.take().ok_or_else(missing_pipe)?;
    let stderr = child.stderr.take().ok_or_else(missing_pipe)?;
    let outcome = tokio::time::timeout(limit, async {
        tokio::try_join!(
            async { child.wait().await.map_err(JavaProbeError::Wait) },
            read_version_stream(stdout),
            read_version_stream(stderr),
        )
    })
    .await;
    let failure = match outcome {
        Ok(Ok((status, stdout, stderr))) if status.success() => return Ok((stdout, stderr)),
        Ok(Ok(_)) => return Err(JavaProbeError::Invalid),
        Ok(Err(error)) => error,
        Err(_) => JavaProbeError::Timeout,
    };
    // 清理失败单独记录，不覆盖原始探测失败，也不继续等待仍开放的输出管道。
    match tokio::time::timeout(Duration::from_secs(1), child.kill()).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => tracing::warn!(%error, "清理 Java 版本检测进程失败"),
        Err(_) => tracing::warn!("等待 Java 版本检测进程退出超时"),
    }
    Err(failure)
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
pub async fn discover() -> Result<Vec<JavaRuntime>, tokio::task::JoinError> {
    cached_discovery(&JAVA_CACHE, false, scan_all()).await
}

/// 重新探测并替换同一份缓存，之后的自动选择能看到新安装或卸载的 Java。
pub async fn discover_fresh() -> Result<Vec<JavaRuntime>, tokio::task::JoinError> {
    cached_discovery(&JAVA_CACHE, true, scan_all()).await
}

type DiscoveryCache = tokio::sync::Mutex<Option<Vec<JavaRuntime>>>;
static JAVA_CACHE: DiscoveryCache = tokio::sync::Mutex::const_new(None);

async fn cached_discovery<E>(
    cache: &DiscoveryCache,
    force: bool,
    scan: impl Future<Output = Result<Vec<JavaRuntime>, E>>,
) -> Result<Vec<JavaRuntime>, E> {
    let mut value = cache.lock().await;
    if force || value.is_none() {
        *value = Some(scan.await?);
    }
    Ok(value.as_deref().unwrap_or_default().to_vec())
}

/// 枚举与规范化路径在阻塞线程中执行，进程状态和输出由异步探测器处理。
fn unique_candidates() -> Vec<(PathBuf, &'static str)> {
    let mut seen_path = std::collections::HashSet::new();
    candidate_paths()
        .into_iter()
        .filter(|(path, _)| {
            path.canonicalize().is_ok_and(|canonical| {
                seen_path.insert(canonical.display().to_string().to_lowercase())
            })
        })
        .collect()
}

async fn scan_all() -> Result<Vec<JavaRuntime>, tokio::task::JoinError> {
    let candidates = tokio::task::spawn_blocking(unique_candidates).await?;
    probe_candidates(candidates, |path, source| async move {
        inspect(&path, source).await
    })
    .await
}

const DISCOVERY_CONCURRENCY: usize = 3;

async fn probe_candidates<F, Fut>(
    candidates: Vec<(PathBuf, &'static str)>,
    probe: F,
) -> Result<Vec<JavaRuntime>, tokio::task::JoinError>
where
    F: Fn(PathBuf, &'static str) -> Fut,
    Fut: Future<Output = Result<JavaRuntime, JavaProbeError>> + Send + 'static,
{
    let mut pending = candidates.into_iter();
    let mut active = tokio::task::JoinSet::new();
    let mut found = Vec::new();
    loop {
        while active.len() < DISCOVERY_CONCURRENCY {
            let Some((path, source)) = pending.next() else {
                break;
            };
            let request = probe(path.clone(), source);
            active.spawn(async move { (path, source, request.await) });
        }
        let Some(completed) = active.join_next().await else {
            break;
        };
        let (path, source, outcome) = completed?;
        match outcome {
            Ok(runtime) => found.push(runtime),
            Err(JavaProbeError::Invalid) => {}
            Err(error) => {
                tracing::warn!(%error, source, candidate = %path.display(), "自动发现 Java：未能验证候选运行时");
            }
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

    Ok(found)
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

    #[tokio::test]
    async fn java探测并发上限为三且慢候选不改变结果顺序() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let candidates = || {
            (0..10)
                .map(|index| (PathBuf::from(index.to_string()), "path"))
                .collect::<Vec<_>>()
        };
        let active = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let probe = |path: PathBuf, source: &'static str| {
            let active = Arc::clone(&active);
            let peak = Arc::clone(&peak);
            async move {
                let index: usize = path.to_str().unwrap().parse().unwrap();
                let current = active.fetch_add(1, Ordering::SeqCst) + 1;
                peak.fetch_max(current, Ordering::SeqCst);
                let ms = if index < 3 { 240 } else { 15 };
                tokio::time::sleep(Duration::from_millis(ms)).await;
                active.fetch_sub(1, Ordering::SeqCst);
                let major = if index < 3 { 17 } else { 21 };
                Ok::<_, JavaProbeError>(JavaRuntime {
                    path: path.display().to_string(),
                    major,
                    version: major.to_string(),
                    arch: if index.is_multiple_of(2) { "64" } else { "32" }.into(),
                    vendor: "测试".into(),
                    source: source.into(),
                })
            }
        };
        let start = std::time::Instant::now();
        for (path, source) in candidates() {
            probe(path, source).await.unwrap();
        }
        let serial = start.elapsed();

        let start = std::time::Instant::now();
        let found = probe_candidates(candidates(), probe).await.unwrap();
        let parallel = start.elapsed();
        assert_eq!(peak.load(Ordering::SeqCst), DISCOVERY_CONCURRENCY);
        assert_eq!(active.load(Ordering::SeqCst), 0);
        assert_eq!(
            found
                .iter()
                .map(|it| (it.major, it.path.as_str()))
                .collect::<Vec<_>>(),
            [(21, "4"), (17, "0")]
        );
        eprintln!(
            "10 个合成候选，串行 {} ms，有界并发 {} ms，峰值 {}",
            serial.as_millis(),
            parallel.as_millis(),
            peak.load(Ordering::SeqCst)
        );
    }

    #[tokio::test]
    async fn 强制发现后自动选择使用新结果且空集也能替换旧值() {
        let cache = DiscoveryCache::default();
        let scan = |major: u32| async move {
            Ok::<_, ()>(vec![JavaRuntime {
                path: "示例".into(),
                version: major.to_string(),
                major,
                arch: "64".into(),
                vendor: "测试".into(),
                source: "path".into(),
            }])
        };
        assert_eq!(
            cached_discovery(&cache, false, scan(17)).await.unwrap()[0].major,
            17
        );
        assert_eq!(
            cached_discovery(&cache, true, scan(25)).await.unwrap()[0].major,
            25
        );
        let refuse_scan = || async { Err::<Vec<JavaRuntime>, _>("不应再次执行") };
        let current = cached_discovery(&cache, false, refuse_scan())
            .await
            .unwrap();
        assert_eq!(pick_for(25, &current).unwrap().major, 25);
        assert!(
            cached_discovery(&cache, true, async { Ok::<_, ()>(Vec::new()) })
                .await
                .unwrap()
                .is_empty()
        );
        assert!(
            cached_discovery(&cache, false, refuse_scan())
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    #[ignore = "仅供版本检测超时测试启动隔离进程"]
    fn 慢速版本检测夹具() {
        if std::env::var_os("MODTRIAGE_TEST_SLOW_JAVA").is_some() {
            std::thread::sleep(Duration::from_secs(4));
        }
    }

    #[tokio::test]
    async fn 慢速版本检测实际超时且提示不是无效判断() {
        let mut command = proc::hidden_tokio(std::env::current_exe().unwrap());
        command
            .args(["--exact", "java::tests::慢速版本检测夹具", "--ignored"])
            .env("MODTRIAGE_TEST_SLOW_JAVA", "1");
        let error = run_version_command(&mut command, Duration::from_millis(120))
            .await
            .unwrap_err();
        assert!(matches!(error, JavaProbeError::Timeout));
        let message = error.user_message(Path::new("慢速Java"));
        assert!(message.contains("超时"));
        assert!(message.contains("不能用于判断"));
    }

    #[tokio::test]
    async fn 启动失败无效退出和输出读取错误各有独立分类() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("不存在的 Java");
        let mut nonexistent = proc::hidden_tokio(&missing);
        assert!(matches!(
            run_version_command(&mut nonexistent, PROBE_LIMIT).await,
            Err(JavaProbeError::Spawn(_))
        ));

        let mut invalid = proc::hidden_tokio(std::env::current_exe().unwrap());
        invalid.arg("--modtriage-invalid-version-probe-option");
        assert!(matches!(
            run_version_command(&mut invalid, PROBE_LIMIT).await,
            Err(JavaProbeError::Invalid)
        ));

        struct BrokenReader;
        impl AsyncRead for BrokenReader {
            fn poll_read(
                self: std::pin::Pin<&mut Self>,
                _cx: &mut std::task::Context<'_>,
                _buf: &mut tokio::io::ReadBuf<'_>,
            ) -> std::task::Poll<std::io::Result<()>> {
                std::task::Poll::Ready(Err(std::io::Error::other("合成输出读取故障")))
            }
        }
        assert!(matches!(
            read_version_stream(BrokenReader).await,
            Err(JavaProbeError::Read(_))
        ));
        assert!(matches!(
            read_version_stream(tokio::io::repeat(0)).await,
            Err(JavaProbeError::OutputLimit)
        ));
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

    #[tokio::test]
    async fn 不存在的路径返回明确的文件读取错误() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("不存在的 Java");
        let error = inspect(&missing, "manual").await.unwrap_err();
        assert!(
            matches!(error, JavaProbeError::Metadata(error) if error.kind() == std::io::ErrorKind::NotFound)
        );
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
