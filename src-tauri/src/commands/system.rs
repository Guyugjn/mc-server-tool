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
    if !path.starts_with("https://") && !path.starts_with("http://") {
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
}

/// 把文本放进剪贴板。
///
/// 用命令写而不是用前端 API，是为了不引入额外插件依赖——
/// Windows 上通过 `clip` 实现，够用且零依赖。
///
/// **两个坑都必须处理，缺一不可**：
///
/// 1. `clip` 在文本包含非法字符时会失败退出。只看 spawn 成功就返回 `Ok`，
///    界面会提示「已复制」而剪贴板是空的。
/// 2. `clip` 按**控制台代码页**解码 stdin，而代码页默认是 GBK（936）。
///    直接把 UTF-8 字节喂进去，`clip` 不报错、退出码是 0，但剪贴板里
///    是乱码——`D:\我的世界` 变成 `D:\鎴戠殑涓栫晫`。只检查退出码
///    完全抓不到这个错误，而本项目处理的恰恰全是中文路径。
///
/// 所以：先 `chcp 65001` 把代码页切到 UTF-8，再跑 `clip`。
#[tauri::command]
pub fn copy_to_clipboard(text: String) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        write_to_stdin_command(
            crate::proc::hidden_output("cmd").args(["/C", "chcp 65001 >nul & clip"]),
            &text,
        )?;
    }
    #[cfg(target_os = "macos")]
    {
        write_to_stdin_command(crate::proc::hidden_output("pbcopy"), &text)?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        write_to_stdin_command(
            crate::proc::hidden_output("xclip").args(["-selection", "clipboard"]),
            &text,
        )?;
    }
    Ok(())
}

/// 把文本写进子进程的 stdin，并确认它真的成功了。
///
/// 收 `&mut Command` 而不是 `Command`：调用点普遍是
/// `hidden_output("x").args([..])` 这种链式形式，它返回的就是 `&mut Command`。
#[cfg(any(target_os = "windows", target_os = "macos", unix))]
pub(super) fn write_to_stdin_command(
    cmd: &mut std::process::Command,
    text: &str,
) -> Result<(), String> {
    use std::io::Write;

    let mut child = cmd
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("无法启动剪贴板程序：{e}"))?;

    // 写 stdin 失败时也必须把子进程回收掉，不能直接 `?` 走人。
    // `std::process::Child` 的 Drop 不会 wait，留下的是孤儿进程 +
    // 泄漏的管道句柄。这里先把错误记下来，继续走到 wait_with_output。
    let write_error = match child.stdin.take() {
        Some(mut stdin) => {
            // 写完要 drop，否则子进程等不到 EOF 会一直挂在那里
            stdin.write_all(text.as_bytes()).err()
        }
        None => None,
    };

    let out = child
        .wait_with_output()
        .map_err(|e| format!("等待剪贴板程序失败：{e}"))?;

    if let Some(e) = write_error {
        return Err(format!("写入剪贴板失败：{e}"));
    }

    if !out.status.success() {
        let detail = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if detail.is_empty() {
            format!("剪贴板程序退出码 {:?}", out.status.code())
        } else {
            format!("复制失败：{detail}")
        });
    }

    Ok(())
}
