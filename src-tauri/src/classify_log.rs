//! 分类过程日志：一次扫描里「每个模组是怎么被判成这个结论的」。
//!
//! ## 为什么不能直接用 `tracing` 的日志
//!
//! `modtriage.log` 是给排障看的运行日志：里面混着启动打点、HTTP 重试、
//! 配置落盘，量级是几万行，且**不含判定证据**——它记录「发生了一件事」，
//! 不记录「为什么这个模组被判成仅客户端」。
//!
//! 用户真正要回答的是后一个问题：某个模组明明站上有条目，为什么判成待确认。
//! 那需要**查询词、每个来源的原始结论、失败原因、最终裁决**四样东西并按模组聚合。
//! 这类内容不适合塞进运行日志，所以单独成一份、单独成文件。
//!
//! ## 三条设计约束
//!
//! 1. **不无限增长**。一个整合包几百个模组 × 四个来源，全量记录可达几十 MB。
//!    这里按行数封顶并保留最近的记录，导出时才落盘。
//! 2. **不参与判定**。日志只读判定结果，任何写日志失败都不影响扫描。
//! 3. **敏感面最小**。只记模组标识与来源结论，不记本机路径以外的用户数据。
//!    文件路径对排障必要（要能对上是哪个 jar），因此保留。

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

/// 内存中最多保留多少条日志。超出后丢弃最旧的，保留最近的。
///
/// 取 20000：几百个模组 × 每模组约 10 条（读取、各来源查询、裁决）在
/// 一万条上下，留一倍余量；按每条约 200 字节估算，峰值内存约 4 MB。
pub const MAX_ENTRIES: usize = 20_000;

/// 单个字段的最大字符数。日志是为了读，不是为了完整转储。
const MAX_FIELD_CHARS: usize = 500;

/// 一条分类日志。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClassifyLogEntry {
    /// 单调递增序号，前端据此稳定排序与去重
    pub seq: u64,
    /// 毫秒级时间戳（相对扫描开始的偏移）
    pub elapsed_ms: u64,
    /// 级别：info / warn / error
    pub level: LogLevel,
    /// 归类，便于前端按类型过滤
    pub category: LogCategory,
    /// 关联的模组（没有则为空）
    #[serde(default)]
    pub mod_id: String,
    /// 关联的 jar 文件名
    #[serde(default)]
    pub file_name: String,
    /// 数据源 id（不是来源相关的记录则为空）
    #[serde(default)]
    pub source: String,
    /// 给用户看的一句话
    pub message: String,
}

/// 日志级别。只保留三档：出现 `error` 就说明这条该被重点看。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LogLevel {
    Info,
    Warn,
    Error,
}

/// 日志分类。前端用它做筛选，不靠解析文案。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LogCategory {
    /// 扫描整体流程（开始、枚举、结束）
    Scan,
    /// 读取 jar 元数据
    Read,
    /// 本地规则判定
    Local,
    /// 远程来源查询
    Query,
    /// 证据裁决
    Verdict,
    /// 依赖救援
    Dependency,
    /// 导出与其它操作
    Export,
}

/// 分类日志缓冲。
///
/// 内部 `Arc<Mutex<..>>`：扫描在多个任务里并发产出日志，
/// 而读取（前端轮询 / 导出）发生在别的线程。锁只在单次追加时短暂持有，
/// 不含任何 await。
#[derive(Clone, Default)]
pub struct ClassifyLog {
    inner: Arc<Mutex<LogState>>,
}

#[derive(Default)]
struct LogState {
    entries: VecDeque<ClassifyLogEntry>,
    next_seq: u64,
    /// 因超出上限被丢弃的条数，导出时如实报告
    dropped: u64,
    started: Option<std::time::Instant>,
}

impl ClassifyLog {
    /// 新建一份空日志。
    pub fn new() -> Self {
        Self::default()
    }

    /// 清空并重置为一次新扫描的开始时刻。
    pub fn reset(&self) {
        if let Ok(mut state) = self.inner.lock() {
            state.entries.clear();
            state.next_seq = 0;
            state.dropped = 0;
            state.started = Some(std::time::Instant::now());
        }
    }

    /// 追加一条，返回写入后的完整记录（含序号与相对时间）。
    ///
    /// 返回整条而不是只返回序号：调用方既要推事件、又要保证推出去的内容
    /// 与存下来的完全一致。再回查一次既多一次加锁，也有「回查时已被覆盖」
    /// 的窗口。写日志失败（锁中毒）时返回 `None`，不 panic——日志是辅助
    /// 功能，不该成为扫描失败的原因。
    pub fn push(
        &self,
        level: LogLevel,
        category: LogCategory,
        mod_id: &str,
        file_name: &str,
        source: &str,
        message: impl Into<String>,
    ) -> Option<ClassifyLogEntry> {
        let mut state = self.inner.lock().ok()?;
        let elapsed_ms = state.started.map_or(0, |t| t.elapsed().as_millis() as u64);
        let seq = state.next_seq;
        state.next_seq += 1;

        if state.entries.len() >= MAX_ENTRIES {
            state.entries.pop_front();
            state.dropped += 1;
        }

        let entry = ClassifyLogEntry {
            seq,
            elapsed_ms,
            level,
            category,
            mod_id: clip(mod_id),
            file_name: clip(file_name),
            source: clip(source),
            message: clip(&message.into()),
        };
        state.entries.push_back(entry.clone());
        Some(entry)
    }

    /// 取序号大于 `after` 的记录。前端增量拉取用。
    pub fn since(&self, after: u64) -> Vec<ClassifyLogEntry> {
        self.inner.lock().map_or_else(
            |_| Vec::new(),
            |state| {
                state
                    .entries
                    .iter()
                    .filter(|e| e.seq > after)
                    .cloned()
                    .collect()
            },
        )
    }

    /// 全部记录。导出用。
    pub fn snapshot(&self) -> LogSnapshot {
        self.inner.lock().map_or_else(
            |_| LogSnapshot::default(),
            |state| LogSnapshot {
                entries: state.entries.iter().cloned().collect(),
                dropped: state.dropped,
                total: state.entries.len() as u64,
            },
        )
    }
}

/// 导出时的完整快照。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LogSnapshot {
    pub entries: Vec<ClassifyLogEntry>,
    /// 因上限被丢弃的条数
    pub dropped: u64,
    /// 当前保留的条数
    pub total: u64,
}

impl LogSnapshot {
    /// 渲染成纯文本，便于直接发给别人或粘进工单。
    ///
    /// 用固定宽度的分列而不是 JSON：用户要的是「扫一眼看出哪个模组没查到」，
    /// JSON 得先去格式化。需要结构化分析时另有 JSONL 版本（见 `to_jsonl`）。
    pub fn to_text(&self) -> String {
        let mut out = String::with_capacity(self.entries.len() * 96);
        out.push_str("# 分类过程日志\n");
        out.push_str(&format!("# 共 {} 条", self.total));
        if self.dropped > 0 {
            out.push_str(&format!("（更早的 {} 条因超出上限被丢弃）", self.dropped));
        }
        out.push('\n');
        out.push_str("# 时间 = 相对扫描开始的毫秒数\n\n");

        for e in &self.entries {
            let level = match e.level {
                LogLevel::Info => "信息",
                LogLevel::Warn => "警告",
                LogLevel::Error => "错误",
            };
            out.push_str(&format!("[{:>8}ms] {level} ", e.elapsed_ms));
            if !e.mod_id.is_empty() {
                out.push_str(&format!("[{}] ", e.mod_id));
            }
            if !e.source.is_empty() {
                out.push_str(&format!("<{}> ", e.source));
            }
            out.push_str(&e.message);
            if !e.file_name.is_empty() && !e.message.contains(&e.file_name) {
                out.push_str(&format!("　（{}）", e.file_name));
            }
            out.push('\n');
        }
        out
    }

    /// JSONL：每行一个对象，便于脚本过滤统计。
    pub fn to_jsonl(&self) -> String {
        let mut out = String::with_capacity(self.entries.len() * 160);
        for e in &self.entries {
            match serde_json::to_string(e) {
                Ok(line) => {
                    out.push_str(&line);
                    out.push('\n');
                }
                // 单条序列化失败不该让整份导出失败
                Err(err) => out.push_str(&format!("{{\"error\":\"{err}\"}}\n")),
            }
        }
        out
    }
}

/// 按字符截断，避免把中文切碎。
fn clip(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.chars().count() <= MAX_FIELD_CHARS {
        return trimmed.to_string();
    }
    let mut out: String = trimmed.chars().take(MAX_FIELD_CHARS).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 追加后能按序号增量读取() {
        let log = ClassifyLog::new();
        log.reset();
        let a = log
            .push(LogLevel::Info, LogCategory::Scan, "", "", "", "开始")
            .unwrap();
        let b = log
            .push(
                LogLevel::Warn,
                LogCategory::Query,
                "jei",
                "jei.jar",
                "mcmod",
                "未命中",
            )
            .unwrap();
        assert!(b.seq > a.seq);
        assert_eq!(log.snapshot().entries.len(), 2);
        assert_eq!(log.since(a.seq).len(), 1);
        assert_eq!(log.since(a.seq)[0].mod_id, "jei");
        assert!(log.since(b.seq).is_empty());
        assert!(log.since(u64::MAX).is_empty());
        // 推出去的那一条必须含完整文案，不能是空串
        assert_eq!(b.message, "未命中");
        assert_eq!(b.source, "mcmod");
    }

    #[test]
    fn 超过上限时丢弃最旧并如实计数() {
        let log = ClassifyLog::new();
        log.reset();
        for i in 0..(MAX_ENTRIES + 5) {
            let _ = log.push(
                LogLevel::Info,
                LogCategory::Scan,
                "",
                "",
                "",
                format!("第 {i} 条"),
            );
        }
        let snap = log.snapshot();
        assert_eq!(snap.total as usize, MAX_ENTRIES);
        assert_eq!(snap.dropped, 5);
        // 保留的应当是最新的那些
        assert!(snap.entries.last().unwrap().message.contains("第 20004 条"));
        assert_eq!(snap.entries.first().unwrap().seq, 5);
        assert!(
            snap.entries
                .windows(2)
                .all(|pair| pair[1].seq == pair[0].seq + 1)
        );
        assert_eq!(log.since(19_999).len(), 5);
    }

    #[test]
    #[ignore = "按需测量满载日志追加成本"]
    fn 满载后连续追加一万条的耗时() {
        let log = ClassifyLog::new();
        log.reset();
        for _ in 0..MAX_ENTRIES {
            log.push(LogLevel::Info, LogCategory::Scan, "", "", "", "预填充");
        }
        let started = std::time::Instant::now();
        for _ in 0..10_000 {
            log.push(LogLevel::Info, LogCategory::Scan, "", "", "", "新记录");
        }
        eprintln!("满载后追加一万条耗时：{:?}", started.elapsed());
        let snapshot = log.snapshot();
        assert_eq!(snapshot.total as usize, MAX_ENTRIES);
        assert_eq!(snapshot.dropped, 10_000);
        assert_eq!(snapshot.entries.first().unwrap().seq, 10_000);
        assert_eq!(snapshot.entries.last().unwrap().seq, 29_999);
    }

    #[test]
    fn 重置会清空上一个扫描的内容() {
        let log = ClassifyLog::new();
        log.reset();
        log.push(LogLevel::Info, LogCategory::Scan, "", "", "", "旧的一轮");
        log.reset();
        assert!(log.snapshot().entries.is_empty());
        assert_eq!(log.snapshot().dropped, 0);
        // 序号重新从 0 开始，前端按 seq 增量拉取不会漏
        let seq = log
            .push(LogLevel::Info, LogCategory::Scan, "", "", "", "新的一轮")
            .unwrap();
        assert_eq!(seq.seq, 0);
    }

    #[test]
    fn 文本导出包含结论与丢弃提示() {
        let log = ClassifyLog::new();
        log.reset();
        log.push(
            LogLevel::Warn,
            LogCategory::Verdict,
            "sodium",
            "sodium.jar",
            "",
            "判为仅客户端",
        );
        let text = log.snapshot().to_text();
        assert!(text.contains("判为仅客户端"));
        assert!(text.contains("sodium"));
        assert!(text.contains("警告"));
    }

    #[test]
    fn 超长字段按字符截断不切碎中文() {
        let log = ClassifyLog::new();
        log.reset();
        let 长文本 = "机械".repeat(400);
        log.push(LogLevel::Info, LogCategory::Read, "", "", "", 长文本);
        let msg = &log.snapshot().entries[0].message;
        assert!(msg.chars().count() <= MAX_FIELD_CHARS + 1);
        assert!(msg.ends_with('…'));
    }

    #[test]
    fn 空模组日志的事件与快照均保留字符串字段() {
        let log = ClassifyLog::new();
        log.reset();
        let entry = log
            .push(LogLevel::Info, LogCategory::Scan, "", "", "", "开始扫描")
            .unwrap();
        let event = serde_json::to_value(&entry).unwrap();
        let snapshot = serde_json::to_value(log.snapshot()).unwrap();
        for payload in [&event, &snapshot["entries"][0]] {
            for field in ["mod_id", "file_name", "source"] {
                assert_eq!(
                    payload.get(field).and_then(serde_json::Value::as_str),
                    Some(""),
                    "IPC 必须保留空字符串字段：{field}"
                );
            }
        }
    }

    #[test]
    fn 旧日志缺少可选字段仍可反序列化为空字符串() {
        let entry: ClassifyLogEntry = serde_json::from_value(serde_json::json!({
            "seq": 0,
            "elapsed_ms": 0,
            "level": "info",
            "category": "scan",
            "message": "开始扫描"
        }))
        .unwrap();
        assert!(entry.mod_id.is_empty());
        assert!(entry.file_name.is_empty());
        assert!(entry.source.is_empty());
    }

    #[test]
    fn jsonl_每行一个合法对象() {
        let log = ClassifyLog::new();
        log.reset();
        log.push(
            LogLevel::Info,
            LogCategory::Scan,
            "a",
            "a.jar",
            "modrinth",
            "命中",
        );
        let jsonl = log.snapshot().to_jsonl();
        for line in jsonl.lines() {
            let parsed: serde_json::Value = serde_json::from_str(line).unwrap();
            assert!(parsed.get("message").is_some());
        }
    }
}
