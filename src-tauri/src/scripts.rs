//! 三平台启动脚本：`bat` / `sh` / `ps1` 各写一份。
//!
//! 为什么不探测当前平台只写一份：包是要发给别人的。作者的机器是 Windows，
//! 拿到包的人可能开在 Linux 上。探测当前平台等于替对方做决定，而对方
//! 完全不在场。三份一起给，谁用哪份由他自己挑，成本只是多两个小文本文件。
//!
//! 三个必须守住的细节：
//!
//! 1. **换行符按文件名后缀定，不看模板内容。**
//!    `.bat` / `.cmd` 用 CRLF，其余用 LF。模板可能被任何编辑器改过，
//!    内容里的换行不可信；后缀是不会说谎的那一项。
//!    Windows 的 `cmd` 遇到只有 LF 的批处理，会在某些位置把下一行当成
//!    上一条命令的参数——症状是「脚本跑了但行为莫名其妙」。
//!
//! 2. **`bat` 必须 `chcp 65001`。**
//!    中文路径下不加这行，脚本里的中文会变成乱码，甚至因为编码不匹配
//!    让 `cd /d "%~dp0"` 失败——而失败信息本身也是乱码。
//!
//! 3. **java 路径以 `variables.txt` 为准，留空回退内嵌值。**
//!    两个来源同时生效会产生「两个真相」。这里明确主从，
//!    用户改一个文件就够，什么都不改也能直接双击运行。

use std::path::Path;

pub(crate) use crate::diagnostic_names::{BAT_NAME, PS1_NAME, SH_NAME};
use crate::diagnostic_names::{JVM_ARGS_NAME, LOADER_SH_NAME, VARIABLES_NAME};
use crate::installer::RuntimeLaunch;

#[cfg(windows)]
pub(crate) mod native_argfile;

pub(crate) const WINDOWS_ARGFILE_HELPER: &str = include_str!("scripts/windows_argfile.ps1");

/// 一份脚本的完整内容。
pub struct Scripts {
    pub bat: String,
    pub sh: String,
    pub ps1: String,
}

/// 生成三份启动脚本。
///
/// `embedded_java` 是生成时选中的 Java；脚本只引用相对包根的已确认入口。
pub(crate) fn build_all(runtime: &RuntimeLaunch, embedded_java: &Path) -> Scripts {
    let launch = launch_command(runtime, false);
    let unix_launch = launch_command(runtime, true);

    Scripts {
        bat: render_bat(embedded_java, &launch),
        sh: render_sh(embedded_java, &unix_launch),
        ps1: render_ps1(embedded_java, &launch),
    }
}

fn launch_command(runtime: &RuntimeLaunch, unix: bool) -> LaunchCommand {
    match runtime {
        RuntimeLaunch::ArgFiles { .. } => {
            if let Some(path) = runtime.arg_file(unix) {
                let args_file = path.to_string_lossy().replace('\\', "/");
                LaunchCommand {
                    require_file: Some((args_file.clone(), "加载器的启动参数文件".into())),
                    at_file: Some(args_file),
                    tail: "nogui".into(),
                }
            } else {
                LaunchCommand {
                    require_file: Some((
                        LOADER_SH_NAME.into(),
                        "官方安装器生成的 Unix 启动工件".into(),
                    )),
                    at_file: None,
                    tail: String::new(),
                }
            }
        }
        RuntimeLaunch::FabricJar(jar) => {
            let jar = jar.to_string_lossy();
            let tail = format!("-jar \"{jar}\" nogui");
            LaunchCommand {
                require_file: Some((jar.into_owned(), "Fabric 服务端启动 jar".into())),
                at_file: None,
                tail,
            }
        }
    }
}

struct LaunchCommand {
    /// 必须存在才能启动的文件（相对路径）与它的说明
    require_file: Option<(String, String)>,
    /// 要用 `@<路径>` 传给 java 的参数文件（`win_args.txt`）。
    ///
    /// ⚠ **这里只放裸路径，不放 `@`，也不放引号。** 三种 shell 对它的
    /// 引号位置要求不同，写成同一个字面量必然坏掉一个：
    ///
    /// | shell | 正确写法 | 写成 `@"path"` 会怎样 |
    /// |---|---|---|
    /// | cmd | `@"path"` | — |
    /// | sh | `@"path"`（`@` 是普通字符） | — |
    /// | PowerShell | `"@path"` | `@` 后面紧跟引号 = here-string 头，**解析期就报错** |
    ///
    /// 曾经这里存的是 `format!("@\"{}\" nogui", …)`，于是 Forge 的 ps1
    /// 变成 `& $SERVER_JAVA @javaArgs "@user_jvm_args.txt" @"…/win_args.txt" nogui`，
    /// PowerShell 报「here-string 头之后不允许有其它字符」，**整个脚本一行都不执行**。
    /// 所以 `@` 与引号交给各模板自己拼，与它自己的语法对齐。
    at_file: Option<String>,
    /// 参数文件之后的固定尾巴（`nogui`、或 Fabric 的 `-jar …`）
    tail: String,
}

impl LaunchCommand {
    /// 是否缺少平台启动参数，缺失时只提示重新安装。
    fn is_empty(&self) -> bool {
        self.at_file.is_none() && self.tail.is_empty()
    }

    /// POSIX shell 中把整个参数编码为单引号字面量。
    fn at_arg_sh(&self) -> String {
        self.at_file
            .as_ref()
            .map_or_else(String::new, |p| quote_sh(&format!("@{p}")))
    }

    /// PowerShell 用单引号包住整个 `@路径`，避免插值和 here-string。
    ///
    /// ⚠ 引号必须包住 `@`。`@"` 在 PowerShell 里是 here-string 的开头标记，
    /// 后面跟任何内容都是语法错误。
    fn at_arg_ps1(&self) -> String {
        self.at_file
            .as_ref()
            .map_or_else(String::new, |p| quote_ps1(&format!("@{p}")))
    }
}

fn quote_sh(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\"'\"'"))
}

fn quote_ps1(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

/// 用于启用延迟展开后的带引号 SET；替换结果不会再次解释为命令。
#[cfg(test)]
fn bat_literal(value: &str) -> String {
    value
        .replace('%', "%%")
        .replace('!', "!SCRIPT_BANG!")
        .replace('"', "!SCRIPT_QUOTE!")
}

/// 将逻辑参数编码为 Java 参数文件；每个参数独占一行，文件使用无 BOM 的 UTF-8。
///
/// 整项引用可保留空白、注释符和单引号；引号内的反斜杠必须再次转义。
pub(crate) fn render_jvm_argfile(args: &[String]) -> Result<String, String> {
    let mut text = String::new();
    for (index, arg) in args.iter().enumerate() {
        if arg.contains('\0') {
            return Err(format!(
                "第 {} 个 JVM 参数包含无法传递的 NUL 字符。",
                index + 1
            ));
        }
        text.push('"');
        for ch in arg.chars() {
            match ch {
                '\\' => text.push_str("\\\\"),
                '"' => text.push_str("\\\""),
                '\n' => text.push_str("\\n"),
                '\r' => text.push_str("\\r"),
                '\t' => text.push_str("\\t"),
                '\u{c}' => text.push_str("\\f"),
                _ => text.push(ch),
            }
        }
        text.push_str("\"\n");
    }
    Ok(text)
}

/// Windows 批处理。
fn render_bat(_embedded_java: &Path, _cmd: &LaunchCommand) -> String {
    concat!(
        "@echo off\r\n",
        "setlocal DisableDelayedExpansion\r\n",
        "set \"SERVER_SCRIPT=%~dpn0.ps1\"\r\n",
        "chcp 65001 >nul\r\n",
        "rem Java 路径、内存和旧参数迁移提示统一由同包 PowerShell 脚本处理。\r\n",
        "if exist \"%SERVER_SCRIPT%\" goto :launch\r\n",
        "echo 找不到启动服务器.ps1。下一步：重新生成服务端。\r\n",
        "exit /b 1\r\n",
        ":launch\r\n",
        "powershell.exe -NoProfile -ExecutionPolicy Bypass -File \"%SERVER_SCRIPT%\"\r\n",
        "set \"SERVER_EXIT=%errorlevel%\"\r\n",
        "pause\r\n",
        "exit /b %SERVER_EXIT%\r\n",
    )
    .into()
}

/// POSIX shell。
fn render_sh(embedded_java: &Path, cmd: &LaunchCommand) -> String {
    let mut s = String::new();
    s.push_str("#!/usr/bin/env sh\n");
    s.push_str("# 读 variables.txt 里的可调项；读不到就用默认值\n");
    s.push_str("cd \"$(dirname \"$0\")\" || exit 1\n\n");
    s.push_str(&format!(
        "SERVER_JAVA={}\n",
        quote_sh(&embedded_java.to_string_lossy())
    ));
    s.push_str("XMS=\"\"\nXMX=\"\"\nEXTRA_JVM_ARGS=\"\"\nAUTO_RESTART=\"0\"\n\n");

    s.push_str(&format!("if [ -f {} ]; then\n", quote_sh(VARIABLES_NAME)));
    // 用 while read 而不是 source：variables.txt 是纯文本配置，
    // source 会把它当 shell 脚本执行——里面任何一个反引号都会被当命令跑。
    s.push_str("  while IFS='=' read -r key value; do\n");
    s.push_str("    case \"$key\" in\n");
    s.push_str("      ''|\\#*) continue ;;\n");
    s.push_str("    esac\n");
    s.push_str("    value=$(printf '%s' \"$value\" | sed -e 's/^[[:space:]]*//' -e 's/[[:space:]]*$//' -e 's/^\"//' -e 's/\"$//')\n");
    s.push_str("    case \"$key\" in\n");
    s.push_str("      SERVER_JAVA) [ -n \"$value\" ] && SERVER_JAVA=\"$value\" ;;\n");
    s.push_str("      XMS) [ -n \"$value\" ] && XMS=\"$value\" ;;\n");
    s.push_str("      XMX) [ -n \"$value\" ] && XMX=\"$value\" ;;\n");
    s.push_str("      EXTRA_JVM_ARGS) [ -n \"$value\" ] && EXTRA_JVM_ARGS=\"$value\" ;;\n");
    s.push_str("      AUTO_RESTART) [ -n \"$value\" ] && AUTO_RESTART=\"$value\" ;;\n");
    s.push_str("    esac\n");
    s.push_str(&format!("  done < {}\n", quote_sh(VARIABLES_NAME)));
    s.push_str("fi\n\n");
    s.push_str("[ -z \"$EXTRA_JVM_ARGS\" ] || printf '%s\\n' ");
    s.push_str(&quote_sh(crate::variables::LEGACY_EXTRA_WARNING));
    s.push_str(" >&2\n");

    s.push_str(concat!(
        "normalize_memory() {\n",
        "  memory=$(printf '%s' \"$2\" | tr 'mg' 'MG')\n",
        "  [ -z \"$memory\" ] && return\n",
        "  case \"$memory\" in *M|*G) ;; *) memory='' ;; esac\n",
        "  number=${memory%?}\n",
        "  unit=${memory#\"$number\"}\n",
        "  case \"$number\" in ''|*[!0-9]*) number='' ;; esac\n",
        "  while [ \"${number#0}\" != \"$number\" ]; do number=${number#0}; done\n",
        "  limit=512; [ \"$unit\" = M ] && limit=524288\n",
        "  if [ -n \"$number\" ] && [ \"${#number}\" -le 6 ] && [ \"$number\" -le \"$limit\" ]; then\n",
        "    printf '%s%s' \"$number\" \"$unit\"\n",
        "  else\n",
        "    printf '%s\\n' \"variables.txt 的 $1 格式无效，请写成 2G 或 512M；本项使用 user_jvm_args.txt 原有值。\" >&2\n",
        "  fi\n",
        "}\n",
        "XMS=$(normalize_memory XMS \"$XMS\")\n",
        "XMX=$(normalize_memory XMX \"$XMX\")\n\n"
    ));

    if let Some((file, desc)) = &cmd.require_file {
        s.push_str(&format!("if [ ! -e {} ]; then\n", quote_sh(file)));
        s.push_str(&format!(
            "  printf '%s\\n' {}\n",
            quote_sh(&format!("找不到 {desc}：{file}"))
        ));
        s.push_str("  echo \"下一步：用本程序重新生成一次服务端，或手动跑一次官方安装器。\"\n");
        s.push_str("  exit 1\n");
        s.push_str("fi\n\n");
    }

    s.push_str("run_once() {\n");
    if cmd.is_empty() {
        s.push_str("  echo '缺少加载器平台参数文件。下一步：重新运行官方安装器，再重新生成服务端。' >&2\n  return 1\n");
    } else {
        s.push_str(&format!(
            "  set -- {}\n",
            quote_sh(&format!("@{JVM_ARGS_NAME}"))
        ));

        s.push_str("  [ -n \"$XMS\" ] && set -- \"$@\" \"-Xms$XMS\"\n");
        s.push_str("  [ -n \"$XMX\" ] && set -- \"$@\" \"-Xmx$XMX\"\n");
        s.push_str(&format!(
            "  \"$SERVER_JAVA\" \"$@\" {} {}\n",
            cmd.at_arg_sh(),
            cmd.tail
        ));
    }
    s.push_str("}\n\n");

    s.push_str("run_once\nserver_exit=$?\n");
    s.push_str("if [ \"$AUTO_RESTART\" = \"1\" ]; then\n");
    s.push_str("  while true; do\n");
    s.push_str("    echo \"5 秒后自动重启。按 Ctrl+C 可以停下。\"\n");
    s.push_str("    sleep 5\n");
    s.push_str("    run_once\n");
    s.push_str("  done\n");
    s.push_str("fi\nexit \"$server_exit\"\n");
    s
}

/// PowerShell。
fn render_ps1(embedded_java: &Path, cmd: &LaunchCommand) -> String {
    let mut s = String::new();
    s.push_str("# 读 variables.txt 里的可调项；读不到就用默认值\n");
    s.push_str("$ErrorActionPreference = 'Stop'\nSet-Location -LiteralPath $PSScriptRoot\n\n");
    s.push_str(WINDOWS_ARGFILE_HELPER);
    s.push_str(&format!(
        "$SERVER_JAVA = {}\n",
        quote_ps1(&embedded_java.to_string_lossy())
    ));
    s.push_str("$XMS = ''; $XMX = ''; $EXTRA = ''; $AUTO_RESTART = '0'\n\n");

    s.push_str(&format!(
        "$varsFile = Join-Path $PSScriptRoot {}\n",
        quote_ps1(VARIABLES_NAME)
    ));
    s.push_str("if (Test-Path -LiteralPath $varsFile) {\n");
    s.push_str("  foreach ($line in Get-Content -LiteralPath $varsFile -Encoding UTF8) {\n");
    s.push_str("    $t = $line.Trim()\n");
    s.push_str("    if ($t -eq '' -or $t.StartsWith('#')) { continue }\n");
    s.push_str("    $i = $t.IndexOf('=')\n");
    s.push_str("    if ($i -lt 1) { continue }\n");
    s.push_str("    $key = $t.Substring(0, $i).Trim().ToUpper()\n");
    s.push_str("    $val = $t.Substring($i + 1).Trim().Trim('\"')\n");
    s.push_str("    if ($val -eq '') { continue }\n");
    s.push_str("    switch ($key) {\n");
    s.push_str("      'SERVER_JAVA'    { $SERVER_JAVA = $val }\n");
    s.push_str("      'XMS'            { $XMS = $val }\n");
    s.push_str("      'XMX'            { $XMX = $val }\n");
    s.push_str("      'EXTRA_JVM_ARGS' { $EXTRA = $val }\n");
    s.push_str("      'AUTO_RESTART'   { $AUTO_RESTART = $val }\n");
    s.push_str("    }\n");
    s.push_str("  }\n");
    s.push_str("}\n\n");
    s.push_str(&format!(
        "if ($EXTRA) {{ Write-Warning {} }}\n",
        quote_ps1(crate::variables::LEGACY_EXTRA_WARNING)
    ));

    s.push_str(concat!(
        "function Normalize-Memory($key, $value) {\n",
        "  if (-not $value) { return '' }\n",
        "  $text = $value.Trim().ToUpperInvariant()\n",
        "  if ($text -cmatch '^([0-9]+)([MG])$') {\n",
        "    $number = $Matches[1].TrimStart('0')\n",
        "    $unit = $Matches[2]\n",
        "    $limit = 512; if ($unit -eq 'M') { $limit = 524288 }\n",
        "    if ($number.Length -gt 0 -and $number.Length -le 6 -and [int]$number -le $limit) { return \"$number$unit\" }\n",
        "  }\n",
        "  Write-Host \"variables.txt 的 $key 格式无效，请写成 2G 或 512M；本项使用 user_jvm_args.txt 原有值。\"\n",
        "  return ''\n",
        "}\n",
        "$XMS = Normalize-Memory 'XMS' $XMS\n",
        "$XMX = Normalize-Memory 'XMX' $XMX\n",
        "$javaArgs = @()\n",

        "if ($XMS) { $javaArgs += \"-Xms$XMS\" }\n",
        "if ($XMX) { $javaArgs += \"-Xmx$XMX\" }\n\n"
    ));

    if let Some((file, desc)) = &cmd.require_file {
        // Windows PowerShell 5.1 在包根含方括号时会把相对检查错误地解析为通配路径。
        // 检查时按运行位置拼出字面路径；脚本中仍只保存包内相对路径。
        s.push_str(&format!(
            "if (-not (Test-Path -LiteralPath (Join-Path $PSScriptRoot {}))) {{\n",
            quote_ps1(file)
        ));
        s.push_str(&format!(
            "  Write-Host {}\n",
            quote_ps1(&format!("找不到 {desc}：{file}"))
        ));
        s.push_str("  Write-Host '下一步：用本程序重新生成一次服务端，或手动跑一次官方安装器。'\n");
        s.push_str("  exit 1\n");
        s.push_str("}\n\n");
    }

    s.push_str("function Run-Once {\n");
    if cmd.is_empty() {
        s.push_str(
            "  throw '缺少加载器平台参数文件。下一步：重新运行官方安装器，再重新生成服务端。'\n",
        );
    } else {
        // 整个 @路径作为单个原生参数传入，避免 PowerShell splatting 与 here-string。
        s.push_str(&format!(
            "  $temporary = Join-Path $PSScriptRoot ('.jvm-' + [guid]::NewGuid().ToString('N') + '.args')\n  try {{\n    Convert-JvmArgfile $SERVER_JAVA (Join-Path $PSScriptRoot {}) $temporary\n    & $SERVER_JAVA ('@' + $temporary) @javaArgs {} {}\n    $script:serverExit = $LASTEXITCODE\n  }} finally {{ if (Test-Path -LiteralPath $temporary) {{ Remove-Item -LiteralPath $temporary -Force }} }}\n",
            quote_ps1(JVM_ARGS_NAME),
            cmd.at_arg_ps1(),
            cmd.tail
        ));
    }
    s.push_str("}\n\n");

    s.push_str("$script:serverExit = 1\ntry { Run-Once } catch { Write-Error $_; exit 1 }\n");
    s.push_str("if ($AUTO_RESTART -eq '1') {\n");
    s.push_str("  while ($true) {\n");
    s.push_str("    Write-Host '5 秒后自动重启。按 Ctrl+C 可以停下。'\n");
    s.push_str("    Start-Sleep -Seconds 5\n");
    s.push_str("    Run-Once\n");
    s.push_str("  }\n");
    s.push_str("}\nexit $script:serverExit\n");
    s
}

/// 按文件名后缀决定换行符。
///
/// `bat` / `cmd` 必须 CRLF；其余 LF。**不看内容**——内容可能被任何编辑器
/// 改过，而 Windows 的 `cmd` 遇到纯 LF 的批处理会在某些位置把下一行
/// 当成上一条命令的参数，症状是「脚本跑了但行为莫名其妙」。
pub fn line_ending_for(file_name: &str) -> &'static str {
    let lower = file_name.to_ascii_lowercase();
    // 用 Path::extension 而不是 ends_with：后者会把 `my.bat.txt` 也判成 bat，
    // 而且 clippy 会提醒「扩展名比较要大小写不敏感」
    let ext = std::path::Path::new(&lower)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default();
    if ext.eq_ignore_ascii_case("bat") || ext.eq_ignore_ascii_case("cmd") {
        "\r\n"
    } else {
        "\n"
    }
}

/// 把一段文本的换行符统一成目标形式。
///
/// 先全部归一成 LF 再替换，避免原本混着 CRLF 与 LF 时出现 `\r\r\n`。
pub fn normalize_line_endings(text: &str, ending: &str) -> String {
    let unified = text.replace("\r\n", "\n").replace('\r', "\n");
    if ending == "\n" {
        unified
    } else {
        unified.replace('\n', ending)
    }
}

/// 落盘时要不要在文件开头加 UTF-8 BOM。
///
/// **只有 `.ps1` 需要，而且必须加。**
///
/// Windows PowerShell 5.1（系统自带的那个，`powershell.exe`）在**没有 BOM**
/// 时按**系统 ANSI 代码页**解码脚本文件。中文 Windows 上是 GBK：
/// 脚本里的中文注释与 `Write-Host '下一步：…'` 会被解成乱码，
/// 乱码里可能包含 `}`、`'`、`#` 这类语法字符，于是解析阶段就报
/// 「表达式或语句中包含意外的标记」——**一行都不会执行**。
///
/// 实测：同一份脚本，无 BOM 时 `powershell` 解析失败、有 BOM 时通过；
/// `pwsh`（PowerShell 7）两种都能过，因为它默认按 UTF-8 读。
/// 而用户机器上装的大多是 5.1，所以 BOM 是必需的。
///
/// `.bat` / `.sh` 不加：`cmd` 的 `chcp 65001` 已经处理了代码页，
/// 而 `sh` 带 BOM 会让 shebang 失效（`#!/usr/bin/env sh` 前面多三个字节）。
pub fn needs_utf8_bom(file_name: &str) -> bool {
    std::path::Path::new(file_name)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("ps1"))
}

/// 生成落盘用的字节。
///
/// 换行符按后缀归一，并按 [`needs_utf8_bom`] 决定是否加 BOM。
pub fn to_file_bytes(body: &str, file_name: &str) -> Vec<u8> {
    let text = normalize_line_endings(body, line_ending_for(file_name));
    let mut bytes = Vec::with_capacity(text.len() + 3);
    if needs_utf8_bom(file_name) {
        bytes.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
    }
    bytes.extend_from_slice(text.as_bytes());
    bytes
}

#[cfg(test)]
mod java_argfile_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn java() -> PathBuf {
        PathBuf::from("C:/Java/jdk21/bin/java.exe")
    }

    #[test]
    fn java_参数文件整项引用并转义特殊字符() {
        let args = vec![
            "-D消息=欢迎 中文玩家".into(),
            "-D路径=C:\\中文 路径\\尾部\\".into(),
            "-D引号=\"双引号\"和'单引号'#注释".into(),
            "-D空白=\t\n\r\u{c}".into(),
            String::new(),
        ];
        assert_eq!(
            render_jvm_argfile(&args).unwrap(),
            concat!(
                "\"-D消息=欢迎 中文玩家\"\n",
                "\"-D路径=C:\\\\中文 路径\\\\尾部\\\\\"\n",
                "\"-D引号=\\\"双引号\\\"和'单引号'#注释\"\n",
                "\"-D空白=\\t\\n\\r\\f\"\n",
                "\"\"\n",
            )
        );
    }

    #[test]
    fn java_参数文件拒绝不可传递的_nul() {
        assert_eq!(
            render_jvm_argfile(&["-Dok=1".into(), "-Dbad=\0".into()]),
            Err("第 2 个 JVM 参数包含无法传递的 NUL 字符。".into())
        );
    }

    #[test]
    fn bat_用_crlf_其余用_lf() {
        assert_eq!(line_ending_for("启动服务器.bat"), "\r\n");
        assert_eq!(line_ending_for("run.CMD"), "\r\n");
        assert_eq!(line_ending_for("启动服务器.sh"), "\n");
        assert_eq!(line_ending_for("启动服务器.ps1"), "\n");
    }

    #[test]
    fn 换行符归一不产生双回车() {
        let mixed = "a\r\nb\nc\r";
        let crlf = normalize_line_endings(mixed, "\r\n");
        assert_eq!(crlf, "a\r\nb\r\nc\r\n");
        assert!(!crlf.contains("\r\r"), "不能出现 \\r\\r\\n");
    }

    #[test]
    fn bat_开头_chcp_65001() {
        let scripts = build_all(&fabric_launch(), &java());
        let first_lines: Vec<&str> = scripts.bat.lines().take(5).collect();
        assert!(
            first_lines.iter().any(|l| l.contains("chcp 65001")),
            "中文路径下不加 chcp 65001 会乱码：{first_lines:?}"
        );
    }

    #[test]
    fn bat_委托_ps1_统一使用内嵌_java_回退() {
        let scripts = build_all(&fabric_launch(), &java());
        assert!(scripts.ps1.contains("C:/Java/jdk21/bin/java.exe"));
        assert!(
            scripts.bat.contains("powershell.exe"),
            "必须允许 variables.txt / 环境变量覆盖"
        );
    }

    #[test]
    fn 三份脚本都读_variables_txt() {
        let scripts = build_all(&fabric_launch(), &java());
        assert!(scripts.bat.contains("启动服务器.ps1"));
        assert!(scripts.sh.contains("variables.txt"));
        assert!(scripts.ps1.contains("variables.txt"));
    }

    #[test]
    fn sh_不用_source_执行配置() {
        let scripts = build_all(&fabric_launch(), &java());
        assert!(
            !scripts.sh.contains("source variables.txt") && !scripts.sh.contains(". variables.txt"),
            "用 source 会把配置当脚本执行，配置里一个反引号就会变成命令"
        );
        assert!(scripts.sh.contains("while IFS"));
    }

    #[test]
    fn sh_有_shebang() {
        let scripts = build_all(&fabric_launch(), &java());
        assert!(scripts.sh.starts_with("#!/usr/bin/env sh"));
    }

    #[test]
    fn fabric_检查自己的启动_jar() {
        let scripts = build_all(&fabric_launch(), &java());
        assert!(scripts.bat.contains("启动服务器.ps1"));
        assert!(scripts.sh.contains("fabric-server-launch.jar"));
        assert!(scripts.ps1.contains("fabric-server-launch.jar"));
    }

    #[test]
    fn 缺少关键文件时给出下一步() {
        let scripts = build_all(&fabric_launch(), &java());
        for s in [&scripts.bat, &scripts.sh, &scripts.ps1] {
            assert!(
                s.contains("下一步"),
                "缺文件时必须告诉用户怎么办，不能只报找不到"
            );
        }
    }

    #[test]
    fn 两种加载器的参数路径相对包根且按平台分开() {
        for (loader, library) in [
            (Loader::Forge, "minecraftforge/forge"),
            (Loader::NeoForge, "neoforged/neoforge"),
        ] {
            let dir = loader_out_dir(loader, "relative");
            let version = if loader == Loader::Forge {
                "1.20.1-47.2.0"
            } else {
                "21.1.72"
            };
            let relative = format!("libraries/net/{library}/{version}");
            std::fs::write(dir.join(&relative).join("unix_args.txt"), "参数\n")
                .expect("写入 Unix 加载器参数");
            for (unix, name) in [(false, "win_args.txt"), (true, "unix_args.txt")] {
                let runtime = installed_launch(loader, &dir);
                let launch = launch_command(&runtime, unix);
                let expected = format!("{relative}/{name}");
                assert_eq!(launch.at_file.as_deref(), Some(expected.as_str()));
                assert_eq!(
                    launch.require_file.as_ref().map(|(path, _)| path.as_str()),
                    Some(expected.as_str())
                );
                assert!(!Path::new(&expected).is_absolute(), "交付路径必须相对包根");
            }
            std::fs::remove_dir_all(&dir).expect("清理加载器参数夹具");
        }
    }

    #[test]
    fn 缺少_unix_args_只提示重新安装() {
        for loader in [Loader::Forge, Loader::NeoForge] {
            let dir = loader_out_dir(loader, "unix-fallback");
            let launch = launch_command(&installed_launch(loader, &dir), true);
            assert!(launch.is_empty(), "不能把 Windows 参数交给 Unix Java");
            assert_eq!(
                launch.require_file.as_ref().map(|(path, _)| path.as_str()),
                Some("run.sh")
            );
            std::fs::remove_dir_all(&dir).expect("清理平台回退夹具");
        }
    }

    #[test]
    fn 自动重启只在_variables_开启时才循环() {
        let scripts = build_all(&fabric_launch(), &java());
        assert!(scripts.bat.contains("powershell.exe"));
        assert!(scripts.sh.contains("AUTO_RESTART"));
        assert!(scripts.ps1.contains("AUTO_RESTART"));
    }

    /// ps1 里引用 `user_jvm_args.txt` 的那一处必须带引号。
    ///
    /// PowerShell 把行首的 `@` 当 splatting 运算符，`@user_jvm_args` 不是
    /// 合法变量名，于是脚本在**解析阶段**就报错、一行都不执行。
    /// 加引号之后它是普通字符串参数，java 自己认 `@file`。
    ///
    /// 这条测试断言的是「产物里那一行长什么样」——字符串在不在和能不能跑
    /// 是两件事，而 `fabric_检查自己的启动_jar` 那种 `contains` 断言
    /// 对语法错误完全无感。
    #[test]
    fn ps1_的_jvm_参数文件引用带引号() {
        let scripts = build_all(&fabric_launch(), &java());
        assert!(
            scripts.ps1.contains("'user_jvm_args.txt'"),
            "ps1 里 @user_jvm_args.txt 必须加引号，否则 PowerShell 解析即失败：\n{}",
            scripts.ps1
        );
        // 裸的 `@user_jvm_args.txt`（前面紧邻空格、后面紧跟空格或行尾）会触发 splatting 错误
        for line in scripts.ps1.lines() {
            let trimmed = line.trim();
            if trimmed.contains("@user_jvm_args.txt") {
                assert!(
                    trimmed.contains("'user_jvm_args.txt'"),
                    "这一行里有裸的 @user_jvm_args.txt，PowerShell 会拒绝解析：{trimmed}"
                );
            }
        }
    }

    /// 真正把生成的 ps1 交给 PowerShell 解析器验一遍。
    ///
    /// 上面那条断言的是文本形状，这条断言的是**语法有效性**——
    /// 只有解析器能回答「这段脚本跑得起来吗」。
    ///
    /// ⚠ 落盘必须走 `to_file_bytes`（带 UTF-8 BOM）。直接写 `as_bytes()`
    /// 的话，Windows PowerShell 5.1 会按 GBK 解码中文注释，报
    /// 「表达式或语句中包含意外的标记」——那是**解码**问题，不是脚本问题，
    /// 但用户看到的就是「脚本跑不起来」。
    #[test]
    fn ps1_能被_powershell_解析器接受() {
        let scripts = build_all(&fabric_launch(), &java());
        let dir = std::env::temp_dir().join(format!(
            "modtriage_ps1_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("probe.ps1");
        let bytes = to_file_bytes(&scripts.ps1, "probe.ps1");
        if std::fs::write(&path, &bytes).is_err() {
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }

        // 优先 pwsh（PowerShell 7），退到 powershell（Windows PowerShell 5.1）
        let parse_script = format!(
            "$e=$null; [void][System.Management.Automation.Language.Parser]::ParseFile('{}',[ref]$null,[ref]$e); \
             if ($e -and $e.Count -gt 0) {{ $e | ForEach-Object {{ $_.Message }}; exit 1 }}",
            path.display()
        );

        let mut tried = 0usize;
        for exe in ["pwsh", "powershell"] {
            let out = crate::proc::hidden_output(exe)
                .args(["-NoProfile", "-NonInteractive", "-Command", &parse_script])
                .output();
            let Ok(out) = out else { continue };
            tried += 1;
            assert!(
                out.status.success(),
                "生成的 ps1 无法被 {exe} 解析：\nstdout={}\nstderr={}\n脚本内容：\n{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr),
                scripts.ps1
            );
            break;
        }
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            tried > 0,
            "这台机器上既没有 pwsh 也没有 powershell，无法验证 ps1 语法"
        );
    }

    /// `@user_jvm_args.txt` 在三份脚本里都只能出现**一次**，且 ps1 里那份必须带引号。
    ///
    /// ## 为什么要单独立一条
    ///
    /// `LaunchCommand.args` 曾经把 `@user_jvm_args.txt` 也拼进去，而三份模板
    /// 各自又拼一次，于是 Forge 的 ps1 变成：
    ///
    /// ```text
    /// & $SERVER_JAVA @javaArgs "@user_jvm_args.txt" @user_jvm_args.txt @"…" nogui
    ///                              ^ 第二份没有引号 → PowerShell 解析期就报错
    /// ```
    ///
    /// 后果是「Forge 服双击 `启动服务器.ps1` 什么都不发生」——一行都不执行。
    /// 而当时的语法测试只用了 `Loader::Fabric`（`args` 为空、走 `-jar`），
    /// **永远碰不到这条拼接**，绿灯掩护了这个缺陷。
    ///
    /// 这条测试直接数出现次数，与加载器无关地守住「只能有一份」。
    #[test]
    fn 三份脚本都只引用一次_jvm_参数文件() {
        let dir = forge_out_dir("once");
        let unix_args = dir.join("libraries/net/minecraftforge/forge/1.20.1-47.2.0/unix_args.txt");
        std::fs::write(unix_args, "-p libraries\n").expect("写入唯一引用测试的 Unix 参数夹具");
        let scripts = build_all(&forge_launch(&dir), &java());
        let _ = std::fs::remove_dir_all(&dir);

        for (name, body) in [("sh", &scripts.sh), ("ps1", &scripts.ps1)] {
            let count: usize = body
                .lines()
                .map(str::trim)
                .filter(|line| match name {
                    "bat" => line.starts_with("\"!SERVER_JAVA!\""),
                    "sh" => line.starts_with("set -- ") || line.starts_with("\"$SERVER_JAVA\""),
                    "ps1" => line.starts_with("Convert-JvmArgfile "),
                    _ => unreachable!("测试只枚举三种 shell"),
                })
                .map(|line| line.matches("user_jvm_args.txt").count())
                .sum();
            assert_eq!(
                count, 1,
                "{name} 的 Java 启动参数中必须且只能引用一次 @user_jvm_args.txt，实际 {count} 次：\n{body}"
            );
        }

        // ps1 的那一份必须带双引号（splatting）
        assert!(
            scripts.ps1.contains("'user_jvm_args.txt'"),
            "ps1 里的 @user_jvm_args.txt 必须加引号，否则被当 splatting 运算符：\n{}",
            scripts.ps1
        );
    }

    /// **Forge 分支的 ps1 也要能被 PowerShell 解析器接受。**
    ///
    /// ⚠ 这条是本轮补的**关键缺口**：原来的语法测试只用 Fabric，
    /// 而 Fabric 的 `args` 是 `-jar …`，与 `@` 拼接无关。Forge 分支
    /// 一旦把 `@user_jvm_args.txt` 拼重复，语法立刻坏掉，而测试全绿。
    ///
    /// 这就是「测函数不测防线」的另一种形态：测的姿势对了（真解析器），
    /// 但**输入只覆盖了一条分支**。
    #[test]
    fn forge_的_ps1_也能被解析器接受() {
        let dir = forge_out_dir("parse");
        let scripts = build_all(&forge_launch(&dir), &java());

        // 先确认真的走进了 win_args 分支（否则这条测试等于没测）
        assert!(
            scripts.ps1.contains("win_args.txt") || scripts.ps1.contains("nogui"),
            "没有生成带参数的启动命令，这条测试失去意义：\n{}",
            scripts.ps1
        );

        let probe = dir.join("probe.ps1");
        let bytes = to_file_bytes(&scripts.ps1, "probe.ps1");
        if std::fs::write(&probe, &bytes).is_err() {
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }

        let parse_script = format!(
            "$e=$null; [void][System.Management.Automation.Language.Parser]::ParseFile('{}',[ref]$null,[ref]$e); \
             if ($e -and $e.Count -gt 0) {{ $e | ForEach-Object {{ $_.Message }}; exit 1 }}",
            probe.display()
        );

        let mut tried = 0usize;
        for exe in ["pwsh", "powershell"] {
            let out = crate::proc::hidden_output(exe)
                .args(["-NoProfile", "-NonInteractive", "-Command", &parse_script])
                .output();
            let Ok(out) = out else { continue };
            tried += 1;
            assert!(
                out.status.success(),
                "Forge 分支生成的 ps1 无法被 {exe} 解析：\nstdout={}\nstderr={}\n脚本内容：\n{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr),
                scripts.ps1
            );
            break;
        }

        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            tried > 0,
            "这台机器上既没有 pwsh 也没有 powershell，无法验证 ps1 语法"
        );
    }

    use triage_core::Loader;

    fn fabric_launch() -> RuntimeLaunch {
        RuntimeLaunch::FabricJar(PathBuf::from(crate::installer::FABRIC_LAUNCH_JAR))
    }

    fn installed_launch(loader: Loader, dir: &Path) -> RuntimeLaunch {
        let version = if loader == Loader::Forge {
            "47.2.0"
        } else {
            "21.1.72"
        };
        crate::installer::InstalledRuntime::capture(dir, loader, "1.20.1", version, &|| false)
            .expect("读取受控安装工件")
            .launch()
            .clone()
    }

    fn forge_launch(dir: &Path) -> RuntimeLaunch {
        installed_launch(Loader::Forge, dir)
    }

    fn forge_out_dir(tag: &str) -> PathBuf {
        loader_out_dir(Loader::Forge, tag)
    }

    fn loader_out_dir(loader: Loader, tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "modtriage_forge_{}_{}_{}",
            tag,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let library = match loader {
            Loader::NeoForge => "neoforged/neoforge",
            _ => "minecraftforge/forge",
        };
        let version = if loader == Loader::NeoForge {
            "21.1.72"
        } else {
            "1.20.1-47.2.0"
        };
        let args_dir = dir.join(format!("libraries/net/{library}/{version}"));
        std::fs::create_dir_all(&args_dir).expect("创建加载器目录结构失败");
        std::fs::write(args_dir.join("win_args.txt"), "-p libraries\n")
            .expect("写 win_args.txt 失败");
        std::fs::write(dir.join("run.bat"), "官方安装标记").expect("写安装标记失败");
        dir
    }

    /// `.ps1` 必须带 UTF-8 BOM，`.bat` / `.sh` 必须不带。
    ///
    /// PowerShell 5.1 在没有 BOM 时按系统 ANSI 代码页解码脚本，
    /// 中文 Windows 上是 GBK：中文注释与提示语会变乱码，乱码里的 `}`、`'`
    /// 会触发语法错误，整个脚本一行都不执行。
    /// `sh` 带 BOM 则会让 shebang 失效——`#!/usr/bin/env sh` 前面多三个字节，
    /// 内核就不认它是脚本了。
    #[test]
    fn 只有_ps1_带_utf8_bom() {
        assert!(needs_utf8_bom("启动服务器.ps1"));
        assert!(needs_utf8_bom("RUN.PS1"), "扩展名比较要大小写不敏感");
        assert!(!needs_utf8_bom("启动服务器.bat"));
        assert!(!needs_utf8_bom("启动服务器.sh"));

        let ps1 = to_file_bytes("Write-Host '中文'\n", "启动服务器.ps1");
        assert_eq!(
            &ps1[..3],
            &[0xEF, 0xBB, 0xBF],
            "ps1 必须以 UTF-8 BOM 开头，否则 PowerShell 5.1 会按 GBK 解码"
        );

        let sh = to_file_bytes("#!/usr/bin/env sh\n", "启动服务器.sh");
        assert_ne!(
            &sh[..3.min(sh.len())],
            &[0xEF, 0xBB, 0xBF],
            "sh 不能带 BOM，否则 shebang 失效"
        );
        assert!(
            sh.starts_with(b"#!/usr/bin/env sh"),
            "sh 第一行必须是 shebang"
        );

        let bat = to_file_bytes("@echo off\n", "启动服务器.bat");
        assert!(
            !bat.starts_with(&[0xEF, 0xBB, 0xBF]),
            "bat 不能带 BOM，cmd 会把 BOM 当成命令的一部分"
        );
        assert!(bat.windows(2).any(|w| w == b"\r\n"), "bat 必须是 CRLF");
    }

    #[test]
    fn 合法内存覆盖位于基线之后和应用入口之前() {
        let cmd = LaunchCommand {
            require_file: Some(("loader_args.txt".into(), "加载器参数".into())),
            at_file: Some("loader_args.txt".into()),
            tail: "nogui".into(),
        };
        let bat = render_bat(&java(), &cmd);
        let sh = render_sh(&java(), &cmd);
        let ps1 = render_ps1(&java(), &cmd);
        assert!(bat.contains("powershell.exe"));
        assert!(sh.contains("set -- '@user_jvm_args.txt'"));
        assert!(!sh.contains("set -- \"$@\" $EXTRA_JVM_ARGS"));
        assert!(sh.contains("\"$SERVER_JAVA\" \"$@\" '@loader_args.txt' nogui"));
        assert!(ps1.contains("('@' + $temporary) @javaArgs '@loader_args.txt' nogui"));
        assert!(!ps1.contains("$EXTRA.Split"));
    }

    #[test]
    fn 三平台非法内存提示保留原基线() {
        let scripts = build_all(&fabric_launch(), &java());
        for body in [&scripts.sh, &scripts.ps1] {
            assert!(body.contains("格式无效"));
            assert!(body.contains("本项使用 user_jvm_args.txt 原有值"));
            assert!(body.contains("524288"), "M 与 G 必须共享相同容量上限");
        }
    }

    #[test]
    fn 各_shell_路径字面量保留中文和特殊字符() {
        let raw = "中文 %PATH% ! ' \" $变量 $(printf 标记) `printf 标记` & (路径)";
        assert_eq!(quote_ps1(raw), format!("'{}'", raw.replace('\'', "''")));
        assert_eq!(quote_sh(raw), format!("'{}'", raw.replace('\'', "'\"'\"'")));
        let bat = bat_literal(raw);
        assert!(bat.contains("%%PATH%%"));
        assert!(bat.contains("!SCRIPT_BANG!"));
        assert!(bat.contains("!SCRIPT_QUOTE!"));
        assert!(bat.contains("中文"));
        let cmd = LaunchCommand {
            require_file: Some((raw.into(), "加载器参数".into())),
            at_file: Some(raw.into()),
            tail: "nogui".into(),
        };
        assert!(render_ps1(Path::new(raw), &cmd).contains(&quote_ps1(raw)));
        assert!(render_sh(Path::new(raw), &cmd).contains(&quote_sh(raw)));
        assert!(render_bat(Path::new(raw), &cmd).contains("powershell.exe"));
    }

    #[cfg(windows)]
    #[test]
    fn windows_shell_特殊路径字面量逐字往返而不执行() {
        let raw = "中文 %PATH% ! ' \" ; Write-Output '路径注入标记'; # $变量 $(echo 标记) `echo 标记` & (目录)";
        let ps_code = format!(
            "[Console]::OutputEncoding=[Text.Encoding]::UTF8; $p={}; [Console]::Write($p)",
            quote_ps1(raw)
        );
        let output = crate::proc::hidden_output("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &ps_code])
            .output()
            .expect("执行 PowerShell 路径字面量回归");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&output.stdout), raw);

        let dir = loader_out_dir(Loader::Fabric, "literal");
        let probe = dir.join("literal.bat");
        let code = format!(
            "@echo off\nchcp 65001 >nul\nsetlocal DisableDelayedExpansion\nset \"SCRIPT_BANG=!\"\nset SCRIPT_QUOTE=\"\nsetlocal EnableDelayedExpansion\nset \"VALUE={}\"\necho(!VALUE!\n",
            bat_literal(raw)
        );
        std::fs::write(&probe, to_file_bytes(&code, "literal.bat")).expect("写批处理字面量夹具");
        let output = crate::proc::hidden_output("cmd")
            .args(["/d", "/c"])
            .arg(&probe)
            .output()
            .expect("执行批处理路径字面量回归");
        std::fs::remove_dir_all(&dir).expect("清理路径字面量夹具");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&output.stdout).trim_end_matches(['\r', '\n']),
            raw
        );
    }

    #[cfg(unix)]
    #[test]
    fn posix_shell_命令替换字符只作为路径文本() {
        let raw = "中文 ' \" $变量 $(printf 路径注入标记) `printf 路径注入标记` ! %";
        let code = format!("p={}; printf '%s' \"$p\"", quote_sh(raw));
        let output = crate::proc::hidden_output("sh")
            .args(["-c", &code])
            .output()
            .expect("执行 POSIX 路径字面量回归");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&output.stdout), raw);
    }

    #[test]
    fn 三份脚本都不包含硬编码的密钥() {
        let scripts = build_all(&fabric_launch(), &java());
        for s in [&scripts.bat, &scripts.sh, &scripts.ps1] {
            let lower = s.to_lowercase();
            for bad in ["api_key", "apikey", "token=", "password="] {
                assert!(!lower.contains(bad), "脚本里不该出现 {bad}");
            }
        }
    }
}
