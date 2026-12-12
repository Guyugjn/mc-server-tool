//! 实例与Java环境探测。

use crate::{builder::ClientInstance, java::JavaRuntime};

/* ───────────────────────── 搭服务端 ───────────────────────── */

#[tauri::command]
pub async fn probe_client_instance(
    root: String,
    allow_unrecognized: Option<bool>,
) -> Result<ClientInstance, String> {
    run_blocking_probe("实例探测", move || {
        probe_instance(&root, allow_unrecognized)
    })
    .await
}

async fn run_blocking_probe<T: Send + 'static>(
    label: &'static str,
    probe: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(probe)
        .await
        .map_err(|error| format!("{label}任务失败：{error}"))?
}

fn probe_instance(root: &str, allow_unrecognized: Option<bool>) -> Result<ClientInstance, String> {
    // 必须是已存在的目录：`probe` 会去读它下面的目录结构，
    // 传一个不存在的路径只会得到一堆空字段，看起来像「没装加载器」。
    let path = crate::validate::existing_dir(root)?;
    let mut instance = if allow_unrecognized.unwrap_or(false) {
        crate::builder::probe_with_confirmation(&path, true)?
    } else {
        crate::builder::probe(&path)?
    };

    // 目录结构判断不出加载器时，读几个 jar
    if instance.loader == triage_core::Loader::Unknown {
        let mods = path.join("mods");
        if mods.is_dir() {
            instance.loader = crate::builder::detect_loader_from_jars(&mods);
        }
    }

    instance.loader_capabilities = crate::builder::LoaderCapabilities::for_loader(instance.loader);
    Ok(instance)
}

#[tauri::command]
pub async fn find_java_runtimes(force: Option<bool>) -> Result<Vec<JavaRuntime>, String> {
    // `force` 为真时绕过进程内缓存：用户刚装完 Java、点「重新扫描」时用得上。
    let result = if force.unwrap_or(false) {
        crate::java::discover_fresh().await
    } else {
        crate::java::discover().await
    };
    result.map_err(|error| format!("Java 自动发现任务未完成：{error}"))
}

#[tauri::command]
pub async fn inspect_java(path: String) -> Result<JavaRuntime, String> {
    let path = run_blocking_probe("Java 路径检查", move || {
        crate::validate::existing_file(&path)
    })
    .await?;
    // 启动进程之前先挡住「任意本地可执行文件」：输出校验发生在进程已经
    // 跑起来之后，来不及阻止执行。
    if !crate::java::looks_like_java_executable(&path) {
        return Err(format!(
            "所选文件不是 Java 可执行文件：{}。下一步：选择 JDK/JRE 安装目录下的 bin\\java.exe（文件名必须是 java 或 java.exe）。",
            path.display()
        ));
    }
    crate::java::inspect(&path, "manual")
        .await
        .map_err(|error| error.user_message(&path))
}

/// 按游戏版本从已发现的 Java 里挑一个最合适的。
///
/// 前端用它做「自动选择」：用户选了客户端实例之后，不必自己在列表里
/// 判断哪个版本对得上。挑法见 `java::pick_for`——优先精确匹配，
/// 其次是最小的够用版本，绝不给更低的版本。
///
/// 返回 `None` 表示没有够用的版本（本机 Java 全低于要求），
/// 这时前端应当提示用户装一个新的，而不是替他选一个跑不起来的。
///
/// `game_version` 会先做范围校验：它不是自由文本，而是从版本列表里选的。
/// 传一个明显异常的长串（比如整段 HTML）进去只会在 `required_java_for`
/// 里做无意义的解析，提前拒掉更清楚。
#[tauri::command]
pub async fn pick_java_for(game_version: String) -> Result<Option<JavaRuntime>, String> {
    // 长度上限：真实的版本号最长也就 `1.20.4-pre2` 这个量级，
    // 32 字符已经很宽松。超长输入只可能来自异常调用。
    if game_version.len() > 32 {
        return Err(format!(
            "游戏版本号过长（{} 个字符）。下一步：从版本列表里选择，不要手工输入。",
            game_version.len()
        ));
    }

    let Some(required) = crate::builder::required_java_for(&game_version) else {
        // 版本号解析不出来就不猜，交回给用户手动选
        return Ok(None);
    };

    let runtimes = find_java_runtimes(None).await?;

    Ok(crate::java::pick_for(required, &runtimes).cloned())
}

#[tauri::command]
pub async fn list_client_worlds(
    client_root: String,
) -> Result<crate::builder::WorldListing, String> {
    tokio::task::spawn_blocking(move || {
        crate::builder::list_worlds(std::path::Path::new(&client_root))
    })
    .await
    .map_err(|e| format!("读取存档列表失败：{e}"))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(flavor = "current_thread")]
    async fn 阻塞探测不占调用线程且等待期间仍执行心跳() {
        let caller = std::thread::current().id();
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let (continue_tx, continue_rx) = std::sync::mpsc::channel();
        let probe = run_blocking_probe("受控探测", move || {
            assert_ne!(std::thread::current().id(), caller);
            started_tx.send(()).unwrap();
            continue_rx
                .recv_timeout(std::time::Duration::from_secs(5))
                .map_err(|error| format!("心跳未执行：{error}"))?;
            Ok("探测完成")
        });
        let heartbeat = async move {
            started_rx.await.unwrap();
            tokio::task::yield_now().await;
            continue_tx.send(()).unwrap();
        };
        let (result, ()) = tokio::join!(probe, heartbeat);
        assert_eq!(result.unwrap(), "探测完成");
    }

    #[tokio::test]
    async fn 探测路径错误仍通过原有结果契约返回() {
        let missing = std::env::temp_dir()
            .join(format!(
                "modtriage_missing_probe_{}_{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ))
            .display()
            .to_string();
        let expected_java = crate::validate::existing_file(&missing).unwrap_err();
        assert_eq!(
            inspect_java(missing.clone()).await.unwrap_err(),
            expected_java
        );
        let expected_instance = crate::validate::existing_dir(&missing).unwrap_err();
        assert_eq!(
            probe_client_instance(missing, None).await.unwrap_err(),
            expected_instance
        );
    }

    #[tokio::test]
    async fn 非java文件名在启动进程之前被拒绝() {
        let root = std::env::temp_dir().join(format!("modtriage_not_java_{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let target = root.join(if cfg!(windows) {
            "notepad.exe"
        } else {
            "notepad"
        });
        std::fs::write(&target, b"not a real executable").unwrap();
        let error = inspect_java(target.display().to_string())
            .await
            .unwrap_err();
        assert!(error.contains("不是 Java 可执行文件"), "{error}");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn java可执行文件名判定只认java且忽略大小写() {
        assert!(crate::java::looks_like_java_executable(
            std::path::Path::new("C:/jdk/bin/java.exe")
        ));
        assert!(crate::java::looks_like_java_executable(
            std::path::Path::new("/usr/lib/jvm/temurin/bin/java")
        ));
        assert!(crate::java::looks_like_java_executable(
            std::path::Path::new("C:/JDK/BIN/JAVA.EXE")
        ));
        assert!(!crate::java::looks_like_java_executable(
            std::path::Path::new("C:/Windows/System32/cmd.exe")
        ));
        assert!(!crate::java::looks_like_java_executable(
            std::path::Path::new("C:/Windows/System32/notepad.exe")
        ));
    }

    #[tokio::test]
    async fn 含五千文件实例异步入口保持同步探测结果() {
        let root =
            std::env::temp_dir().join(format!("modtriage_probe_5000_{}", std::process::id()));
        std::fs::create_dir_all(root.join("mods")).unwrap();
        std::fs::create_dir_all(root.join("config")).unwrap();
        for index in 0..5000 {
            std::fs::write(root.join("config").join(format!("配置{index}.txt")), b"x").unwrap();
        }
        let path = root.display().to_string();
        let expected = probe_instance(&path, Some(true)).unwrap();
        let actual = probe_client_instance(path, Some(true)).await.unwrap();
        assert_eq!(
            serde_json::to_value(actual).unwrap(),
            serde_json::to_value(expected).unwrap()
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}
