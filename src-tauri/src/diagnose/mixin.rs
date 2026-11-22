//! 失败后的只读 Mixin 候选定位，不参与扫描与侧别裁决。

use std::io::Read;
use std::path::Path;

const MAX_DIRECTORY_ENTRIES: usize = 4096;
const MAX_JARS: usize = 2048;
const MAX_SCAN_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_CONFIG_BYTES: u64 = 256 * 1024;
const MAX_TOTAL_CONFIG_BYTES: u64 = 16 * 1024 * 1024;
const MAX_CONFIGS_PER_JAR: usize = 128;
const MAX_CANDIDATES: usize = 32;
const MAX_WARNINGS: usize = 20;
const MAX_LOG_CHARS: usize = 512 * 1024;
const MAX_TOKENS: usize = 8192;

/// 只说明日志中的名称与归档内容对应，不是模组侧别或责任结论。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum MixinMatchKind {
    ConfigurationName,
    MixinClass,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct MixinCandidate {
    pub file_name: String,
    pub config_path: String,
    pub match_kind: MixinMatchKind,
    pub matched: String,
    pub rationale: String,
}

#[derive(Default)]
pub(super) struct LocateReport {
    pub candidates: Vec<MixinCandidate>,
    pub warnings: Vec<String>,
}

impl LocateReport {
    fn warn(&mut self, warning: String) {
        if self.warnings.len() < MAX_WARNINGS {
            self.warnings.push(warning);
        }
    }
}

pub(super) fn locate(log_text: &str, mods_dir: &Path) -> LocateReport {
    let mut report = LocateReport::default();
    let Ok(metadata) = std::fs::symlink_metadata(mods_dir) else {
        report.warn("无法读取输出模组目录，未补充 Mixin 候选。".into());
        return report;
    };
    if !metadata.file_type().is_dir() {
        report.warn("输出模组目录不是普通目录，未补充 Mixin 候选。".into());
        return report;
    }
    let Ok(entries) = std::fs::read_dir(mods_dir) else {
        report.warn("输出模组目录无法枚举，未补充 Mixin 候选。".into());
        return report;
    };
    let bounded_log: String = log_text.chars().take(MAX_LOG_CHARS).collect();
    if bounded_log.len() < log_text.len() {
        report.warn("候选定位只分析有界日志片段，结果可能不完整。".into());
    }
    let tokens: std::collections::HashSet<String> = bounded_log
        .split(|ch: char| {
            !(ch.is_ascii_alphanumeric() || matches!(ch, '_' | '$' | '.' | '/' | '-' | '\\'))
        })
        .filter(|token| !token.is_empty() && token.len() <= 512)
        .take(MAX_TOKENS)
        .map(|token| token.trim_matches('.').replace('\\', "/"))
        .collect();
    let mut jars = Vec::new();
    for (index, entry) in entries.enumerate() {
        if index >= MAX_DIRECTORY_ENTRIES {
            report.warn("输出目录条目过多，Mixin 候选定位已限量。".into());
            break;
        }
        let Ok(entry) = entry else { continue };
        let path = entry.path();
        if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("jar"))
        {
            jars.push(path);
        }
    }
    jars.sort();
    let mut compressed_bytes = 0_u64;
    let mut config_bytes = 0_u64;
    for (index, path) in jars.iter().enumerate() {
        if index >= MAX_JARS || report.candidates.len() >= MAX_CANDIDATES {
            report.warn("Mixin 候选定位达到数量上限，结果可能不完整。".into());
            break;
        }
        let Ok(metadata) = std::fs::symlink_metadata(path) else {
            continue;
        };
        if !metadata.file_type().is_file() {
            continue;
        }
        compressed_bytes = compressed_bytes.saturating_add(metadata.len());
        if compressed_bytes > MAX_SCAN_BYTES {
            report.warn("Mixin 候选定位达到归档读取总量上限，结果可能不完整。".into());
            break;
        }
        inspect_jar(path, &tokens, &mut config_bytes, &mut report);
        if config_bytes >= MAX_TOTAL_CONFIG_BYTES {
            report.warn("Mixin 配置读取达到总量上限，结果可能不完整。".into());
            break;
        }
    }
    report
}

fn inspect_jar(
    path: &Path,
    tokens: &std::collections::HashSet<String>,
    total_bytes: &mut u64,
    report: &mut LocateReport,
) {
    let file_name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let Ok(file) = std::fs::File::open(path) else {
        return;
    };
    let mut archive = match triage_archive::open_limited_archive(file) {
        Ok(archive) => archive,
        Err(error) => {
            report.warn(format!("{file_name} 无法受控读取，未定位其 Mixin：{error}"));
            return;
        }
    };
    let mut configs = 0;
    for index in 0..archive.len() {
        if configs >= MAX_CONFIGS_PER_JAR
            || *total_bytes >= MAX_TOTAL_CONFIG_BYTES
            || report.candidates.len() >= MAX_CANDIDATES
        {
            report.warn(format!(
                "{file_name} 的 Mixin 定位达到限制，结果可能不完整。"
            ));
            break;
        }
        let Ok(mut entry) = archive.by_index(index) else {
            continue;
        };
        let Ok(name) = entry.name().map(std::borrow::Cow::into_owned) else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        if !Path::new(&name)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
            || !(lower.contains("mixin") || tokens.contains(&name))
        {
            continue;
        }
        configs += 1;
        if entry.size() > MAX_CONFIG_BYTES {
            report.warn(format!("{file_name} 的配置 {name} 超过读取上限，已跳过。"));
            continue;
        }
        let remaining = MAX_TOTAL_CONFIG_BYTES.saturating_sub(*total_bytes);
        let limit = MAX_CONFIG_BYTES.min(remaining);
        let mut bytes = Vec::new();
        if entry
            .by_ref()
            .take(limit + 1)
            .read_to_end(&mut bytes)
            .is_err()
        {
            report.warn(format!("{file_name} 的配置 {name} 无法完整读取，已跳过。"));
            continue;
        }
        *total_bytes = total_bytes.saturating_add(bytes.len() as u64);
        if bytes.len() as u64 > limit {
            continue;
        }
        let Ok(config) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            continue;
        };
        let Some((match_kind, matched)) = match_config(&config, &name, tokens) else {
            continue;
        };
        report.candidates.push(MixinCandidate {
            file_name: file_name.clone(), config_path: name, match_kind, matched,
            rationale: "日志点名与此归档中的 Mixin 配置或类名一致；仅供人工定位，不代表整个模组仅适用于客户端，也不自动修改分类。".into(),
        });
    }
}

fn match_config(
    config: &serde_json::Value,
    name: &str,
    tokens: &std::collections::HashSet<String>,
) -> Option<(MixinMatchKind, String)> {
    let object = config.as_object()?;
    let has_lists = ["mixins", "client", "server"]
        .iter()
        .any(|key| object.get(*key).is_some_and(serde_json::Value::is_array));
    if !has_lists {
        return None;
    }
    let base_name = name.rsplit('/').next().unwrap_or(name);
    if tokens.contains(name) || tokens.contains(base_name) {
        return Some((MixinMatchKind::ConfigurationName, name.to_owned()));
    }
    let package = object
        .get("package")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    if package.is_empty() {
        return None;
    }
    for key in ["mixins", "client", "server"] {
        let Some(classes) = object.get(key).and_then(serde_json::Value::as_array) else {
            continue;
        };
        for class in classes.iter().filter_map(serde_json::Value::as_str) {
            let qualified = format!("{package}.{class}");
            if tokens.contains(&qualified) || tokens.contains(&qualified.replace('.', "/")) {
                return Some((MixinMatchKind::MixinClass, qualified));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn fixture(name: &str) -> std::path::PathBuf {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "modtriage_mixin_{}_{}_{name}",
            std::process::id(),
            SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn jar(dir: &Path, name: &str, config_name: &str, text: &[u8]) {
        let file = std::fs::File::create(dir.join(name)).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        zip.start_file(config_name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(text).unwrap();
        zip.finish().unwrap();
    }

    #[test]
    fn 配置必须被日志点名且不能按客户端列表自动认责() {
        let dir = fixture("config");
        jar(
            &dir,
            "示例.jar",
            "sample.mixins.json",
            br#"{"package":"example.mixin","client":["ScreenMixin"]}"#,
        );
        assert_eq!(
            locate("NoClassDefFoundError: net/minecraft/client/Minecraft", &dir)
                .candidates
                .len(),
            0
        );
        let report = locate("Mixin apply failed sample.mixins.json", &dir);
        assert_eq!(report.candidates.len(), 1);
        assert_eq!(
            report.candidates[0].match_kind,
            MixinMatchKind::ConfigurationName
        );
        assert!(report.candidates[0].rationale.contains("不自动修改分类"));
        assert!(dir.join("示例.jar").is_file());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn 完整类名匹配而子串和未声明类不匹配() {
        let dir = fixture("class");
        jar(
            &dir,
            "example.jar",
            "nested/example.mixins.json",
            br#"{"package":"example.mixin","mixins":["CommonMixin"],"client":["ScreenMixin"]}"#,
        );
        assert_eq!(
            locate("example.mixin.ScreenMixin", &dir).candidates.len(),
            1
        );
        assert_eq!(
            locate("example/mixin/ScreenMixin", &dir).candidates.len(),
            1
        );
        for log in [
            "notexample.mixin.ScreenMixin",
            "example.mixin.ScreenMixinExtra",
            "example.mixin.OtherMixin",
        ] {
            assert_eq!(locate(log, &dir).candidates.len(), 0, "{log}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn 损坏和超限归档不影响其余候选且保留警告() {
        let dir = fixture("limits");
        std::fs::write(dir.join("bad.jar"), b"broken").unwrap();
        jar(
            &dir,
            "big.jar",
            "big.mixins.json",
            &vec![b' '; usize::try_from(MAX_CONFIG_BYTES).unwrap() + 1],
        );
        jar(&dir, "good.jar", "good.mixins.json", br#"{"client":[]}"#);
        let report = locate("bad.mixins.json big.mixins.json good.mixins.json", &dir);
        assert_eq!(report.candidates.len(), 1);
        assert_eq!(report.candidates[0].file_name, "good.jar");
        assert_eq!(report.warnings.len(), 2);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn 未就绪才读取目录且普通失败无mixin线索不枚举目录() {
        let missing = std::path::Path::new("不存在的诊断模组目录");
        assert!(
            super::super::diagnose_with_mods("Mixin failed sample.mixins.json", true, missing)
                .is_none()
        );
        let diagnosis =
            super::super::diagnose_with_mods("Missing mod: examplelib", false, missing).unwrap();
        assert_eq!(diagnosis.warnings.len(), 0);
        assert_eq!(diagnosis.mixin_candidates.len(), 0);
    }
}
