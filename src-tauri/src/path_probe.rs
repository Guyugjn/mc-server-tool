//! 只读路径探测与输出路径安全校验。

use std::path::{Component, Path, PathBuf};

#[derive(Debug, serde::Serialize)]
pub struct PathProbe {
    pub severity: &'static str,
    pub message: String,
    pub suggested_path: Option<String>,
    pub can_continue: bool,
    pub entry_type: Option<&'static str>,
}

fn response(
    severity: &'static str,
    message: impl Into<String>,
    suggestion: Option<PathBuf>,
) -> PathProbe {
    PathProbe {
        severity,
        message: message.into(),
        suggested_path: suggestion.map(|p| p.display().to_string()),
        can_continue: severity != "error",
        entry_type: None,
    }
}

/// 解析既有祖先的真实路径，再处理尚未创建的路径段。
pub(crate) fn resolve_path(path: &Path) -> Result<PathBuf, String> {
    if !path.is_absolute() {
        return Err("请选择绝对路径".into());
    }
    let mut ancestor = path;
    let mut suffix = Vec::new();
    loop {
        match std::fs::symlink_metadata(ancestor) {
            Ok(_) => break,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let name = ancestor
                    .file_name()
                    .ok_or_else(|| format!("无法解析路径：{}", path.display()))?;
                suffix.push(name.to_os_string());
                ancestor = ancestor
                    .parent()
                    .ok_or_else(|| format!("无法解析路径：{}", path.display()))?;
            }
            Err(e) => return Err(format!("无法检查路径 {}：{e}", ancestor.display())),
        }
    }
    let mut resolved = std::fs::canonicalize(ancestor)
        .map_err(|e| format!("无法解析路径 {}：{e}", ancestor.display()))?;
    for part in suffix.iter().rev() {
        for component in Path::new(part).components() {
            match component {
                Component::Normal(p) => resolved.push(p),
                Component::CurDir => {}
                Component::ParentDir => {
                    if !resolved.pop() {
                        return Err("路径超出根目录".into());
                    }
                }
                _ => return Err("无效的路径片段".into()),
            }
        }
    }
    Ok(resolved)
}

/// 按路径段比较，Windows 比较不区分大小写。
pub(crate) fn contains_path(parent: &Path, child: &Path) -> bool {
    let mut left = parent.components();
    let mut right = child.components();
    loop {
        match (left.next(), right.next()) {
            (None, _) => return true,
            (Some(_), None) => return false,
            (Some(a), Some(b)) => {
                let equal = if cfg!(windows) {
                    a.as_os_str().to_string_lossy().to_lowercase()
                        == b.as_os_str().to_string_lossy().to_lowercase()
                } else {
                    a == b
                };
                if !equal {
                    return false;
                }
            }
        }
    }
}

pub(crate) fn validate_empty_server_output(path: &Path) -> Result<(), String> {
    if !path.is_absolute() {
        return Err("程序生成的输出路径不是绝对路径。".into());
    }
    crate::path_safety::reject_link_ancestors(path)?;
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("无法检查输出目录 {}：{e}", path.display())),
        Ok(meta) if !meta.is_dir() || crate::path_safety::is_link_or_reparse(&meta) => {
            Err("输出路径不是安全的普通目录，请检查程序旁的数据目录后重试。".into())
        }
        Ok(_) => match std::fs::read_dir(path)
            .map_err(|e| format!("无法检查输出目录 {}：{e}", path.display()))?
            .next()
        {
            None => Ok(()),
            Some(Ok(_)) => Err(format!(
                "输出目录不是空的：{}。为保护现有文件，本轮已停止，请重新生成。",
                path.display()
            )),
            Some(Err(e)) => Err(format!("无法检查输出目录 {}：{e}", path.display())),
        },
    }
}

const MOD_DIRECTORY_SAMPLE: usize = 257;

#[derive(Debug, PartialEq, Eq)]
enum JarPresence {
    Found,
    Absent,
    Unknown,
}

fn sample_jar_entries<T>(
    mut entries: impl Iterator<Item = std::io::Result<T>>,
    mut is_jar: impl FnMut(T) -> std::io::Result<bool>,
) -> JarPresence {
    let mut unreadable = false;
    for entry in entries.by_ref().take(MOD_DIRECTORY_SAMPLE) {
        match entry.and_then(&mut is_jar) {
            Ok(true) => return JarPresence::Found,
            Ok(false) => {}
            Err(_) => unreadable = true,
        }
    }
    if unreadable || entries.next().is_some() {
        JarPresence::Unknown
    } else {
        JarPresence::Absent
    }
}

fn inspect_dir(path: &Path) -> Result<JarPresence, String> {
    let entries =
        std::fs::read_dir(path).map_err(|e| format!("无法读取目录 {}：{e}", path.display()))?;
    Ok(sample_jar_entries(entries, |entry| {
        if !Path::new(&entry.file_name())
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("jar"))
        {
            return Ok(false);
        }
        let meta = entry.metadata()?;
        Ok(meta.is_file() && !crate::path_safety::is_link_or_reparse(&meta))
    }))
}

fn probe(path: &str, kind: &str, source: Option<&str>) -> PathProbe {
    let mut result = probe_inner(path, kind, source);
    if let Ok(metadata) = std::fs::metadata(path.trim()) {
        result.entry_type = if metadata.is_dir() {
            Some("directory")
        } else if metadata.is_file() {
            Some("file")
        } else {
            None
        };
    }
    result
}

fn probe_inner(path: &str, kind: &str, source: Option<&str>) -> PathProbe {
    let path = path.trim();
    if path.is_empty() || path.contains('\0') {
        return response("error", "路径为空或包含无效字符，请重新选择。", None);
    }
    let path = Path::new(path);
    if !path.is_absolute() {
        return response("error", "请选择绝对路径。", None);
    }
    if kind == "output" || kind == "server-output" {
        let resolved = match resolve_path(path) {
            Ok(p) => p,
            Err(e) => return response("error", e, None),
        };
        if path.exists() && !path.is_dir() {
            return response("error", "输出路径不是目录。", None);
        }
        if let Some(source) = source.filter(|s| !s.trim().is_empty()) {
            let source = match resolve_path(Path::new(source)) {
                Ok(p) => p,
                Err(e) => return response("error", e, None),
            };
            if contains_path(&resolved, &source)
                || (kind == "server-output" && contains_path(&source, &resolved))
            {
                return response(
                    "error",
                    "输出目录与源目录重叠，可能覆盖原文件，请选择其他目录。",
                    None,
                );
            }
        }
        if kind == "server-output"
            && let Err(e) = validate_empty_server_output(path)
        {
            return response("error", e, None);
        }
        return if path.exists() {
            response("ok", "输出目录可用。", None)
        } else {
            response(
                "ok",
                "输出目录尚不存在，将在需要时创建。也可以选择独立的自建目录。",
                None,
            )
        };
    }
    let meta = match std::fs::metadata(path) {
        Ok(m) => m,
        Err(e) => return response("error", format!("无法访问所选路径：{e}"), None),
    };
    match kind {
        "drop" => {
            if meta.is_file() || meta.is_dir() {
                response("ok", "已识别所选文件或目录。", None)
            } else {
                response("error", "所选路径不是普通文件或目录。", None)
            }
        }
        "mods" | "client" => {
            if !meta.is_dir() {
                return response("error", "请选择目录。", None);
            }
            let presence = match inspect_dir(path) {
                Ok(v) => v,
                Err(e) => return response("error", e, None),
            };
            let mods = path.join("mods");
            if kind == "mods" {
                match presence {
                    JarPresence::Found => return response("ok", "目录中发现模组文件。", None),
                    JarPresence::Unknown => {
                        return response(
                            "warning",
                            "快速检查未能核对全部目录条目，无法确定是否有模组文件。确认位置正确后可继续完整扫描。",
                            None,
                        );
                    }
                    JarPresence::Absent => {}
                }
                if std::fs::symlink_metadata(&mods).is_ok_and(|meta| {
                    meta.is_dir() && !crate::path_safety::is_link_or_reparse(&meta)
                }) && inspect_dir(&mods).is_ok_and(|v| v == JarPresence::Found)
                {
                    return response(
                        "warning",
                        "当前目录未发现模组文件，子目录 mods 中发现模组。",
                        Some(mods),
                    );
                }
                return response(
                    "warning",
                    "未在当前目录发现模组文件；可检查启动器具体实例游戏目录下的 mods 文件夹，也可继续使用当前目录。",
                    None,
                );
            }
            if mods.is_dir() {
                return response("ok", "发现客户端实例的 mods 目录。", None);
            }
            if presence == JarPresence::Found
                && path
                    .file_name()
                    .is_some_and(|n| n.eq_ignore_ascii_case("mods"))
            {
                return response(
                    "warning",
                    "所选目录可能是 mods 目录，请确认是否使用上级实例目录。",
                    path.parent().map(Path::to_path_buf),
                );
            }
            for base in [
                path.join("versions"),
                path.join(".minecraft").join("versions"),
                path.join(".minecraft"),
            ] {
                if base.is_dir() {
                    if base.join("mods").is_dir() {
                        return response(
                            "warning",
                            "所选目录可能是启动器目录，发现一个实例目录。",
                            Some(base),
                        );
                    }
                    if let Ok(entries) = std::fs::read_dir(&base) {
                        for entry in entries.take(128).flatten() {
                            let candidate = entry.path();
                            if candidate.is_dir() && candidate.join("mods").is_dir() {
                                return response(
                                    "warning",
                                    "所选目录可能是启动器目录，请选择具体实例。",
                                    Some(candidate),
                                );
                            }
                        }
                    }
                }
            }
            response(
                "warning",
                "未发现常见实例标记；请检查启动器中对应实例的游戏目录，例如 .minecraft/versions/版本目录（具体位置依启动器而异）。如确认正确仍可继续。",
                None,
            )
        }
        "java" => {
            if !meta.is_file() {
                return response("error", "请选择 Java 可执行文件。", None);
            }
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if ["java", "java.exe", "javaw.exe", "javaw"]
                .iter()
                .any(|s| name.eq_ignore_ascii_case(s))
            {
                response(
                    "warning",
                    "文件名符合 Java 运行时；检查版本时将执行该文件，请确认来源可信。",
                    None,
                )
            } else {
                response(
                    "warning",
                    "文件名不像 Java 运行时；请选择可信 JDK 或 JRE 的 bin/java.exe。检查版本会执行所选文件，请确认来源可信。",
                    None,
                )
            }
        }
        "image" => {
            if !meta.is_file() {
                return response("error", "请选择图片文件。", None);
            }
            if path.extension().and_then(|s| s.to_str()).is_some_and(|s| {
                ["png", "jpg", "jpeg", "webp", "bmp"]
                    .iter()
                    .any(|e| s.eq_ignore_ascii_case(e))
            }) {
                response("ok", "图片文件已选择。", None)
            } else {
                response(
                    "warning",
                    "文件扩展名不是常见图片格式，请确认文件内容。",
                    None,
                )
            }
        }
        _ => response("error", "不支持的路径类型。", None),
    }
}

#[tauri::command(rename_all = "snake_case")]
pub async fn probe_path(
    path: String,
    kind: String,
    source_path: Option<String>,
) -> Result<PathProbe, String> {
    tauri::async_runtime::spawn_blocking(move || probe(&path, &kind, source_path.as_deref()))
        .await
        .map_err(|e| format!("路径检查失败：{e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    struct TestRoot(PathBuf);
    impl TestRoot {
        fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for TestRoot {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn root() -> TestRoot {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "modtriage_path_probe_{}_{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&dir).unwrap();
        TestRoot(dir)
    }
    #[test]
    fn 模组抽样区分穷尽上限和读取错误() {
        let sample =
            |len, jar| sample_jar_entries((0..len).map(Ok), |index| Ok(Some(index) == jar));
        assert_eq!(sample(0, None), JarPresence::Absent);
        assert_eq!(sample(MOD_DIRECTORY_SAMPLE, None), JarPresence::Absent);
        assert_eq!(
            sample(MOD_DIRECTORY_SAMPLE, Some(MOD_DIRECTORY_SAMPLE - 1)),
            JarPresence::Found
        );
        assert_eq!(
            sample(MOD_DIRECTORY_SAMPLE + 1, Some(MOD_DIRECTORY_SAMPLE)),
            JarPresence::Unknown
        );
        assert_eq!(
            sample_jar_entries([Ok(())].into_iter(), |()| Err(std::io::Error::other(
                "属性读取失败"
            ))),
            JarPresence::Unknown
        );
    }

    #[test]
    fn 实例根能建议模组子目录且空目录只警告() {
        let dir = root();
        let mods = dir.path().join("mods");
        std::fs::create_dir(&mods).unwrap();
        std::fs::write(mods.join("中文.jar"), b"x").unwrap();
        let r = probe(dir.path().to_str().unwrap(), "mods", None);
        assert_eq!(r.severity, "warning");
        assert_eq!(r.suggested_path.as_deref(), mods.to_str());
        assert!(r.can_continue);
        assert_eq!(
            probe(dir.path().to_str().unwrap(), "client", None).severity,
            "ok"
        );
        let empty = root();
        assert!(probe(empty.path().to_str().unwrap(), "mods", None).can_continue);
    }
    #[test]
    fn 新输出可选择但重叠阻断() {
        let dir = root();
        let source = dir.path().join("mods");
        std::fs::create_dir(&source).unwrap();
        let new = dir.path().join("new");
        assert!(
            probe(
                new.to_str().unwrap(),
                "output",
                Some(source.to_str().unwrap())
            )
            .can_continue
        );
        assert!(
            !probe(
                dir.path().to_str().unwrap(),
                "output",
                Some(source.to_str().unwrap())
            )
            .can_continue
        );
    }
    #[test]
    fn 服务端非空目录阻断且普通输出不受影响() {
        let root = root();
        let output = root.path().join("服务端");
        let client = root.path().join("客户端");
        std::fs::create_dir(&output).unwrap();
        std::fs::create_dir(&client).unwrap();
        let check =
            |path: &Path, kind| probe(path.to_str().unwrap(), kind, Some(client.to_str().unwrap()));
        assert_eq!(check(&output, "server-output").severity, "ok");
        assert_eq!(
            check(&root.path().join("新服务端"), "server-output").severity,
            "ok"
        );
        std::fs::write(output.join("existing.txt"), "现有内容").unwrap();
        let blocked = check(&output, "server-output");
        assert_eq!(blocked.severity, "error");
        assert!(!blocked.can_continue);
        assert!(blocked.message.contains("不是空的"));
        assert_eq!(check(&output, "output").severity, "ok");
        assert!(!check(&client.join("子目录"), "server-output").can_continue);
        assert_eq!(
            std::fs::read_to_string(output.join("existing.txt")).unwrap(),
            "现有内容"
        );
    }
    #[test]
    fn 输出目录校验不创建或修改任何文件() {
        let root = root();
        let absent = root.path().join("新目录");
        assert!(validate_empty_server_output(&absent).is_ok());
        assert!(!absent.exists());
        std::fs::create_dir(&absent).unwrap();
        assert!(validate_empty_server_output(&absent).is_ok());
        std::fs::create_dir(absent.join("空子目录")).unwrap();
        assert!(
            validate_empty_server_output(&absent)
                .unwrap_err()
                .contains("不是空的")
        );
        assert!(absent.join("空子目录").is_dir());
        let file = root.path().join("普通文件");
        std::fs::write(&file, "保留".as_bytes()).unwrap();
        assert!(
            validate_empty_server_output(&file)
                .unwrap_err()
                .contains("普通目录")
        );
        assert_eq!(std::fs::read(file).unwrap(), "保留".as_bytes());
    }

    #[cfg(unix)]
    #[test]
    fn 输出目录拒绝符号链接祖先() {
        let root = root();
        let real = root.path().join("实际目录");
        let link = root.path().join("链接");
        std::fs::create_dir(&real).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(
            validate_empty_server_output(&link.join("新目录"))
                .unwrap_err()
                .contains("符号链接")
        );
        assert!(!real.join("新目录").exists());
    }

    #[test]
    fn 拖放按照真实类型而不是扩展名判断() {
        let dir = root();
        let zipped = dir.path().join("实例.zip");
        std::fs::create_dir(&zipped).unwrap();
        let file = dir.path().join("mods");
        std::fs::write(&file, "内容".as_bytes()).unwrap();
        assert_eq!(
            probe(zipped.to_str().unwrap(), "drop", None).entry_type,
            Some("directory")
        );
        assert_eq!(
            probe(file.to_str().unwrap(), "drop", None).entry_type,
            Some("file")
        );
        assert_eq!(
            probe(dir.path().join("missing").to_str().unwrap(), "drop", None).entry_type,
            None
        );
    }
    #[test]
    fn 缺失输入和错误类型阻断() {
        let dir = root();
        assert!(!probe(dir.path().join("不存在").to_str().unwrap(), "mods", None).can_continue);
        assert!(!probe(dir.path().to_str().unwrap(), "unknown", None).can_continue);
    }
}
