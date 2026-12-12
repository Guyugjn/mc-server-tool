//! 报告导出。
//!
//! 五种格式各有用途，不是冗余：
//!
//! - CSV：丢进 Excel 排序筛选
//! - JSON：程序再处理，含完整证据链
//! - 摘要 TXT：贴在群里给人看
//! - HTML：双击就能在浏览器里看，带颜色分组
//! - Markdown：贴论坛、贴 GitHub issue
//!
//! 导出是**手动动作**，扫描完不自动写文件。用户的磁盘不该被程序
//! 擅自塞东西，而且大多数时候扫完就直接去处理了，不需要报告。

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use triage_core::{ModProfile, ScanSummary, SideRequirement};

/// 导出哪些格式。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportFormats {
    pub csv: bool,
    pub json: bool,
    pub summary: bool,
    pub html: bool,
    pub markdown: bool,
}

impl Default for ExportFormats {
    fn default() -> Self {
        Self {
            csv: true,
            json: true,
            summary: true,
            html: true,
            markdown: true,
        }
    }
}

impl ExportFormats {
    pub fn any(&self) -> bool {
        self.csv || self.json || self.summary || self.html || self.markdown
    }
}

/// 默认仅导出适于分享的字段。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ExportMode {
    #[default]
    Share,
    Diagnostic,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ExportFormat {
    Csv,
    Json,
    Summary,
    Html,
    Markdown,
    Text,
    Jsonl,
}

impl ExportFormat {
    fn suffix(self) -> &'static str {
        match self {
            Self::Csv => ".csv",
            Self::Json => ".json",
            Self::Summary => "-摘要.txt",
            Self::Html => ".html",
            Self::Markdown => ".md",
            Self::Text => ".txt",
            Self::Jsonl => ".jsonl",
        }
    }
}

#[derive(Debug, Serialize)]
pub struct ExportFailure {
    pub format: ExportFormat,
    pub reason: String,
}

#[derive(Debug, Default, Serialize)]
pub struct ExportResult {
    pub directory: Option<String>,
    pub files: Vec<String>,
    pub failures: Vec<ExportFailure>,
}

/// 每批独占一个目录，每种格式也独占创建，绝不替换已有产物。
pub struct ExportBatch {
    directory: PathBuf,
    base: String,
    result: ExportResult,
}

impl ExportBatch {
    pub fn create(dir: &Path, prefix: &str, stamp: &str) -> Result<Self, ExportError> {
        fs::create_dir_all(dir)?;
        let prefix = sanitize(prefix);
        let stamp = sanitize(stamp);
        for sequence in 1..=10_000 {
            let base = if sequence == 1 {
                format!("{prefix}-{stamp}")
            } else {
                format!("{prefix}-{stamp}-{sequence}")
            };
            let directory = dir.join(&base);
            match fs::create_dir(&directory) {
                Ok(()) => {
                    return Ok(Self {
                        directory,
                        base,
                        result: ExportResult::default(),
                    });
                }
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
                Err(err) => return Err(err.into()),
            }
        }
        Err(ExportError::BatchNameUnavailable)
    }

    pub fn write(&mut self, format: ExportFormat, rendered: Result<String, ExportError>) {
        let path = self
            .directory
            .join(format!("{}{}", self.base, format.suffix()));
        match rendered.and_then(|text| write_new(&path, text.as_bytes())) {
            Ok(()) => self.result.files.push(path.display().to_string()),
            Err(err) => self.result.failures.push(ExportFailure {
                format,
                reason: err.to_string(),
            }),
        }
    }

    pub fn finish(mut self) -> ExportResult {
        if self.result.files.is_empty() {
            // 只清理空目录，不删除任何未由本次导出成功写入的文件。
            let _ = fs::remove_dir(&self.directory);
        } else {
            self.result.directory = Some(self.directory.display().to_string());
        }
        self.result
    }
}

fn write_new(path: &Path, contents: &[u8]) -> Result<(), ExportError> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    let result = file.write_all(contents).and_then(|()| file.sync_all());
    drop(file);
    if let Err(cause) = result {
        if let Err(cleanup) = fs::remove_file(path)
            && cleanup.kind() != io::ErrorKind::NotFound
        {
            return Err(ExportError::IncompleteFile {
                path: path.display().to_string(),
                cause,
                cleanup,
            });
        }
        return Err(cause.into());
    }
    Ok(())
}

/// `notes` 缺省时导出分享版；传入改判表才会导出完整诊断。
pub fn export_all(
    dir: &Path,
    profiles: &[ModProfile],
    summary: &ScanSummary,
    formats: &ExportFormats,
    prefix: Option<&str>,
    stamp: &str,
    notes: Option<&OverrideNotes>,
) -> Result<ExportResult, ExportError> {
    if !formats.any() {
        return Err(ExportError::NoFormat);
    }
    let prefix = prefix
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .unwrap_or("MC服务器工具");
    let stamp = if notes.is_some() {
        format!("{stamp}-本机诊断")
    } else {
        stamp.to_owned()
    };
    let mut batch = ExportBatch::create(dir, prefix, &stamp)?;
    if formats.csv {
        batch.write(ExportFormat::Csv, Ok(build_csv(profiles, notes)));
    }
    if formats.json {
        batch.write(ExportFormat::Json, build_json(profiles, summary, notes));
    }
    if formats.summary {
        batch.write(
            ExportFormat::Summary,
            Ok(build_summary(profiles, summary, notes)),
        );
    }
    if formats.html {
        batch.write(ExportFormat::Html, Ok(build_html(profiles, summary, notes)));
    }
    if formats.markdown {
        batch.write(
            ExportFormat::Markdown,
            Ok(build_markdown(profiles, summary, notes)),
        );
    }
    Ok(batch.finish())
}

/// 按完整档案上下文匹配的人工记录快照。
pub type OverrideNotes = triage_config::OverrideTable;

/// 仅输出当前档案实际匹配且已生效的人工备注。
fn note_of<'a>(p: &ModProfile, notes: Option<&'a OverrideNotes>) -> &'a str {
    if !p.overridden {
        return "";
    }
    notes
        .and_then(|notes| notes.resolve(&p.mod_id, &p.version, p.loader, p.file_sha256.as_deref()))
        .filter(|entry| entry.requirement == p.verdict.requirement)
        .map_or("", |entry| entry.note.as_str())
}

// 分享版只保留文件末级名称和结构化分类状态，不透传本机路径与自由文本。
fn file_name(p: &ModProfile, diagnostic: bool) -> &str {
    if diagnostic {
        &p.file_name
    } else {
        p.file_name
            .rsplit(['/', '\\', ':'])
            .next()
            .unwrap_or_default()
    }
}

/// 文件名里不能出现的字符。
fn sanitize(s: &str) -> String {
    s.chars()
        .take(60)
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' | '.' => '_',
            c if is_line_control(c) => '_',
            c => c,
        })
        .collect()
}

/// CSV 字段转义。
///
/// 单元格内的控制字符转为空格，含逗号或引号时整体加引号、内部引号翻倍。
fn esc(s: &str) -> String {
    let text = one_line(s);
    // 单元格引号不能阻止电子表格执行公式，须先把危险前缀转成文本。
    let value =
        if text.trim_start().starts_with(['=', '+', '-', '@']) || s.starts_with(['\t', '\r']) {
            format!("'{text}")
        } else {
            text
        };
    if value.contains([',', '"']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value
    }
}

/// 分类的中文名。
fn label(req: SideRequirement) -> &'static str {
    req.label()
}

/// 主依据文案。
fn primary_reason(p: &ModProfile) -> String {
    if !p.readable {
        return p
            .read_error
            .clone()
            .unwrap_or_else(|| "文件无法读取".into());
    }
    match p.verdict.primary_evidence() {
        Some(e) => format!("{}（{}）", e.rationale, e.provider_label),
        None => "所有来源都没有给出结论".into(),
    }
}

/// 主要依据的来源名与可信度。
///
/// CSV 里单独成列，而不是只塞在「主要依据」那一句里：
/// 用户拿 CSV 去 Excel 里排序筛选时，最常做的两件事就是
/// 「按来源分组看」和「只看确定/较可信的」，挤在一个字符串里做不到。
fn primary_source(p: &ModProfile) -> (String, String) {
    match p.verdict.primary_evidence() {
        Some(e) => (e.provider_label.clone(), e.confidence.label().to_string()),
        None => ("—".to_string(), "—".to_string()),
    }
}

pub fn build_csv(profiles: &[ModProfile], notes: Option<&OverrideNotes>) -> String {
    if notes.is_none() {
        let mut out =
            String::from("文件名,分类,加载器,是否手动改判,来源存在分歧,是否可读取,文件大小\n");
        for p in profiles {
            let yes_no = |value| if value { "是" } else { "否" };
            out.push_str(&format!(
                "{},{},{},{},{},{},{}\n",
                esc(file_name(p, false)),
                label(p.verdict.requirement),
                p.loader.label(),
                yes_no(p.overridden),
                yes_no(p.verdict.is_contested()),
                yes_no(p.readable),
                p.file_size,
            ));
        }
        return out;
    }
    let mut out = String::from(
        "文件名,模组ID,显示名,版本,分类,加载器,是否手动改判,改判备注,主要依据,来源,来源可信度,来源存在分歧,文件大小,文件路径\n",
    );

    for p in profiles {
        let (provider, confidence) = primary_source(p);

        out.push_str(&esc(&p.file_name));
        out.push(',');
        out.push_str(&esc(&p.mod_id));
        out.push(',');
        out.push_str(&esc(&p.display_name));
        out.push(',');
        out.push_str(&esc(&p.version));
        out.push(',');
        out.push_str(label(p.verdict.requirement));
        out.push(',');
        out.push_str(p.loader.label());
        out.push(',');
        out.push_str(if p.overridden { "是" } else { "否" });
        out.push(',');
        // 改判备注：只有真的写了才输出。空备注写成空单元格，
        // 而不是「—」——Excel 里空单元格才好筛「有没有填过备注」。
        out.push_str(&esc(note_of(p, notes)));
        out.push(',');
        out.push_str(&esc(&primary_reason(p)));
        out.push(',');
        out.push_str(&esc(&provider));
        out.push(',');
        out.push_str(&esc(&confidence));
        out.push(',');
        out.push_str(if p.verdict.is_contested() {
            "是"
        } else {
            "否"
        });
        out.push(',');
        out.push_str(&p.file_size.to_string());
        out.push(',');
        out.push_str(&esc(&p.file_path));
        out.push('\n');
    }

    out
}

pub fn build_json(
    profiles: &[ModProfile],
    summary: &ScanSummary,
    notes: Option<&OverrideNotes>,
) -> Result<String, ExportError> {
    let Some(notes) = notes else {
        let profiles: Vec<_> = profiles
            .iter()
            .map(|p| {
                serde_json::json!({
                    "file_name": file_name(p, false),
                    "file_size": p.file_size,
                    "loader": p.loader,
                    "readable": p.readable,
                    "overridden": p.overridden,
                    "requirement": p.verdict.requirement,
                    "contested": p.verdict.is_contested(),
                })
            })
            .collect();
        return Ok(escape_json_controls(serde_json::to_string_pretty(
            &serde_json::json!({
                "report_schema": 3,
                "mode": "share",
                "summary": summary,
                "profiles": profiles,
            }),
        )?));
    };
    // JSON 里把备注单独放一层 `overrides`，不塞进 profiles：
    // profiles 是扫描产物的原样快照，备注是用户配置。混在一起的话，
    // 把这份 JSON 当成「扫描结果」重新读回去时字段语义就变了。
    let overrides: Vec<serde_json::Value> = profiles
        .iter()
        .filter(|p| !note_of(p, Some(notes)).is_empty())
        .filter_map(|p| {
            notes
                .resolve(&p.mod_id, &p.version, p.loader, p.file_sha256.as_deref())
                .map(|entry| {
                    serde_json::json!({
                        "profile_id": p.id,
                        "file_name": p.file_name,
                        "record_key": entry.record_key(),
                        "record": entry,
                    })
                })
        })
        .collect();

    let payload = serde_json::json!({
        "report_schema": 2,
        "summary": summary,
        "profiles": profiles,
        "overrides": overrides,
    });
    Ok(escape_json_controls(serde_json::to_string_pretty(
        &payload,
    )?))
}

pub fn build_summary(
    profiles: &[ModProfile],
    summary: &ScanSummary,
    notes: Option<&OverrideNotes>,
) -> String {
    let mut out = String::new();
    out.push_str("MC服务器工具 — 分类结果\n");
    out.push_str("==========================\n\n");

    out.push_str(&format!("总数：{}\n", summary.total));
    out.push_str(&format!("两端都需要：{}\n", summary.both_sides));
    out.push_str(&format!("仅客户端：{}\n", summary.display_only));
    out.push_str(&format!("服务端可选：{}\n", summary.server_optional));
    out.push_str(&format!("待确认：{}\n", summary.unresolved));
    if summary.contested > 0 {
        out.push_str(&format!("来源之间存在分歧：{}\n", summary.contested));
    }
    if summary.damaged > 0 {
        out.push_str(&format!("文件无法读取：{}\n", summary.damaged));
    }
    out.push_str(&format!(
        "耗时：{:.1} 秒\n\n",
        summary.elapsed_ms as f64 / 1000.0
    ));

    for req in [
        SideRequirement::BothSides,
        SideRequirement::DisplayOnly,
        SideRequirement::ServerOptional,
        SideRequirement::Unresolved,
    ] {
        let list: Vec<&ModProfile> = profiles
            .iter()
            .filter(|p| p.verdict.requirement == req)
            .collect();

        if list.is_empty() {
            continue;
        }

        out.push_str(&format!("【{}】{} 个\n", label(req), list.len()));
        for p in list {
            out.push_str(&format!("  - {}", one_line(file_name(p, notes.is_some()))));
            if notes.is_some() && !p.display_name.is_empty() && p.display_name != p.file_name {
                out.push_str(&format!("　({})", one_line(&p.display_name)));
            }
            out.push('\n');
            if notes.is_some() {
                out.push_str(&format!("    {}\n", one_line(&primary_reason(p))));
            }

            // 改判备注单独一行：它是人写的依据，比程序找的理由更该被看到。
            // 摘要 TXT 的用途是「贴到群里给人看」，备注正是最值得贴的部分。
            let note = note_of(p, notes);
            if !note.is_empty() {
                out.push_str(&format!("    备注：{}\n", one_line(note)));
            }
        }
        out.push('\n');
    }

    out
}

/// HTML 转义。
fn h(s: &str) -> String {
    one_line(s)
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub fn build_html(
    profiles: &[ModProfile],
    summary: &ScanSummary,
    notes: Option<&OverrideNotes>,
) -> String {
    let mut rows = String::new();

    for p in profiles {
        let (cls, name) = match p.verdict.requirement {
            SideRequirement::BothSides => ("keep", "两端都需要"),
            SideRequirement::DisplayOnly => ("drop", "仅客户端"),
            SideRequirement::ServerOptional => ("optional", "服务端可选"),
            SideRequirement::Unresolved => ("unsure", "待确认"),
        };

        let flag = if p.verdict.is_contested() {
            " ⚠"
        } else if p.overridden {
            " ✎"
        } else {
            ""
        };

        // 改判备注：塞在依据那一格的下方，用 `.sub` 样式。
        // 单独开一列会把表格挤宽，而 HTML 报告的主要用途是「浏览器打开扫一眼」，
        // 列越少越好。备注为空时整段不输出，避免每行都挂一个空 div。
        let note = note_of(p, notes);
        let note_html = if note.is_empty() {
            String::new()
        } else {
            format!(r#"<div class="sub">备注：{}</div>"#, h(note))
        };

        rows.push_str(&format!(
            r#"<tr class="{cls}">
  <td><code>{file}</code><div class="sub">{name}</div></td>
  <td><span class="badge {cls}">{label}{flag}</span></td>
  <td>{loader}</td>
  <td>{reason}{note_html}</td>
</tr>
"#,
            cls = cls,
            file = h(file_name(p, notes.is_some())),
            name = h(if notes.is_none() {
                ""
            } else if p.display_name.is_empty() {
                &p.mod_id
            } else {
                &p.display_name
            }),
            label = name,
            flag = flag,
            loader = p.loader.label(),
            reason = notes.map_or_else(String::new, |_| h(&primary_reason(p))),
            note_html = note_html,
        ));
    }

    // 提前算好，不要写成 `secs = format!("{:.1}", ..)` 直接塞进 format! 的参数里。
    // 那样是「格式化表达式的参数里再跑一次格式化」，可读性差，而且一旦要改
    // 精度或单位就得进两层字符串里找。
    let secs = format!("{:.1}", summary.elapsed_ms as f64 / 1000.0);

    format!(
        r#"<!doctype html>
<html lang="zh-CN">
<head>
<meta charset="utf-8">
<title>MC服务器工具 — 分类结果</title>
<style>
:root {{
  --bg: #0f0f14; --surface: #17171f; --line: #2a2a36;
  --ink: #e8e8ef; --muted: #9a9aae; --faint: #6a6a80;
  --keep: #34d399; --drop: #60a5fa; --optional: #c4b5fd; --unsure: #fbbf24;
}}
@media (prefers-color-scheme: light) {{
  :root {{
    --bg: #f7f7fa; --surface: #fff; --line: #e3e3ec;
    --ink: #1a1a24; --muted: #5c5c72; --faint: #9393a8;
    --keep: #059669; --drop: #2563eb; --optional: #6d28d9; --unsure: #b45309;
  }}
}}
* {{ box-sizing: border-box; }}
body {{
  margin: 0; padding: 32px 24px;
  background: var(--bg); color: var(--ink);
  font: 14px/1.6 -apple-system, "Segoe UI", "Microsoft YaHei", sans-serif;
}}
.wrap {{ max-width: 1100px; margin: 0 auto; }}
h1 {{ font-size: 22px; margin: 0 0 4px; }}
.meta {{ color: var(--faint); font-size: 12.5px; margin-bottom: 24px; }}
.cards {{ display: grid; grid-template-columns: repeat(auto-fit, minmax(135px, 1fr)); gap: 12px; margin-bottom: 24px; }}
.card {{ background: var(--surface); border: 1px solid var(--line); border-radius: 12px; padding: 14px 16px; }}
.card .k {{ font-size: 12px; color: var(--muted); }}
.card .v {{ font-size: 26px; font-weight: 600; font-variant-numeric: tabular-nums; margin-top: 2px; }}
.card.keep .v {{ color: var(--keep); }}
.card.drop .v {{ color: var(--drop); }}
.card.optional .v {{ color: var(--optional); }}
.card.unsure .v {{ color: var(--unsure); }}
table {{ width: 100%; border-collapse: collapse; background: var(--surface); border-radius: 12px; overflow: hidden; border: 1px solid var(--line); }}
th {{ text-align: left; font-size: 11.5px; font-weight: 600; color: var(--faint);
     padding: 10px 14px; border-bottom: 1px solid var(--line); }}
td {{ padding: 10px 14px; border-bottom: 1px solid var(--line); vertical-align: top; }}
tr:last-child td {{ border-bottom: none; }}
code {{ font-family: "Cascadia Code", Consolas, monospace; font-size: 12px; }}
.sub {{ font-size: 11.5px; color: var(--faint); margin-top: 2px; }}
.badge {{ display: inline-block; padding: 2px 8px; border-radius: 6px; font-size: 11.5px; font-weight: 500; white-space: nowrap; }}
.badge.keep {{ color: var(--keep); background: color-mix(in srgb, var(--keep) 12%, transparent); }}
.badge.drop {{ color: var(--drop); background: color-mix(in srgb, var(--drop) 12%, transparent); }}
.badge.optional {{ color: var(--optional); background: color-mix(in srgb, var(--optional) 12%, transparent); }}
.badge.unsure {{ color: var(--unsure); background: color-mix(in srgb, var(--unsure) 12%, transparent); }}
</style>
</head>
<body>
<div class="wrap">
  <h1>MC服务器工具 — 分类结果</h1>
  <p class="meta">共 {total} 个模组，耗时 {secs} 秒</p>

  <div class="cards">
    <div class="card"><div class="k">总数</div><div class="v">{total}</div></div>
    <div class="card keep"><div class="k">两端都需要</div><div class="v">{both}</div></div>
    <div class="card drop"><div class="k">仅客户端</div><div class="v">{drop}</div></div>
    <div class="card optional"><div class="k">服务端可选</div><div class="v">{optional}</div></div>
    <div class="card unsure"><div class="k">待确认</div><div class="v">{unsure}</div></div>
  </div>

  <table>
    <thead><tr><th>模组</th><th>分类</th><th>加载器</th><th>判定依据</th></tr></thead>
    <tbody>
{rows}
    </tbody>
  </table>
</div>
</body>
</html>
"#,
        total = summary.total,
        secs = secs,
        both = summary.both_sides,
        drop = summary.display_only,
        optional = summary.server_optional,
        unsure = summary.unresolved,
        rows = rows,
    )
}

fn is_line_control(c: char) -> bool {
    c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')
}

/// 单行显示不可信字段；换行由输出格式自身生成。
pub(crate) fn one_line(s: &str) -> String {
    s.chars()
        .map(|c| if is_line_control(c) { ' ' } else { c })
        .collect()
}

/// JSON 序列化已经转义 C0；继续转义其余控制字符，不改变解析后的字段值。
pub(crate) fn escape_json_controls(json: String) -> String {
    use std::fmt::Write as _;
    let needs_escape = |c: char| matches!(c, '\u{007f}'..='\u{009f}' | '\u{2028}' | '\u{2029}');
    if !json.contains(needs_escape) {
        return json;
    }
    let mut escaped = String::with_capacity(json.len());
    for c in json.chars() {
        if needs_escape(c) {
            write!(&mut escaped, "\\u{:04x}", u32::from(c)).expect("写入字符串不会失败");
        } else {
            escaped.push(c);
        }
    }
    escaped
}

/// 普通正文用字符引用保留标点，不让 Markdown 将标点解释为语法。
fn markdown_text(s: &str) -> String {
    let mut out = String::new();
    for c in one_line(s).trim().chars() {
        if c.is_ascii_punctuation() {
            out.push_str(&format!("&#{};", u32::from(c)));
        } else {
            out.push(c);
        }
    }
    out
}

/// 行内代码用长于内容中反引号的分隔符；边界反引号用空格隔开。
fn markdown_code(s: &str) -> String {
    let text = one_line(s);
    if text.trim().is_empty() {
        return "`—`".to_owned();
    }
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest + 1);
    if text.starts_with(['`', ' ']) || text.ends_with(['`', ' ']) {
        format!("{fence} {text} {fence}")
    } else {
        format!("{fence}{text}{fence}")
    }
}

pub fn build_markdown(
    profiles: &[ModProfile],
    summary: &ScanSummary,
    notes: Option<&OverrideNotes>,
) -> String {
    let mut out = String::new();

    out.push_str("# MC服务器工具 — 分类结果\n\n");
    out.push_str(&format!(
        "共 {} 个模组，耗时 {:.1} 秒。\n\n",
        summary.total,
        summary.elapsed_ms as f64 / 1000.0
    ));

    out.push_str("| 分类 | 数量 |\n|---|---|\n");
    out.push_str(&format!("| 两端都需要 | {} |\n", summary.both_sides));
    out.push_str(&format!("| 仅客户端 | {} |\n", summary.display_only));
    out.push_str(&format!("| 服务端可选 | {} |\n", summary.server_optional));
    out.push_str(&format!("| 待确认 | {} |\n\n", summary.unresolved));

    for req in [
        SideRequirement::BothSides,
        SideRequirement::DisplayOnly,
        SideRequirement::ServerOptional,
        SideRequirement::Unresolved,
    ] {
        let list: Vec<&ModProfile> = profiles
            .iter()
            .filter(|p| p.verdict.requirement == req)
            .collect();

        if list.is_empty() {
            continue;
        }

        out.push_str(&format!("## {}（{} 个）\n\n", label(req), list.len()));

        for p in list {
            let mark = if p.verdict.is_contested() {
                " ⚠"
            } else if p.overridden {
                " ✎"
            } else {
                ""
            };
            let name =
                if notes.is_none() || p.display_name.is_empty() || p.display_name == p.file_name {
                    String::new()
                } else {
                    format!("　{}", markdown_text(&p.display_name))
                };
            let file = markdown_code(file_name(p, notes.is_some()));
            out.push_str(&format!("- {file}{mark}{name}\n"));
            if notes.is_some() {
                out.push_str(&format!("  - {}\n", markdown_text(&primary_reason(p))));
            }
            let note = note_of(p, notes);
            if !note.is_empty() {
                out.push_str(&format!("    - ✎ 备注：{}\n", markdown_text(note)));
            }
        }
        out.push('\n');
    }

    out.push_str("---\n\n");
    out.push_str("标记说明：⚠ 来源之间存在分歧，✎ 经过手动改判。\n");

    out
}

/// 导出时的默认文件名时间戳，采用系统时区并保留秒精度。
pub fn timestamp_for_filename() -> String {
    format_filename_time(&jiff::Zoned::now())
}

fn format_filename_time(time: &jiff::Zoned) -> String {
    time.strftime("%Y%m%d-%H%M%S").to_string()
}

#[derive(Debug, thiserror::Error)]
pub enum ExportError {
    #[error("没有选择任何导出格式")]
    NoFormat,

    #[error("没有可用的导出批次名，请选择另一个目录")]
    BatchNameUnavailable,

    #[error("写入失败：{cause}；未能清理不完整文件 {path}：{cleanup}")]
    IncompleteFile {
        path: String,
        cause: io::Error,
        cleanup: io::Error,
    },

    #[error("写入文件失败：{0}")]
    Io(#[from] std::io::Error),

    #[error("序列化失败：{0}")]
    Serialize(#[from] serde_json::Error),
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use triage_core::{Confidence, Evidence, Loader, Verdict};

    /// 空备注表。
    ///
    /// 绝大多数格式测试关心的是「分类、依据、转义」这些，与改判备注无关，
    /// 传空表最省事；真正验备注的那条测试自己造 `OverrideNotes`。
    fn empty_notes() -> OverrideNotes {
        OverrideNotes::default()
    }

    fn 备注记录(id: &str, note: &str) -> triage_config::OverrideEntry {
        triage_config::OverrideEntry {
            mod_id: id.into(),
            requirement: SideRequirement::BothSides,
            scope: triage_config::OverrideScope::All,
            mod_version: None,
            loader: None,
            file_sha256: None,
            note: note.into(),
            created_at: String::new(),
            last_used_at: None,
        }
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("modtriage_report_{}_{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn profile(name: &str, req: SideRequirement) -> ModProfile {
        ModProfile {
            id: name.into(),
            file_name: format!("{name}.jar"),
            file_path: format!("C:/mods/{name}.jar"),
            file_size: 1024,
            loader: Loader::Fabric,
            descriptor_read: true,
            warnings: vec![],
            metadata_origin: Some("fabric.mod.json".into()),
            mod_id: name.into(),
            display_name: format!("模组 {name}"),
            description: String::new(),
            version: "1.0".into(),
            declared_environment: None,
            entrypoints: vec![],
            dependency_sides: vec![],
            depends_on: vec![],
            provides: vec![],
            nested_jars: 0,
            readable: true,
            read_error: None,
            verdict: Verdict {
                requirement: req,
                supporting: vec![Evidence::new(
                    "minekuai",
                    "麦块",
                    Some(req),
                    Confidence::Certain,
                    "接口标注服务端必需",
                )],
                dissenting: vec![],
                inconclusive: vec![],
            },
            overridden: false,
            file_sha256: None,
            dependency_details: vec![],
            bundled_mods: vec![],
        }
    }

    fn sample() -> (Vec<ModProfile>, ScanSummary) {
        let profiles = vec![
            profile("jei", SideRequirement::BothSides),
            profile("sodium", SideRequirement::DisplayOnly),
            profile("mystery", SideRequirement::Unresolved),
        ];
        let summary = ScanSummary::tally(&profiles, 2500);
        (profiles, summary)
    }

    #[test]
    fn csv_含表头与全部行() {
        let (profiles, _) = sample();
        let csv = build_csv(&profiles, Some(&empty_notes()));
        let lines: Vec<&str> = csv.lines().collect();

        assert_eq!(lines.len(), 4, "表头 + 3 行");
        assert!(lines[0].contains("文件名"));
        assert!(lines[1].contains("jei"));
    }

    #[test]
    fn csv_转义逗号与引号() {
        assert_eq!(esc("a,b"), "\"a,b\"");
        assert_eq!(esc("他说\"好\""), "\"他说\"\"好\"\"\"");
        assert_eq!(esc("普通"), "普通");
    }

    #[test]
    fn csv_公式前缀转成文本且保留普通字段() {
        for value in ["=1+1", "+1", "-1", "@SUM(A1)", "\t=1", "\r=1"] {
            let escaped = esc(value);
            assert!(
                escaped.starts_with('\'') || escaped.starts_with("\"'"),
                "{escaped}"
            );
        }
        assert_eq!(esc("普通中文名"), "普通中文名");
        assert_eq!(esc("文件,中文.jar"), "\"文件,中文.jar\"");
        assert_eq!(
            esc("=HYPERLINK(\"https://example.invalid\",\"点我\")"),
            "\"'=HYPERLINK(\"\"https://example.invalid\"\",\"\"点我\"\")\""
        );
    }

    #[test]
    fn csv_元数据与改判备注中的公式不会裸写() {
        let mut p = profile("demo", SideRequirement::BothSides);
        p.display_name = "=1+1".into();
        p.file_name = "+demo.jar".into();
        let mut notes = OverrideNotes::default();
        p.overridden = true;
        notes.insert(备注记录("demo", "@SUM(A1)"));
        let csv = build_csv(&[p], Some(&notes));
        assert!(csv.contains(",'=1+1,"));
        assert!(csv.lines().nth(1).unwrap().starts_with("'+demo.jar,"));
        assert!(csv.contains(",'@SUM(A1),"));
        assert!(!csv.contains(",=1+1,"));
    }

    #[test]
    fn json_可被解析回来() {
        let (profiles, summary) = sample();
        let json = build_json(&profiles, &summary, Some(&empty_notes())).unwrap();
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();

        assert_eq!(v["summary"]["total"], 3);
        assert_eq!(v["profiles"].as_array().unwrap().len(), 3);
    }

    #[test]
    fn 摘要按分类分组() {
        let (profiles, summary) = sample();
        let text = build_summary(&profiles, &summary, Some(&empty_notes()));

        assert!(text.contains("两端都需要"));
        assert!(text.contains("仅客户端"));
        assert!(text.contains("待确认"));
        assert!(text.contains("jei.jar"));
    }

    #[test]
    fn 人读报告的字段保持单行且分享不输出诊断信息() {
        let mut p = profile("demo", SideRequirement::BothSides);
        p.file_name = "中文\r\n示例.jar".into();
        p.display_name = "模组\u{001f}名称".into();
        p.verdict.supporting[0].rationale = "来源\u{0085}依据".into();
        p.overridden = true;
        let mut notes = empty_notes();
        notes.insert(备注记录("demo", "人工\u{2028}备注"));
        let items = [p];
        let summary = ScanSummary::tally(&items, 0);
        let diagnostic = build_summary(&items, &summary, Some(&notes));
        assert!(diagnostic.contains("  - 中文  示例.jar　(模组 名称)\n"));
        assert!(diagnostic.contains("    来源 依据（麦块）\n    备注：人工 备注\n"));
        let renderers = [build_summary, build_markdown, build_html];
        for render in renderers {
            let share = render(&items, &summary, None);
            assert!(share.contains("中文  示例.jar"));
            assert!(!share.contains("模组 名称"));
            assert!(!share.contains("来源 依据"));
            assert!(!share.contains("人工 备注"));
            for text in [share, render(&items, &summary, Some(&notes))] {
                assert!(!text.chars().any(|c| c != '\n' && is_line_control(c)));
            }
        }
        let csv = build_csv(&items, Some(&notes));
        assert_eq!(csv.lines().count(), 2);
        assert!(csv.contains("人工 备注"));
        assert!(!csv.chars().any(|c| c != '\n' && is_line_control(c)));
        let json = build_json(&items, &summary, Some(&notes)).unwrap();
        assert!(!json.chars().any(|c| c != '\n' && is_line_control(c)));
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["profiles"][0]["file_name"], items[0].file_name);
    }

    #[test]
    fn 分享与诊断的五种格式都保留服务端可选分类() {
        let profiles = [profile("独立安装", SideRequirement::ServerOptional)];
        let summary = ScanSummary::tally(&profiles, 0);
        let notes = empty_notes();
        for mode in [None, Some(&notes)] {
            let json: serde_json::Value =
                serde_json::from_str(&build_json(&profiles, &summary, mode).unwrap()).unwrap();
            assert_eq!(json["summary"]["server_optional"], 1);
            assert_eq!(json["summary"]["unresolved"], 0);
            let row = &json["profiles"][0];
            let requirement = if mode.is_some() {
                &row["verdict"]["requirement"]
            } else {
                &row["requirement"]
            };
            assert_eq!(requirement, "server-optional");
            assert!(
                build_csv(&profiles, mode)
                    .lines()
                    .nth(1)
                    .unwrap()
                    .contains(",服务端可选,")
            );
            let txt = build_summary(&profiles, &summary, mode);
            assert!(txt.contains("服务端可选：1"));
            assert!(txt.contains("【服务端可选】1 个\n  - 独立安装.jar"));
            let md = build_markdown(&profiles, &summary, mode);
            assert!(md.contains("| 服务端可选 | 1 |"));
            assert!(md.contains("## 服务端可选（1 个）\n\n- `独立安装.jar`"));
            let html = build_html(&profiles, &summary, mode);
            assert!(html.contains(r#"服务端可选</div><div class="v">1"#));
            assert!(html.contains(r#"<span class="badge optional">服务端可选</span>"#));
        }
    }

    #[test]
    fn html_转义特殊字符() {
        assert_eq!(h("<script>"), "&lt;script&gt;");
        assert_eq!(h("a & b"), "a &amp; b");
        assert_eq!(h("\"引号\""), "&quot;引号&quot;");
    }

    #[test]
    fn html_含完整结构() {
        let (profiles, summary) = sample();
        let html = build_html(&profiles, &summary, Some(&empty_notes()));

        assert!(html.starts_with("<!doctype html>"));
        assert!(html.contains("</html>"));
        assert!(html.contains("jei.jar"));
        assert!(html.contains("prefers-color-scheme"), "应跟随系统深浅色");
    }

    #[test]
    fn html_恶意文件名被转义() {
        let mut p = profile("x", SideRequirement::BothSides);
        p.file_name = "<img src=x onerror=alert(1)>.jar".into();

        let html = build_html(&[p], &ScanSummary::default(), Some(&empty_notes()));
        assert!(
            !html.contains("<img src=x"),
            "文件名里的 HTML 必须被转义，否则导出文件打开会执行脚本"
        );
    }

    #[test]
    fn markdown_含分组与表格() {
        let (profiles, summary) = sample();
        let md = build_markdown(&profiles, &summary, Some(&empty_notes()));

        assert!(md.starts_with("# MC服务器工具 — 分类结果"));
        assert!(md.contains("| 分类 | 数量 |"));
        assert!(md.contains("## 两端都需要"));
        assert!(md.contains("`jei.jar`"));
    }

    #[test]
    fn markdown_在中文与普通保留标点下保持行结构() {
        let mut p = profile("demo", SideRequirement::BothSides);
        p.file_name = "手册 `一` 版.jar".into();
        p.display_name = "配方 [精装] & 附录\n第二卷".into();
        p.verdict.supporting[0].rationale = "原料 * 2；注：<第 3 节>".into();
        p.overridden = true;
        let mut notes = OverrideNotes::default();
        notes.insert(备注记录("demo", "核对 A|B\r\n第二页"));
        let markdown = build_markdown(&[p], &ScanSummary::default(), Some(&notes));
        assert!(
            markdown.contains("- ``手册 `一` 版.jar`` ✎　配方 &#91;精装&#93; &#38; 附录 第二卷\n")
        );
        assert!(markdown.contains("  - 原料 &#42; 2；注：&#60;第 3 节&#62;（麦块）\n"));
        assert!(markdown.contains("    - ✎ 备注：核对 A&#124;B  第二页\n"));
        assert_eq!(markdown_code("`一``"), "``` `一`` ```");
    }

    #[test]
    fn 分享报告默认省略所有绝对路径和自由文本且诊断保留旧结构() {
        let mut p = profile("demo", SideRequirement::BothSides);
        p.file_path = "C:/用户/青林/样例包/demo.jar".into();
        p.display_name = format!("配方目录：{}", p.file_path);
        p.verdict.supporting[0].rationale = format!("档案目录：{}", p.file_path);
        p.id.clone_from(&p.file_path);
        p.overridden = true;
        let private_path = p.file_path.clone();
        let profiles = [p];
        let summary = ScanSummary::tally(&profiles, 10);
        let mut notes = OverrideNotes::default();
        notes.insert(备注记录("demo", &private_path));
        for share in [
            build_csv(&profiles, None),
            build_json(&profiles, &summary, None).unwrap(),
            build_summary(&profiles, &summary, None),
            build_html(&profiles, &summary, None),
            build_markdown(&profiles, &summary, None),
        ] {
            assert!(share.contains("demo.jar"));
            assert!(!share.contains("青林"));
        }
        let share: serde_json::Value =
            serde_json::from_str(&build_json(&profiles, &summary, None).unwrap()).unwrap();
        assert_eq!(share["report_schema"], 3);
        assert!(share["profiles"][0].get("file_path").is_none());
        assert!(share.get("overrides").is_none());
        let diagnostic: serde_json::Value =
            serde_json::from_str(&build_json(&profiles, &summary, Some(&notes)).unwrap()).unwrap();
        assert_eq!(diagnostic["report_schema"], 2);
        assert_eq!(diagnostic["profiles"][0]["file_path"], private_path);
        assert!(build_csv(&profiles, Some(&notes)).contains(&private_path));
    }

    #[test]
    fn 同一秒的并发批次分开发布且不会覆盖既有批次() {
        let dir = temp_dir("concurrent");
        let old = dir.join("分类日志-固定时间");
        fs::write(&old, "原有产物").unwrap();
        let barrier = std::sync::Barrier::new(2);
        let [first, second] = std::thread::scope(|scope| {
            let worker = |content: &str| {
                barrier.wait();
                let mut batch = ExportBatch::create(&dir, "分类日志", "固定时间").unwrap();
                batch.write(ExportFormat::Text, Ok(content.to_owned()));
                batch.finish()
            };
            let first = scope.spawn(move || worker("第一批"));
            let second = scope.spawn(move || worker("第二批"));
            [first.join().unwrap(), second.join().unwrap()]
        });
        assert_ne!(first.files, second.files);
        assert_eq!(fs::read_to_string(&first.files[0]).unwrap(), "第一批");
        assert_eq!(fs::read_to_string(&second.files[0]).unwrap(), "第二批");
        assert_eq!(fs::read_to_string(old).unwrap(), "原有产物");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn 第二种格式写入受阻时返回已生成项并继续其余项() {
        let dir = temp_dir("partial");
        let mut batch = ExportBatch::create(&dir, "报告", "固定时间").unwrap();
        let blocked = batch.directory.join(format!("{}.json", batch.base));
        fs::create_dir(&blocked).unwrap();
        batch.write(ExportFormat::Csv, Ok("第一种".to_owned()));
        batch.write(ExportFormat::Json, Ok("第二种".to_owned()));
        batch.write(ExportFormat::Markdown, Ok("第三种".to_owned()));
        let result = batch.finish();
        assert_eq!(result.files.len(), 2);
        assert_eq!(result.failures.len(), 1);
        assert!(matches!(result.failures[0].format, ExportFormat::Json));
        assert!(blocked.is_dir());
        assert_eq!(fs::read_to_string(&result.files[0]).unwrap(), "第一种");
        assert_eq!(fs::read_to_string(&result.files[1]).unwrap(), "第三种");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn 未选择格式时报错() {
        let (profiles, summary) = sample();
        let formats = ExportFormats {
            csv: false,
            json: false,
            summary: false,
            html: false,
            markdown: false,
        };

        let dir = temp_dir("noformat");
        let err = export_all(
            &dir,
            &profiles,
            &summary,
            &formats,
            None,
            "20260101",
            Some(&empty_notes()),
        )
        .unwrap_err();
        assert!(matches!(err, ExportError::NoFormat));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 可以只导出一种格式() {
        let (profiles, summary) = sample();
        let formats = ExportFormats {
            csv: false,
            json: false,
            summary: false,
            html: false,
            markdown: true,
        };

        let dir = temp_dir("onlymd");
        let r = export_all(
            &dir,
            &profiles,
            &summary,
            &formats,
            None,
            "20260101",
            Some(&empty_notes()),
        )
        .unwrap();

        assert_eq!(r.files.len(), 1);
        // 用 Path::extension 判扩展名，而不是 ends_with(".md")：
        // 后者是大小写敏感的子串判断，换个大小写就失效。测试同样不该埋这个坑。
        assert_eq!(
            Path::new(&r.files[0])
                .extension()
                .and_then(|e| e.to_str())
                .map(str::to_ascii_lowercase)
                .as_deref(),
            Some("md")
        );
        assert!(Path::new(&r.files[0]).is_file());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 全部格式都能写出() {
        let (profiles, summary) = sample();
        let dir = temp_dir("all");

        let r = export_all(
            &dir,
            &profiles,
            &summary,
            &ExportFormats::default(),
            None,
            "20260101",
            Some(&empty_notes()),
        )
        .unwrap();

        assert_eq!(r.files.len(), 5);
        for f in &r.files {
            assert!(Path::new(f).is_file(), "{f} 应存在");
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 文件名前缀被清理() {
        let (profiles, summary) = sample();
        let dir = temp_dir("prefix");

        let r = export_all(
            &dir,
            &profiles,
            &summary,
            &ExportFormats {
                csv: true,
                json: false,
                summary: false,
                html: false,
                markdown: false,
            },
            Some("我的/报告:1"),
            "20260101",
            Some(&empty_notes()),
        )
        .unwrap();

        let name = Path::new(&r.files[0])
            .file_name()
            .unwrap()
            .to_string_lossy()
            .to_string();

        assert!(!name.contains('/'), "文件名不该含斜杠");
        assert!(!name.contains(':'));
        assert!(name.contains("20260101"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 时间戳格式正确() {
        let ts = timestamp_for_filename();
        assert_eq!(ts.len(), 15, "形如 20261030-213050，实际 {ts}");
        assert!(ts.contains('-'));
    }

    #[test]
    fn 文件名按指定时区跨日而不使用固定偏移() {
        let time: jiff::Timestamp = "2024-02-29T23:34:56Z".parse().unwrap();
        let shanghai = time.in_tz("Asia/Shanghai").unwrap();
        let new_york = time.in_tz("America/New_York").unwrap();
        assert_eq!(format_filename_time(&shanghai), "20240301-073456");
        assert_eq!(format_filename_time(&new_york), "20240229-183456");
    }

    #[test]
    fn 手动改判有标记() {
        let mut p = profile("jei", SideRequirement::BothSides);
        p.overridden = true;

        let md = build_markdown(
            std::slice::from_ref(&p),
            // 这里必须也是借用：`&[p]` 会把 `p` move 走，而上一个参数还借着它。
            // `tally` 只读，用 `from_ref` 语义也更准。
            &ScanSummary::tally(std::slice::from_ref(&p), 0),
            Some(&empty_notes()),
        );
        assert!(md.contains('✎'), "改判过的应能看出来");

        let csv = build_csv(&[], Some(&empty_notes()));
        assert!(csv.contains("是否手动改判"));
    }

    /// 改判备注必须进导出。
    ///
    /// 这条测试存在的理由：`OverrideEntry.note` 早就有了、界面上也能填，
    /// 但**导出里一直是空的**——用户写了备注，导出的报告里看不到，等于白填。
    /// 把参数加进签名只是「接上了管子」，这条测试才证明水真的流到了。
    #[test]
    fn 改判备注进三种导出() {
        let mut p = profile("jei", SideRequirement::BothSides);
        p.overridden = true;

        let mut notes = OverrideNotes::default();
        notes.insert(备注记录("jei", "作者说服务端必须装，实测缺了会崩"));

        // CSV：有独立一列，且内容是原文
        let csv = build_csv(std::slice::from_ref(&p), Some(&notes));
        assert!(csv.contains("改判备注"), "CSV 表头应有「改判备注」列");
        assert!(
            csv.contains("作者说服务端必须装"),
            "CSV 应写出备注原文，实际：{csv}"
        );

        // Markdown：作为依据的子项出现
        let md = build_markdown(
            std::slice::from_ref(&p),
            &ScanSummary::tally(std::slice::from_ref(&p), 0),
            Some(&notes),
        );
        assert!(
            md.contains("作者说服务端必须装"),
            "Markdown 应写出备注原文，实际：{md}"
        );

        // 摘要 TXT：单独一行「备注：」
        let txt = build_summary(
            std::slice::from_ref(&p),
            &ScanSummary::tally(std::slice::from_ref(&p), 0),
            Some(&notes),
        );
        assert!(
            txt.contains("备注：作者说服务端必须装"),
            "摘要应写出备注，实际：{txt}"
        );
    }

    #[test]
    fn 同id不同作用域备注按档案输出且json不合并() {
        let mut first = profile("same", SideRequirement::BothSides);
        first.id = "第一份.jar".into();
        first.version = "1".into();
        first.overridden = true;
        first.file_sha256 = Some("a".repeat(64));
        let mut second = first.clone();
        second.id = "第二份.jar".into();
        second.version = "2".into();
        second.file_sha256 = Some("b".repeat(64));
        let mut notes = OverrideNotes::default();
        for (version, note) in [("1", "版本一备注"), ("2", "版本二备注")] {
            let mut entry = 备注记录("same", note);
            entry.scope = triage_config::OverrideScope::VersionLoader;
            entry.mod_version = Some(version.into());
            entry.loader = Some(Loader::Fabric);
            notes.insert(entry);
        }
        let mut exact = 备注记录("same", "当前文件备注");
        exact.scope = triage_config::OverrideScope::File;
        exact.file_sha256 = first.file_sha256.clone();
        notes.insert(exact);
        assert_eq!(note_of(&first, Some(&notes)), "当前文件备注");
        assert_eq!(note_of(&second, Some(&notes)), "版本二备注");
        let mut automatic = second.clone();
        automatic.overridden = false;
        assert_eq!(note_of(&automatic, Some(&notes)), "");
        let mut unmatched = second.clone();
        unmatched.version = "3".into();
        assert_eq!(note_of(&unmatched, Some(&notes)), "");
        let profiles = vec![first, second, automatic, unmatched];
        let summary = ScanSummary::tally(&profiles, 0);
        let text = build_json(&profiles, &summary, Some(&notes)).unwrap();
        let json: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(json["report_schema"], 2);
        let records = json["overrides"].as_array().unwrap();
        assert_eq!(records.len(), 2);
        assert_eq!(records[0]["profile_id"], "第一份.jar");
        assert_eq!(records[0]["record"]["scope"], "file");
        assert_eq!(records[1]["record"]["note"], "版本二备注");
        for rendered in [
            build_csv(&profiles, Some(&notes)),
            build_summary(&profiles, &summary, Some(&notes)),
            build_html(&profiles, &summary, Some(&notes)),
            build_markdown(&profiles, &summary, Some(&notes)),
        ] {
            assert!(rendered.contains("当前文件备注"));
            assert!(rendered.contains("版本二备注"));
            assert!(!rendered.contains("版本一备注"));
        }
    }

    /// 没有备注时不该产生空行/空段。
    ///
    /// 反面同样重要：若每条模组后面都跟一个空的「备注：」，
    /// 报告会被上百行噪声撑开，真正的备注反而找不到。
    #[test]
    fn 没有备注时不产生空备注行() {
        let p = profile("sodium", SideRequirement::DisplayOnly);

        let csv = build_csv(std::slice::from_ref(&p), Some(&empty_notes()));
        // 表头有列名是正常的；数据行里不该出现「备注」二字
        let data_line = csv.lines().nth(1).unwrap_or("");
        assert!(
            !data_line.contains("备注"),
            "没有备注时数据行不该出现「备注」，实际：{data_line}"
        );

        let md = build_markdown(
            std::slice::from_ref(&p),
            &ScanSummary::tally(std::slice::from_ref(&p), 0),
            Some(&empty_notes()),
        );
        assert!(!md.contains("备注："), "没有备注时不该输出备注段");
    }

    #[test]
    fn 损坏文件在报告里说明原因() {
        let mut p = profile("broken", SideRequirement::Unresolved);
        p.readable = false;
        p.read_error = Some("zip 结构损坏".into());
        p.verdict.supporting.clear();

        let csv = build_csv(&[p], Some(&empty_notes()));
        assert!(csv.contains("zip 结构损坏"));
    }
}
