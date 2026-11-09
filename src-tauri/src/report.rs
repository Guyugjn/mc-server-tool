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

use std::path::Path;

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

/// 导出结果。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportResult {
    pub files: Vec<String>,
}

/// 导出报告。
///
/// 文件名带时间戳，避免用户连续导出几次后自己都分不清哪份是最新的。
pub fn export_all(
    dir: &Path,
    profiles: &[ModProfile],
    summary: &ScanSummary,
    formats: &ExportFormats,
    prefix: Option<&str>,
    stamp: &str,
    notes: &OverrideNotes,
) -> Result<ExportResult, ExportError> {
    if !formats.any() {
        return Err(ExportError::NoFormat);
    }

    std::fs::create_dir_all(dir)?;

    let base = match prefix {
        Some(p) if !p.trim().is_empty() => format!("{}-{}", sanitize(p.trim()), stamp),
        _ => format!("MC服务器工具-{stamp}"),
    };

    let mut files = Vec::new();

    if formats.csv {
        let p = dir.join(format!("{base}.csv"));
        std::fs::write(&p, build_csv(profiles, notes))?;
        files.push(p.display().to_string());
    }
    if formats.json {
        let p = dir.join(format!("{base}.json"));
        std::fs::write(&p, build_json(profiles, summary, notes)?)?;
        files.push(p.display().to_string());
    }
    if formats.summary {
        let p = dir.join(format!("{base}-摘要.txt"));
        std::fs::write(&p, build_summary(profiles, summary, notes))?;
        files.push(p.display().to_string());
    }
    if formats.html {
        let p = dir.join(format!("{base}.html"));
        std::fs::write(&p, build_html(profiles, summary, notes))?;
        files.push(p.display().to_string());
    }
    if formats.markdown {
        let p = dir.join(format!("{base}.md"));
        std::fs::write(&p, build_markdown(profiles, summary, notes))?;
        files.push(p.display().to_string());
    }

    Ok(ExportResult { files })
}

/// 改判备注表：`mod_id → 用户写的备注`。
///
/// 备注存在**配置的覆写表**里，不在 `ModProfile` 上：它描述的是「人为什么
/// 这么判」，属于用户数据，不是 jar 的属性。所以导出时由命令层把它传进来，
/// 而不是给领域模型加一个永远由配置填充的字段。
///
/// 键是 `mod_id`。没有 `mod_id` 的 jar 不会有改判，也就不会有备注——
/// 这不是遗漏，是改判本身按模组 ID 生效的必然结果。
pub type OverrideNotes = std::collections::HashMap<String, String>;

/// 取某个档案对应的改判备注。没有就返回空串。
///
/// 返回的生命周期绑在 `notes` 上（备注的文字从这张表里借出来），
/// 不是绑在 `p` 上——调用方会把它直接塞进 `format!`，不该复制一次。
fn note_of<'a>(p: &ModProfile, notes: &'a OverrideNotes) -> &'a str {
    if p.mod_id.is_empty() {
        return "";
    }
    // `map(..).unwrap_or("")` 换成 `map_or`：前者先构造一个 Option 再解包，
    // 后者一次调用就完事。语义等价，是 clippy 的 `map_unwrap_or`。
    notes.get(&p.mod_id).map_or("", String::as_str)
}

/// 文件名里不能出现的字符。
fn sanitize(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c => c,
        })
        .collect()
}

/// CSV 字段转义。
///
/// 规则：含逗号、引号、换行时整体加引号，内部引号翻倍。
/// 这是 RFC 4180 的做法，Excel 与 LibreOffice 都认。
fn esc(s: &str) -> String {
    // 单元格引号不能阻止电子表格执行公式，须先把危险前缀转成文本。
    let protected;
    let value = if s.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        protected = format!("'{s}");
        protected.as_str()
    } else {
        s
    };
    if value.contains(',') || value.contains('"') || value.contains('\n') || value.contains('\r') {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_string()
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

pub fn build_csv(profiles: &[ModProfile], notes: &OverrideNotes) -> String {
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
    notes: &OverrideNotes,
) -> Result<String, ExportError> {
    // JSON 里把备注单独放一层 `overrides`，不塞进 profiles：
    // profiles 是扫描产物的原样快照，备注是用户配置。混在一起的话，
    // 把这份 JSON 当成「扫描结果」重新读回去时字段语义就变了。
    let overrides: serde_json::Map<String, serde_json::Value> = profiles
        .iter()
        .filter(|p| !p.mod_id.is_empty() && !note_of(p, notes).is_empty())
        .map(|p| {
            (
                p.mod_id.clone(),
                serde_json::json!({
                    "requirement": p.verdict.requirement,
                    "note": note_of(p, notes),
                }),
            )
        })
        .collect();

    let payload = serde_json::json!({
        "summary": summary,
        "profiles": profiles,
        "overrides": overrides,
    });
    Ok(serde_json::to_string_pretty(&payload)?)
}

pub fn build_summary(
    profiles: &[ModProfile],
    summary: &ScanSummary,
    notes: &OverrideNotes,
) -> String {
    let mut out = String::new();
    out.push_str("MC服务器工具 — 分类结果\n");
    out.push_str("==========================\n\n");

    out.push_str(&format!("总数：{}\n", summary.total));
    out.push_str(&format!("两端都需要：{}\n", summary.both_sides));
    out.push_str(&format!("仅客户端：{}\n", summary.display_only));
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
            out.push_str(&format!("  - {}", p.file_name));
            if !p.display_name.is_empty() && p.display_name != p.file_name {
                out.push_str(&format!("　({})", p.display_name));
            }
            out.push('\n');
            out.push_str(&format!("    {}\n", primary_reason(p)));

            // 改判备注单独一行：它是人写的依据，比程序找的理由更该被看到。
            // 摘要 TXT 的用途是「贴到群里给人看」，备注正是最值得贴的部分。
            let note = note_of(p, notes);
            if !note.is_empty() {
                out.push_str(&format!("    备注：{note}\n"));
            }
        }
        out.push('\n');
    }

    out
}

/// HTML 转义。
fn h(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub fn build_html(profiles: &[ModProfile], summary: &ScanSummary, notes: &OverrideNotes) -> String {
    let mut rows = String::new();

    for p in profiles {
        let (cls, name) = match p.verdict.requirement {
            SideRequirement::BothSides => ("keep", "两端都需要"),
            SideRequirement::DisplayOnly => ("drop", "仅客户端"),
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
            file = h(&p.file_name),
            name = h(if p.display_name.is_empty() {
                &p.mod_id
            } else {
                &p.display_name
            }),
            label = name,
            flag = flag,
            loader = p.loader.label(),
            reason = h(&primary_reason(p)),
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
  --keep: #34d399; --drop: #60a5fa; --unsure: #fbbf24;
}}
@media (prefers-color-scheme: light) {{
  :root {{
    --bg: #f7f7fa; --surface: #fff; --line: #e3e3ec;
    --ink: #1a1a24; --muted: #5c5c72; --faint: #9393a8;
    --keep: #059669; --drop: #2563eb; --unsure: #b45309;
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
.cards {{ display: grid; grid-template-columns: repeat(4, 1fr); gap: 12px; margin-bottom: 24px; }}
.card {{ background: var(--surface); border: 1px solid var(--line); border-radius: 12px; padding: 14px 16px; }}
.card .k {{ font-size: 12px; color: var(--muted); }}
.card .v {{ font-size: 26px; font-weight: 600; font-variant-numeric: tabular-nums; margin-top: 2px; }}
.card.keep .v {{ color: var(--keep); }}
.card.drop .v {{ color: var(--drop); }}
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
        unsure = summary.unresolved,
        rows = rows,
    )
}

pub fn build_markdown(
    profiles: &[ModProfile],
    summary: &ScanSummary,
    notes: &OverrideNotes,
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
    out.push_str(&format!("| 待确认 | {} |\n\n", summary.unresolved));

    for req in [
        SideRequirement::BothSides,
        SideRequirement::DisplayOnly,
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
            out.push_str(&format!("- `{}`{}{}\n", p.file_name, mark, {
                if p.display_name.is_empty() || p.display_name == p.file_name {
                    String::new()
                } else {
                    format!("　{}", p.display_name)
                }
            }));
            out.push_str(&format!("  - {}\n", primary_reason(p)));

            // 改判备注作为依据的子项：Markdown 的缩进层级比再加一列更耐读，
            // 而且贴到论坛 / GitHub 时不会因为多一列而错行。
            let note = note_of(p, notes);
            if !note.is_empty() {
                out.push_str(&format!("    - ✎ 备注：{note}\n"));
            }
        }
        out.push('\n');
    }

    out.push_str("---\n\n");
    out.push_str("标记说明：⚠ 来源之间存在分歧，✎ 经过手动改判。\n");

    out
}

/// 导出时的默认文件名时间戳。
pub fn timestamp_for_filename() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};

    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());

    // 转成本地时间需要时区信息，标准库给不了。这里用 UTC 加 8 小时
    // 近似出北京时间——只用于文件名，差一小时无伤大雅。
    let local = secs + 8 * 3600;
    let days = local / 86_400;
    let rem = local % 86_400;

    let (y, mo, d) = civil_from_days(days as i64);
    let h = rem / 3600;
    let mi = (rem % 3600) / 60;
    let s = rem % 60;

    format!("{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}")
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = if m <= 2 { y + 1 } else { y };
    (y, m, d)
}

#[derive(Debug, thiserror::Error)]
pub enum ExportError {
    #[error("没有选择任何导出格式")]
    NoFormat,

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
        OverrideNotes::new()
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
        let csv = build_csv(&profiles, &empty_notes());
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
        let mut notes = OverrideNotes::new();
        notes.insert("demo".into(), "@SUM(A1)".into());
        let csv = build_csv(&[p], &notes);
        assert!(csv.contains(",'=1+1,"));
        assert!(csv.lines().nth(1).unwrap().starts_with("'+demo.jar,"));
        assert!(csv.contains(",'@SUM(A1),"));
        assert!(!csv.contains(",=1+1,"));
    }

    #[test]
    fn json_可被解析回来() {
        let (profiles, summary) = sample();
        let json = build_json(&profiles, &summary, &empty_notes()).unwrap();
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();

        assert_eq!(v["summary"]["total"], 3);
        assert_eq!(v["profiles"].as_array().unwrap().len(), 3);
    }

    #[test]
    fn 摘要按三类分组() {
        let (profiles, summary) = sample();
        let text = build_summary(&profiles, &summary, &empty_notes());

        assert!(text.contains("两端都需要"));
        assert!(text.contains("仅客户端"));
        assert!(text.contains("待确认"));
        assert!(text.contains("jei.jar"));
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
        let html = build_html(&profiles, &summary, &empty_notes());

        assert!(html.starts_with("<!doctype html>"));
        assert!(html.contains("</html>"));
        assert!(html.contains("jei.jar"));
        assert!(html.contains("prefers-color-scheme"), "应跟随系统深浅色");
    }

    #[test]
    fn html_恶意文件名被转义() {
        let mut p = profile("x", SideRequirement::BothSides);
        p.file_name = "<img src=x onerror=alert(1)>.jar".into();

        let html = build_html(&[p], &ScanSummary::default(), &empty_notes());
        assert!(
            !html.contains("<img src=x"),
            "文件名里的 HTML 必须被转义，否则导出文件打开会执行脚本"
        );
    }

    #[test]
    fn markdown_含分组与表格() {
        let (profiles, summary) = sample();
        let md = build_markdown(&profiles, &summary, &empty_notes());

        assert!(md.starts_with("# MC服务器工具 — 分类结果"));
        assert!(md.contains("| 分类 | 数量 |"));
        assert!(md.contains("## 两端都需要"));
        assert!(md.contains("`jei.jar`"));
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
            &empty_notes(),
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
            &empty_notes(),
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
            &empty_notes(),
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
            &empty_notes(),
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
    fn 手动改判有标记() {
        let mut p = profile("jei", SideRequirement::BothSides);
        p.overridden = true;

        let md = build_markdown(
            std::slice::from_ref(&p),
            // 这里必须也是借用：`&[p]` 会把 `p` move 走，而上一个参数还借着它。
            // `tally` 只读，用 `from_ref` 语义也更准。
            &ScanSummary::tally(std::slice::from_ref(&p), 0),
            &empty_notes(),
        );
        assert!(md.contains('✎'), "改判过的应能看出来");

        let csv = build_csv(&[], &empty_notes());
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

        let mut notes = OverrideNotes::new();
        notes.insert(
            "jei".to_string(),
            "作者说服务端必须装，实测缺了会崩".to_string(),
        );

        // CSV：有独立一列，且内容是原文
        let csv = build_csv(std::slice::from_ref(&p), &notes);
        assert!(csv.contains("改判备注"), "CSV 表头应有「改判备注」列");
        assert!(
            csv.contains("作者说服务端必须装"),
            "CSV 应写出备注原文，实际：{csv}"
        );

        // Markdown：作为依据的子项出现
        let md = build_markdown(
            std::slice::from_ref(&p),
            &ScanSummary::tally(std::slice::from_ref(&p), 0),
            &notes,
        );
        assert!(
            md.contains("作者说服务端必须装"),
            "Markdown 应写出备注原文，实际：{md}"
        );

        // 摘要 TXT：单独一行「备注：」
        let txt = build_summary(
            std::slice::from_ref(&p),
            &ScanSummary::tally(std::slice::from_ref(&p), 0),
            &notes,
        );
        assert!(
            txt.contains("备注：作者说服务端必须装"),
            "摘要应写出备注，实际：{txt}"
        );
    }

    /// 没有备注时不该产生空行/空段。
    ///
    /// 反面同样重要：若每条模组后面都跟一个空的「备注：」，
    /// 报告会被上百行噪声撑开，真正的备注反而找不到。
    #[test]
    fn 没有备注时不产生空备注行() {
        let p = profile("sodium", SideRequirement::DisplayOnly);

        let csv = build_csv(std::slice::from_ref(&p), &empty_notes());
        // 表头有列名是正常的；数据行里不该出现「备注」二字
        let data_line = csv.lines().nth(1).unwrap_or("");
        assert!(
            !data_line.contains("备注"),
            "没有备注时数据行不该出现「备注」，实际：{data_line}"
        );

        let md = build_markdown(
            std::slice::from_ref(&p),
            &ScanSummary::tally(std::slice::from_ref(&p), 0),
            &empty_notes(),
        );
        assert!(!md.contains("备注："), "没有备注时不该输出备注段");
    }

    #[test]
    fn 损坏文件在报告里说明原因() {
        let mut p = profile("broken", SideRequirement::Unresolved);
        p.readable = false;
        p.read_error = Some("zip 结构损坏".into());
        p.verdict.supporting.clear();

        let csv = build_csv(&[p], &empty_notes());
        assert!(csv.contains("zip 结构损坏"));
    }
}
