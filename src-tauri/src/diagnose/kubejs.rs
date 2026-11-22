//! 从本轮日志的一条报错中读取 KubeJS 虚拟路径和行号，不访问脚本文件。

/// `Err` 表示出现脚本报错但不能唯一安全定位；不能忽略它而选择另一条报错。
fn parse(line: &str) -> Result<Option<(String, u32)>, ()> {
    if !["kubejs", "KubeJS", "_scripts"]
        .iter()
        .any(|s| line.contains(s))
    {
        return Ok(None);
    }
    if line.len() > 8192 {
        return Err(());
    }
    let lower = line.to_ascii_lowercase();
    if lower.contains("/info]")
        || lower.contains("[info]")
        || ![
            "failed to load java class",
            "error:",
            "exception:",
            "error in script",
            "syntaxerror",
            "referenceerror",
            "typeerror",
        ]
        .iter()
        .any(|marker| lower.contains(marker))
    {
        return Ok(None);
    }
    let mut tokens = line
        .split(|ch: char| {
            ch.is_whitespace() || matches!(ch, '\'' | '"' | '(' | ')' | '[' | ']' | ',')
        })
        .filter(|s| s.contains(".js#"));
    let token = tokens.next().ok_or(())?;
    if tokens.next().is_some() {
        return Err(());
    }
    let (path, position) = token.split_once('#').ok_or(())?;
    let position = position.strip_suffix(':').unwrap_or(position);
    if !position.bytes().all(|b| b.is_ascii_digit()) {
        return Err(());
    }
    let number = position.parse::<u32>().ok().filter(|n| *n != 0).ok_or(())?;
    let path = path.strip_prefix("kubejs/").unwrap_or(path);
    for scope in ["startup_scripts", "server_scripts"] {
        let Some(relative) = path
            .strip_prefix(scope)
            .and_then(|p| p.strip_prefix([':', '/']))
        else {
            continue;
        };
        if relative.len() <= 256
            && std::path::Path::new(relative)
                .extension()
                .is_some_and(|ext| ext == "js")
            && relative.split('/').all(safe_segment)
        {
            return Ok(Some((format!("kubejs/{scope}/{relative}"), number)));
        }
    }
    Err(())
}

fn safe_segment(part: &str) -> bool {
    let stem = part.split('.').next().unwrap_or("").to_ascii_uppercase();
    !stem.is_empty()
        && !["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str())
        && !["COM", "LPT"].iter().any(|p| {
            stem.strip_prefix(p).is_some_and(|s| {
                matches!(
                    s,
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
        })
        && !part.ends_with('.')
        && part
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

pub(super) fn location(line: &str) -> Option<(String, u32)> {
    parse(line).ok().flatten()
}

/// 其他线程的报错、加载器的独立故障或不能关联的异常链，均不作为该脚本的证据。
fn separate_failure(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    [
        "/error]",
        "[error]",
        "/fatal]",
        "[fatal]",
        "exception:",
        "error:",
        "caused by:",
        "could not execute entrypoint",
        "which is missing",
        "but it is not installed",
        "incompatible mod set",
        "missing or unsupported mandatory dependencies",
        "could not reserve enough space",
        "failed to start",
        "duplicate mod",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
}

pub(crate) fn kubejs_location(log: &str) -> Option<(String, u32)> {
    let mut unique = None;
    for line in log.lines() {
        if let Some(candidate) = parse(line).ok()? {
            if unique.as_ref().is_some_and(|old| *old != candidate) {
                return None;
            }
            unique = Some(candidate);
        } else if separate_failure(line) {
            return None;
        }
    }
    unique
}

#[cfg(test)]
mod tests {
    use super::super::{FailureKind, diagnose};
    use super::*;

    #[test]
    fn 同一报错行定位脚本且不提出旁置动作() {
        for path in [
            "startup_scripts:配方/机器.js",
            "kubejs/startup_scripts/配方/机器.js",
        ] {
            let text = format!("[KubeJS/ERROR] {path}#17: Failed to load Java class 'example.Bad'");
            let d = diagnose(&text, false).unwrap();
            assert_eq!(d.kind, FailureKind::ScriptIssue);
            assert!(d.summary.contains("kubejs/startup_scripts/配方/机器.js"));
            assert!(d.summary.contains("17"));
            assert_eq!(d.highlights, [text.as_str()]);
            assert!(d.kind.advice().contains("不隔离"));
            assert!(diagnose(&text, true).is_none());
        }
    }

    #[test]
    fn 旁置必须唯一且同轮其他报错不能被忽略() {
        let line = "[KubeJS/ERROR] server_scripts:正常/配方.js#7: TypeError: x";
        assert_eq!(
            kubejs_location(&format!("{line}\n{line}")),
            Some(("kubejs/server_scripts/正常/配方.js".into(), 7))
        );
        for other in [
            "[ERROR] startup_scripts:x.js#3: TypeError: y",
            "[KubeJS/ERROR] Failed to load Java class 'x.Y'",
            "[其他线程/ERROR]: registry 失败",
            "Caused by: java.io.IOException: 拒绝写入",
            "- Mod '宿主' (host) 1 requires any version of lib, which is missing!",
            "client_scripts:x.js#3: TypeError: y",
            "server_scripts:CON.js#2: TypeError: y",
            "server_scripts:LPT².js#2: TypeError: y",
            "startup_scripts:x.js#2 startup_scripts:y.js#2 TypeError: y",
        ] {
            assert!(
                kubejs_location(&format!("{line}\n{other}")).is_none(),
                "{other}"
            );
        }
    }

    #[test]
    fn 不按目录时间跨行猜测也不接受越界定位() {
        for log in [
            "[INFO] startup_scripts:test.js#3 loaded successfully",
            "[INFO] server_scripts:test.js#2\n[ERROR] Failed to load Java class 'x.Y'",
            "[ERROR] Failed to load Java class 'x.Y'",
            "[ERROR] server_scripts:../test.js#3: TypeError: x",
            "[ERROR] C:/user/kubejs/server_scripts/test.js#3: TypeError: x",
            "[ERROR] startup_scripts:test.js#0: TypeError: x",
            "[ERROR] startup_scripts:test.js#321a TypeError: x",
            "[ERROR] startup_scripts:test.js#4294967297: TypeError: x",
        ] {
            assert_ne!(
                diagnose(log, false).unwrap().kind,
                FailureKind::ScriptIssue,
                "{log}"
            );
        }
    }
}
