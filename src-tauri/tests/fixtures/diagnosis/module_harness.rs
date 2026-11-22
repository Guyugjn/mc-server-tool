//! 复用当前模块的独立测试入口，避免编译无关桌面命令。
#![allow(dead_code)]
#[path = "../../../src/diagnose.rs"]
mod diagnose;
#[path = "../../../src/launch.rs"]
mod launch;
#[path = "../../../src/proc.rs"]
mod proc;
