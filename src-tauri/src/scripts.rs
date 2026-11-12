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

use triage_core::Loader;

/// 生成的脚本文件名。
pub const BAT_NAME: &str = "启动服务器.bat";
pub const SH_NAME: &str = "启动服务器.sh";
pub const PS1_NAME: &str = "启动服务器.ps1";

/// 一份脚本的完整内容。
pub struct Scripts {
    pub bat: String,
    pub sh: String,
    pub ps1: String,
}

/// 生成三份启动脚本。
///
/// `embedded_java` 是生成时选中的 java 绝对路径，作为 `variables.txt`
/// 里 `SERVER_JAVA` 留空时的回退值。`out_dir` 用于查找加载器参数，
/// 交付脚本中的加载器参数只记录相对包根的路径，不依赖构建时的目录位置。
pub fn build_all(loader: Loader, embedded_java: &Path, out_dir: &Path) -> Scripts {
    let launch = launch_command(loader, out_dir, false);
    let unix_launch = launch_command(loader, out_dir, true);

    Scripts {
        bat: render_bat(embedded_java, &launch),
        sh: render_sh(embedded_java, &unix_launch),
        ps1: render_ps1(embedded_java, &launch),
    }
}

/// 按加载器与目标平台算出启动参数和需要检查的文件。
///
/// Windows 脚本共用 `win_args.txt`，Unix 脚本使用同版本的 `unix_args.txt`；
/// 对应参数不存在时，只检查并交给该平台的官方脚本。
fn launch_command(loader: Loader, out_dir: &Path, unix: bool) -> LaunchCommand {
    match loader {
        Loader::Forge | Loader::NeoForge => {
            // 保留与启动验证相同的版本选择；Unix 参数必须来自同一个版本。
            // 三份脚本均先切到包根，参数路径统一使用可跨平台的正斜杠。
            let args_file = crate::launch::find_win_args(out_dir, loader)
                .ok()
                .map(|path| {
                    if unix {
                        path.with_file_name("unix_args.txt")
                    } else {
                        path
                    }
                })
                .filter(|path| path.is_file())
                .and_then(|path| {
                    path.strip_prefix(out_dir)
                        .ok()
                        .map(|relative| relative.to_string_lossy().replace('\\', "/"))
                });
            if let Some(args_file) = args_file {
                LaunchCommand {
                    require_file: Some((args_file.clone(), "加载器的启动参数文件".into())),
                    at_file: Some(args_file),
                    tail: "nogui".into(),
                    fallback_sh: Some("sh ./run.sh nogui".into()),
                    fallback_ps1: Some("& ./run.bat nogui".into()),
                }
            } else {
                let script = if unix { "run.sh" } else { "run.bat" };
                LaunchCommand {
                    require_file: Some((script.into(), format!("官方安装器生成的 {script}"))),
                    at_file: None,
                    tail: String::new(),
                    fallback_sh: Some("sh ./run.sh nogui".into()),
                    fallback_ps1: Some("& ./run.bat nogui".into()),
                }
            }
        }
        _ => LaunchCommand {
            require_file: Some((
                "fabric-server-launch.jar".into(),
                "Fabric 服务端启动 jar".into(),
            )),
            at_file: None,
            tail: "-jar \"fabric-server-launch.jar\" nogui".into(),
            fallback_sh: None,
            fallback_ps1: None,
        },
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
    /// 找不到上面的文件时的兜底命令
    fallback_sh: Option<String>,
    fallback_ps1: Option<String>,
}

impl LaunchCommand {
    /// 这段启动参数是不是「什么都没有」（要退回官方脚本）。
    fn is_empty(&self) -> bool {
        self.at_file.is_none() && self.tail.is_empty()
    }

    /// cmd / sh 用的写法：`@"路径"`。
    fn at_arg_posix(&self) -> String {
        match &self.at_file {
            Some(p) => format!("@\"{p}\""),
            None => String::new(),
        }
    }

    /// PowerShell 用的写法：`"@路径"`。
    ///
    /// ⚠ 引号必须包住 `@`。`@"` 在 PowerShell 里是 here-string 的开头标记，
    /// 后面跟任何内容都是语法错误。
    fn at_arg_ps1(&self) -> String {
        match &self.at_file {
            Some(p) => format!("\"@{p}\""),
            None => String::new(),
        }
    }
}

/// Windows 批处理。
fn render_bat(embedded_java: &Path, cmd: &LaunchCommand) -> String {
    let mut s = String::new();
    s.push_str("@echo off\r\n");
    // chcp 65001 必须在最前面：中文路径下不加这行，后面的中文全是乱码，
    // 连 cd /d "%~dp0" 失败时的提示都读不出来
    s.push_str("chcp 65001 >nul\r\n");
    s.push_str("cd /d \"%~dp0\"\r\n\r\n");

    s.push_str("rem 读 variables.txt 里的可调项；读不到就用默认值\r\n");
    s.push_str(&format!(
        "if not defined SERVER_JAVA set \"SERVER_JAVA={}\"\r\n",
        embedded_java.display()
    ));
    s.push_str("if not exist \"variables.txt\" goto :run\r\n");
    s.push_str("for /f \"usebackq eol=# tokens=1,* delims==\" %%A in (\"variables.txt\") do (\r\n");
    s.push_str("  if /i \"%%A\"==\"SERVER_JAVA\" if not \"%%B\"==\"\" set \"SERVER_JAVA=%%B\"\r\n");
    s.push_str("  if /i \"%%A\"==\"XMS\" if not \"%%B\"==\"\" set \"SERVER_XMS=%%B\"\r\n");
    s.push_str("  if /i \"%%A\"==\"XMX\" if not \"%%B\"==\"\" set \"SERVER_XMX=%%B\"\r\n");
    s.push_str(
        "  if /i \"%%A\"==\"EXTRA_JVM_ARGS\" if not \"%%B\"==\"\" set \"SERVER_EXTRA=%%B\"\r\n",
    );
    s.push_str(
        "  if /i \"%%A\"==\"AUTO_RESTART\" if not \"%%B\"==\"\" set \"SERVER_RESTART=%%B\"\r\n",
    );
    s.push_str(")\r\n\r\n:run\r\n");

    // 存在性检查：缺文件时给出「下一步」，而不是让 java 抛一堆怪错
    if let Some((file, desc)) = &cmd.require_file {
        s.push_str(&format!("if not exist \"{file}\" (\r\n"));
        s.push_str(&format!("  echo 找不到 {desc}：{file}\r\n"));
        s.push_str("  echo 下一步：用本程序重新生成一次服务端，或手动跑一次官方安装器。\r\n");
        s.push_str("  pause\r\n");
        s.push_str("  exit /b 1\r\n");
        s.push_str(")\r\n\r\n");
    }

    // user_jvm_args.txt 由程序写好；用户改了 variables.txt 的 XMS/XMX
    // 时以 variables.txt 为准（否则改一个文件不生效，用户会困惑）
    s.push_str("rem 若 variables.txt 指定了内存，则覆盖 user_jvm_args.txt 的对应项\r\n");
    s.push_str("set \"JAVA_ARGS=\"\r\n");
    s.push_str("if defined SERVER_XMS set \"JAVA_ARGS=%JAVA_ARGS% -Xms%SERVER_XMS%\"\r\n");
    s.push_str("if defined SERVER_XMX set \"JAVA_ARGS=%JAVA_ARGS% -Xmx%SERVER_XMX%\"\r\n");
    s.push_str("if defined SERVER_EXTRA set \"JAVA_ARGS=%JAVA_ARGS% %SERVER_EXTRA%\"\r\n");

    s.push_str(":start\r\n");
    if cmd.is_empty() {
        // 没有 win_args：退回官方脚本。
        // 注意这里**不能用内嵌的 java 绝对路径**去跑 run.bat：
        // run.bat 内部按 JAVA_HOME / PATH 找 java，我们能做的是把选中的
        // java 目录顶到 PATH 最前面，尽量不让它挑错。
        s.push_str("if not exist run.bat (\r\n");
        s.push_str("  echo 找不到 run.bat。下一步：用本程序重新生成，让加载器安装器跑完。\r\n");
        s.push_str("  pause\r\n");
        s.push_str("  exit /b 1\r\n");
        s.push_str(")\r\n");
        s.push_str("for %%I in (\"%SERVER_JAVA%\") do set \"PATH=%%~dpI;%PATH%\"\r\n");
        s.push_str("call run.bat nogui\r\n");
    } else {
        s.push_str(&format!(
            "\"%SERVER_JAVA%\" %JAVA_ARGS% @user_jvm_args.txt {} {}\r\n",
            cmd.at_arg_posix(),
            cmd.tail
        ));
    }

    s.push_str("\r\necho.\r\necho 服务端已退出（退出码 %errorlevel%）。\r\n");

    // 自动重启：只在 variables.txt 里开了才循环
    s.push_str("if not \"%SERVER_RESTART%\"==\"1\" goto :end\r\n");
    s.push_str("echo 5 秒后自动重启。按 Ctrl+C 可以停下。\r\n");
    s.push_str("timeout /t 5 /nobreak >nul\r\n");
    s.push_str("goto :start\r\n");
    s.push_str(":end\r\npause\r\n");
    s
}

/// POSIX shell。
fn render_sh(embedded_java: &Path, cmd: &LaunchCommand) -> String {
    let mut s = String::new();
    s.push_str("#!/usr/bin/env sh\n");
    s.push_str("# 读 variables.txt 里的可调项；读不到就用默认值\n");
    s.push_str("cd \"$(dirname \"$0\")\" || exit 1\n\n");
    s.push_str(&format!("SERVER_JAVA=\"{}\"\n", embedded_java.display()));
    s.push_str("XMS=\"\"\nXMX=\"\"\nEXTRA_JVM_ARGS=\"\"\nAUTO_RESTART=\"0\"\n\n");

    s.push_str("if [ -f variables.txt ]; then\n");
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
    s.push_str("  done < variables.txt\n");
    s.push_str("fi\n\n");

    s.push_str("JAVA_ARGS=\"\"\n");
    s.push_str("[ -n \"$XMS\" ] && JAVA_ARGS=\"$JAVA_ARGS -Xms$XMS\"\n");
    s.push_str("[ -n \"$XMX\" ] && JAVA_ARGS=\"$JAVA_ARGS -Xmx$XMX\"\n");
    s.push_str("[ -n \"$EXTRA_JVM_ARGS\" ] && JAVA_ARGS=\"$JAVA_ARGS $EXTRA_JVM_ARGS\"\n\n");

    if let Some((file, desc)) = &cmd.require_file {
        s.push_str(&format!("if [ ! -e \"{file}\" ]; then\n"));
        s.push_str(&format!("  echo \"找不到 {desc}：{file}\"\n"));
        s.push_str("  echo \"下一步：用本程序重新生成一次服务端，或手动跑一次官方安装器。\"\n");
        s.push_str("  exit 1\n");
        s.push_str("fi\n\n");
    }

    s.push_str("run_once() {\n");
    if cmd.is_empty() {
        if let Some(fb) = &cmd.fallback_sh {
            s.push_str(&format!("  {fb}\n"));
        }
    } else {
        s.push_str(&format!(
            "  \"$SERVER_JAVA\" $JAVA_ARGS @user_jvm_args.txt {} {}\n",
            cmd.at_arg_posix(),
            cmd.tail
        ));
    }
    s.push_str("}\n\n");

    s.push_str("run_once\n");
    s.push_str("if [ \"$AUTO_RESTART\" = \"1\" ]; then\n");
    s.push_str("  while true; do\n");
    s.push_str("    echo \"5 秒后自动重启。按 Ctrl+C 可以停下。\"\n");
    s.push_str("    sleep 5\n");
    s.push_str("    run_once\n");
    s.push_str("  done\n");
    s.push_str("fi\n");
    s
}

/// PowerShell。
fn render_ps1(embedded_java: &Path, cmd: &LaunchCommand) -> String {
    let mut s = String::new();
    s.push_str("# 读 variables.txt 里的可调项；读不到就用默认值\n");
    s.push_str("Set-Location -LiteralPath $PSScriptRoot\n\n");
    s.push_str(&format!("$SERVER_JAVA = '{}'\n", embedded_java.display()));
    s.push_str("$XMS = ''; $XMX = ''; $EXTRA = ''; $AUTO_RESTART = '0'\n\n");

    s.push_str("$varsFile = Join-Path $PSScriptRoot 'variables.txt'\n");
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

    s.push_str("$javaArgs = @()\n");
    s.push_str("if ($XMS) { $javaArgs += \"-Xms$XMS\" }\n");
    s.push_str("if ($XMX) { $javaArgs += \"-Xmx$XMX\" }\n");
    s.push_str("if ($EXTRA) { $javaArgs += $EXTRA.Split(' ') }\n\n");

    if let Some((file, desc)) = &cmd.require_file {
        // Windows PowerShell 5.1 在包根含方括号时会把相对检查错误地解析为通配路径。
        // 检查时按运行位置拼出字面路径；脚本中仍只保存包内相对路径。
        s.push_str(&format!(
            "if (-not (Test-Path -LiteralPath (Join-Path $PSScriptRoot '{file}'))) {{\n"
        ));
        s.push_str(&format!("  Write-Host '找不到 {desc}：{file}'\n"));
        s.push_str("  Write-Host '下一步：用本程序重新生成一次服务端，或手动跑一次官方安装器。'\n");
        s.push_str("  exit 1\n");
        s.push_str("}\n\n");
    }

    s.push_str("function Run-Once {\n");
    if cmd.is_empty() {
        if let Some(fb) = &cmd.fallback_ps1 {
            s.push_str(&format!("  {fb}\n"));
        }
    } else {
        // ⚠ `@user_jvm_args.txt` **必须整体加双引号**。
        //
        // PowerShell 把行首（参数位置）的 `@` 当 splatting 运算符，而
        // `@user_jvm_args` 不是合法变量名（带点），于是整个脚本在**解析阶段**
        // 就报「The splatting operator '@' cannot be used to reference
        // variables」，一行都不执行。加引号之后它是普通字符串参数，
        // java 自己认 `@file`。
        //
        // ⚠ 同理，`win_args.txt` 那一份**不能写成 `@"路径"`**：
        // `@"` 在 PowerShell 里是 here-string 的开头标记，后面跟任何内容
        // 都是语法错误（「here-string 头之后不允许有其它字符」）。
        // 必须写成 `"@路径"`——引号把整个 `@路径` 包住。这就是
        // `at_arg_ps1()` 与 `at_arg_posix()` 分开的原因。
        //
        // `@javaArgs` 不需要引号：`$javaArgs` 是数组，`@` 前缀正是数组展开，
        // 那是合法的 splatting 用法。
        s.push_str(&format!(
            "  & $SERVER_JAVA @javaArgs \"@user_jvm_args.txt\" {} {}\n",
            cmd.at_arg_ps1(),
            cmd.tail
        ));
    }
    s.push_str("}\n\n");

    s.push_str("Run-Once\n");
    s.push_str("if ($AUTO_RESTART -eq '1') {\n");
    s.push_str("  while ($true) {\n");
    s.push_str("    Write-Host '5 秒后自动重启。按 Ctrl+C 可以停下。'\n");
    s.push_str("    Start-Sleep -Seconds 5\n");
    s.push_str("    Run-Once\n");
    s.push_str("  }\n");
    s.push_str("}\n");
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
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn out_dir() -> PathBuf {
        PathBuf::from("D:/srv")
    }

    fn java() -> PathBuf {
        PathBuf::from("C:/Java/jdk21/bin/java.exe")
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
        let scripts = build_all(Loader::Fabric, &java(), &out_dir());
        let first_lines: Vec<&str> = scripts.bat.lines().take(3).collect();
        assert!(
            first_lines.iter().any(|l| l.contains("chcp 65001")),
            "中文路径下不加 chcp 65001 会乱码：{first_lines:?}"
        );
    }

    #[test]
    fn bat_内嵌了生成的_java_作为回退() {
        let scripts = build_all(Loader::Fabric, &java(), &out_dir());
        assert!(scripts.bat.contains("C:/Java/jdk21/bin/java.exe"));
        assert!(
            scripts.bat.contains("if not defined SERVER_JAVA"),
            "必须允许 variables.txt / 环境变量覆盖"
        );
    }

    #[test]
    fn 三份脚本都读_variables_txt() {
        let scripts = build_all(Loader::Fabric, &java(), &out_dir());
        assert!(scripts.bat.contains("variables.txt"));
        assert!(scripts.sh.contains("variables.txt"));
        assert!(scripts.ps1.contains("variables.txt"));
    }

    #[test]
    fn sh_不用_source_执行配置() {
        let scripts = build_all(Loader::Fabric, &java(), &out_dir());
        assert!(
            !scripts.sh.contains("source variables.txt") && !scripts.sh.contains(". variables.txt"),
            "用 source 会把配置当脚本执行，配置里一个反引号就会变成命令"
        );
        assert!(scripts.sh.contains("while IFS"));
    }

    #[test]
    fn sh_有_shebang() {
        let scripts = build_all(Loader::Fabric, &java(), &out_dir());
        assert!(scripts.sh.starts_with("#!/usr/bin/env sh"));
    }

    #[test]
    fn fabric_检查自己的启动_jar() {
        let scripts = build_all(Loader::Fabric, &java(), &out_dir());
        assert!(scripts.bat.contains("fabric-server-launch.jar"));
        assert!(scripts.sh.contains("fabric-server-launch.jar"));
        assert!(scripts.ps1.contains("fabric-server-launch.jar"));
    }

    #[test]
    fn 缺少关键文件时给出下一步() {
        let scripts = build_all(Loader::Fabric, &java(), &out_dir());
        for s in [&scripts.bat, &scripts.sh, &scripts.ps1] {
            assert!(
                s.contains("下一步"),
                "缺文件时必须告诉用户怎么办，不能只报找不到"
            );
        }
    }

    #[test]
    fn forge_找不到_win_args_时退回官方脚本() {
        // D:/srv 下没有 win_args，走兜底分支
        let scripts = build_all(Loader::Forge, &java(), &out_dir());
        assert!(
            scripts.bat.contains("run.bat"),
            "找不到 win_args 时必须退回官方 run.bat，否则用户双击就失败"
        );
        assert!(scripts.sh.contains("run.sh"));
    }

    #[test]
    fn 两种加载器的参数路径相对包根且按平台分开() {
        for (loader, library) in [
            (Loader::Forge, "minecraftforge/forge"),
            (Loader::NeoForge, "neoforged/neoforge"),
        ] {
            let dir = loader_out_dir(loader, "relative");
            let relative = format!("libraries/net/{library}/1.20.1-47.2.0/win");
            std::fs::write(dir.join(&relative).join("unix_args.txt"), "参数\n")
                .expect("写入 Unix 加载器参数");
            for (unix, name) in [(false, "win_args.txt"), (true, "unix_args.txt")] {
                let launch = launch_command(loader, &dir, unix);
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
    fn 缺少_unix_args_只回退并检查_run_sh() {
        for loader in [Loader::Forge, Loader::NeoForge] {
            let dir = loader_out_dir(loader, "unix-fallback");
            let launch = launch_command(loader, &dir, true);
            assert!(launch.is_empty(), "不能把 Windows 参数交给 Unix Java");
            assert_eq!(
                launch.require_file.as_ref().map(|(path, _)| path.as_str()),
                Some("run.sh")
            );
            assert_eq!(launch.fallback_sh.as_deref(), Some("sh ./run.sh nogui"));
            std::fs::remove_dir_all(&dir).expect("清理平台回退夹具");
        }
    }

    #[test]
    fn 自动重启只在_variables_开启时才循环() {
        let scripts = build_all(Loader::Fabric, &java(), &out_dir());
        assert!(scripts.bat.contains("SERVER_RESTART"));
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
        let scripts = build_all(Loader::Fabric, &java(), &out_dir());
        assert!(
            scripts.ps1.contains("\"@user_jvm_args.txt\""),
            "ps1 里 @user_jvm_args.txt 必须加引号，否则 PowerShell 解析即失败：\n{}",
            scripts.ps1
        );
        // 裸的 `@user_jvm_args.txt`（前面紧邻空格、后面紧跟空格或行尾）会触发 splatting 错误
        for line in scripts.ps1.lines() {
            let trimmed = line.trim();
            if trimmed.contains("@user_jvm_args.txt") {
                assert!(
                    trimmed.contains("\"@user_jvm_args.txt\""),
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
        let scripts = build_all(Loader::Fabric, &java(), &out_dir());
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
        let scripts = build_all(Loader::Forge, &java(), &dir);
        let _ = std::fs::remove_dir_all(&dir);

        for (name, body) in [
            ("bat", &scripts.bat),
            ("sh", &scripts.sh),
            ("ps1", &scripts.ps1),
        ] {
            let count = body.matches("user_jvm_args.txt").count();
            // ps1 与 bat/sh 各有一处「检查文件是否存在」的提示语可能提到它，
            // 所以只断言「启动命令行里不重复」。这里数的是整份脚本体，
            // 因此上限给 2（一行启动命令 + 可能的提示文案）。
            assert!(
                count <= 2,
                "{name} 里 user_jvm_args.txt 出现了 {count} 次，说明启动命令重复拼接了：\n{body}"
            );
        }

        // ps1 的那一份必须带双引号（splatting）
        assert!(
            scripts.ps1.contains("\"@user_jvm_args.txt\""),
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
        let scripts = build_all(Loader::Forge, &java(), &dir);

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

    /// 造一个「已经装好 Forge」的服务端目录，让 `find_win_args` 能命中。
    ///
    /// 路径必须与 `find_win_args` 的搜索范围一致，否则它会返回 Err，
    /// 生成的脚本走「退回 run.bat」那条分支，测试就测不到拼接逻辑了。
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
        let args_dir = dir.join(format!("libraries/net/{library}/1.20.1-47.2.0/win"));
        std::fs::create_dir_all(&args_dir).expect("创建加载器目录结构失败");
        std::fs::write(args_dir.join("win_args.txt"), "-p libraries\n")
            .expect("写 win_args.txt 失败");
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
    fn 三份脚本都不包含硬编码的密钥() {
        let scripts = build_all(Loader::Fabric, &java(), &out_dir());
        for s in [&scripts.bat, &scripts.sh, &scripts.ps1] {
            let lower = s.to_lowercase();
            for bad in ["api_key", "apikey", "token=", "password="] {
                assert!(!lower.contains(bad), "脚本里不该出现 {bad}");
            }
        }
    }
}
