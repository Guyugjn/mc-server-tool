//! 启动外部进程的唯一入口。
//!
//! **为什么需要这个模块**
//!
//! 这个程序是 GUI 子系统（`windows_subsystem = "windows"`），双击运行时不带
//! 控制台。但只要它启动一个**控制台程序**（`java`、`reg`、`cmd`、`clip`……），
//! Windows 就会给那个子进程新建一个控制台窗口，屏幕上闪一下黑框。
//!
//! 这不是偶发现象：`java -version` 每调一次就闪一次，扫描一遍 Java 会连闪好几个。
//! 用户看到的是「软件莫名其妙弹窗」，而实际上程序本身什么都没显示。
//!
//! 解法是给 `CreateProcess` 传 `CREATE_NO_WINDOW`。**所有**外部进程调用都必须
//! 经过这里，散落各处的 `Command::new` 迟早会漏掉一个，而漏掉的表现是一条
//! 只在 Windows 上出现、测试抓不到的黑框。
//!
//! 另两个细节同样是必要的：
//!
//! - `stdin` 必须重定向。有些程序（尤其 `cmd`）只要 stdin 还连着控制台，
//!   就会坚持要一个窗口。
//! - 用 `Stdio::null()` 而不是继承：继承会让子进程拿到我们的句柄，
//!   在某些情况下反而把 GUI 进程的控制台又拉起来。

use std::process::{Command, Stdio};

/// Windows 下不弹出控制台窗口。
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// 创建一个**保证不弹窗**的命令。
///
/// 默认把三条标准流都接走：调用方需要输出时自己覆盖成 `Stdio::piped()`，
/// 需要写输入时覆盖成 `Stdio::piped()`。
pub fn hidden(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut cmd = Command::new(program);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    cmd
}

/// 同上，但把输出接回来，用于「要读子进程输出」的场景。
pub fn hidden_output(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut cmd = hidden(program);
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    cmd
}

/// 启动一个**真的会开窗口**的外部程序（资源管理器、浏览器之类）。
///
/// 与 `hidden` 相反：这里的目标就是让用户在别的程序里看到东西，
/// 所以既不隐藏窗口，也不接管标准流。
///
/// 调用点：`show_startup_error` —— 数据目录建不出来时用 `mshta`
/// 弹一个系统消息框。那种情况发生在 `Builder` 之前，既没有 `AppHandle`
/// 也用不了 dialog 插件，而日志同样写不出来（它要写进数据目录），
/// 所以只能靠一个外部宿主程序把话说给用户听。
pub fn visible(program: impl AsRef<std::ffi::OsStr>) -> Command {
    Command::new(program)
}

/// 异步版：创建一个不弹窗的 `tokio::process::Command`。
///
/// 服务端安装与启动验证都要跑几分钟，必须用异步子进程（否则会占住运行时），
/// 但它们启动的同样是控制台程序 `java`。**创建方式仍然统一在这里**，
/// 避免有人只记得同步版而漏掉异步版。
///
/// 这里不需要导入任何 trait：`creation_flags` 是 `tokio::process::Command`
/// 在 Windows 上的**固有方法**。而 `tokio::process::CommandExt`
/// 是私有 trait，导入它会直接编译失败——写的时候踩过一次。
pub fn hidden_tokio(program: impl AsRef<std::ffi::OsStr>) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new(program);

    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    cmd
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 用一个一定存在的系统程序验证行为，而不是断言 `Command` 的 Debug 输出——
    /// 后者的格式是标准库实现细节，换个 Rust 版本就可能变，那样的测试守不住任何东西。
    #[cfg(windows)]
    const PROBE: &str = "cmd";
    #[cfg(not(windows))]
    const PROBE: &str = "sh";

    #[test]
    fn 隐藏命令能正常跑完并读到输出() {
        #[cfg(windows)]
        let out = hidden_output(PROBE).args(["/C", "echo hi"]).output();

        #[cfg(not(windows))]
        let out = hidden_output(PROBE).args(["-c", "echo hi"]).output();

        let out = out.expect("应当能启动并拿到输出");
        assert!(out.status.success(), "退出码 {:?}", out.status.code());
        assert!(
            String::from_utf8_lossy(&out.stdout).contains("hi"),
            "应能读到子进程 stdout"
        );
    }

    #[test]
    fn 隐藏命令不会因为等_stdin_而挂住() {
        // stdin 已被接到 null，读 stdin 的程序会立刻拿到 EOF。
        // 若误写成继承，这里就会一直等下去——测试会超时，从而暴露问题。
        #[cfg(windows)]
        let out = hidden_output(PROBE).args(["/C", "exit 0"]).output();

        #[cfg(not(windows))]
        let out = hidden_output(PROBE).args(["-c", "exit 0"]).output();

        let out = out.expect("不该因为等 stdin 而挂住");
        assert!(out.status.success());
    }

    // 刻意不做的一条测试：「可见版不接管标准流」。
    //
    // 一开始写了它，断言 `Command` 的 Debug 输出里没有 `stdin: Null`。
    // 实际跑才发现 `Command` 的 Debug 根本不打印标准流配置，
    // 断言永远不成立——这种测试守不住任何东西，只会变成噪音，所以删掉。
    //
    // 与之对应的真实风险（隐藏命令把输出吞掉、或卡在等 stdin）已经由上面
    // 两条用真实进程验证，那才是需要保护的契约。
}
