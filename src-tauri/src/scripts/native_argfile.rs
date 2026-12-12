use std::path::{Path, PathBuf};

use crate::diagnostic_names::JVM_ARGS_NAME;

/// 一轮启动独占的系统编码副本；UTF-8 权威文件始终不修改。
pub(crate) struct NativeArgfile {
    path: PathBuf,
    name: String,
}

impl NativeArgfile {
    pub(crate) fn cleanup(&self) -> Result<(), String> {
        match std::fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(format!("清理临时 Java 参数文件失败：{error}")),
        }
    }

    /// 调用方以输出目录为工作目录；只传 ASCII 文件名，避开 Java 对非 ASCII @路径的系统编码转换。
    pub(crate) fn argument(&self) -> std::ffi::OsString {
        let mut value = std::ffi::OsString::from("@");
        value.push(&self.name);
        value
    }
}

impl Drop for NativeArgfile {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_file(&self.path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(path = %self.path.display(), %error, "清理临时 Java 参数文件失败");
        }
    }
}

pub(crate) async fn prepare(java: &Path, directory: &Path) -> Result<NativeArgfile, String> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    let name = format!(
        ".jvm-{stamp}-{}-{}.args",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    );
    let temporary = NativeArgfile {
        path: directory.join(&name),
        name,
    };
    let source = directory.join(JVM_ARGS_NAME);
    let text = tokio::fs::read_to_string(&source)
        .await
        .map_err(|error| format!("准备 Java 参数文件失败：无法读取 UTF-8 参数文件：{error}"))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    if text.contains('\0') {
        return Err("准备 Java 参数文件失败：参数包含无法传递的 NUL 字符。".into());
    }
    if text.is_ascii() {
        use tokio::io::AsyncWriteExt;
        let mut file = tokio::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temporary.path)
            .await
            .map_err(|error| format!("创建临时 Java 参数文件失败：{error}"))?;
        file.write_all(text.as_bytes())
            .await
            .map_err(|error| format!("写入临时 Java 参数文件失败：{error}"))?;
        file.flush()
            .await
            .map_err(|error| format!("刷新临时 Java 参数文件失败：{error}"))?;
        drop(file);
        return Ok(temporary);
    }
    let code = format!(
        "[Console]::OutputEncoding = New-Object Text.UTF8Encoding($false)\n{}\ntry {{ Convert-JvmArgfile $env:MCST_JAVA $env:MCST_SOURCE $env:MCST_TARGET }} catch {{ [Console]::Error.WriteLine($_.Exception.Message); exit 1 }}",
        super::WINDOWS_ARGFILE_HELPER
    );
    let mut command = crate::proc::hidden_tokio("powershell.exe");
    command
        .args(["-NoProfile", "-NonInteractive", "-Command", &code])
        .env("MCST_JAVA", java)
        .env("MCST_SOURCE", &source)
        .env("MCST_TARGET", &temporary.path)
        .kill_on_drop(true);
    let output = tokio::time::timeout(std::time::Duration::from_secs(15), command.output())
        .await
        .map_err(|_| "准备 Java 参数文件超时。".to_owned())?
        .map_err(|error| format!("无法准备 Java 参数文件：{error}"))?;
    if !output.status.success() {
        return Err(format!(
            "准备 Java 参数文件失败：{}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    if !temporary.path.is_file() {
        return Err("Java 参数转码未生成临时文件，无法启动。".into());
    }
    Ok(temporary)
}
