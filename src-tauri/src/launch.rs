//! 启动服务端，并判断它「到底起没起来」。
//!
//! 目录结构对了、`eula.txt` 写了、`server.properties` 生成了，都不等于能开服。
//! 模组之间打架、前置没装、Java 版本不对，这些问题只有真的跑一次、读它自己的
//! 输出才会暴露。这个模块就干这件事，供上层 async 命令调用。
//!
//! 四条硬约束，每条都对应一个真会翻车的地方：
//!
//! 1. **不经过 cmd。** 参数全部通过数组交给 `Command`，不拼 shell 字符串。
//!    用户目录里常见空格、中文、`&`、全角括号，走 shell 会被拆成别的意思。
//!    Windows 上另加 `CREATE_NO_WINDOW`，否则每次验证都弹一个黑窗口滚屏。
//! 2. **不阻塞运行时。** 读输出用 tokio 的异步行读取，进程状态用 `try_wait`
//!    轮询，写日志走 tokio 的文件句柄。不起 std 线程，也不做阻塞读。
//! 3. **日志有上限。** 服务端进入报错循环能在几秒里刷出几十 MB。到上限就停止
//!    追加，但**仍然继续读**——不写盘不等于不再观察，判定还要靠后面的行。
//! 4. **验证沿用正式监听。** 使用正式 `server.properties` 的监听地址和端口，不强制本机回环。
//!    实际可达范围取决于监听配置、防火墙、网络和第三方模组。
//!
//! 判定原则是**宁可报失败，不可假报成功**：没看到完成标志就不算起来；进程
//! 提前退出时把退出码和日志路径一起交出去，而不是猜。

use sha2::{Digest, Sha256};
use std::ffi::OsString;
use std::fmt::Write as _;
use std::io::{self, Read, Seek};
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin};
use tokio::sync::{Mutex, mpsc};

pub(crate) use crate::diagnostic_names::RECOVERY_NAME;
use crate::diagnostic_names::{
    EULA_NAME, JVM_ARGS_NAME, OBSERVATION_NAME, SERVER_PROPERTIES_NAME, VALIDATION_LOG_NAME,
    VARIABLES_NAME,
};
use crate::installer::RuntimeLaunch;
use crate::scan_files::ScanDirectory;

static ATTEMPT_SEQ: AtomicU64 = AtomicU64::new(0);

/// 本轮验证的用途，不代表增加启动次数。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum LaunchPhase {
    Configuration,
    Verification,
}

/// 本轮尝试在启动前或进程结束时的结构化结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum TerminationReason {
    Ready,
    ConfigurationGenerated,
    ExitedBeforeReady,
    AbnormalExit,
    TimedOut,
    ForcedStop,
    Cancelled,
    InfrastructureError,
}

/// 日志文件最大字节数。
///
/// 到上限就停止追加，但读流不中断：判定要靠日志行，磁盘不能被日志吃掉。
const LOG_LIMIT_BYTES: u64 = 8 * 1024 * 1024;

/// 单行上限。有的模组会把整段 NBT、整个异常栈甚至 base64 打成一行。
const LINE_LIMIT_BYTES: usize = 8 * 1024;

/// 状态检查间隔。取消与超时的响应精度由它决定。
const POLL_INTERVAL: Duration = Duration::from_millis(250);

/// 等完成标志的上限。大整合包首次启动要初始化上万条注册项，五分钟是常见量级。
const READY_TIMEOUT: Duration = Duration::from_mins(5);

/// 等 `eula.txt` / `server.properties` 的上限。这两个文件在启动早期就会写出来。
const FIRST_RUN_TIMEOUT: Duration = Duration::from_mins(2);

/// 发出 `stop` 后等它自己关服的上限。存档落盘慢的整合包会吃满这三十秒。
const STOP_GRACE: Duration = Duration::from_secs(30);

/// 回收已结束进程的上限。正常只要几毫秒，但不留一个会无限等待的出口。
const REAP_TIMEOUT: Duration = Duration::from_secs(10);

/// 收尾时等日志尾巴落盘的上限。
const DRAIN_GRACE: Duration = Duration::from_secs(2);

/// 发过 `stop` 之后仍不退出时，再补发几次 `stop` 的总耐心。
///
/// `STOP_GRACE` 之后不立刻强杀：大整合包首次生成世界时关服很慢，
/// 而强杀会丢掉还没落盘的区块。多给两轮，每轮之间再发一次 `stop`。
const STOP_RETRY_ROUNDS: usize = 2;

/// 日志行在任务之间传递的缓冲深度。
///
/// 队列满时读取会慢下来，背压一路传到子进程的管道：宁可让服务端等一等，
/// 也不能把日志堆进内存——那恰好发生在它刷屏报错的时候。
const CHANNEL_CAPACITY: usize = 256;

/* ───────────────────────── 公开接口 ───────────────────────── */

/// 一次启动验证的观察结果。
///
/// 三个布尔量如实反映「看到了什么」，不做「应该起来了」的推断。上层据此决定
/// 能不能打包交给用户；这里误报成功，用户拿到手的就是一个开不起来的服务端。
#[derive(Debug, Clone, serde::Serialize)]
pub struct LaunchOutcome {
    /// 本轮独立标识，同时用于日志和观察记录文件名。
    pub attempt_id: String,
    pub phase: LaunchPhase,
    pub duration_ms: u64,
    /// 系统没有提供退出码时为 None，不以零代替。
    pub exit_code: Option<i32>,
    pub termination_reason: TerminationReason,
    /// 包含单行、总大小或读流收尾超时导致的截断。
    pub log_truncated: bool,
    /// 由本轮输出流计算，不信任事后被替换的同名日志。
    pub log_sha256: String,
    pub observation_path: String,
    /// 日志里出现过完成标志
    pub reached_done: bool,
    /// 本次运行结束时，输出目录下存在 eula.txt
    pub eula_generated: bool,
    /// 本次运行结束时，输出目录下存在 server.properties
    pub properties_generated: bool,
    /// 是否因为多次 `stop` 无效而强制结束了进程。
    ///
    /// 为 true 时，输出目录里可能有尚未落盘的世界数据。上层应当把它
    /// 写进构建警告里，而不是当成一次干净的验证。
    pub forced_stop: bool,
    /// 完整启停日志；没有可用的游戏输出时为空。
    pub log_path: String,
    /// 服务端业务失败（未就绪退出、超时或无法正常关停）；取消和基础设施错误仍返回 Err。
    pub failure: Option<String>,
}

/// 启动取消与基础设施失败分开传递，中文详情仅用于展示。
#[derive(Debug, thiserror::Error)]
pub enum LaunchError {
    #[error("{0}")]
    Cancelled(String),
    #[error("{0}")]
    Failed(String),
    #[error("{detail}")]
    Observed {
        detail: String,
        cancelled: bool,
        observation: Box<LaunchOutcome>,
    },
}

impl LaunchError {
    pub fn is_cancelled(&self) -> bool {
        matches!(
            self,
            Self::Cancelled(_)
                | Self::Observed {
                    cancelled: true,
                    ..
                }
        )
    }
}

impl From<String> for LaunchError {
    fn from(detail: String) -> Self {
        Self::Failed(detail)
    }
}

/// 启动一次服务端，直到出现完成标志或进程结束。
///
/// `wait_for_done = true`：等到日志出现完成标志才算成功，随后发 `stop` 让它
/// 体面地关掉——存档要落盘，直接 kill 会留下没保存的世界。
/// `wait_for_done = false`：用于补齐默认配置；原先缺失的文件齐全后优雅关停。
/// 两文件均已预写时，必须等到真实就绪后再关停，不能把存在性当成本次启动成功。
/// 未就绪退出和超时返回带 failure 的观察结果；取消与基础设施错误返回 Err。
///
/// `cancel` 与 `progress` 都是同步回调：前者每 250 毫秒问一次，后者每条日志调
/// 一次。两个都不进后台线程，调用方可以放心传闭包。
/// 缺省预算用于生产；测试可缩短等待，但不替换进程监督与日志链路。
pub(crate) struct LaunchVerification<'a> {
    pub wait_for_done: bool,
    pub budget: Option<Duration>,
    pub expected_mods: &'a std::collections::BTreeMap<String, String>,
}

pub(crate) async fn run_once_with_budget(
    java: &Path,
    out_dir: &Path,
    launch: &RuntimeLaunch,
    cancel: &(dyn Fn() -> bool + Send + Sync),
    progress: &(dyn Fn(&str) + Send + Sync),
    verification: LaunchVerification<'_>,
) -> Result<LaunchOutcome, LaunchError> {
    let LaunchVerification {
        wait_for_done,
        budget,
        expected_mods,
    } = verification;
    if !out_dir.is_dir() {
        return Err(LaunchError::Failed(format!(
            "服务端目录不存在：{}。下一步：先完成前面的构建步骤，再重试验证。",
            out_dir.display()
        )));
    }

    let paths = RunPaths::new(out_dir);
    let started = Instant::now();
    let phase = if wait_for_done {
        LaunchPhase::Verification
    } else {
        LaunchPhase::Configuration
    };
    // 启动验证沿用正式 server.properties 与真实端口；只核验本轮模组身份，
    // 不临时改写监听设置，也不因模组的代理或端口接管而阻止启动。
    let verify_root = out_dir.to_path_buf();
    let expected_mods = expected_mods.clone();
    let stop = Arc::new(AtomicBool::new(false));
    let worker_stop = Arc::clone(&stop);
    let mut verification = tokio::task::spawn_blocking(move || {
        verify_expected_mods(&verify_root, &expected_mods, &|| {
            worker_stop.load(Ordering::Relaxed)
        })
    });
    let verification_result = loop {
        tokio::select! {
            result = &mut verification => break result,
            () = tokio::time::sleep(POLL_INTERVAL) => {
                if cancel() { stop.store(true, Ordering::Relaxed); }
            }
        }
    };
    let _verified_mods = match verification_result {
        _ if cancel() => {
            return Err(persist_early_failure(
                &paths,
                phase,
                started,
                LaunchError::Cancelled("已取消启动前的模组身份核验。".into()),
            )
            .await);
        }
        Ok(Ok(files)) => files,
        Ok(Err(error)) => {
            return Err(
                persist_early_failure(&paths, phase, started, error.to_string().into()).await,
            );
        }
        Err(error) => {
            return Err(persist_early_failure(
                &paths,
                phase,
                started,
                format!("核验本轮模组身份失败：{error}").into(),
            )
            .await);
        }
    };

    // 参数先算清楚。找不到 win_args.txt 这类问题应该在拉起进程之前就发现，
    // 否则用户看到的是「跑两秒就退出」，而真正原因是安装器没跑完。
    let mut args = match launch_args(out_dir, launch) {
        Ok(args) => args,
        Err(error) => return Err(persist_early_failure(&paths, phase, started, error.into()).await),
    };
    let loader_label = launch.loader().label();
    #[cfg(windows)]
    let native_args = {
        let temporary = match crate::scripts::native_argfile::prepare(java, out_dir).await {
            Ok(temporary) => temporary,
            Err(error) => {
                return Err(persist_early_failure(&paths, phase, started, error.into()).await);
            }
        };
        args[0] = temporary.argument();
        temporary
    };
    #[cfg(not(windows))]
    let _ = &mut args;
    let log_display = paths.log.display().to_string();

    let flags = Arc::new(ReadFlags::default());

    // 启动前先记下这两个文件是否已经存在。
    //
    // `wait_for_done = false`（首次启动）的完成判据是「跑完这次之后文件齐了」，
    // 但重复构建时 eula.txt / server.properties 在启动之前就已经由上层写好了，
    // 「两个文件都存在」这个判断在第一次轮询就成立，于是进程刚 spawn 就被 kill，
    // 首次启动这一步完全白跑——名义上要「让服务端自己生成一份完整配置」，
    // 实际一行日志都没读到，用户拿到的还是程序自己 render 的那六项。
    let eula_preexisting = paths.eula.is_file();
    let properties_preexisting = paths.properties.is_file();

    let mut cmd = crate::proc::hidden_tokio(java);
    cmd.args(&args)
        // 工作目录必须是输出目录：服务端按相对路径找 mods、config、eula.txt
        .current_dir(out_dir)
        // stdin 留着发 stop；stdout / stderr 都接管，否则输出喷到看不见的地方
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // 上层把 future 丢掉时（切页面、关窗口），别把 java 留成孤儿进程
        .kill_on_drop(true);

    tracing::info!(
        java = %java.display(),
        dir = %out_dir.display(),
        loader = loader_label,
        wait_for_done,
        "开始启动验证"
    );
    progress(&format!(
        "正在启动 {loader_label} 服务端…本轮使用正式监听地址和端口；实际可达范围取决于配置、防火墙、网络和模组。"
    ));
    let mut formal = match FormalProperties::capture(&paths.properties) {
        Ok(formal) => formal,
        Err(error) => {
            let message = format!("无法读取正式 server.properties：{error}");
            return Err(persist_early_failure(&paths, phase, started, message.into()).await);
        }
    };

    let sink = match LogSink::open(&paths.log).await {
        Ok(sink) => Arc::new(Mutex::new(sink)),
        Err(error) => {
            return Err(persist_early_failure(&paths, phase, started, error.into()).await);
        }
    };

    let mut child = match cmd.spawn() {
        Ok(child) => {
            formal.safe_to_restore = false;
            child
        }
        Err(error) => {
            let message = format!(
                "无法启动 Java（{}）：{error}。下一步：确认这个路径指向可用的 java.exe，且是 64 位版本。",
                java.display()
            );
            return Err(persist_early_failure(&paths, phase, started, message.into()).await);
        }
    };

    let mut stdin = child.stdin.take();
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        let mut message = "没能接管服务端的输出，无法判断是否启动成功。".to_owned();
        match kill_and_reap(&mut child).await {
            Ok(()) => formal.safe_to_restore = true,
            Err(error) => message.push_str(&format!("；{error}")),
        }
        if let Err(error) = formal.restore(false) {
            message.push_str(&format!("；恢复正式属性失败：{error}"));
        }
        return Err(persist_early_failure(&paths, phase, started, message.into()).await);
    };

    // 读流与判定拆成两件事：写盘要等磁盘，不能让它拖慢对完成标志的观察
    let (line_tx, mut rx) = mpsc::channel(CHANNEL_CAPACITY);
    let mut out_task = tokio::spawn(pump(stdout, sink.clone(), flags.clone(), line_tx.clone()));
    let mut err_task = tokio::spawn(pump(stderr, sink.clone(), flags.clone(), line_tx));

    let watch = Watch {
        wait_for_done,
        cancel,
        progress,
        eula: paths.eula.clone(),
        properties: paths.properties.clone(),
        // 这两个标志决定「首次启动」什么时候算跑完，见上面 spawn 前的说明
        eula_preexisting,
        properties_preexisting,
        log_display,
        budget,
    };

    let mut result = supervise(&mut child, &mut stdin, &mut rx, flags.as_ref(), &watch).await;

    // 读取任务始终由本轮持有；收尾超时后中止并等待，不留下继续写旧轮日志的任务。
    drop(rx);
    drop(stdin.take());
    let mut out_joined = false;
    let mut err_joined = false;
    let drained = tokio::time::timeout(DRAIN_GRACE, async {
        if (&mut out_task).await.is_err() {
            flags.io_failed.store(true, Ordering::Relaxed);
        }
        out_joined = true;
        if (&mut err_task).await.is_err() {
            flags.io_failed.store(true, Ordering::Relaxed);
        }
        err_joined = true;
    })
    .await
    .is_ok();
    if !drained {
        out_task.abort();
        err_task.abort();
        if !out_joined {
            let _ = out_task.await;
        }
        if !err_joined {
            let _ = err_task.await;
        }
    }
    let mut sink_guard = sink.lock().await;
    if sink_guard.file.flush().await.is_err() {
        flags.io_failed.store(true, Ordering::Relaxed);
    }
    let log_truncated =
        !drained || flags.line_truncated.load(Ordering::Relaxed) || sink_guard.capped;
    let log_sha256 = crate::output::digest_hex(&sink_guard.hash.clone().finalize());
    drop(sink_guard);
    result = prefer_log_failure(
        result,
        flags.io_failed.load(Ordering::Relaxed) || !drained,
        &paths.log,
    );
    #[cfg(windows)]
    if let Err(error) = native_args.cleanup() {
        result = append_launch_limitation(result, error);
    }
    let exit = child.try_wait().ok().flatten();
    formal.safe_to_restore = exit.is_some();
    let keep_defaults = !wait_for_done
        && result
            .as_ref()
            .is_ok_and(|outcome| outcome.failure.is_none());
    if let Err(restore) = formal.restore(keep_defaults) {
        result = append_launch_limitation(result, format!("无法恢复正式服务端属性：{restore}"));
    }
    let exit_code = exit.and_then(|status| status.code());
    let mut observation = match &result {
        Ok(outcome) => outcome.clone(),
        Err(message) => {
            let mut outcome = build_failure(&watch, message.to_string());
            outcome.termination_reason = if message.is_cancelled() {
                TerminationReason::Cancelled
            } else {
                TerminationReason::InfrastructureError
            };
            outcome
        }
    };
    observation.attempt_id = paths.attempt_id.clone();
    observation.phase = phase;
    observation.duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    observation.exit_code = exit_code;
    observation.reached_done = flags.reached_done.load(Ordering::Relaxed);
    observation.log_truncated = log_truncated;
    observation.log_sha256 = log_sha256;
    observation.observation_path = paths.observation.display().to_string();
    let persisted = persist_observation(&paths.observation, &observation).await;
    finish_observation(result.err(), observation, persisted)
}

fn prefer_log_failure(
    result: Result<LaunchOutcome, LaunchError>,
    io_failed: bool,
    log: &Path,
) -> Result<LaunchOutcome, LaunchError> {
    if io_failed {
        append_launch_limitation(
            result,
            format!(
                "读取服务端输出或写入启动验证日志失败，无法完成可靠验证。日志：{}",
                log.display()
            ),
        )
    } else {
        result
    }
}

fn append_launch_limitation(
    result: Result<LaunchOutcome, LaunchError>,
    limitation: String,
) -> Result<LaunchOutcome, LaunchError> {
    Err(match result {
        Err(error) if error.is_cancelled() => {
            LaunchError::Cancelled(format!("{error}；{limitation}"))
        }
        Err(error) => LaunchError::Failed(format!("{error}；{limitation}")),
        Ok(outcome) => LaunchError::Failed(append_detail(outcome.failure, limitation)),
    })
}

fn append_detail(previous: Option<String>, limitation: String) -> String {
    match previous {
        Some(previous) => format!("{previous}；{limitation}"),
        None => limitation,
    }
}

/* ───────────────────────── 判定规则 ───────────────────────── */

/// 一行日志是否代表服务端已经就绪。
///
/// 只接受服务端线程 INFO 日志中的完整就绪消息，不以子任务完成或端口可连作为依据。
///
/// ```text
/// [12:34:56] [Server thread/INFO]: Done (12.345s)! For help, type "help"
/// ```
///
pub fn is_server_ready_line(line: &str) -> bool {
    let Some((header, message)) = line.trim().split_once("]: ") else {
        return false;
    };
    let Some((prefix, last_field)) = header.rsplit_once('[') else {
        return false;
    };
    let (prefix, thread) = if let Some((prefix, thread)) = prefix
        .strip_suffix("] ")
        .and_then(|header| header.rsplit_once('['))
        && is_dedicated_logger(last_field)
    {
        (prefix, thread)
    } else {
        (prefix, last_field)
    };
    if !(prefix.is_empty() || is_log_timestamp(prefix))
        || !(thread.eq_ignore_ascii_case("Server thread/INFO")
            || thread.eq_ignore_ascii_case("Server/INFO"))
    {
        return false;
    }
    let Some((start, tail)) = message.split_at_checked("Done (".len()) else {
        return false;
    };
    if !start.eq_ignore_ascii_case("Done (") {
        return false;
    }
    let Some((elapsed, help)) = tail.split_once(")! ") else {
        return false;
    };
    let Some(seconds) = elapsed.strip_suffix(['s', 'S']) else {
        return false;
    };
    let (whole, fraction) = seconds.split_once('.').unwrap_or((seconds, "0"));
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    digits(whole)
        && digits(fraction)
        && (help.eq_ignore_ascii_case(r#"For help, type "help""#)
            || help.eq_ignore_ascii_case(r#"For help, type "help" or "?""#))
}

fn is_dedicated_logger(name: &str) -> bool {
    let name = name.trim_end_matches('/');
    [
        "minecraft/DedicatedServer",
        "minecraft/MinecraftServer",
        "net.minecraft.server.dedicated.DedicatedServer",
        "net.minecraft.server.MinecraftServer",
    ]
    .iter()
    .any(|known| name.eq_ignore_ascii_case(known))
}

fn is_log_timestamp(prefix: &str) -> bool {
    let Some(timestamp) = prefix.strip_prefix('[').and_then(|s| s.strip_suffix("] ")) else {
        return false;
    };
    let (date, time) = timestamp.rsplit_once(' ').unwrap_or(("", timestamp));
    if !(date.is_empty()
        || date.len() == 9
            && date.as_bytes()[..2].iter().all(u8::is_ascii_digit)
            && date.as_bytes()[2..5].iter().all(u8::is_ascii_alphabetic)
            && date.as_bytes()[5..].iter().all(u8::is_ascii_digit))
    {
        return false;
    }
    let (clock, millis) = time.split_once('.').unwrap_or((time, "0"));
    clock.len() == 8
        && clock.bytes().enumerate().all(|(i, c)| {
            if i == 2 || i == 5 {
                c == b':'
            } else {
                c.is_ascii_digit()
            }
        })
        && !millis.is_empty()
        && millis.bytes().all(|c| c.is_ascii_digit())
}

/// 一行日志是否在说「EULA 没同意」。
///
/// 措辞在各版本、各加载器之间略有差异，所以抓两个特征：完整提示语，或者干脆
/// 提到 `eula.txt`。已经写了 `eula=true` 的行必须排除——否则
/// 「eula.txt 里写着 eula=true」这种正常日志会被当成失败原因误导用户。
pub fn is_eula_hint_line(line: &str) -> bool {
    let lower = line.to_lowercase();
    if lower.contains("eula=true") {
        return false;
    }
    lower.contains("you need to agree to the eula") || lower.contains("eula.txt")
}

/* ───────────────────────── 服务端属性 ───────────────────────── */

const PROPERTIES_LIMIT: u64 = 2 * 1024 * 1024;

fn plain_path(path: &Path) -> io::Result<()> {
    crate::path_safety::reject_link_ancestors(path).map_err(io::Error::other)
}

/// 只核验本轮模组是否与分类快照逐一对应；不评判模组是否会接管端口。
fn verify_expected_mods(
    root: &Path,
    expected: &std::collections::BTreeMap<String, String>,
    cancel: &dyn Fn() -> bool,
) -> io::Result<Option<(ScanDirectory, Vec<std::fs::File>)>> {
    let mods = root.join("mods");
    let directory = match ScanDirectory::open(&mods) {
        Ok(directory) => directory,
        Err(error) if error.kind() == io::ErrorKind::NotFound && expected.is_empty() => {
            return Ok(None);
        }
        Err(error) => return Err(error),
    };
    let mut checked = Vec::new();
    let probes = triage_archive::default_probes();
    for entry in directory.entries()? {
        if cancel() {
            return Err(io::Error::other("已取消模组身份核验"));
        }
        let path = entry?;
        if path
            .extension()
            .is_none_or(|ext| !ext.eq_ignore_ascii_case("jar"))
        {
            continue;
        }
        let name = path
            .file_name()
            .ok_or_else(|| io::Error::other("模组文件缺少名称"))?;
        let unknown = |reason: &str| {
            io::Error::other(format!(
                "启动验证未运行：无法核验模组 {}：{reason}。请重新分类并生成到干净目录；只验证您信任的模组。",
                name.to_string_lossy()
            ))
        };
        let sha256 = name
            .to_str()
            .and_then(|name| expected.get(name))
            .ok_or_else(|| unknown("不在本轮确认的模组清单中"))?;
        let mut file = directory.ordinary_file(name)?;
        let before = file.metadata()?;
        verify_validation_jar(&mut file, sha256, cancel)
            .map_err(|error| unknown(&error.to_string()))?;
        match validation_identity(&mut file, &path, &probes) {
            ValidationIdentity::KnownProxy | ValidationIdentity::Other => {}
            ValidationIdentity::Unknown => return Err(unknown("归档缺少可核验的模组标识或版本")),
        }
        directory
            .verify_file(&file, &before, name)
            .map_err(|error| unknown(&error))?;
        checked.push(file);
    }
    if checked.len() != expected.len() {
        return Err(io::Error::other(
            "启动验证未运行：本轮确认的模组文件有缺失，请重新分类并生成。",
        ));
    }
    Ok(Some((directory, checked)))
}

fn verify_validation_jar(
    file: &mut std::fs::File,
    expected: &str,
    cancel: &dyn Fn() -> bool,
) -> io::Result<()> {
    const MAX_BYTES: u64 = 512 * 1024 * 1024;
    let meta = file.metadata()?;
    if !meta.is_file() || crate::path_safety::is_link_or_reparse(&meta) || meta.len() > MAX_BYTES {
        return Err(io::Error::other("不是合限的普通模组文件"));
    }
    let mut hash = Sha256::new();
    let reader = file.take(meta.len() + 1);
    let bytes = match triage_sources::stream_hash::read_limited(
        reader,
        64 * 1024,
        meta.len(),
        cancel,
        |chunk| {
            hash.update(chunk);
            Ok(())
        },
    ) {
        Ok(bytes) => bytes,
        Err(triage_sources::stream_hash::StreamError::Cancelled) => {
            return Err(io::Error::other("已取消模组摘要核验"));
        }
        Err(triage_sources::stream_hash::StreamError::LimitExceeded) => {
            return Err(io::Error::other("内容摘要与本轮确认结果不符"));
        }
        Err(triage_sources::stream_hash::StreamError::Io(error)) => return Err(error),
        Err(triage_sources::stream_hash::StreamError::Visit(error)) => {
            return Err(io::Error::other(error));
        }
    };
    if bytes != meta.len()
        || !crate::output::digest_hex(&hash.finalize()).eq_ignore_ascii_case(expected)
    {
        return Err(io::Error::other("内容摘要与本轮确认结果不符"));
    }
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
enum ValidationIdentity {
    KnownProxy,
    Other,
    Unknown,
}

fn validation_identity(
    reader: &mut (impl Read + Seek),
    path: &Path,
    probes: &[Box<dyn triage_archive::Probe>],
) -> ValidationIdentity {
    let mut known = false;
    let mut uncertain = false;
    for probe in probes {
        if reader.rewind().is_err() {
            return ValidationIdentity::Unknown;
        }
        let parsed = triage_archive::read_jar_from(&mut *reader, path, std::slice::from_ref(probe));
        let Ok(parsed) = parsed else {
            return ValidationIdentity::Unknown;
        };
        let meta = parsed.metadata;
        // 没有该探测器对应的描述符时，归档只给出文件名回退；不视作身份。
        if meta.origin.is_none()
            && parsed.warnings.as_slice() == ["未找到可用的元数据文件，改用文件名推断"]
        {
            continue;
        }
        for (id, version) in std::iter::once((meta.mod_id.as_str(), meta.version.as_str()))
            .chain(
                meta.bundled_mods
                    .iter()
                    .map(|item| (item.mod_id.as_str(), item.version.as_str())),
            )
            .filter(|(id, _)| !id.is_empty())
        {
            let valid_id = id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.'));
            if !valid_id || version.trim().is_empty() {
                uncertain = true;
                continue;
            }
            // 已确认的接管组件对所有版本执行保守策略，不从文件名或展示名推断。
            if id.eq_ignore_ascii_case("zstdnet") {
                return ValidationIdentity::KnownProxy;
            }
            known = true;
        }
        uncertain |= meta.origin.is_none()
            || parsed
                .warnings
                .iter()
                .any(|warning| !warning.contains("名称或描述包含损坏字符"));
    }
    if known && !uncertain {
        ValidationIdentity::Other
    } else {
        ValidationIdentity::Unknown
    }
}

pub(crate) fn read_properties(path: &Path) -> io::Result<Option<String>> {
    plain_path(path)?;
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
        Ok(meta) if !meta.is_file() || crate::path_safety::is_link_or_reparse(&meta) => {
            return Err(io::Error::other("server.properties 不是普通文件"));
        }
        Ok(_) => {}
    }
    let file = std::fs::File::open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("server.properties 不是普通文件"));
    }
    let mut text = String::new();
    file.take(PROPERTIES_LIMIT + 1).read_to_string(&mut text)?;
    if text.len() as u64 > PROPERTIES_LIMIT {
        return Err(io::Error::other("server.properties 超出大小限制"));
    }
    Ok(Some(text))
}

pub(crate) fn write_properties(path: &Path, text: &str, replace: bool) -> io::Result<()> {
    plain_path(path)?;
    let mut staged = crate::path_safety::StagedFile::create(path, ".properties")?;
    staged.write_all(text.as_bytes())?;
    plain_path(path)?;
    let mode = if replace {
        crate::path_safety::PublishMode::Replace
    } else {
        crate::path_safety::PublishMode::NoClobber
    };
    staged.publish(path, mode)?;
    #[cfg(unix)]
    {
        let parent = path
            .parent()
            .ok_or_else(|| io::Error::other("属性文件缺少父目录"))?;
        std::fs::File::open(parent)?.sync_all()?;
    }
    Ok(())
}

fn property_whitespace(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\u{c}')
}

fn slash_continues(line: &str) -> bool {
    line.bytes().rev().take_while(|&c| c == b'\\').count() % 2 != 0
}

fn physical_line(text: &str) -> (&str, &str, &str) {
    let Some(index) = text.find(['\r', '\n']) else {
        return (text, "", "");
    };
    let (line, rest) = text.split_at(index);
    let length = if rest.starts_with("\r\n") { 2 } else { 1 };
    let (ending, rest) = rest.split_at(length);
    (line, ending, rest)
}

struct PropertyRecord<'a> {
    raw: &'a str,
    ending: &'a str,
    bom: bool,
    key: Option<String>,
    continues_at_end: bool,
}

fn property_records(mut text: &str) -> impl Iterator<Item = io::Result<PropertyRecord<'_>>> {
    let original_len = text.len();
    std::iter::from_fn(move || {
        if text.is_empty() {
            return None;
        }
        let start = text;
        let (line, mut ending, rest) = physical_line(text);
        text = rest;
        let bom = start.len() == original_len && line.starts_with('\u{feff}');
        let mut line = if bom {
            line.strip_prefix('\u{feff}').unwrap_or(line)
        } else {
            line
        }
        .trim_start_matches(property_whitespace);
        let is_property = !line.is_empty() && !line.starts_with(['#', '!']);
        let mut logical = String::new();
        let mut continues = is_property && slash_continues(line);
        if is_property {
            while continues && !text.is_empty() {
                if let Some(part) = line.strip_suffix('\\') {
                    logical.push_str(part);
                }
                let (next, end, rest) = physical_line(text);
                line = next.trim_start_matches(property_whitespace);
                if logical.is_empty() && (line.is_empty() || line.starts_with(['#', '!'])) {
                    return Some(Ok(PropertyRecord {
                        raw: &start[..start.len() - text.len()],
                        ending,
                        bom,
                        key: None,
                        continues_at_end: false,
                    }));
                }
                text = rest;
                ending = end;
                continues = slash_continues(line);
            }
            logical.push_str(line);
        }
        Some((|| {
            Ok(PropertyRecord {
                raw: &start[..start.len() - text.len()],
                ending,
                bom,
                key: is_property.then(|| property_key(&logical)).transpose()?,
                continues_at_end: continues && text.is_empty(),
            })
        })())
    })
}

fn property_key(logical: &str) -> io::Result<String> {
    let mut key = String::new();
    let mut reading_key = true;
    let mut chars = logical.chars();
    while let Some(c) = chars.next() {
        let decoded = match c {
            '\\' => match chars.next() {
                // Java 解码整个逻辑属性；无效 Unicode 不可当成有效的监听设置。
                Some('u') => {
                    let mut value = 0;
                    for _ in 0..4 {
                        let digit = chars.next().and_then(|c| c.to_digit(16)).ok_or_else(|| {
                            io::Error::new(
                                io::ErrorKind::InvalidData,
                                "属性包含无效的 Unicode 转义",
                            )
                        })?;
                        value = value * 16 + digit;
                    }
                    char::from_u32(value).unwrap_or(char::REPLACEMENT_CHARACTER)
                }
                Some('t') => '\t',
                Some('r') => '\r',
                Some('n') => '\n',
                Some('f') => '\u{c}',
                Some(other) => other,
                None => break,
            },
            ':' | '=' if reading_key => {
                reading_key = false;
                continue;
            }
            c if reading_key && property_whitespace(c) => {
                reading_key = false;
                continue;
            }
            other => other,
        };
        if reading_key {
            key.push(decoded);
        }
    }
    Ok(key)
}

fn end_before_append(text: &mut String, continues: bool) {
    if !text.is_empty() && !text.ends_with(['\r', '\n']) {
        text.push('\n');
    }
    if continues {
        // 末尾裸续行在 EOF 结束；追加独立记录时用物理空行维持该逻辑值。
        text.push(if text.ends_with('\r') { '\r' } else { '\n' });
    }
}

pub(crate) fn merge_property_records(
    existing: &str,
    desired: &[(&str, &str)],
) -> io::Result<String> {
    let mut result = String::with_capacity(existing.len());
    let mut seen = vec![false; desired.len()];
    let mut continues = false;
    for record in property_records(existing) {
        let record = record?;
        if let Some((i, (key, value))) = desired
            .iter()
            .enumerate()
            .find(|(_, (key, _))| record.key.as_deref() == Some(*key))
        {
            if record.bom {
                result.push('\u{feff}');
            }
            result.push_str(key);
            result.push('=');
            result.push_str(value);
            result.push_str(record.ending);
            // Java 的部分读取路径会把 BOM 解释为键的一部分，还需保留普通键。
            seen[i] |= !record.bom;
            continues = false;
        } else {
            result.push_str(record.raw);
            continues = record.continues_at_end;
        }
    }
    for ((key, value), seen) in desired.iter().zip(seen) {
        if !seen {
            end_before_append(&mut result, continues);
            continues = false;
            writeln!(&mut result, "{key}={value}").map_err(io::Error::other)?;
        }
    }
    Ok(result)
}

fn with_generated_defaults(mut original: String, generated: &str) -> io::Result<String> {
    let mut original_keys = std::collections::HashSet::new();
    let mut continues = false;
    for record in property_records(&original) {
        let record = record?;
        if let Some(key) = record.key {
            original_keys.insert(key);
        }
        continues = record.continues_at_end;
    }
    for record in property_records(generated) {
        let record = record?;
        if let Some(key) = record.key.as_deref()
            && !original_keys.contains(key)
        {
            end_before_append(&mut original, continues);
            original.push_str(record.raw);
            continues = record.continues_at_end;
        }
    }
    Ok(original)
}

pub(crate) fn ensure_properties_recovered(dir: &Path) -> Result<(), String> {
    let recovery = dir.join(RECOVERY_NAME);
    match std::fs::symlink_metadata(&recovery) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("无法核对启动验证恢复状态：{error}")),
        Ok(_) => Err(format!(
            "启动验证属性尚未恢复，不能启动、打包或交付。确认验证用 Java 已退出后，请按 {} 内的说明恢复配置。",
            recovery.display()
        )),
    }
}

/// 验证直接沿用正式 `server.properties`，不做任何监听覆盖。
///
/// 唯一要处理的是「首次启动让服务端自己补全默认项」：把本轮服务端生成的键
/// 并回正式配置。因为从不改写正式文件，也就不再需要恢复目录。
struct FormalProperties {
    path: PathBuf,
    original: Option<String>,
    safe_to_restore: bool,
}

impl FormalProperties {
    /// 只记下正式配置原样；不写入、不创建恢复目录。
    fn capture(path: &Path) -> io::Result<Self> {
        Ok(Self {
            path: path.to_owned(),
            original: read_properties(path)?,
            safe_to_restore: true,
        })
    }

    /// 首次启动后把服务端补出的默认项并回正式配置；验证轮次则还原被进程改写的键。
    fn restore(&mut self, keep_defaults: bool) -> io::Result<()> {
        if !self.safe_to_restore {
            return Err(io::Error::other("未确认验证进程退出，不能恢复正式属性"));
        }
        let original = self.original.take();
        let current = read_properties(&self.path)?;
        if keep_defaults {
            let merged = with_generated_defaults(
                original.unwrap_or_default(),
                current.as_deref().unwrap_or_default(),
            )?;
            return write_properties(&self.path, &merged, true);
        }
        // 验证轮次不改监听设置；仅当进程自行改写了正式文件时按原文还原。
        if let Some(text) = original
            && current.as_deref() != Some(text.as_str())
        {
            write_properties(&self.path, &text, true)?;
        }
        Ok(())
    }
}

/* ───────────────────────── 启动参数 ───────────────────────── */

/// 一次验证里反复用到的路径。
struct RunPaths {
    eula: PathBuf,
    properties: PathBuf,
    log: PathBuf,
    observation: PathBuf,
    attempt_id: String,
}

impl RunPaths {
    fn new(out_dir: &Path) -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let seq = ATTEMPT_SEQ.fetch_add(1, Ordering::Relaxed);
        let attempt_id = format!("{stamp}-{}-{seq}", std::process::id());
        Self {
            eula: out_dir.join(EULA_NAME),
            properties: out_dir.join(SERVER_PROPERTIES_NAME),
            log: out_dir.join(format!("{VALIDATION_LOG_NAME}-{attempt_id}.txt")),
            observation: out_dir.join(format!("{OBSERVATION_NAME}-{attempt_id}.json")),
            attempt_id,
        }
    }
}

/// 按加载器拼启动参数。
///
/// 全部用 `OsString`：路径要原样交给 Windows，不能中途转成 UTF-8 再转回来，
/// 那会在非 UTF-8 目录上变成问号。
fn launch_args(out_dir: &Path, launch: &RuntimeLaunch) -> Result<Vec<OsString>, String> {
    let mut args = vec![OsString::from(format!("@{JVM_ARGS_NAME}"))];
    match std::fs::read_to_string(out_dir.join(VARIABLES_NAME)) {
        Ok(text) => {
            for (key, flag) in [("XMS", "-Xms"), ("XMX", "-Xmx")] {
                if let Some(value) = crate::variables::read_key(&text, key)
                    .and_then(|raw| crate::variables::normalize_memory(&raw))
                {
                    args.push(OsString::from(format!("{flag}{value}")));
                }
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("读取 variables.txt 失败：{error}")),
    }
    match launch {
        RuntimeLaunch::FabricJar(jar) => {
            args.extend([
                OsString::from("-jar"),
                jar.as_os_str().to_owned(),
                OsString::from("nogui"),
            ]);
        }
        RuntimeLaunch::ArgFiles { .. } => {
            let relative = launch
                .arg_file(cfg!(not(windows)))
                .ok_or("本次加载器安装没有生成当前平台的启动参数文件，请重新安装。")?;
            let mut at = OsString::from("@");
            at.push(out_dir.join(relative));
            args.extend([at, OsString::from("nogui")]);
        }
    }
    Ok(args)
}

/* ───────────────────────── 日志落盘 ───────────────────────── */

/// 追加写日志的句柄，带总大小上限。
struct LogSink {
    file: tokio::fs::File,
    written: u64,
    hash: Sha256,
    /// 已经到上限（或写失败）：后续只读不写
    capped: bool,
}

impl LogSink {
    async fn open(path: &Path) -> Result<Self, String> {
        let file = tokio::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(path)
            .await
            .map_err(|e| format!("创建本轮启动验证日志失败（{}）：{e}", path.display()))?;
        Ok(Self {
            file,
            written: 0,
            hash: Sha256::new(),
            capped: false,
        })
    }

    /// 追加一行。写不进去（磁盘满、文件被占用）就停止写，但绝不影响读取。
    async fn append(&mut self, line: &str) -> Result<(), ()> {
        if self.capped {
            return Ok(());
        }

        let mut row = String::with_capacity(line.len() + 1);
        row.push_str(line);
        row.push('\n');

        let add = row.len() as u64;
        if self.written.saturating_add(add) > LOG_LIMIT_BYTES {
            self.capped = true;
            return Ok(());
        }

        if self.file.write_all(row.as_bytes()).await.is_err() {
            self.capped = true;
            return Err(());
        }

        self.hash.update(row.as_bytes());
        self.written += add;
        Ok(())
    }
}

/* ───────────────────────── 输出读取 ───────────────────────── */

/// 从日志里观察到的、判定要用的两个事实。
///
/// 用原子量而不是让读取任务直接下结论：判定只发生在一个地方（监督循环），
/// 读流只负责记录「看到过什么」，这样「什么时候判」不会散在两处。
#[derive(Default)]
struct ReadFlags {
    reached_done: AtomicBool,
    eula_hint: AtomicBool,
    io_failed: AtomicBool,
    line_truncated: AtomicBool,
}

/// 读完一路输出：写日志、记录标志、再转给判定循环做进度展示。
///
/// 这里刻意不用 `lines()`：它要求每行都是合法 UTF-8，而 Windows 中文代码页下
/// Java 输出可能是 GBK，一旦某行不合法，`lines()` 直接返回错误，本次读取就此
/// 中断——后面的 `Done (...)` 永远看不到，服务端明明起来了却被判失败。所以自己
/// 按字节切行，再用 `from_utf8_lossy` 解码：非 UTF-8 的中文变成替代字符，
/// 但 ASCII 的完成标志一个都不会丢。
async fn pump<R>(
    reader: R,
    sink: Arc<Mutex<LogSink>>,
    flags: Arc<ReadFlags>,
    line_tx: mpsc::Sender<String>,
) where
    R: tokio::io::AsyncRead + Unpin,
{
    let mut buf = BufReader::with_capacity(LINE_LIMIT_BYTES, reader);
    let mut line: Vec<u8> = Vec::with_capacity(256);
    let mut truncated = false;

    loop {
        // 先取到缓冲区里的内容自己切行：单行长度有上限，
        // 病态的长行不会把内存吃光
        let mut eof = false;
        let mut consumed = 0usize;
        let mut saw_newline = false;

        {
            // let-else：读失败（管道被关、句柄失效）时直接结束这个循环。
            // 成败仍由进程状态决定，不在这里下结论。
            let Ok(available) = buf.fill_buf().await else {
                flags.io_failed.store(true, Ordering::Relaxed);
                break;
            };

            if available.is_empty() {
                eof = true;
            } else if let Some(pos) = available.iter().position(|b| *b == b'\n') {
                // 上面两个分支互斥，`else { if .. }` 直接展平成一个 else-if，
                // 少一层缩进（clippy::collapsible_else_if）。
                push_capped(&mut line, &mut truncated, &available[..pos]);
                consumed = pos + 1;
                saw_newline = true;
            } else {
                consumed = available.len();
                push_capped(&mut line, &mut truncated, available);
            }
        }

        if truncated {
            flags.line_truncated.store(true, Ordering::Relaxed);
        }
        if eof {
            // 最后一行可能没有换行符（进程被 kill 时很常见），别丢
            if !line.is_empty() {
                deliver_line(&line, &sink, &flags, &line_tx).await;
            }
            break;
        }

        buf.consume(consumed);

        if saw_newline {
            deliver_line(&line, &sink, &flags, &line_tx).await;
            line.clear();
            truncated = false;
        }
    }
}

/// 往行缓冲里追加字节，超过单行上限就丢掉后面的部分。
fn push_capped(line: &mut Vec<u8>, truncated: &mut bool, bytes: &[u8]) {
    if *truncated {
        return;
    }
    let room = LINE_LIMIT_BYTES.saturating_sub(line.len());
    if bytes.len() <= room {
        line.extend_from_slice(bytes);
    } else {
        line.extend_from_slice(&bytes[..room]);
        *truncated = true;
    }
}

/// 一行读齐了：记录标志、写日志、转给判定循环。
async fn deliver_line(
    bytes: &[u8],
    sink: &Mutex<LogSink>,
    flags: &ReadFlags,
    line_tx: &mpsc::Sender<String>,
) {
    let mut text = String::from_utf8_lossy(bytes).into_owned();
    // Windows 的换行是 \r\n；\n 已经切掉了，剩下的 \r 自己去掉
    if text.ends_with('\r') {
        text.pop();
    }

    if is_server_ready_line(&text) {
        flags.reached_done.store(true, Ordering::Relaxed);
    }
    if is_eula_hint_line(&text) {
        flags.eula_hint.store(true, Ordering::Relaxed);
    }

    if sink.lock().await.append(&text).await.is_err() {
        flags.io_failed.store(true, Ordering::Relaxed);
    }

    // 判定循环那边慢了就等它——背压一路传到子进程，比堆内存好
    let _ = line_tx.send(text).await;
}

/* ───────────────────────── 判定决策（纯函数） ───────────────────────── */

/// 关停阶段到点后该做什么。
///
/// 抽成纯函数是因为这段判断有三个出口，而它们都关系到「会不会丢掉
/// 还没落盘的世界数据」——必须有测试盯着，不能只靠读代码。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StopAction {
    /// 还在宽限期内，继续等它自己退出。
    ///
    /// **当前没有任何代码构造这个变体，这是刻意的，不要删。**
    ///
    /// 它记录的是状态机的一个真实语义位置：`decide_stop_action` 的调用点是
    /// 「已经到 `stop_at` 时点」那个分支，此时宽限期已经走完，所以这个纯函数
    /// 只会返回 `RetryStop` 或 `ForceKill`；`KeepWaiting` 只在同一个 match 里
    /// 作为「按继续等待处理」的兜底分支被**读取**（见 supervise 循环）。
    ///
    /// 也就是说「继续等」这个状态是真实存在的，只是它的判定在计时器那一层
    /// （`Instant::now() >= stop_at` 为假时循环自然继续），不在这个枚举的
    /// 返回值里。删掉这个变体，后来的人就看不出「宽限期」是一个独立状态，
    /// 会误以为设计上不需要独立的宽限期状态。
    ///
    /// 保留成本为零：`Copy` 枚举，不构造就不占内存。
    #[allow(dead_code)]
    KeepWaiting,
    /// 补发一次 `stop` 并再宽限一轮
    RetryStop,
    /// 确实关不掉：强制结束，并如实标记
    ForceKill,
}

/// 关停阶段到点时的决策。
///
/// `retries_done` 是**已经补发过**的次数。之前这里是「30 秒一到就 kill」，
/// 而 `kill` 会丢掉未落盘的区块——本文件头注释自己写着「直接 kill 会留下
/// 没保存的世界」。现在先补发 `stop` 再宽限，只有补发满
/// `STOP_RETRY_ROUNDS` 次仍不退出才动刀。
fn decide_stop_action(retries_done: usize) -> StopAction {
    if retries_done < STOP_RETRY_ROUNDS {
        StopAction::RetryStop
    } else {
        StopAction::ForceKill
    }
}

/// 「首次启动」这一步是否已经达成目的。
///
/// 只有本次补齐原先缺失的文件才算生成完成。两文件均已预写时，
/// 存在性不能证明实际启动过，监督循环必须等到就绪后正常关停。
fn first_run_goal_reached(
    eula_preexisting: bool,
    eula_now: bool,
    properties_preexisting: bool,
    properties_now: bool,
) -> bool {
    eula_now && properties_now && (!eula_preexisting || !properties_preexisting)
}

/// 超时时该报哪一句。
///
/// 两个阶段的超时原因完全不同：等就绪是「模组可能打架」，
/// 等配置文件是「它卡在某一步」。报错话术必须跟着阶段走，
/// 否则用户会拿着错误的线索去排查。
fn timeout_message(wait_for_done: bool, log_path: &str) -> String {
    if wait_for_done {
        format!(
            "服务端在 {} 分钟内没有报告就绪，已结束进程。日志：{log_path}。下一步：打开日志搜最后一条 ERROR，多半是模组与服务端版本不匹配。",
            READY_TIMEOUT.as_secs() / 60,
        )
    } else {
        format!(
            "服务端在 {} 分钟内没有生成 eula.txt 与 server.properties，已结束进程。日志：{log_path}。下一步：打开日志看它卡在哪一步。",
            FIRST_RUN_TIMEOUT.as_secs() / 60,
        )
    }
}

/* ───────────────────────── 进程监督 ───────────────────────── */

#[cfg(test)]
tokio::task_local! {
    pub(crate) static TIME_OUT_AFTER_LOG: &'static str;
}

/// 判定循环需要的外部信息。
struct Watch<'a> {
    wait_for_done: bool,
    cancel: &'a (dyn Fn() -> bool + Send + Sync),
    progress: &'a (dyn Fn(&str) + Send + Sync),
    eula: PathBuf,
    properties: PathBuf,
    /// 启动之前 eula.txt 是否已经存在（决定「首次启动」的完成判据）
    eula_preexisting: bool,
    /// 启动之前 server.properties 是否已经存在
    properties_preexisting: bool,
    log_display: String,
    budget: Option<Duration>,
}

/// 盯着进程与日志，直到有结论。
///
/// 出口只有两类：交出一个如实填写的 [`LaunchOutcome`]，或交出一句中文错误并附上
/// 日志路径。所有出口都保证子进程已被回收。
async fn supervise(
    child: &mut Child,
    stdin: &mut Option<ChildStdin>,
    rx: &mut mpsc::Receiver<String>,
    flags: &ReadFlags,
    watch: &Watch<'_>,
) -> Result<LaunchOutcome, LaunchError> {
    let expects_ready =
        watch.wait_for_done || (watch.eula_preexisting && watch.properties_preexisting);
    let budget = watch.budget.unwrap_or(if expects_ready {
        READY_TIMEOUT
    } else {
        FIRST_RUN_TIMEOUT
    });
    let deadline = Instant::now() + budget;

    let mut readers_open = true;
    let mut exit: Option<ExitStatus> = None;
    // 就绪或默认配置生成完成后进入关停阶段，不再受启动 deadline 约束
    let mut stop_deadline: Option<Instant> = None;
    let mut stop_sent = false;
    let mut stop_retries = 0usize;

    // 计时器必须在循环**外面**创建并复用。
    //
    // 曾经写法是 `_ = tokio::time::sleep(POLL_INTERVAL) => {}` 写在 select! 的分支里，
    // 每轮迭代都是一个全新的 Sleep，从当前时刻重新计时。而 `biased` 让
    // `rx.recv()` 永远优先：服务端刷屏报错时 recv 一路 ready，sleep 分支
    // 永远轮不到，那个 future 被丢弃、下轮重新计时——计时器永远走不完。
    //
    // 后果是循环里剩下的判断一次都不执行：取消点不动、try_wait 不查、
    // 超时不到点。`READY_TIMEOUT` 形同虚设，用户点「取消」毫无反应，
    // 只能去任务管理器杀 java。而「服务端进入报错循环刷屏」恰恰是本文件
    // 头注释预告过的场景。
    let mut tick = tokio::time::interval(POLL_INTERVAL);
    // 落后时不要「补发」积压的 tick：我们要的是节奏，不是次数
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    let outcome: Result<LaunchOutcome, LaunchError> = 'supervise: loop {
        #[cfg(test)]
        let mut test_timeout_after_log = false;
        tokio::select! {
            biased;
            // 日志要持续读：管道读满会把服务端自己卡住
            line = rx.recv(), if readers_open => {
                match line {
                    Some(text) => {
                        #[cfg(test)]
                        {
                            test_timeout_after_log = TIME_OUT_AFTER_LOG
                                .try_with(|expected| text.contains(expected))
                                .unwrap_or(false);
                        }
                        (watch.progress)(&text);
                    }
                    None => readers_open = false,
                }
            }
            // `interval` 的 tick 跨迭代持久，不会被 recv 分支饿死
            _ = tick.tick() => {}
        }

        // 检查本身由 tick 节流，不需要再比一次 last_check

        // 1. 取消优先于一切。用户点了取消就该立刻停，不用等到超时
        if (watch.cancel)() {
            kill_and_reap(child).await?;
            break 'supervise Err(LaunchError::Cancelled(format!(
                "已取消启动验证。日志：{}。下一步：需要验证时重新发起，或直接双击「启动服务器.bat」自己看。",
                watch.log_display
            )));
        }

        // 2. 进程自己退出了吗（try_wait 不阻塞，也不与子进程的借用冲突）
        if exit.is_none() {
            match child.try_wait() {
                Ok(Some(status)) => exit = Some(status),
                Ok(None) => {}
                Err(e) => {
                    kill_and_reap(child).await?;
                    break 'supervise Err(LaunchError::Failed(format!(
                        "查询服务端进程状态失败：{e}"
                    )));
                }
            }
        }

        // 3. 关停阶段：只等它自己退出
        if let Some(stop_at) = stop_deadline {
            if exit.is_some() {
                let outcome = if exit.is_some_and(|status| status.success()) {
                    build_outcome(flags.reached_done.load(Ordering::Relaxed), watch)
                } else {
                    build_failure(
                        watch,
                        "服务端关停时异常退出，日志中保留了退出前的输出。".into(),
                    )
                };
                break 'supervise Ok(outcome);
            }
            if Instant::now() >= stop_at {
                // 关不掉不是「没启动成功」：完成标志已经出现过，启动这件事已经
                // 验证过了。但**强杀会丢掉还没落盘的区块**——本文件头注释自己
                // 写着「直接 kill 会留下没保存的世界」。所以先补发 `stop` 再宽限，
                // 而不是 30 秒一到就动刀。决策见 `decide_stop_action`。
                match decide_stop_action(stop_retries) {
                    StopAction::RetryStop => {
                        stop_retries += 1;
                        let _ = write_stop(stdin).await;
                        (watch.progress)(&format!(
                            "服务端还没关闭，再等一轮并重发关闭指令（第 {stop_retries} 次）…"
                        ));
                        stop_deadline = Some(Instant::now() + STOP_GRACE);
                        continue;
                    }
                    // KeepWaiting 在「到点了」这个分支里不可能出现，按继续等待处理
                    StopAction::KeepWaiting => continue,
                    StopAction::ForceKill => {
                        // 确实关不掉：强制结束，并且**如实告知**。
                        // 之前这里只推一句 progress，用户看不到，结果照旧报成功，
                        // 他不知道自己拿到的目录可能带着半写好的存档。
                        kill_and_reap(child).await?;
                        tracing::warn!(
                            log = %watch.log_display,
                            "服务端已报告就绪，但多次 stop 后仍未退出，已强制结束"
                        );
                        (watch.progress)(
                            "服务端多次要求关闭后仍未退出，已强制结束。\
                             注意：强制结束可能丢掉尚未保存的世界数据，建议首次开服后自己正常关闭一次。",
                        );
                        break 'supervise Ok(build_outcome_forced(
                            flags.reached_done.load(Ordering::Relaxed),
                            watch,
                        ));
                    }
                }
            }
            continue;
        }

        // 4. 超时
        let timed_out = Instant::now() >= deadline;
        #[cfg(test)]
        let timed_out = timed_out || test_timeout_after_log;
        if timed_out {
            kill_and_reap(child).await?;
            let mut failure =
                build_failure(watch, timeout_message(expects_ready, &watch.log_display));
            failure.termination_reason = TerminationReason::TimedOut;
            break 'supervise Ok(failure);
        }

        if exit.is_some() && readers_open {
            drain_tail(rx, watch.progress, DRAIN_GRACE).await;
            readers_open = false;
        }
        let reached_done = flags.reached_done.load(Ordering::Relaxed);
        let eula_hint = flags.eula_hint.load(Ordering::Relaxed);

        if expects_ready || reached_done {
            if reached_done {
                if exit.is_some() {
                    // 完成标志出现过，进程随后自己退出：启动这件事已经验证过了
                    break 'supervise Ok(if exit.is_some_and(|status| status.success()) {
                        build_outcome(true, watch)
                    } else {
                        build_failure(watch, "服务端报告就绪后异常退出。".into())
                    });
                }

                // 优雅关停。控制台只认 stdin 上的 stop；直接 kill 会丢存档
                if !stop_sent {
                    stop_sent = true;
                    if write_stop(stdin).await {
                        (watch.progress)("服务端已就绪，正在让它正常关闭…");
                    }
                }
                stop_deadline = Some(Instant::now() + STOP_GRACE);
                continue;
            }

            if let Some(status) = exit {
                // 没出现完成标志就退出——绝不报告成功
                let mut message = format!(
                    "服务端在出现就绪标志前退出了（{}）。日志：{}。下一步：打开日志看最后几十行。",
                    describe_exit(&status),
                    watch.log_display
                );
                if eula_hint {
                    message.push_str("日志里提到 EULA，先写好 eula=true 再重试。");
                }
                let mut failure = build_failure(watch, message);
                failure.termination_reason = TerminationReason::ExitedBeforeReady;
                break 'supervise Ok(failure);
            }
            continue;
        }

        // wait_for_done = false：两个配置文件都生成、或已经看到 EULA 提示，
        // 这次运行就到站了。判据见 `first_run_goal_reached`：
        // 原先缺失的文件应被补齐；两文件均已预写时改等真实就绪。
        let goal_reached = first_run_goal_reached(
            watch.eula_preexisting,
            watch.eula.is_file(),
            watch.properties_preexisting,
            watch.properties.is_file(),
        );
        if goal_reached || eula_hint {
            if exit.is_none() {
                // 配置已生成仍须正常关停，避免强杀正在写入的世界。
                let _ = write_stop(stdin).await;
                stop_sent = true;
                stop_deadline = Some(Instant::now() + STOP_GRACE);
                continue;
            }
            break 'supervise Ok(build_outcome(false, watch));
        }

        if let Some(status) = exit {
            if status.success() {
                // 正常退出但文件没齐：如实返回，别让上层以为文件齐了
                break 'supervise Ok(build_outcome(false, watch));
            }
            break 'supervise Ok(build_failure(
                watch,
                format!(
                    "服务端在生成 eula.txt / server.properties 之前退出了（{}）。日志：{}。下一步：打开日志看最后几十行。",
                    describe_exit(&status),
                    watch.log_display
                ),
            ));
        }
    };

    // 进程已经结束，但管道里往往还剩最后几行没读完——失败原因常常就在那里。
    // 先收干净再交结果，否则用户点开日志恰好缺掉最要紧的部分。
    drain_tail(rx, watch.progress, DRAIN_GRACE).await;

    outcome
}

/// 进程结束后把管道里剩下的日志行收完，最多等 `grace`。
async fn drain_tail(
    rx: &mut mpsc::Receiver<String>,
    progress: &(dyn Fn(&str) + Send + Sync),
    grace: Duration,
) {
    let deadline = tokio::time::Instant::now() + grace;
    loop {
        match tokio::time::timeout_at(deadline, rx.recv()).await {
            Ok(Some(text)) => progress(&text),
            // 两路都读完了，或者到点还没读完：都不再等
            Ok(None) | Err(_) => return,
        }
    }
}

/// 往 stdin 写 `stop`，让服务端自己收尾关服。
///
/// 返回是否写成功。写失败通常意味着进程已经死了，交给关停阶段的 `try_wait`
/// 去发现，不在这里当错误报——那会把「其实已经成功启动」变成一个假失败。
async fn write_stop(stdin: &mut Option<ChildStdin>) -> bool {
    let Some(pipe) = stdin.as_mut() else {
        return false;
    };
    let wrote = pipe.write_all(b"stop\n").await.is_ok();
    let flushed = pipe.flush().await.is_ok();
    wrote && flushed
}

/// 结束子进程并回收。
///
/// `start_kill` 只是发信号，一定要再 `wait` 一次：否则进程变成僵尸，在 Windows
/// 上表现为句柄泄漏、输出目录删不掉。
async fn kill_and_reap(child: &mut Child) -> Result<(), LaunchError> {
    let kill_error = child.start_kill().err();
    // 已自然退出时 start_kill 可能失败，但 wait 成功仍确认直接子进程已回收。
    match tokio::time::timeout(REAP_TIMEOUT, child.wait()).await {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(error)) => Err(LaunchError::Failed(format!(
            "回收服务端进程失败：{error}；终止请求：{kill_error:?}"
        ))),
        Err(_) => Err(LaunchError::Failed(format!(
            "回收服务端进程超时，无法确认退出；终止请求：{kill_error:?}"
        ))),
    }
}

fn describe_exit(status: &ExitStatus) -> String {
    match status.code() {
        Some(code) => format!("退出码 {code}"),
        // 被系统终止时没有退出码，Windows 上常见于访问越界或内存不足
        None => "没有退出码，进程被系统终止".to_string(),
    }
}

fn build_outcome(reached_done: bool, watch: &Watch<'_>) -> LaunchOutcome {
    LaunchOutcome {
        attempt_id: String::new(),
        phase: if watch.wait_for_done {
            LaunchPhase::Verification
        } else {
            LaunchPhase::Configuration
        },
        duration_ms: 0,
        exit_code: None,
        termination_reason: if reached_done {
            TerminationReason::Ready
        } else if watch.eula.is_file() && watch.properties.is_file() {
            TerminationReason::ConfigurationGenerated
        } else {
            TerminationReason::ExitedBeforeReady
        },
        log_truncated: false,
        log_sha256: String::new(),
        observation_path: String::new(),
        reached_done,
        eula_generated: watch.eula.is_file(),
        properties_generated: watch.properties.is_file(),
        forced_stop: false,
        log_path: watch.log_display.clone(),
        failure: None,
    }
}

fn build_failure(watch: &Watch<'_>, message: String) -> LaunchOutcome {
    let mut outcome = build_outcome(false, watch);
    outcome.termination_reason = TerminationReason::AbnormalExit;
    outcome.failure = Some(message);
    outcome
}

/// 强制结束进程后的结果。
///
/// `reached_done` 仍然是 true——启动这件事确实验证过了。
/// 但 `forced_stop` 为 true，让上层能把「可能丢了未保存数据」写进警告里，
/// 而不是让用户以为一切正常。
fn build_outcome_forced(reached_done: bool, watch: &Watch<'_>) -> LaunchOutcome {
    let mut outcome = build_outcome(reached_done, watch);
    outcome.forced_stop = true;
    outcome.termination_reason = TerminationReason::ForcedStop;
    outcome.failure =
        Some("服务端多次 stop 后仍未正常关闭，已强制结束；请检查日志与世界完整性。".into());
    outcome
}

async fn persist_observation(path: &Path, outcome: &LaunchOutcome) -> Result<(), String> {
    let bytes =
        serde_json::to_vec_pretty(outcome).map_err(|e| format!("编码启动验证记录失败：{e}"))?;
    let mut file = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .await
        .map_err(|e| format!("创建启动验证记录失败（{}）：{e}", path.display()))?;
    file.write_all(&bytes)
        .await
        .map_err(|e| format!("写入启动验证记录失败：{e}"))?;
    file.flush()
        .await
        .map_err(|e| format!("刷新启动验证记录失败：{e}"))
}

async fn persist_early_failure(
    paths: &RunPaths,
    phase: LaunchPhase,
    started: Instant,
    error: LaunchError,
) -> LaunchError {
    let observation = LaunchOutcome {
        attempt_id: paths.attempt_id.clone(),
        phase,
        duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        exit_code: None,
        termination_reason: if error.is_cancelled() {
            TerminationReason::Cancelled
        } else {
            TerminationReason::InfrastructureError
        },
        log_truncated: false,
        log_sha256: String::new(),
        observation_path: paths.observation.display().to_string(),
        reached_done: false,
        eula_generated: paths.eula.is_file(),
        properties_generated: paths.properties.is_file(),
        forced_stop: false,
        log_path: String::new(),
        failure: Some(error.to_string()),
    };
    let persisted = persist_observation(&paths.observation, &observation).await;
    observed_error(error, observation, persisted)
}

fn mark_observation_unavailable(observation: &mut LaunchOutcome, error: String) {
    observation.observation_path.clear();
    observation.failure = Some(append_detail(
        observation.failure.take(),
        format!("本轮启动验证记录不可用，无法完成可靠验证：{error}"),
    ));
    tracing::warn!(%error, "本轮启动验证记录不可用");
}

fn observed_error(
    error: LaunchError,
    mut observation: LaunchOutcome,
    persisted: Result<(), String>,
) -> LaunchError {
    observation.failure = Some(error.to_string());
    if let Err(error) = persisted {
        mark_observation_unavailable(&mut observation, error);
    }
    LaunchError::Observed {
        detail: observation
            .failure
            .clone()
            .unwrap_or_else(|| error.to_string()),
        cancelled: error.is_cancelled(),
        observation: Box::new(observation),
    }
}

fn finish_observation(
    error: Option<LaunchError>,
    mut observation: LaunchOutcome,
    persisted: Result<(), String>,
) -> Result<LaunchOutcome, LaunchError> {
    if let Some(error) = error {
        return Err(observed_error(error, observation, persisted));
    }
    if let Err(error) = persisted {
        if observation.failure.is_none() {
            observation.termination_reason = TerminationReason::InfrastructureError;
        }
        mark_observation_unavailable(&mut observation, error);
    }
    Ok(observation)
}

#[cfg(test)]
pub(crate) mod controlled_process {
    use std::path::{Path, PathBuf};
    use std::sync::OnceLock;

    pub(crate) fn java() -> &'static Path {
        static JAVA: OnceLock<PathBuf> = OnceLock::new();
        JAVA.get_or_init(|| {
            let root = std::env::temp_dir().join(format!("modtriage_controlled_java_{}", std::process::id()));
            std::fs::create_dir_all(&root).unwrap();
            let source = root.join("controlled.rs");
            std::fs::write(&source, r#"
use std::{fs, io::{self, BufRead, Write}, path::Path};
fn main() {
    if std::env::args().any(|arg| arg == "-version") {
        eprintln!("    native.encoding = UTF-8");
        eprintln!("openjdk version \"17.0.1\"");
        return;
    }
    let mode = fs::read_to_string("mode").unwrap_or_default();
    let count = fs::read_to_string("runs").unwrap_or_default().parse::<usize>().unwrap_or(0) + 1;
    fs::write("runs", count.to_string()).unwrap();
    if let Ok(observed) = fs::read_to_string("server.properties") {
        fs::write(format!("启动前监听配置-{count}.txt"), observed).unwrap();
    }
    if mode.trim() == "task_done_only" {
        println!("[Server thread/INFO]: Recipe loading Done (0.3s)!");
        return;
    }
    if (mode.trim() == "zero_first" && count == 1) || (mode.trim() == "zero_second" && count == 2) {
        println!("[Server thread/INFO]: startup ended before readiness");
        return;
    }
    if mode.trim() == "repair_move" && Path::new("mods/clientmod.jar").exists() {
        eprintln!("java.lang.RuntimeException: Could not execute entrypoint stage 'main' due to errors, provided by 'clientmod' at 'example.Entry'!");
        eprintln!("Caused by: java.lang.NoClassDefFoundError: net/minecraft/client/Minecraft"); std::process::exit(1);
    }
    if mode.trim() == "repair_restore" && !Path::new("mods/missinglib.jar").exists() {
        eprintln!("Mod 'Host' (hostmod) 1.0 requires any version of missinglib, which is missing!"); std::process::exit(1);
    }
    if mode.trim() == "repair_script" && Path::new("kubejs/server_scripts/broken.js").exists() {
        eprintln!("[KubeJS/ERROR] server_scripts:broken.js#7: TypeError: x"); std::process::exit(1);
    }
    if mode.trim() == "fail" || (mode.trim() == "fail_second" && count == 2) {
        eprintln!("[Server thread/ERROR]: Missing or unsupported mandatory dependencies: examplelib not installed");
        std::process::exit(1);
    }
    if !Path::new("eula.txt").exists() { fs::write("eula.txt", "eula=false\n").unwrap(); }
    if !Path::new("server.properties").exists() { fs::write("server.properties", "spawn-protection=16\nserver-port=25565\n").unwrap(); }
    let mut properties = fs::read_to_string("server.properties").unwrap();
    if !properties.contains("spawn-protection=") {
        properties.push_str("spawn-protection=16\n");
        fs::write("server.properties", &properties).unwrap();
    }
    fs::write(format!("properties-{count}"), properties).unwrap();
    if mode.trim() == "generate_only" {
        println!("[Server thread/INFO]: configuration generated");
        return;
    }
    match mode.trim() {
        "silent_timeout" => {}
        "timeout" => println!("[Server thread/INFO]: preparing world"),
        _ => println!("[Server thread/INFO]: Done (0.100s)! For help, type \"help\""),
    }
    io::stdout().flush().unwrap();
    for line in io::stdin().lock().lines() {
        if line.unwrap().trim() == "stop" {
            fs::write(format!("stopped-{count}"), "stop").unwrap();
            println!("[Server thread/INFO]: saved world");
            break;
        }
    }
}
"#).unwrap();
            let java = root.join(format!("controlled{}", std::env::consts::EXE_SUFFIX));
            let output = crate::proc::hidden_output("rustc")
                .args(["--edition=2024", "--crate-name", "controlled_java"])
                .arg(&source).arg("-o").arg(&java).output().unwrap();
            assert!(output.status.success(), "受控进程编译失败：{}", String::from_utf8_lossy(&output.stderr));
            java
        })
    }
}

/* ───────────────────────── 单元测试 ───────────────────────── */

#[cfg(test)]
mod tests {
    use super::*;

    fn fabric_launch() -> RuntimeLaunch {
        RuntimeLaunch::FabricJar(PathBuf::from(crate::installer::FABRIC_LAUNCH_JAR))
    }

    async fn run_once(
        java: &Path,
        out_dir: &Path,
        launch: &RuntimeLaunch,
        wait_for_done: bool,
        cancel: &(dyn Fn() -> bool + Send + Sync),
        progress: &(dyn Fn(&str) + Send + Sync),
    ) -> Result<LaunchOutcome, LaunchError> {
        run_once_with_budget(
            java,
            out_dir,
            launch,
            cancel,
            progress,
            LaunchVerification {
                wait_for_done,
                budget: None,
                expected_mods: &std::collections::BTreeMap::new(),
            },
        )
        .await
    }

    fn 临时目录(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("modtriage_launch_{}_{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("user_jvm_args.txt"), "").unwrap();
        dir
    }

    fn 造文件(path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        // 占位内容，只为让文件存在
        std::fs::write(path, "由安装器生成\n".as_bytes()).unwrap();
    }

    #[test]
    fn 接管监听的代理照常通过身份核验而不再被拦截() {
        let dir = tempfile::tempdir().unwrap();
        let named = dir.path().join("mods/普通显示名称.jar");
        let expected = 静态模组档案(&named, "zstdnet");
        // 没有 config/zstdnet-server.properties 也应通过：验证沿用正式配置，不评判代理。
        assert!(verify_expected_mods(dir.path(), &expected, &|| false).is_ok());
        std::fs::create_dir_all(dir.path().join("config")).unwrap();
        std::fs::write(
            dir.path().join("config/zstdnet-server.properties"),
            "enabled=true\nauto_takeover=true\n",
        )
        .unwrap();
        assert!(verify_expected_mods(dir.path(), &expected, &|| false).is_ok());
    }

    fn 静态模组档案(path: &Path, id: &str) -> std::collections::BTreeMap<String, String> {
        use std::io::Write;

        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let file = std::fs::File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        zip.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        let data = serde_json::json!({"schemaVersion":1,"id":id,"version":"1.0","name":"静态样本"});
        zip.write_all(data.to_string().as_bytes()).unwrap();
        drop(zip.finish().unwrap());
        let sha = crate::output::digest_hex(&Sha256::digest(std::fs::read(path).unwrap()));
        [(path.file_name().unwrap().to_str().unwrap().to_owned(), sha)].into()
    }

    #[test]
    fn 无关模组不由名称误判且缺少摘要或身份时停止() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mods/带zstdnet字样.jar");
        let mut expected = 静态模组档案(&path, "ordinary_mod");
        assert!(verify_expected_mods(dir.path(), &expected, &|| false).is_ok());
        assert!(
            verify_expected_mods(dir.path(), &std::collections::BTreeMap::new(), &|| false)
                .is_err()
        );
        for hash in expected.values_mut() {
            *hash = "0".repeat(64);
        }
        assert!(verify_expected_mods(dir.path(), &expected, &|| false).is_err());
        let unknown = 静态模组档案(&path, "");
        assert!(verify_expected_mods(dir.path(), &unknown, &|| false).is_err());
    }

    #[tokio::test]
    async fn 观察写入失败保留启动错误和取消类别() {
        let dir = tempfile::tempdir().unwrap();
        for initial in [
            LaunchError::Failed("无法启动 Java：原始错误".into()),
            LaunchError::Cancelled("用户停止".into()),
        ] {
            let detail = initial.to_string();
            let cancelled = initial.is_cancelled();
            let paths = RunPaths::new(dir.path());
            std::fs::create_dir(&paths.observation).unwrap();
            let error =
                persist_early_failure(&paths, LaunchPhase::Verification, Instant::now(), initial)
                    .await;
            assert_eq!(error.is_cancelled(), cancelled);
            assert!(error.to_string().contains(&detail));
            assert!(error.to_string().contains("启动验证记录不可用"));
            let LaunchError::Observed { observation, .. } = error else {
                panic!("应保留本轮观察");
            };
            assert_eq!(observation.observation_path, "");
            assert_eq!(observation.log_path, "");
            assert_eq!(
                observation.termination_reason,
                if cancelled {
                    TerminationReason::Cancelled
                } else {
                    TerminationReason::InfrastructureError
                }
            );
        }
    }

    #[test]
    fn 已观察就绪但证据写入失败不算可靠验证() {
        let watch = Watch {
            wait_for_done: true,
            cancel: &|| false,
            progress: &|_| {},
            eula: PathBuf::new(),
            properties: PathBuf::new(),
            eula_preexisting: false,
            properties_preexisting: false,
            log_display: "本机日志".into(),
            budget: None,
        };
        let success = build_outcome(true, &watch);
        let incomplete = finish_observation(None, success, Err("空间不足".into())).unwrap();
        assert!(incomplete.reached_done);
        assert_eq!(
            incomplete.termination_reason,
            TerminationReason::InfrastructureError
        );
        assert_eq!(incomplete.observation_path, "");
        assert!(incomplete.failure.unwrap().contains("无法完成可靠验证"));
        let business_failure = build_failure(&watch, "服务端原始错误".into());
        let incomplete =
            finish_observation(None, business_failure, Err("空间不足".into())).unwrap();
        assert_eq!(
            incomplete.termination_reason,
            TerminationReason::AbnormalExit
        );
        assert!(incomplete.failure.unwrap().contains("服务端原始错误"));
    }

    #[test]
    fn 验证沿用正式监听设置并在结束后保持原样() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("server.properties");
        let original = "\u{feff}server-ip=192.0.2.10\r\nserver-port=25577\r\nenable-rcon=true\r\n";
        std::fs::write(&path, original).unwrap();
        let mut formal = FormalProperties::capture(&path).unwrap();
        // 捕获阶段完全不改写正式文件，验证期就是正式端口。
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        formal.safe_to_restore = false;
        assert!(
            formal
                .restore(false)
                .unwrap_err()
                .to_string()
                .contains("未确认验证进程退出")
        );
        formal.safe_to_restore = true;
        formal.restore(false).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        assert!(!dir.path().join(RECOVERY_NAME).exists());
    }

    #[test]
    fn 首启只把服务端新补的默认项并回正式配置() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("server.properties");
        std::fs::write(&path, "server-port=25577\n").unwrap();
        let mut formal = FormalProperties::capture(&path).unwrap();
        std::fs::write(
            &path,
            "server-port=25577\nmotd=A Minecraft Server\nmax-players=20\n",
        )
        .unwrap();
        formal.restore(true).unwrap();
        let merged = std::fs::read_to_string(&path).unwrap();
        assert!(merged.contains("server-port=25577"));
        assert!(merged.contains("motd=A Minecraft Server"));
        assert!(merged.contains("max-players=20"));
    }

    #[tokio::test]
    async fn 受控进程_预写配置首启必须就绪并优雅关闭() {
        let dir = 临时目录("controlled_preexisting");
        std::fs::write(dir.join("eula.txt"), "# 保留同意\neula=true\n").unwrap();
        std::fs::write(dir.join("server.properties"), "spawn-protection=31\n").unwrap();
        let result = tokio::time::timeout(
            Duration::from_secs(3),
            run_once(
                controlled_process::java(),
                &dir,
                &fabric_launch(),
                false,
                &|| false,
                &|_| {},
            ),
        )
        .await;
        assert!(result.is_ok(), "健康首启不能继续等待不存在的文件生成条件");
        let outcome = result.unwrap().unwrap();
        assert!(outcome.reached_done);
        assert!(!outcome.forced_stop);
        assert!(dir.join("stopped-1").is_file(), "必须收到stop而非强杀");
        assert_eq!(
            std::fs::read_to_string(dir.join("server.properties")).unwrap(),
            "spawn-protection=31\n"
        );
        assert!(!dir.join(RECOVERY_NAME).exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn 受控进程_业务失败必须可诊断而取消仍为错误() {
        let dir = 临时目录("controlled_failure");
        std::fs::write(dir.join("mode"), "fail").unwrap();
        let result = run_once(
            controlled_process::java(),
            &dir,
            &fabric_launch(),
            true,
            &|| false,
            &|_| {},
        )
        .await;
        assert!(
            result.is_ok(),
            "业务失败要携带观察结果而非挡住诊断：{result:?}"
        );
        let outcome = result.unwrap();
        assert!(!outcome.reached_done);
        assert!(
            std::fs::read_to_string(&outcome.log_path)
                .unwrap()
                .contains("examplelib")
        );
        std::fs::write(dir.join("mode"), "timeout").unwrap();
        let error = run_once(
            controlled_process::java(),
            &dir,
            &fabric_launch(),
            true,
            &|| true,
            &|_| {},
        )
        .await
        .unwrap_err();
        assert!(error.is_cancelled(), "必须传递结构化取消：{error:?}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn 启动日志或收尾失败优先于取消且不读中文详情() {
        assert!(!LaunchError::Failed("取消目录不存在".into()).is_cancelled());
        let cancel = || Err(LaunchError::Cancelled("用户停止".into()));
        assert!(
            prefer_log_failure(cancel(), false, Path::new("日志"))
                .unwrap_err()
                .is_cancelled()
        );
        assert!(
            prefer_log_failure(cancel(), true, Path::new("日志"))
                .unwrap_err()
                .is_cancelled()
        );
    }

    fn 确认正式超时(outcome: &LaunchOutcome) {
        assert_eq!(outcome.termination_reason, TerminationReason::TimedOut);
        assert!(!outcome.reached_done);
        let reason = outcome.failure.as_deref().unwrap();
        assert!(reason.contains("没有报告就绪") && reason.contains(&outcome.log_path));
    }

    #[tokio::test]
    async fn 受控进程_正式超时保留已经收到的输出并回收进程() {
        let dir = 临时目录("controlled_output_timeout");
        std::fs::write(dir.join("mode"), "timeout").unwrap();
        let paths = RunPaths::new(&dir);
        let sink = Arc::new(Mutex::new(LogSink::open(&paths.log).await.unwrap()));
        let flags = Arc::new(ReadFlags::default());
        let mut child = crate::proc::hidden_tokio(controlled_process::java())
            .current_dir(&dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take();
        let (tx, mut rx) = mpsc::channel(CHANNEL_CAPACITY);
        let pump_task = tokio::spawn(pump(
            child.stdout.take().unwrap(),
            sink.clone(),
            flags.clone(),
            tx,
        ));
        // 先从真实管道收到首行，再验证截止分支；外层时限只用于报告夹具故障。
        let first = tokio::time::timeout(Duration::from_secs(30), rx.recv())
            .await
            .expect("受控进程未在测试保护时限内输出首行")
            .expect("首行前管道已关闭");
        assert!(first.contains("preparing world"));
        let watch = Watch {
            wait_for_done: true,
            cancel: &|| false,
            progress: &|_| {},
            eula: paths.eula,
            properties: paths.properties,
            eula_preexisting: false,
            properties_preexisting: false,
            log_display: paths.log.display().to_string(),
            budget: Some(Duration::ZERO),
        };
        let outcome = supervise(&mut child, &mut stdin, &mut rx, &flags, &watch)
            .await
            .unwrap();
        确认正式超时(&outcome);
        assert!(child.try_wait().unwrap().is_some());
        pump_task.await.unwrap();
        sink.lock().await.file.flush().await.unwrap();
        assert!(std::fs::read_to_string(paths.log).unwrap().contains(&first));
        assert!(!dir.join("stopped-1").exists());
        drop(sink);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn 受控进程_正式超时没有输出仍记录失败() {
        let dir = 临时目录("controlled_silent_timeout");
        std::fs::write(dir.join("mode"), "silent_timeout").unwrap();
        let outcome = run_once_with_budget(
            controlled_process::java(),
            &dir,
            &fabric_launch(),
            &|| false,
            &|_| {},
            LaunchVerification {
                wait_for_done: true,
                budget: Some(Duration::ZERO),
                expected_mods: &std::collections::BTreeMap::new(),
            },
        )
        .await
        .unwrap();
        确认正式超时(&outcome);
        assert!(!outcome.log_truncated);
        assert_eq!(std::fs::metadata(&outcome.log_path).unwrap().len(), 0);
        let record: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&outcome.observation_path).unwrap()).unwrap();
        assert_eq!(record["termination_reason"], "timed-out");
        assert_eq!(record["failure"].as_str(), outcome.failure.as_deref());
        assert!(!dir.join("stopped-1").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn 受控进程_创建失败仍为基础设施错误() {
        let dir = 临时目录("controlled_spawn_failure");
        let error = run_once(
            &dir.join("不存在的java.exe"),
            &dir,
            &fabric_launch(),
            true,
            &|| false,
            &|_| {},
        )
        .await
        .unwrap_err();
        assert!(!error.is_cancelled());
        assert!(error.to_string().contains("无法启动 Java"));
        assert!(!dir.join("server.properties").exists());
        assert!(!dir.join(RECOVERY_NAME).exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn 受控进程_预写首启零码无就绪必须保留失败事实() {
        let dir = 临时目录("controlled_zero_first");
        std::fs::write(dir.join("mode"), "zero_first").unwrap();
        std::fs::write(dir.join("eula.txt"), "eula=true\n").unwrap();
        std::fs::write(dir.join("server.properties"), "server-port=25565\n").unwrap();
        let outcome = run_once(
            controlled_process::java(),
            &dir,
            &fabric_launch(),
            false,
            &|| false,
            &|_| {},
        )
        .await
        .unwrap();
        assert!(!outcome.reached_done);
        let failure = outcome
            .failure
            .expect("两文件已预写时，退出码0不能替代真实Done");
        assert!(failure.contains("就绪标志前退出"));
        assert!(failure.contains("退出码 0"));
        assert!(
            std::fs::read_to_string(outcome.log_path)
                .unwrap()
                .contains("startup ended before readiness")
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn 受控进程_缺失配置正常补齐仍兼容纯生成模式() {
        for (eula, properties) in [(false, false), (true, false), (false, true), (true, true)] {
            let dir = 临时目录(&format!("controlled_generate_{eula}_{properties}"));
            std::fs::write(dir.join("mode"), "generate_only").unwrap();
            if eula {
                std::fs::write(dir.join("eula.txt"), "eula=true\n").unwrap();
            }
            if properties {
                std::fs::write(dir.join("server.properties"), "server-port=25565\n").unwrap();
            }
            let outcome = run_once(
                controlled_process::java(),
                &dir,
                &fabric_launch(),
                false,
                &|| false,
                &|_| {},
            )
            .await
            .unwrap();
            assert!(!outcome.reached_done);
            assert!(outcome.eula_generated && outcome.properties_generated);
            assert_eq!(
                outcome.failure.is_some(),
                eula && properties,
                "仅两文件均预写时必须等Done，原状态 eula={eula} properties={properties}"
            );
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[tokio::test]
    async fn 每轮独立日志和记录包含真实终止原因() {
        let dir = 临时目录("independent_attempts");
        std::fs::write(dir.join("mode"), "fail").unwrap();
        let first = run_once(
            controlled_process::java(),
            &dir,
            &fabric_launch(),
            true,
            &|| false,
            &|_| {},
        )
        .await
        .unwrap();
        std::fs::write(dir.join("mode"), "zero_second").unwrap();
        let second = run_once(
            controlled_process::java(),
            &dir,
            &fabric_launch(),
            true,
            &|| false,
            &|_| {},
        )
        .await
        .unwrap();
        assert_ne!(first.attempt_id, second.attempt_id);
        assert_ne!(first.log_path, second.log_path);
        assert_eq!(first.exit_code, Some(1));
        assert_eq!(second.exit_code, Some(0));
        assert_eq!(
            second.termination_reason,
            TerminationReason::ExitedBeforeReady
        );
        assert!(!second.log_truncated);
        assert!(second.duration_ms > 0);
        let first_text = std::fs::read_to_string(first.log_path).unwrap();
        let second_text = std::fs::read_to_string(second.log_path).unwrap();
        assert!(first_text.contains("examplelib"));
        assert!(!second_text.contains("examplelib"));
        let record: serde_json::Value =
            serde_json::from_slice(&std::fs::read(second.observation_path).unwrap()).unwrap();
        assert_eq!(record["termination_reason"], "exited-before-ready");
        assert_eq!(record["exit_code"], 0);
        assert_eq!(record["attempt_id"], second.attempt_id);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn 取消和超时保留各自独立观察记录() {
        let dir = 临时目录("attempt_termination");
        std::fs::write(dir.join("mode"), "timeout").unwrap();
        let timed_out = run_once_with_budget(
            controlled_process::java(),
            &dir,
            &fabric_launch(),
            &|| false,
            &|_| {},
            LaunchVerification {
                wait_for_done: true,
                budget: Some(Duration::from_millis(100)),
                expected_mods: &std::collections::BTreeMap::new(),
            },
        )
        .await
        .unwrap();
        assert_eq!(timed_out.termination_reason, TerminationReason::TimedOut);
        assert!(
            run_once(
                controlled_process::java(),
                &dir,
                &fabric_launch(),
                true,
                &|| true,
                &|_| {}
            )
            .await
            .is_err()
        );
        let records: Vec<serde_json::Value> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("启动验证记录-")
            })
            .map(|entry| serde_json::from_slice(&std::fs::read(entry.path()).unwrap()).unwrap())
            .collect();
        assert_eq!(records.len(), 2);
        assert!(
            records
                .iter()
                .any(|record| record["termination_reason"] == "cancelled")
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn 日志总量和单行截断可观察且不污染其他轮() {
        let dir = 临时目录("attempt_caps");
        let first_path = RunPaths::new(&dir).log;
        let mut first = LogSink::open(&first_path).await.unwrap();
        first.written = LOG_LIMIT_BYTES;
        first.append("被截断的旧轮").await.unwrap();
        assert!(first.capped);
        let second_path = RunPaths::new(&dir).log;
        let second = Arc::new(Mutex::new(LogSink::open(&second_path).await.unwrap()));
        let flags = Arc::new(ReadFlags::default());
        let (tx, mut rx) = mpsc::channel(2);
        let input = vec![b'x'; LINE_LIMIT_BYTES + 100];
        pump(input.as_slice(), second.clone(), flags.clone(), tx).await;
        assert!(flags.line_truncated.load(Ordering::Relaxed));
        assert_eq!(rx.recv().await.unwrap().len(), LINE_LIMIT_BYTES);
        assert!(!second.lock().await.capped);
        drop(first);
        drop(second);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /* ── 完成标志 ── */

    #[test]
    fn 完成标志_标准行算就绪() {
        for line in [
            r#"[12:34:56] [Server thread/INFO]: Done (12.345s)! For help, type "help""#,
            r#"[Server/INFO]: Done (12s)! For help, type "help" or "?""#,
            r#"[12:34:56.321] [Server thread/INFO] [minecraft/DedicatedServer]: Done (12.345s)! For help, type "help""#,
            r#"[09Dec2026 01:14:11.221] [Server thread/INFO] [net.minecraft.server.dedicated.DedicatedServer/]: Done (12.345s)! For help, type "help""#,
        ] {
            assert!(is_server_ready_line(line), "不能识别：{line}");
        }
    }

    #[test]
    fn 完成标志_仅帮助文案和子任务完成不能证明整服就绪() {
        for line in [
            r#"[Server thread/INFO]: For help, type "help""#,
            "[Server thread/INFO]: Recipe loading Done (0.3s)!",
            r#"[Server thread/INFO]: Done (12 entries)! For help, type "help""#,
            "[Server thread/INFO]: Done (0.1s)! Recipe loading finished",
            r#"[Server thread/INFO]: Done (0.1s)! For help, type "help" after recipes load"#,
            r#"[Server thread/INFO] [example/RecipeLoader]: Done (0.1s)! For help, type "help""#,
            r#"[main/INFO]: [Server thread/INFO]: Done (0.1s)! For help, type "help""#,
        ] {
            assert!(!is_server_ready_line(line), "不该判成就绪：{line}");
        }
    }

    #[test]
    fn 完成标志_忽略大小写() {
        assert!(is_server_ready_line(
            r#"[12:34:56] [SERVER THREAD/INFO]: DONE (1.2s)! FOR HELP, TYPE "HELP""#
        ));
    }

    /// 没有服务端主线程前缀的行一律不算就绪。
    ///
    /// 这是防「假报成功」的关键：模组在初始化阶段打印的 `Done (...)!`
    /// 与真正的就绪标志长得一模一样，只有线程前缀能区分。
    #[test]
    fn 完成标志_没有服务端线程前缀不算就绪() {
        for line in [
            // 模组/渲染线程打印的、形似完成标志的行
            "[Render thread/INFO] Model baking Done (120 entries)!",
            "Task Done (0.3s)!",
            "[main/INFO]: Recipe loading Done (12 entries)!",
            r#"For help, type "help""#,
            // 客户端的 Server thread 前缀不该出现在服务端日志里，
            // 但即便出现，缺完成标志本身也不该命中
            "[12:34:56] [Server thread/INFO]: Preparing level \"world\"",
        ] {
            assert!(
                !is_server_ready_line(line),
                "没有服务端主线程前缀（或缺少完成标志）时不该判就绪：{line}"
            );
        }
    }

    #[test]
    fn 启动中的日志不算就绪() {
        for line in [
            "[12:34:50] [Server thread/INFO]: Starting minecraft server version 1.20.1",
            r#"[12:34:51] [Server thread/INFO]: Preparing level "world""#,
            "[12:34:52] [Server thread/INFO]: Stopping the server",
            // 有 Done ( 但没有 )!，也不是 for help 那半句
            "[12:34:53] [Server thread/INFO]: Done (12.3s)",
            "",
            "随便一行中文日志",
        ] {
            assert!(!is_server_ready_line(line), "不该判成就绪：{line}");
        }
    }

    /* ── EULA 提示 ── */

    #[test]
    fn eula_提示_完整提示语算命中() {
        let line = "[12:34:56] [Server thread/ERROR]: You need to agree to the EULA in order to run the server. Go to eula.txt for more info.";
        assert!(is_eula_hint_line(line));
        assert!(is_eula_hint_line("You need to agree to the EULA"));
    }

    #[test]
    fn eula_提示_提到文件名也算命中() {
        assert!(is_eula_hint_line(
            "[12:34:56] [Server thread/WARN]: see eula.txt for details"
        ));
        assert!(is_eula_hint_line("EULA.TXT 不存在"));
    }

    #[test]
    fn eula_提示_已同意的行不算() {
        // 写了 eula=true 的正常日志不能被当成失败原因
        assert!(!is_eula_hint_line("eula=true"));
        assert!(!is_eula_hint_line(
            "[12:34:56] [Server thread/INFO]: Written eula.txt with eula=true"
        ));
        assert!(!is_eula_hint_line(
            "[12:34:50] [Server thread/INFO]: Starting minecraft server version 1.20.1"
        ));
        assert!(!is_eula_hint_line(""));
    }

    /* ── win_args.txt 查找 ── */

    /* ── 启动参数 ── */

    #[test]
    fn fabric_参数顺序固定() {
        let dir = 临时目录("args_fabric");
        let args = launch_args(&dir, &fabric_launch()).unwrap();
        let joined: Vec<String> = args
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();

        assert_eq!(
            joined,
            vec![
                "@user_jvm_args.txt",
                "-jar",
                "fabric-server-launch.jar",
                "nogui"
            ]
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 原生验证同样在基线后按_variables_覆盖合法内存() {
        let dir = 临时目录("args_variables_memory");
        std::fs::write(
            dir.join("variables.txt"),
            "XMS=00032m\nXMX=64M\nEXTRA_JVM_ARGS=-D旧配置=不执行\n",
        )
        .unwrap();
        let args = launch_args(&dir, &fabric_launch()).unwrap();
        assert_eq!(
            args,
            [
                "@user_jvm_args.txt",
                "-Xms32M",
                "-Xmx64M",
                "-jar",
                "fabric-server-launch.jar",
                "nogui",
            ]
            .map(OsString::from)
        );
        std::fs::write(dir.join("variables.txt"), "XMS=非法\nXMX=\n").unwrap();
        assert_eq!(launch_args(&dir, &fabric_launch()).unwrap().len(), 4);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn forge_参数用绝对路径引用_win_args() {
        let dir = 临时目录("args_forge");
        let win = dir
            .join("libraries")
            .join("net")
            .join("minecraftforge")
            .join("forge")
            .join("1.20.1-47.4.0")
            .join("win_args.txt");
        造文件(&win);

        let relative = win.strip_prefix(&dir).unwrap();
        let launch = RuntimeLaunch::ArgFiles {
            loader: triage_core::Loader::Forge,
            windows: relative.to_owned(),
            unix: Some(relative.to_owned()),
        };
        let args = launch_args(&dir, &launch).unwrap();
        assert_eq!(args.len(), 3);
        assert_eq!(args[0], OsString::from("@user_jvm_args.txt"));
        assert_eq!(args[2], OsString::from("nogui"));

        let second = args[1].to_string_lossy().into_owned();
        assert!(second.starts_with('@'), "win_args 要用 @ 引用：{second}");

        // 工作目录虽然会设成 out_dir，@ 后面的路径仍必须是绝对的：
        // 相对路径在 Forge 自己的参数展开里解析不出来
        let path = Path::new(&second[1..]);
        assert!(path.is_absolute(), "win_args 必须给绝对路径：{second}");
        assert_eq!(path, win);

        let _ = std::fs::remove_dir_all(&dir);
    }

    /* ── 行缓冲与结果填充 ── */

    #[test]
    fn 单行超过上限被截断() {
        // 短行原样保留
        let mut line = Vec::new();
        let mut truncated = false;
        push_capped(&mut line, &mut truncated, b"hello");
        assert_eq!(line, b"hello");
        assert!(!truncated);

        // 刚好到上限不算截断
        let mut line = Vec::new();
        let mut truncated = false;
        push_capped(&mut line, &mut truncated, &vec![b'b'; LINE_LIMIT_BYTES]);
        assert_eq!(line.len(), LINE_LIMIT_BYTES);
        assert!(!truncated);

        // 再追加就截断，且长度不再增长
        push_capped(&mut line, &mut truncated, b"overflow");
        push_capped(&mut line, &mut truncated, b"more");
        assert!(truncated);
        assert_eq!(line.len(), LINE_LIMIT_BYTES);

        // 一次喂进来超长内容也照样截到上限
        let mut line = Vec::new();
        let mut truncated = false;
        push_capped(
            &mut line,
            &mut truncated,
            &vec![b'a'; LINE_LIMIT_BYTES + 500],
        );
        assert_eq!(line.len(), LINE_LIMIT_BYTES);
        assert!(truncated);
    }

    /* ── 关停阶段的决策 ── */

    /// 关停超时后必须先补发 `stop`，不能直接强杀。
    ///
    /// 强杀会丢掉还没落盘的区块（本文件头注释自己写着「直接 kill 会留下
    /// 没保存的世界」）。这条测试盯着「补发次数用完之前不动刀」。
    #[test]
    fn 关停超时先补发再强杀() {
        // 一次都还没补发过 → 应该补发
        assert_eq!(decide_stop_action(0), StopAction::RetryStop);
        // 补发次数还没用完 → 继续补发
        assert_eq!(
            decide_stop_action(STOP_RETRY_ROUNDS - 1),
            StopAction::RetryStop
        );
        // 用完了 → 才允许强杀
        assert_eq!(decide_stop_action(STOP_RETRY_ROUNDS), StopAction::ForceKill);
        // 超出也仍然是强杀，不能回到补发（否则会无限循环）
        assert_eq!(
            decide_stop_action(STOP_RETRY_ROUNDS + 5),
            StopAction::ForceKill
        );
    }

    /* ── 首次启动的完成判据 ── */

    /// 两个文件都是「启动前没有、启动后有了」才算跑完。
    #[test]
    fn 首次启动要求文件是新生成的() {
        // 正常情况：之前都没有，跑完之后都有了
        assert!(first_run_goal_reached(false, true, false, true));

        // 关键回归：文件在启动前就存在（重复构建），跑完还是存在
        // ——不能算「本次生成了」，否则进程刚 spawn 就被杀，一步白跑
        assert!(
            !first_run_goal_reached(true, true, true, true),
            "文件本来就存在时不该判成已完成，否则首次启动一步会白跑"
        );

        // 只生成了一个也不算
        assert!(!first_run_goal_reached(false, true, false, false));
        assert!(!first_run_goal_reached(false, false, false, true));

        // 一个已预写、另一个本次补齐，也属于配置生成完成。
        assert!(first_run_goal_reached(true, true, false, true));
        assert!(first_run_goal_reached(false, true, true, true));
    }

    /* ── 超时话术 ── */

    /// 两个阶段的超时原因不同，报错话术必须跟着阶段走。
    #[test]
    fn 超时话术按阶段区分() {
        let ready = timeout_message(true, "D:/srv/启动验证日志.txt");
        assert!(ready.contains("没有报告就绪"), "实际：{ready}");
        assert!(
            ready.contains("模组与服务端版本不匹配"),
            "要给排查线索：{ready}"
        );

        let first = timeout_message(false, "D:/srv/启动验证日志.txt");
        assert!(first.contains("没有生成 eula.txt"), "实际：{first}");
        assert!(
            !first.contains("模组与服务端版本不匹配"),
            "两个阶段的话术不能混"
        );

        // 两者都要带上日志路径——没有它用户无从下手
        assert!(ready.contains("启动验证日志.txt"));
        assert!(first.contains("启动验证日志.txt"));
    }

    /* ── 强制结束的结果标记 ── */

    /// 强杀必须让上层看得见，不能悄悄当成一次干净的验证。
    #[test]
    fn 强制结束会打上标记() {
        let dir = 临时目录("forced");
        let cancel = || false;
        let progress = |_: &str| {};
        let paths = RunPaths::new(&dir);
        let watch = Watch {
            wait_for_done: true,
            cancel: &cancel,
            progress: &progress,
            eula: paths.eula.clone(),
            properties: paths.properties.clone(),
            eula_preexisting: false,
            properties_preexisting: false,
            log_display: paths.log.display().to_string(),
            budget: None,
        };

        // 正常结束：没有标记
        assert!(!build_outcome(true, &watch).forced_stop);
        // 强杀结束：有标记，但「启动已验证」这件事仍然为真
        let forced = build_outcome_forced(true, &watch);
        assert!(forced.forced_stop);
        assert!(
            forced.reached_done,
            "强杀不代表启动失败——完成标志确实出现过"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 结果里的文件标志按实际存在填写() {
        let dir = 临时目录("outcome");
        std::fs::write(dir.join("eula.txt"), b"eula=true\n").unwrap();

        let cancel = || false;
        let progress = |_: &str| {};
        let paths = RunPaths::new(&dir);
        let watch = Watch {
            wait_for_done: true,
            cancel: &cancel,
            progress: &progress,
            eula: paths.eula.clone(),
            properties: paths.properties.clone(),
            eula_preexisting: false,
            properties_preexisting: false,
            log_display: paths.log.display().to_string(),
            budget: None,
        };

        let outcome = build_outcome(false, &watch);
        assert!(outcome.eula_generated);
        assert!(
            !outcome.properties_generated,
            "server.properties 没建出来，不能报成已生成"
        );
        assert!(!outcome.reached_done);
        assert!(!outcome.forced_stop, "没走强制结束路径时不该标记");
        assert!(outcome.log_path.contains(VALIDATION_LOG_NAME));
        assert!(
            Path::new(&outcome.log_path)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("txt"))
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
