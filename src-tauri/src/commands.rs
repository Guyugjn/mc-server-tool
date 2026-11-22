//! 按领域组织的 Tauri 命令入口；命令名与 IPC 参数保持稳定。

use std::sync::atomic::AtomicU64;

/// 扫描与构建共享的运行序号，用于隔离过期事件。
static RUN_SEQ: AtomicU64 = AtomicU64::new(0);

pub(crate) mod app;
pub(crate) mod build;
mod build_snapshot;
pub(crate) mod cache;
pub(crate) mod credentials;
pub(crate) mod dependencies;
pub(crate) mod environment;
pub(crate) mod imports;
pub(crate) mod java;
pub(crate) mod log;
pub(crate) mod output;
pub(crate) mod overrides;
pub(crate) mod report;
pub(crate) mod rules;
pub(crate) mod scan;
pub(crate) mod system;
pub(crate) mod updates;

#[cfg(test)]
mod scan_acceptance;
#[cfg(test)]
mod tests;
