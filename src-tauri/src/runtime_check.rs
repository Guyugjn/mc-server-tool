//! 创建主窗口前检查 Windows WebView2 基础能力。
const MIN_WEBVIEW_MAJOR: u32 = 111;

fn judge_version(value: &str) -> Result<(), String> {
    let major = value
        .split('.')
        .next()
        .and_then(|part| part.parse::<u32>().ok());
    match major {
        Some(major) if major >= MIN_WEBVIEW_MAJOR => Ok(()),
        Some(_) => Err(format!("当前 WebView2 Runtime 为 {value}，界面至少需要 {MIN_WEBVIEW_MAJOR}。请更新 Microsoft Edge WebView2 Evergreen Runtime 后重新打开。下载：https://developer.microsoft.com/microsoft-edge/webview2/")),
        None => Err("无法识别 WebView2 Runtime 版本，请安装或修复 Microsoft Edge WebView2 Evergreen Runtime 后重试。".into()),
    }
}

#[cfg(windows)]
pub(crate) fn check() -> Result<(), String> {
    let version = tauri::webview_version().map_err(|e| format!("无法使用 Microsoft Edge WebView2 Runtime：{e}。本程序的界面需要该运行时，安装浏览器本身不一定能解决。请安装或修复 Evergreen Runtime 后重试。下载：https://developer.microsoft.com/microsoft-edge/webview2/"))?;
    judge_version(&version)
}

#[cfg(not(windows))]
pub(crate) fn check() -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn 旧运行时不静默进入缺样式的界面() {
        assert!(judge_version("110.0.100.1").unwrap_err().contains("更新"));
        assert!(judge_version("111.0.100.1").is_ok());
        assert!(judge_version("145.0.1.2").is_ok());
        assert!(judge_version("145.0.1.2 beta").is_ok());
        assert!(judge_version("").is_err());
        assert!(judge_version("unknown").is_err());
    }
}
