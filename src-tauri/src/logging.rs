//! 日志与崩溃兜底。
//!
//! ## 为什么这个模块存在
//!
//! release 构建同时开了 `panic = "abort"`（不可捕获）、`strip = true`（无符号表）
//! 与 `windows_subsystem = "windows"`（没有控制台）。三者叠加的后果是：
//! 程序崩溃时用户看到的是「窗口没了」，开发者拿到的是「零线索」——
//! 连哪一行、哪个线程崩的都无从得知。
//!
//! **日志是唯一的入口。** 所以这里做两件事：
//!
//! 1. **`tracing` 双文件输出**：一份人类可读（`modtriage.log`，沿用既有格式，
//!    用户直接发给人看），一份 JSONL（`modtriage.jsonl`，每行一个 JSON 对象，
//!    便于用脚本过滤、按字段统计、贴给自动化工具分析）。
//! 2. **自定义 panic hook**：把 payload、位置、线程名写进日志并**强制 flush**。
//!    `panic = "abort"` 下 hook 仍然会执行（abort 发生在 hook 之后），
//!    但不要指望 unwind 之后的任何清理代码——所以 flush 必须在 hook 里做完。
//!
//! ## 为什么不用 `tracing-appender`
//!
//! 它带一整套滚动/清理/后台线程逻辑，而这里只需要「追加写两个文件」。
//! 多一个依赖换来的复杂度不划算，且它的非阻塞写入在 `abort` 时可能丢掉
//! 最后几条——而「最后几条」恰恰是崩溃现场最需要的。

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use tracing_subscriber::EnvFilter;

/// 人类可读日志的文件名。用户排障时看的就是这个。
pub const HUMAN_LOG: &str = "modtriage.log";

/// JSONL 日志的文件名。每行一个 JSON 对象。
pub const JSONL_LOG: &str = "modtriage.jsonl";

/// 单个日志文件超过该大小时，下次启动转入 `.1` 历史文件。
const MAX_LOG_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Debug, Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FrontendErrorSource {
    WindowError,
    UnhandledRejection,
    RootBoundary,
    WorkspaceBoundary,
}

#[derive(Debug, Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FrontendErrorKind {
    TypeError,
    ReferenceError,
    RangeError,
    SyntaxError,
    Error,
    Unknown,
}

#[derive(Debug, Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FrontendErrorContext {
    Startup,
    Root,
    Classification,
    Generation,
    Settings,
}

const FRONTEND_ERROR_PERIOD: Duration = Duration::from_secs(30);
const FRONTEND_ERROR_LIMIT: u8 = 8;

#[derive(Default)]
struct FrontendErrorGate {
    window: Option<Instant>,
    admitted: u8,
    writing: bool,
}

impl FrontendErrorGate {
    fn admit(&mut self, now: Instant) -> bool {
        if self.writing {
            return false;
        }
        if self
            .window
            .is_none_or(|since| now.saturating_duration_since(since) >= FRONTEND_ERROR_PERIOD)
        {
            self.window = Some(now);
            self.admitted = 0;
        }
        if self.admitted >= FRONTEND_ERROR_LIMIT {
            return false;
        }
        self.admitted += 1;
        self.writing = true;
        true
    }
}

static FRONTEND_ERROR_GATE: Mutex<FrontendErrorGate> = Mutex::new(FrontendErrorGate {
    window: None,
    admitted: 0,
    writing: false,
});

pub(crate) struct FrontendErrorPermit;

pub(crate) fn reserve_frontend_error() -> Option<FrontendErrorPermit> {
    let mut gate = FRONTEND_ERROR_GATE.lock().ok()?;
    if !gate.admit(Instant::now()) {
        return None;
    }
    Some(FrontendErrorPermit)
}

impl FrontendErrorPermit {
    pub(crate) fn record(
        self,
        source: FrontendErrorSource,
        kind: FrontendErrorKind,
        context: Option<FrontendErrorContext>,
    ) {
        // 两个持久日志均走现有 tracing 输出，不回发 WebView 事件。
        tracing::error!(
            ?source,
            ?kind,
            ?context,
            backend_ms_since_start = crate::startup_ms(),
            frontend_ready =
                crate::FRONTEND_READY_SEQ.load(std::sync::atomic::Ordering::Relaxed) > 0,
            "界面未处理错误"
        );
        drop(self);
    }
}

impl Drop for FrontendErrorPermit {
    fn drop(&mut self) {
        if let Ok(mut gate) = FRONTEND_ERROR_GATE.lock() {
            gate.writing = false;
        }
    }
}

/// 一个「追加写文件」的 writer，供 `tracing` 的 fmt 层使用。
///
/// `MakeWriter` 要求每次 `write` 返回一个 `io::Write`；这里直接借用内部
/// `File` 的实现，靠 `Mutex` 串行化（一次只有一条日志在写，竞争极低）。
///
/// **为什么自己写而不是用 `tracing_appender::rolling`**：见模块头注释。
#[derive(Clone, Default)]
pub(crate) struct RuntimeLogWarning(Arc<OnceLock<String>>);

impl RuntimeLogWarning {
    pub(crate) fn current(&self) -> Option<String> {
        self.0.get().cloned()
    }

    fn observe<T>(&self, stream: &str, result: std::io::Result<T>) -> std::io::Result<T> {
        if let Err(error) = &result {
            self.0.get_or_init(|| {
                format!(
                    "{stream} 运行中写入失败，日志可能不完整。请检查磁盘空间和目录权限：{error}"
                )
            });
        }
        result
    }
}

pub struct FileWriter {
    file: Mutex<std::fs::File>,
    stream: &'static str,
    warning: RuntimeLogWarning,
}

impl FileWriter {
    /// 打开（或创建）一个追加写的日志文件。
    ///
    /// 返回原始 I/O 错误供调用方记录；日志写不进去不该妨碍用户用软件。
    #[cfg(test)]
    fn open(path: &Path) -> std::io::Result<Self> {
        Self::open_with_warning(path, "测试日志", RuntimeLogWarning::default())
    }

    fn open_with_warning(
        path: &Path,
        stream: &'static str,
        warning: RuntimeLogWarning,
    ) -> std::io::Result<Self> {
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)?;
        Ok(Self {
            file: Mutex::new(file),
            stream,
            warning,
        })
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for FileWriter {
    type Writer = FileWriterGuard<'a>;

    fn make_writer(&'a self) -> Self::Writer {
        FileWriterGuard(self)
    }
}

/// 单次写入的句柄。`drop` 时**显式 flush**。
///
/// flush 是必要的：`BufWriter` 之类会攒着，而崩溃现场的日志如果还留在
/// 用户态缓冲区里就等于没写。这里底层是裸 `File`（无缓冲），
/// flush 本身几乎零成本，但它保证了「写完就真的落到内核」。
pub struct FileWriterGuard<'a>(&'a FileWriter);

impl std::io::Write for FileWriterGuard<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let result = self
            .0
            .file
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .write(buf)
            .and_then(|written| {
                if written == 0 && !buf.is_empty() {
                    Err(std::io::Error::from(std::io::ErrorKind::WriteZero))
                } else {
                    Ok(written)
                }
            });
        self.0.warning.observe(self.0.stream, result)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        let result = self
            .0
            .file
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .flush();
        self.0.warning.observe(self.0.stream, result)
    }
}

/// 日志初始化结果。
///
/// 返回它而不是 `()`，是为了让调用方能记一条「日志落在哪、哪一层没起来」——
/// 日志系统自己的问题也必须能被看见，否则「为什么没有日志」会变成新的盲区。
pub struct LogGuard {
    /// 日志目录
    pub dir: PathBuf,
    /// 人类可读日志是否成功打开
    pub human_ok: bool,
    /// JSONL 日志是否成功打开
    pub jsonl_ok: bool,
    /// 成功写出的备用故障说明文件；写出失败时为空。
    pub fallback_note_path: Option<PathBuf>,
    /// 本次日志故障原因与可用的备用说明位置，供界面展示。
    pub failure_message: Option<String>,
    pub(crate) runtime_warning: RuntimeLogWarning,
}

fn prepare_log_files(data_dir: &Path) -> (LogGuard, Option<FileWriter>, Option<FileWriter>) {
    let log_dir = data_dir.join("logs");
    let directory_error = std::fs::create_dir_all(&log_dir).err();
    let human_path = log_dir.join(HUMAN_LOG);
    let jsonl_path = log_dir.join(JSONL_LOG);
    rotate_log_if_needed(&human_path);
    rotate_log_if_needed(&jsonl_path);
    let runtime_warning = RuntimeLogWarning::default();
    let human = FileWriter::open_with_warning(&human_path, "人类可读日志", runtime_warning.clone());
    let jsonl = FileWriter::open_with_warning(&jsonl_path, "结构化日志", runtime_warning.clone());
    let human_error = human.as_ref().err().map(ToString::to_string);
    let jsonl_error = jsonl.as_ref().err().map(ToString::to_string);
    let mut guard = LogGuard {
        dir: log_dir,
        human_ok: human.is_ok(),
        jsonl_ok: jsonl.is_ok(),
        fallback_note_path: None,
        failure_message: None,
        runtime_warning,
    };
    if !guard.human_ok || !guard.jsonl_ok {
        let note = format!(
            "本次运行日志写入失败，排障记录可能不完整。\n日志目录：{}\n目录错误：{}\n人类可读日志：{}\n打开成功：{}\n错误：{}\nJSONL 日志：{}\n打开成功：{}\n错误：{}\n",
            guard.dir.display(),
            directory_error
                .as_ref()
                .map_or_else(|| "无".into(), ToString::to_string),
            human_path.display(),
            guard.human_ok,
            human_error.as_deref().unwrap_or("无"),
            jsonl_path.display(),
            guard.jsonl_ok,
            jsonl_error.as_deref().unwrap_or("无")
        );
        let note_path = data_dir.join("logs-unavailable.txt");
        let mut failure = note;
        match std::fs::write(&note_path, &failure) {
            Ok(()) => guard.fallback_note_path = Some(note_path),
            Err(error) => failure.push_str(&format!(
                "备用说明写入失败：{}（{error}）\n",
                note_path.display()
            )),
        }
        if let Some(path) = &guard.fallback_note_path {
            failure.push_str(&format!("故障详情已保存：{}", path.display()));
        }
        guard.failure_message = Some(failure);
    }
    (guard, human.ok(), jsonl.ok())
}

/// 启动时按大小轮转当前日志，只保留一份历史。
///
/// 轮转失败不影响启动：继续追加写旧文件，至少不丢日志。
fn rotate_log_if_needed(path: &Path) {
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return;
    };
    if !metadata.is_file() || metadata.len() <= MAX_LOG_BYTES {
        return;
    }
    let history = rotated_log_path(path);
    let _ = std::fs::remove_file(&history);
    let _ = std::fs::rename(path, history);
}

fn rotated_log_path(path: &Path) -> PathBuf {
    let file_name = path.file_name().map_or_else(
        || "modtriage.log".to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    path.with_file_name(format!("{file_name}.1"))
}

/// 初始化日志：控制台 + 人类可读文件 + JSONL 文件。
///
/// **必须在 Tauri 启动之前调用**（见 `run()` 的注释），因为启动早期的
/// panic 与 setup 阶段的耗时打点都要能被记录下来。
///
/// 重复调用是安全的：`try_init` 失败会被忽略（说明已经初始化过），
/// 但文件仍会打开——测试里多次调用 `run()` 的场景不该 panic。
pub fn init(data_dir: &Path) -> LogGuard {
    let (guard, human_writer, jsonl_writer) = prepare_log_files(data_dir);

    // 默认只输出 info 以上，避免把依赖库的噪音刷满控制台。
    // 需要排障时设环境变量 `MODTRIAGE_LOG=debug`。
    let filter = EnvFilter::try_from_env("MODTRIAGE_LOG")
        .unwrap_or_else(|_| EnvFilter::new("info,modtriage=debug"));

    use tracing_subscriber::prelude::*;

    let stdout_layer = tracing_subscriber::fmt::layer()
        .with_writer(std::io::stdout)
        .with_target(false);

    let human_layer = human_writer.map(|w| {
        tracing_subscriber::fmt::layer()
            .with_writer(w)
            .with_ansi(false)
            .with_target(false)
    });

    // JSONL 层：`json()` 把每条事件渲染成一个单行 JSON 对象。
    //
    // 三个开关都是为了「便于机器处理」：
    // - `flatten_event(true)`：把 `message` / 各字段摊平到顶层，
    //   而不是塞进一个 `fields` 子对象——这样 `jq '.message'` 直接可用；
    // - `with_current_span(false)`：不输出 span 结构（本项目几乎不用 span）；
    // - `with_span_list(false)`：同上，避免每行都带一个空数组。
    //
    // ⚠ 需要 `tracing-subscriber` 的 `json` feature（见 Cargo.toml）。
    let jsonl_layer = jsonl_writer.map(|w| {
        tracing_subscriber::fmt::layer()
            .json()
            .flatten_event(true)
            .with_current_span(false)
            .with_span_list(false)
            .with_ansi(false)
            .with_writer(w)
    });

    let registry = tracing_subscriber::registry()
        .with(filter)
        .with(stdout_layer)
        .with(human_layer)
        .with(jsonl_layer);

    // 失败（已经初始化过）不是错误，忽略即可。
    let _ = registry.try_init();

    guard
}

/// 安装自定义 panic hook：把崩溃现场写进日志并**立刻 flush**。
///
/// ## 为什么必须在 hook 里 flush
///
/// release 是 `panic = "abort"`。abort 会在 hook 返回后立刻终止进程，
/// 没有任何 unwind、没有 `Drop`、没有 atexit。此刻若还有日志留在用户态
/// 缓冲区里，它会跟着进程一起消失——而崩溃前的最后几条恰恰最值钱。
///
/// ## 记什么
///
/// | 项 | 为什么需要 |
/// |---|---|
/// | payload | 是 panic 的消息本身，最直接的线索 |
/// | location | 文件:行:列，没有它就只能靠猜 |
/// | thread | 崩溃发生在哪个线程——主线程与 tokio worker 的处置完全不同 |
/// | 时间戳 | 与其它日志对齐，判断「崩之前最后发生了什么」 |
///
/// `strip = true` 意味着 release 版的 backtrace 只有地址没有符号，
/// 所以这里**不强求** backtrace：`RUST_BACKTRACE=1` 时它才有意义，
/// 平时输出一堆地址反而干扰阅读。但仍然把它附在最后，
/// 因为配上符号服务器或同版本 debug 构建时它是有用的。
pub fn install_panic_hook() {
    // 记住原来的 hook：我们只负责**追加**记录，最终仍交给默认实现，
    // 这样 debug 构建下控制台的 panic 输出（含彩色 backtrace）保持原样。
    let previous = std::panic::take_hook();

    std::panic::set_hook(Box::new(move |info| {
        let payload = info.payload();
        let message = payload
            .downcast_ref::<&str>()
            .copied()
            .map(std::string::ToString::to_string)
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "（panic 内容不是字符串）".to_string());

        let location = info.location().map_or_else(
            || "（位置未知）".to_string(),
            |l| format!("{}:{}:{}", l.file(), l.line(), l.column()),
        );

        let thread = std::thread::current();
        let thread_name = thread.name().unwrap_or("（未命名线程）").to_string();

        // 用 `tracing::error!` 而不是直接写文件：这样崩溃记录会同时进
        // 人类可读层、JSONL 层与控制台，三处都能看到，不用分别写三遍。
        //
        // ⚠ 但 tracing 本身也可能没初始化（例如在 `init` 之前就崩了）。
        // 那种情况下 `tracing::error!` 是空操作，所以**额外**直接写一次文件，
        // 保证「启动期崩溃」也留得下痕迹。
        tracing::error!(
            panic.message = %message,
            panic.location = %location,
            panic.thread = %thread_name,
            "程序发生 panic，即将终止"
        );

        append_crash_note(&message, &location, &thread_name);

        // 交给原来的 hook：debug 构建下仍能看到标准输出与 backtrace。
        previous(info);
    }));
}

/// 直接把崩溃记录追加到人类可读日志，并 flush。
///
/// 这是 `tracing` 之外的**兜底通道**：`init` 之前的 panic（例如数据目录
/// 推导失败、日志文件打不开）走 tracing 会完全静默，而那种崩溃恰恰
/// 是最难排查的一类——程序连窗口都没出来就没了。
///
/// 路径从环境变量拿：hook 是全局的、没有上下文参数，而数据目录在
/// `run()` 里才确定。这里用一个进程级 `OnceLock` 传递，避免为它引入
/// 全局可变状态。
fn append_crash_note(message: &str, location: &str, thread: &str) {
    let Some(path) = crash_log_path() else {
        return;
    };

    let stamp = triage_config::now_iso8601();
    let line =
        format!("{stamp} ERROR 崩溃记录：message={message} location={location} thread={thread}\n");

    // 用 `OpenOptions::append` 而不是复用 `FileWriter`：崩溃路径上要尽量少依赖
    // 其它状态（tracing 的全局 registry 可能正处于半初始化状态）。
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = f.write_all(line.as_bytes());
        // **这一步是关键**：abort 会紧接着发生，不 flush 就等于没写。
        let _ = f.flush();
    }
}

/// 崩溃兜底日志的路径。
///
/// 用 `OnceLock` 存而不是每次重算：hook 里没有上下文，而路径推导
/// （`app_data_dir`）需要 `AppHandle`。`run()` 在拿到目录后立刻写入。
static CRASH_LOG: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// 登记崩溃兜底日志的路径。由 `run()` 在确定数据目录后调用。
///
/// 重复调用只有第一次生效（`OnceLock` 语义），这是刻意的：
/// 崩溃日志的落点必须稳定，否则「上一次崩溃写哪儿了」会变得不可预测。
pub fn set_crash_log_path(path: PathBuf) {
    let _ = CRASH_LOG.set(path);
}

fn crash_log_path() -> Option<PathBuf> {
    CRASH_LOG.get().cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 界面上报一次只写一条且固定时间窗口限频() {
        let mut gate = FrontendErrorGate::default();
        let now = Instant::now();
        for _ in 0..FRONTEND_ERROR_LIMIT {
            assert!(gate.admit(now));
            assert!(!gate.admit(now + FRONTEND_ERROR_PERIOD));
            gate.writing = false;
        }
        let before_boundary = (now + FRONTEND_ERROR_PERIOD)
            .checked_sub(Duration::from_millis(1))
            .unwrap();
        assert!(!gate.admit(before_boundary));
        assert!(gate.admit(now + FRONTEND_ERROR_PERIOD));
    }

    #[test]
    fn 界面错误只接受固定分类并写入两类持久日志() {
        use tracing_subscriber::prelude::*;

        assert!(serde_json::from_str::<FrontendErrorSource>(r#""unhandled_rejection""#).is_ok());
        assert!(serde_json::from_str::<FrontendErrorSource>(r#""任意事件""#).is_err());
        assert!(serde_json::from_str::<FrontendErrorKind>(r#""type_error""#).is_ok());
        assert!(serde_json::from_str::<FrontendErrorKind>(r#""任意错误消息""#).is_err());
        assert!(serde_json::from_str::<FrontendErrorContext>(r#""settings""#).is_ok());
        assert!(serde_json::from_str::<FrontendErrorContext>(r#""file:///local""#).is_err());

        let root = tempfile::tempdir().unwrap();
        let (logs, human, jsonl) = prepare_log_files(root.path());
        let subscriber = tracing_subscriber::registry()
            .with(
                tracing_subscriber::fmt::layer()
                    .with_ansi(false)
                    .with_writer(human.unwrap()),
            )
            .with(
                tracing_subscriber::fmt::layer()
                    .json()
                    .flatten_event(true)
                    .with_writer(jsonl.unwrap()),
            );
        tracing::subscriber::with_default(subscriber, || {
            let permit = reserve_frontend_error().unwrap();
            assert!(reserve_frontend_error().is_none());
            permit.record(
                FrontendErrorSource::UnhandledRejection,
                FrontendErrorKind::TypeError,
                Some(FrontendErrorContext::Settings),
            );
        });
        let text = std::fs::read_to_string(logs.dir.join(HUMAN_LOG)).unwrap();
        assert!(text.contains("界面未处理错误"));
        let text = std::fs::read_to_string(logs.dir.join(JSONL_LOG)).unwrap();
        let event: serde_json::Value = serde_json::from_str(text.trim()).unwrap();
        assert_eq!(event["source"], "UnhandledRejection");
        assert_eq!(event["kind"], "TypeError");
        assert_eq!(event["context"], "Some(Settings)");
        assert!(event["frontend_ready"].is_boolean());
        assert!(event["backend_ms_since_start"].is_u64());
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("modtriage_log_{}_{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn 运行期文件拒绝写入后独立保留首条警告() {
        let temp = tempfile::NamedTempFile::new().unwrap();
        let warning = RuntimeLogWarning::default();
        let writer = FileWriter {
            file: Mutex::new(std::fs::File::open(temp.path()).unwrap()),
            stream: "首个日志流",
            warning: warning.clone(),
        };
        assert!(warning.current().is_none());
        assert!(FileWriterGuard(&writer).write_all(b"test").is_err());
        let first = warning.current().unwrap();
        assert!(first.contains("首个日志流"));
        let _ = warning.observe::<()>("另一个日志流", Err(std::io::Error::other("故障")));
        assert_eq!(warning.current().as_deref(), Some(first.as_str()));
    }

    /// 文件 writer 能追加写，且 `drop` 之后内容仍在盘上（说明真的 flush 了）。
    #[test]
    fn 文件_writer_写入后落盘() {
        let dir = temp_dir("writer");
        let path = dir.join("a.log");

        {
            let writer = FileWriter::open(&path).expect("应当能打开");
            let mut guard = tracing_subscriber::fmt::MakeWriter::make_writer(&writer);
            guard.write_all("第一行\n".as_bytes()).unwrap();
            guard.flush().unwrap();
        }

        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("第一行"));

        // 再开一次应当是**追加**而不是截断
        {
            let writer = FileWriter::open(&path).expect("应当能打开");
            let mut guard = tracing_subscriber::fmt::MakeWriter::make_writer(&writer);
            guard.write_all("第二行\n".as_bytes()).unwrap();
        }
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("第一行"), "追加写不该覆盖已有内容");
        assert!(text.contains("第二行"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 目录不存在时返回原始错误而不是 panic。
    #[test]
    fn 打不开文件时返回原始错误() {
        // 用一个必然无法当作目录的路径（把文件当目录用）
        let dir = temp_dir("blocked");
        let blocker = dir.join("file");
        std::fs::write(&blocker, b"x").unwrap();

        assert!(
            FileWriter::open(&blocker.join("a.log")).is_err(),
            "父路径是文件时应当打不开，而不是 panic"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 初始化会建出两个文件，且名字就是约定好的那两个。
    ///
    /// 这两个文件名是**对外契约**：用户排障时被告知去看 `modtriage.log`，
    /// 自动化脚本读的是 `modtriage.jsonl`。改名等于让所有既有说明失效。
    #[test]
    fn 初始化建出人类可读与_jsonl_两个文件() {
        let dir = temp_dir("init");
        let guard = init(&dir);

        assert!(guard.human_ok, "人类可读日志应当能打开");
        assert!(guard.jsonl_ok, "JSONL 日志应当能打开");
        assert_eq!(guard.dir, dir.join("logs"));

        assert!(
            dir.join("logs").join(HUMAN_LOG).is_file(),
            "应当建出 {HUMAN_LOG}"
        );
        assert!(
            dir.join("logs").join(JSONL_LOG).is_file(),
            "应当建出 {JSONL_LOG}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 日志目录是文件时写出备用说明并公开定位路径() {
        let dir = temp_dir("directory_blocked");
        std::fs::write(dir.join("logs"), b"blocked").unwrap();
        let (guard, human, jsonl) = prepare_log_files(&dir);
        assert!(!guard.human_ok && !guard.jsonl_ok);
        assert!(human.is_none() && jsonl.is_none());
        let path = guard.fallback_note_path.as_ref().expect("应有备用说明");
        assert_eq!(path, &dir.join("logs-unavailable.txt"));
        let note = std::fs::read_to_string(path).unwrap();
        assert!(note.contains("打开成功：false"));
        assert!(note.contains(&dir.join("logs").join(HUMAN_LOG).display().to_string()));
        assert!(note.contains(&dir.join("logs").join(JSONL_LOG).display().to_string()));
        assert!(!note.contains("目录错误：无"));
        assert!(
            guard
                .failure_message
                .as_ref()
                .unwrap()
                .contains(&path.display().to_string())
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 单个日志打不开仍保留另一个并报告故障() {
        let dir = temp_dir("one_blocked");
        std::fs::create_dir_all(dir.join("logs").join(HUMAN_LOG)).unwrap();
        let (guard, human, jsonl) = prepare_log_files(&dir);
        assert!(!guard.human_ok && guard.jsonl_ok);
        assert!(human.is_none() && jsonl.is_some());
        assert!(guard.fallback_note_path.is_some());
        assert!(guard.failure_message.is_some());
        drop(jsonl);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 备用说明写入失败仍向界面公开原因() {
        let dir = temp_dir("fallback_blocked");
        std::fs::write(dir.join("logs"), b"blocked").unwrap();
        std::fs::create_dir_all(dir.join("logs-unavailable.txt")).unwrap();
        let (guard, _, _) = prepare_log_files(&dir);
        assert!(guard.fallback_note_path.is_none());
        let message = guard.failure_message.unwrap();
        assert!(message.contains("备用说明写入失败"));
        assert!(message.contains("logs-unavailable.txt"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 常量名与文件名一致，避免两处各写一份字符串。
    #[test]
    fn 文件名常量符合约定() {
        assert_eq!(HUMAN_LOG, "modtriage.log");
        assert_eq!(JSONL_LOG, "modtriage.jsonl");
    }

    #[test]
    fn 日志超过阈值后启动会轮转并保留一份历史() {
        let dir = temp_dir("rotate");
        let logs = dir.join("logs");
        std::fs::create_dir_all(&logs).unwrap();
        let human = logs.join(HUMAN_LOG);
        let jsonl = logs.join(JSONL_LOG);
        std::fs::write(&human, vec![b'a'; MAX_LOG_BYTES as usize + 1]).unwrap();
        std::fs::write(&jsonl, b"old-jsonl").unwrap();

        let (guard, human_writer, jsonl_writer) = prepare_log_files(&dir);
        assert!(guard.human_ok && guard.jsonl_ok);
        assert!(human_writer.is_some() && jsonl_writer.is_some());
        let history = human.with_file_name(format!("{HUMAN_LOG}.1"));
        assert!(history.is_file(), "超过阈值的主日志应转入 .1");
        assert_eq!(
            std::fs::metadata(&history).unwrap().len(),
            MAX_LOG_BYTES + 1
        );
        assert_eq!(std::fs::metadata(&human).unwrap().len(), 0);
        assert_eq!(
            std::fs::read(&jsonl).unwrap(),
            b"old-jsonl",
            "未超过阈值的日志继续追加，不应被轮转"
        );
        drop((human_writer, jsonl_writer));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
