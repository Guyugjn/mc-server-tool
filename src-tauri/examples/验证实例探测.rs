//! 拿真实的客户端实例目录跑一遍探测，确认版本与加载器读对了。
//!
//! 这不是单元测试：它依赖本机磁盘上的真实整合包，而测试要保持可移植。
//! 需要亲眼核对真实数据时手动跑：
//!
//! ```text
//! cargo run -p modtriage --example 验证实例探测 -- "D:/游戏/.minecraft"
//! ```
//!
//! 三种输入都支持：单个实例目录、`versions/` 这一层、启动器根目录 `.minecraft`。

// 直接把探测模块编进来，而不是把 `builder` 提升成 pub：
// 为了一个手动验证工具去扩大库的公开 API 不划算。
#[path = "../src/builder.rs"]
#[allow(dead_code)]
mod builder;

#[path = "../src/diagnostic_names.rs"]
#[allow(dead_code)]
mod diagnostic_names;

#[path = "../src/path_safety.rs"]
#[allow(dead_code)]
mod path_safety;

use std::path::{Path, PathBuf};

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(target) = args.next() else {
        eprintln!("用法：验证实例探测 <实例目录 / versions 目录 / 启动器根目录>");
        std::process::exit(2);
    };

    let root = PathBuf::from(target);
    if !root.is_dir() {
        eprintln!("不是目录：{}", root.display());
        std::process::exit(2);
    }

    println!("探测根目录：{}", root.display());
    println!();

    // 根目录自己就是一个实例（探测成功）→ 只报它一个
    if report(&root).is_some() {
        return;
    }

    // 否则把它当容器，列出下面的实例。
    //   · 传 `.minecraft`          → 实例在 `versions/*`
    //   · 传 `.minecraft/versions` → 实例就是直接子目录
    let container = {
        let v = root.join("versions");
        if v.is_dir() { v } else { root.clone() }
    };

    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&container) {
        for e in entries.flatten() {
            if e.path().is_dir() {
                dirs.push(e.path());
            }
        }
    }
    dirs.sort();

    if dirs.is_empty() {
        return;
    }

    println!("各实例（共 {} 个）：", dirs.len());
    let mut ok = 0usize;
    for p in &dirs {
        if report(p).is_some() {
            ok += 1;
        }
    }
    println!("\n合计：{ok}/{} 个实例成功识别出版本", dirs.len());
}

/// 探一个目录并打印一行；返回 `Some(实例)` 表示探测成功。
fn report(dir: &Path) -> Option<builder::ClientInstance> {
    print!("{:<36}", tail(dir));
    match builder::probe(dir) {
        Ok(inst) => {
            let loader = inst.loader_version.as_deref().map_or_else(
                || inst.loader.label().to_string(),
                |v| format!("{} {v}", inst.loader.label()),
            );
            println!(
                "game={:<10} loader={:<20} java={:<3} mods={}",
                inst.game_version.as_deref().unwrap_or("（无）"),
                loader,
                inst.required_java
                    .map_or_else(|| "?".to_string(), |j| j.to_string()),
                inst.mods_count
                    .map_or_else(|| "无法统计".to_string(), |n| n.to_string())
            );
            Some(inst)
        }
        Err(e) => {
            // 错误信息是多行的，压成一句，避免把表格冲散
            println!("✗ {}", e.replace('\n', " "));
            None
        }
    }
}

/// 只显示路径最后一段，表格才放得下。
fn tail(p: &Path) -> String {
    p.file_name().map_or_else(
        || p.display().to_string(),
        |n| n.to_string_lossy().to_string(),
    )
}
