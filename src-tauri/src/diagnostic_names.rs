//! 服务端启动工件与本机诊断的文件名约定。

use std::path::Path;

pub(crate) const INSTALL_LOG_NAME: &str = "加载器安装日志.txt";
pub(crate) const OFFICIAL_LOG_NAME: &str = "官方加载器安装日志.txt";
pub(crate) const VALIDATION_LOG_NAME: &str = "启动验证日志";
pub(crate) const OBSERVATION_NAME: &str = "启动验证记录";
pub(crate) const RECOVERY_NAME: &str = "启动验证未完成-正式属性恢复";

pub(crate) const BAT_NAME: &str = "启动服务器.bat";
pub(crate) const SH_NAME: &str = "启动服务器.sh";
pub(crate) const PS1_NAME: &str = "启动服务器.ps1";
pub(crate) const EULA_NAME: &str = "eula.txt";
pub(crate) const SERVER_PROPERTIES_NAME: &str = "server.properties";
pub(crate) const JVM_ARGS_NAME: &str = "user_jvm_args.txt";
pub(crate) const VARIABLES_NAME: &str = "variables.txt";

pub(crate) const SERVER_ICON_NAME: &str = "server-icon.png";

pub(crate) const LOADER_BAT_NAME: &str = "run.bat";
pub(crate) const LOADER_SH_NAME: &str = "run.sh";
pub(crate) const WIN_ARGS_NAME: &str = "win_args.txt";
pub(crate) const UNIX_ARGS_NAME: &str = "unix_args.txt";
pub(crate) const FABRIC_LAUNCHER_PROPERTIES_NAME: &str = "fabric-server-launcher.properties";

pub(crate) const MANAGED_LAUNCH_FILES: &[&str] =
    &[BAT_NAME, SH_NAME, PS1_NAME, JVM_ARGS_NAME, VARIABLES_NAME];
pub(crate) const LOADER_LAUNCH_FILES: &[&str] = &[
    LOADER_BAT_NAME,
    LOADER_SH_NAME,
    WIN_ARGS_NAME,
    UNIX_ARGS_NAME,
    FABRIC_LAUNCHER_PROPERTIES_NAME,
];
pub(crate) const CHECKED_LAUNCH_CONFIGS: &[&str] = &[EULA_NAME, SERVER_PROPERTIES_NAME];
pub(crate) const REPAIR_FIXED_INPUTS: &[&str] = &[JVM_ARGS_NAME, VARIABLES_NAME, EULA_NAME];

/// 只识别服务端根下用于本机排障的文件和目录。
pub(crate) fn is_local_diagnostic(relative: &Path) -> bool {
    let Some(name) = relative.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    if relative.components().count() != 1 {
        return false;
    }
    let lower = name.to_ascii_lowercase();
    matches!(name, INSTALL_LOG_NAME | OFFICIAL_LOG_NAME | RECOVERY_NAME)
        || matches!(
            lower.as_str(),
            "logs" | "crash-reports" | ".mc-launch-repair.lock"
        )
        || name.starts_with(".mc-repair-")
        || ((lower.starts_with("forge-") || lower.starts_with("neoforge-"))
            && lower.ends_with("-installer.jar.log"))
        || [(VALIDATION_LOG_NAME, ".txt"), (OBSERVATION_NAME, ".json")]
            .into_iter()
            .any(|(prefix, suffix)| {
                name.strip_suffix(suffix).is_some_and(|stem| {
                    stem == prefix
                        || stem
                            .strip_prefix(prefix)
                            .is_some_and(|id| id.starts_with('-'))
                })
            })
}
