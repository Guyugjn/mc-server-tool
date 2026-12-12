//! 系统文件与剪贴板集成。

/* ───────────────────────── 系统集成 ───────────────────────── */

// 下面几个命令都会启动外部程序。**全部经 `crate::proc`**：
// 这个程序是 GUI 子系统，启动控制台程序时不加隐藏标志会闪黑框。
// 这几种调用恰好都是「用户点一下才发生」，闪一次也不算灾难，
// 但既然有统一入口，就不该留着零散的不一致。

/// 在资源管理器里定位一个文件。
///
/// 目标的路径本身是用户给的，能不能打开取决于系统。所以这里**等它退出**
/// 并检查退出码：`explorer /select` 在路径不存在时会返回非 0，
/// 而只 `spawn` 不等待的实现会让前端拿到 `Ok(())` 并提示「已打开」——
/// 用户点了一下，什么也没发生，程序还说成功了。
#[tauri::command]
pub fn reveal_in_explorer(path: String) -> Result<(), String> {
    // ── 输入校验 ──
    //
    // 与 `open_path` 同一套口径，只有一条差别：**不接受网址**。
    // 「在资源管理器里定位一个网址」没有意义，放行只会让下游传一个
    // 不存在的路径给 `explorer /select`，然后失败得莫名其妙。
    //
    // 校验放在 `cfg` 分支之外：三个平台都要走同一套规则，
    // 否则「Windows 上被拒的路径在 macOS 上能过」会让安全边界变成平台相关的。
    let path = crate::validate::revealable_path(&path).map_err(|e| e.message())?;

    #[cfg(target_os = "windows")]
    {
        if !std::path::Path::new(&path).exists() {
            return Err(format!("这个文件不存在了：{path}"));
        }
        // 路径含双引号时无法安全拼进 /select 参数：引号会把后面的内容切断，
        // explorer 可能定位到别的目录。这种路径在 Windows 上合法（虽极罕见），
        // 所以明确拒绝并说明原因，而不是静默定位错地方。
        if path.contains('"') {
            return Err(format!(
                "这个路径含双引号，无法在资源管理器中定位：{path}。请在资源管理器里手动打开它所在的目录。"
            ));
        }
        // explorer 的 /select 参数要求路径与开关紧邻，不能拆成两个参数。
        //
        // ⚠ 路径必须用双引号包起来。`/select,` 之后的内容由 explorer 自己解析，
        // 它把逗号当参数分隔符——路径里一旦有逗号（例如 `整合包,备份`），
        // 不加引号就会被切成两段，定位到不存在的位置或直接打开上级目录。
        // 本项目处理的正是中文路径与用户自定义目录名，逗号并不罕见。
        let status = crate::proc::hidden_output("explorer")
            .arg(format!("/select,\"{path}\""))
            .status()
            .map_err(|e| format!("无法启动资源管理器：{e}"))?;
        // explorer 即使在成功时也可能返回非 0（它是个特殊的老程序），
        // 所以这里只用它做事后判断，不把非 0 一律当失败。
        if !status.success() {
            tracing::debug!(code = ?status.code(), "explorer /select 返回非零退出码");
        }
    }
    #[cfg(target_os = "macos")]
    {
        crate::proc::hidden_output("open")
            .args(["-R", &path])
            .status()
            .map_err(|e| format!("无法打开访达：{e}"))?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let parent = std::path::Path::new(&path)
            .parent()
            .map(|p| p.display().to_string())
            .unwrap_or(path);
        crate::proc::hidden_output("xdg-open")
            .arg(parent)
            .status()
            .map_err(|e| format!("无法打开文件管理器：{e}"))?;
    }
    Ok(())
}

/// 用系统默认方式打开一个目录、文件或网址。
///
/// 与 `reveal_in_explorer` 一样要检查目标是否存在：
/// 传一个不存在的路径时 explorer 什么都不会做，但程序会返回成功。
///
/// ## 安全口径（用户已拍板）
///
/// 校验是**形状校验**，不是根目录白名单：必须是绝对路径、拒绝 UNC、
/// 拒绝 Windows 设备路径、拒绝系统关键目录，但**允许任意位置的普通路径**
/// 与 `http(s)` 链接。
///
/// 为什么不加根目录白名单：那会让三个真实功能失效——打开日志文件、
/// 打开构建产物（在用户自己选的输出目录里）、打开外部链接。
/// 用户主动打开自己电脑上的某个文件本来就是这个功能该做的事；
/// 白名单挡不住恶意，只会挡住正常使用。详见 `validate` 模块头。
#[tauri::command]
pub async fn open_path(path: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || open_with_default_handler(&path))
        .await
        .map_err(|e| format!("打开任务未完成：{e}"))?
}

/// 打开便携数据下的总输出目录，尚未有产物时建立该目录。
#[tauri::command]
pub async fn open_output_root(state: tauri::State<'_, crate::AppState>) -> Result<(), String> {
    let data = state.data_dir().to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        let root = crate::data_dir::output_root(&data)?;
        open_with_default_handler(&root.to_string_lossy())
    })
    .await
    .map_err(|e| format!("打开输出目录的任务未完成：{e}"))?
}

fn open_with_default_handler(raw: &str) -> Result<(), String> {
    let path = crate::validate::openable_path(raw).map_err(|e| e.message())?;
    let url = web_url(&path)?;
    let target = url.as_ref().map_or(path.as_str(), reqwest::Url::as_str);
    if url.is_none() && !std::path::Path::new(target).exists() {
        return Err(format!("这个位置不存在了：{path}"));
    }
    // 「打开」只服务于查看：可执行/脚本类目标交给系统默认处理器等价于执行，
    // 这里在 spawn 之前就拒绝，并给出「去资源管理器里手动打开」的下一步。
    if url.is_none() && is_executable_target(std::path::Path::new(target)) {
        return Err(format!(
            "出于安全考虑，程序不会直接运行本地可执行文件：{path}。下一步：在资源管理器里手动打开它，或只查看它所在目录。"
        ));
    }

    #[cfg(target_os = "windows")]
    {
        if url.is_some() {
            open_windows_web_url(target)?;
        } else {
            crate::proc::hidden("explorer")
                .arg(target)
                .spawn()
                .map_err(|e| format!("无法打开：{e}"))?;
        }
    }
    #[cfg(target_os = "macos")]
    {
        crate::proc::hidden_output("open")
            .arg(target)
            .spawn()
            .map_err(|e| format!("无法打开：{e}"))?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        crate::proc::hidden_output("xdg-open")
            .arg(target)
            .spawn()
            .map_err(|e| format!("无法打开：{e}"))?;
    }
    Ok(())
}

fn web_url(path: &str) -> Result<Option<reqwest::Url>, String> {
    if !path.starts_with("https://") {
        if path.starts_with("http://") {
            return Err(
                "只允许打开 https 链接：明文 http 可能被中间人替换，请改用 https 地址。".into(),
            );
        }
        return Ok(None);
    }
    if path.chars().any(char::is_control) || path.contains('\\') {
        return Err("网址包含无法使用的字符。".into());
    }
    reqwest::Url::parse(path)
        .ok()
        .filter(|url| url.host_str().is_some())
        .map(Some)
        .ok_or_else(|| "无法打开：网址格式不正确。".into())
}

/// 交给系统默认处理器等价于执行的后缀。命中即拒绝直接打开。
const EXECUTABLE_EXTENSIONS: &[&str] = &[
    "exe", "com", "bat", "cmd", "msi", "msp", "scr", "pif", "cpl", "lnk", "ps1", "psm1", "vbs",
    "vbe", "js", "jse", "wsf", "wsh", "hta", "reg", "jar", "appx", "msix",
];

fn is_executable_target(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            EXECUTABLE_EXTENSIONS
                .iter()
                .any(|candidate| extension.eq_ignore_ascii_case(candidate))
        })
}

/// 一次 IPC 取回「可见 / 最小化」两个状态。
///
/// 前端的视觉生命周期每秒要兜底检查一次；分成两个 JS 侧调用就是每秒两条
/// IPC，合并成一条能让这条常驻轮询的固定开销减半。
#[tauri::command]
pub fn window_visual_state(window: tauri::WebviewWindow) -> Result<(bool, bool), String> {
    let visible = window
        .is_visible()
        .map_err(|e| format!("读取窗口可见状态失败：{e}"))?;
    let minimized = window
        .is_minimized()
        .map_err(|e| format!("读取窗口最小化状态失败：{e}"))?;
    Ok((visible, minimized))
}

#[cfg(target_os = "windows")]
fn open_windows_web_url(url: &str) -> Result<(), String> {
    let status = crate::proc::hidden("powershell.exe")
        .args([
            "-NoLogo", "-NoProfile", "-NonInteractive", "-Command",
            "$ErrorActionPreference='Stop'; $target = New-Object System.Diagnostics.ProcessStartInfo; $target.FileName = $env:MODTRIAGE_OPEN_URL; $target.UseShellExecute = $true; [void][System.Diagnostics.Process]::Start($target)",
        ])
        .env("MODTRIAGE_OPEN_URL", url)
        .status()
        .map_err(|e| format!("无法调用系统默认浏览器：{e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err("Windows 未能打开网址，请检查默认浏览器设置。".into())
    }
}

#[cfg(test)]
mod open_tests {
    use super::*;

    #[test]
    fn 百科链接保留表单查询且拒绝畸形网址() {
        let url = web_url("https://search.mcmod.cn/s?key=Randomly+TP%2B%26")
            .unwrap()
            .unwrap();
        assert_eq!(url.query_pairs().next().unwrap().1, "Randomly TP+&");
        assert!(web_url("https://").is_err());
        assert!(web_url("https://example.com/\npage").is_err());
    }

    #[test]
    fn 明文网址被拒绝而不是静默交给浏览器() {
        let error = web_url("http://example.com/a").unwrap_err();
        assert!(error.contains("https"), "{error}");
        assert!(web_url("http://bg.localhost/壁纸.png").is_err());
    }

    #[test]
    fn 可执行后缀在启动系统处理器之前被拒绝() {
        let 目录 = std::env::temp_dir().join(format!(
            "modtriage_open_guard_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        std::fs::create_dir_all(&目录).unwrap();
        for 文件名 in ["payload.exe", "run.bat", "click.lnk", "tool.JAR"] {
            let path = 目录.join(文件名);
            std::fs::write(&path, b"placeholder").unwrap();
            let error = open_with_default_handler(&path.display().to_string()).unwrap_err();
            assert!(error.contains("不会直接运行"), "{文件名}: {error}");
        }
        // 普通日志与压缩包仍按「查看」处理，只做后缀判定。
        assert!(!is_executable_target(&目录.join("server.log")));
        assert!(!is_executable_target(&目录.join("batch.zip")));
        assert!(is_executable_target(&目录.join("x.EXE")));
        std::fs::remove_dir_all(目录).unwrap();
    }
}

/// 把文本放进剪贴板。
///
/// Windows 在单个 STA 进程中直接访问剪贴板；标准输入显式按 UTF-8 解码。
/// 文本只经标准输入传递，不组成命令或参数。
#[tauri::command]
pub async fn copy_to_clipboard(text: String) -> Result<(), String> {
    const LIMIT: std::time::Duration = std::time::Duration::from_secs(5);
    #[cfg(target_os = "windows")]
    let mut command = {
        let mut command = crate::proc::hidden_tokio("powershell.exe");
        command.args([
            "-NoLogo", "-NoProfile", "-NonInteractive", "-STA", "-Command",
            "$ErrorActionPreference='Stop'; Add-Type -AssemblyName System.Windows.Forms; $reader=[IO.StreamReader]::new([Console]::OpenStandardInput(),[Text.UTF8Encoding]::new($false,$true),$false); $text=$reader.ReadToEnd(); if ($text.Length -eq 0) { [Windows.Forms.Clipboard]::Clear() } else { [Windows.Forms.Clipboard]::SetText($text) }",
        ]);
        command
    };
    #[cfg(target_os = "macos")]
    let mut command = crate::proc::hidden_tokio("pbcopy");
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut command = {
        let mut command = crate::proc::hidden_tokio("xclip");
        command.args(["-selection", "clipboard"]);
        command
    };
    write_to_stdin_command(&mut command, &text, LIMIT).await
}

/// 写入输入、排空错误输出和等待退出共享同一截止时间。
async fn write_to_stdin_command(
    cmd: &mut tokio::process::Command,
    text: &str,
    limit: std::time::Duration,
) -> Result<(), String> {
    use std::process::Stdio;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let deadline = tokio::time::Instant::now() + limit;
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("无法启动剪贴板程序：{e}"))?;

    let input = child.stdin.take();
    let errors = child.stderr.take();
    let outcome = tokio::time::timeout_at(deadline, async {
        let send = async move {
            let mut input = input.ok_or("无法打开剪贴板输入管道。")?;
            input
                .write_all(text.as_bytes())
                .await
                .map_err(|e| format!("写入剪贴板失败：{e}"))
        };
        let receive = async move {
            let mut errors = errors.ok_or("无法打开剪贴板错误输出管道。")?;
            let mut message = Vec::new();
            (&mut errors)
                .take(8192)
                .read_to_end(&mut message)
                .await
                .map_err(|e| format!("读取剪贴板程序输出失败：{e}"))?;
            tokio::io::copy(&mut errors, &mut tokio::io::sink())
                .await
                .map_err(|e| format!("读取剪贴板程序输出失败：{e}"))?;
            Ok::<_, String>(message)
        };
        let wait = async {
            child
                .wait()
                .await
                .map_err(|e| format!("等待剪贴板程序失败：{e}"))
        };
        // 输入错误不抢先丢掉非零退出码和系统诊断；三个分支都受同一截止时间约束。
        tokio::join!(send, receive, wait)
    })
    .await;

    let (write, stderr, status) = match outcome {
        Ok((write, stderr, Ok(status))) => (write, stderr?, status),
        Ok((_, _, Err(error))) => {
            reap_clipboard_process(&mut child).await;
            return Err(error);
        }
        Err(_) => {
            return Err(if reap_clipboard_process(&mut child).await {
                "剪贴板操作超时，已结束剪贴板程序。".into()
            } else {
                "剪贴板操作超时，未能确认剪贴板程序已退出。".into()
            });
        }
    };

    if !status.success() {
        let detail = String::from_utf8_lossy(&stderr).trim().to_string();
        return Err(if detail.is_empty() {
            format!("剪贴板程序退出码 {:?}", status.code())
        } else {
            format!("复制失败：{detail}")
        });
    }

    write
}

async fn reap_clipboard_process(child: &mut tokio::process::Child) -> bool {
    let cleanup = tokio::time::timeout(std::time::Duration::from_secs(1), child.kill()).await;
    if matches!(cleanup, Ok(Ok(()))) {
        true
    } else {
        tracing::warn!(?cleanup, "剪贴板程序回收未得到确认");
        false
    }
}

#[cfg(test)]
mod clipboard_tests {
    use super::*;
    use std::time::Duration;

    #[test]
    #[ignore = "仅由剪贴板回归启动的本地测试进程"]
    fn 剪贴板夹具() {
        use std::io::{Read, Write};
        match std::env::var("MODTRIAGE_CLIPBOARD_FIXTURE").as_deref() {
            Ok("慢进程") => std::thread::sleep(Duration::from_secs(10)),
            Ok("正常") => {
                std::io::stderr()
                    .write_all(&vec![b'-'; 128 * 1024])
                    .unwrap();
                let mut input = String::new();
                std::io::stdin().read_to_string(&mut input).unwrap();
                assert_eq!(input, "中文剪贴板\r\n文字".repeat(32 * 1024));
            }
            Ok("失败") => {
                std::io::stderr()
                    .write_all("合成剪贴板故障".as_bytes())
                    .unwrap();
                std::process::exit(3);
            }
            _ => (),
        }
    }

    fn clipboard_fixture(mode: &str) -> tokio::process::Command {
        let mut command = crate::proc::hidden_tokio(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "commands::system::clipboard_tests::剪贴板夹具",
                "--ignored",
                "--nocapture",
            ])
            .env("MODTRIAGE_CLIPBOARD_FIXTURE", mode);
        command
    }

    #[tokio::test]
    async fn 剪贴板同时排空错误流并传输完整的中文文本() {
        write_to_stdin_command(
            &mut clipboard_fixture("正常"),
            &"中文剪贴板\r\n文字".repeat(32 * 1024),
            Duration::from_secs(5),
        )
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn 剪贴板非零退出保留诊断() {
        let message = write_to_stdin_command(
            &mut clipboard_fixture("失败"),
            "只读回归用文字",
            Duration::from_secs(5),
        )
        .await
        .unwrap_err();
        assert!(message.contains("合成剪贴板故障"), "{message}");
    }

    #[tokio::test]
    async fn 剪贴板不读取输入或不退出均按期回收() {
        for text in [String::new(), "大块剪贴板输入".repeat(128 * 1024)] {
            let before = std::time::Instant::now();
            let message = write_to_stdin_command(
                &mut clipboard_fixture("慢进程"),
                &text,
                Duration::from_millis(200),
            )
            .await
            .unwrap_err();
            assert!(message.contains("超时，已结束"), "{message}");
            assert!(before.elapsed() < Duration::from_secs(3));
        }
    }
}
