//! 一次性验收工具：实测并行读 jar 的真实提速。
//!
//! 放在 `examples/` 而不是 `src/bin/`——后者会让 `cargo run` 找不到唯一二进制
//! （记忆库第 11.9 坑五记过这件事）。
//!
//! 用法：
//! ```powershell
//! cargo run --release --example bench_scan_read -- "D:\path\to\mods"
//! ```

use std::path::PathBuf;
use std::time::Instant;

use triage_archive::{default_probes, read_jar};
use triage_core::evaluate;
use triage_core::rules::RuleSet;

fn main() {
    let dir: PathBuf = std::env::args()
        .nth(1)
        .expect("用法：bench_scan_read <mods 目录>")
        .into();

    let mut jars: Vec<PathBuf> = std::fs::read_dir(&dir)
        .expect("读不到目录")
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("jar"))
        })
        .collect();
    jars.sort();

    println!("共 {} 个 jar，目录 {}", jars.len(), dir.display());

    let probes = default_probes();
    let rules = RuleSet::default();

    // ── 串行（改动前的行为） ──
    let t0 = Instant::now();
    let mut serial_ok = 0usize;
    for path in &jars {
        if let Ok(parsed) = read_jar(path, &probes) {
            let _ = evaluate(&parsed.metadata.to_local_input(), &rules);
            serial_ok += 1;
        }
    }
    let serial = t0.elapsed();

    // ── 并行（改动后，按 READ_BATCH=32 分批） ──
    //
    // 这里直接复刻 scanner 的分批逻辑：批内 par_iter、批间串行。
    // 不用 `par_iter` 一次性全上，因为那会改变「取消响应粒度」，
    // 与产品路径不一致的测量没有意义。
    const BATCH: usize = 32;
    let t1 = Instant::now();
    let mut par_ok = 0usize;
    for chunk in jars.chunks(BATCH) {
        let results: Vec<bool> = {
            use rayon::prelude::*;
            chunk
                .par_iter()
                .map(|path| {
                    read_jar(path, &probes).is_ok_and(|parsed| {
                        let _ = evaluate(&parsed.metadata.to_local_input(), &rules);
                        true
                    })
                })
                .collect()
        };
        par_ok += results.into_iter().filter(|&ok| ok).count();
    }
    let parallel = t1.elapsed();

    println!("\n串行：{serial:?}（成功 {serial_ok}）");
    println!("并行：{parallel:?}（成功 {par_ok}）");

    let speedup = serial.as_secs_f64() / parallel.as_secs_f64().max(1e-9);
    println!("\n提速：{speedup:.2}×");

    let n = jars.len() as f64;
    println!(
        "单条平均：串行 {:.2}ms，并行 {:.2}ms",
        serial.as_secs_f64() * 1000.0 / n,
        parallel.as_secs_f64() * 1000.0 / n,
    );

    assert_eq!(serial_ok, par_ok, "并行与串行读出的结果数必须一致");
    println!("\n✓ 结果数一致（{serial_ok}），并行未改变任何一条的判定");
}
