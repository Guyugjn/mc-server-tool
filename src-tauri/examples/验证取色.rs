//! 用真实背景图验证取色与令牌推导结果。
//!
//! 这不是正式测试，是一次性验收工具：直接打印真实壁纸推导出的令牌，
//! 并逐项核对对比度，用数字确认「界面真的会变好看且能读」。
//!
//! 运行：
//!   cargo run -p modtriage --example 验证取色 -- <图片路径>
//!
//! ⚠ 放在 `examples/` 而不是 `src/bin/`：`src/bin/` 里多一个二进制会让
//! `cargo run` 报「could not determine which binary to run」，
//! 而 `npm run app:dev`（tauri dev）正是靠 `cargo run` 起应用的——
//! 本工具曾在那位置把整个桌面开发流程搞挂过一次。

use modtriage_lib::palette::{self, PaletteTokens, Rgb, contrast_ratio, parse_hex_for_check};

fn main() {
    let path = std::env::args().nth(1).unwrap_or_else(|| {
        eprintln!("用法：验证取色 <图片路径>");
        std::process::exit(2);
    });

    let bytes = std::fs::read(&path).expect("读不到图片");
    println!("图片：{path}（{} 字节）", bytes.len());

    let start = std::time::Instant::now();
    let tokens = palette::extract_palette(&bytes);
    let elapsed = start.elapsed();

    let Some(t) = tokens else {
        println!("结论：这张图取不出配色，前端会静默回落静态令牌");
        return;
    };

    println!("\n耗时：{elapsed:?}（含解码 + 缩放 + 聚类）");
    print_tokens(&t);
    check_contrast(&t);

    // 缓存键：同一文件两次必须一致
    let p = std::path::Path::new(&path);
    let k1 = palette::CacheKey::from_path(p);
    let k2 = palette::CacheKey::from_path(p);
    println!("\n缓存键稳定：{}", if k1 == k2 { "是 ✓" } else { "否 ✗" });
}

fn print_tokens(t: &PaletteTokens) {
    println!("\n── 推导出的令牌 ──");
    println!("  brand         {}", t.brand);
    println!("  brand_solid   {}", t.brand_solid);
    println!("  brand_hover   {}", t.brand_hover);
    println!("  brand_dim     {}", t.brand_dim);
    println!("  canvas        {}", t.canvas);
    println!("  surface       {}", t.surface);
    println!("  surface_raised{}", t.surface_raised);
    println!("  line          {}", t.line);
}

fn check_contrast(t: &PaletteTokens) {
    const WHITE: Rgb = Rgb {
        r: 255,
        g: 255,
        b: 255,
    };

    println!("\n── 对比度核对（WCAG AA 要求 ≥ 4.5:1）──");

    let solid = parse_hex_for_check(&t.brand_solid).expect("brand_solid 必须是合法色值");
    let hover = parse_hex_for_check(&t.brand_hover).expect("brand_hover 必须是合法色值");
    let canvas = parse_hex_for_check(&t.canvas).expect("canvas 必须是合法色值");
    let raised = parse_hex_for_check(&t.surface_raised).expect("surface_raised 必须是合法色值");

    let mut all_ok = true;
    for (name, fg, bg, need) in [
        ("白字 / 主按钮", WHITE, solid, 4.5),
        ("白字 / 按钮悬停", WHITE, hover, 4.5),
        // 正文用近白（ink #f2f2f7 近似），压在画布上
        (
            "正文 / 画布",
            Rgb {
                r: 242,
                g: 242,
                b: 247,
            },
            canvas,
            4.5,
        ),
        (
            "正文 / 卡片",
            Rgb {
                r: 242,
                g: 242,
                b: 247,
            },
            raised,
            4.5,
        ),
    ] {
        let r = contrast_ratio(fg, bg);
        let ok = r >= need;
        if !ok {
            all_ok = false;
        }
        println!(
            "  {} {:<14} {:>6.2}:1  （要求 ≥ {need}）",
            if ok { "PASS" } else { "FAIL" },
            name,
            r
        );
    }

    println!(
        "\n结论：{}",
        if all_ok {
            "全部达标 ✓"
        } else {
            "存在未达标项 ✗"
        }
    );
}
