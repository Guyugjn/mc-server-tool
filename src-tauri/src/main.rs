// Windows 上必须显式声明子系统为 windows。
//
// 不写这行，Rust 默认链接成控制台子系统程序：用户双击 exe 会先弹出一个
// 黑色控制台窗口，里面滚动着日志输出，看起来像程序出了错。
//
// 在 debug 构建里保留控制台是有用的——开发时能直接看到 tracing 的输出，
// 不必另开终端。所以只在非 debug 时隐藏。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // **第一件事就是记时刻**，早于任何初始化。
    //
    // 启动打点的意义在于回答「用户双击之后那几百毫秒花在哪了」，
    // 而这段计时的起点必须尽可能靠前——放在 `run()` 里就会把
    // 「进入 main 到调用 run 之间」那段算丢（虽然只有几十微秒，
    // 但这个函数的成本本来就接近于零，没有理由不放在最前面）。
    modtriage_lib::mark_start();
    modtriage_lib::run();
}
