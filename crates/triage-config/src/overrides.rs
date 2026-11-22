//! 人工改判的作用域、兼容读取与精确匹配。

use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};

use serde::{Deserialize, Serialize};
use triage_core::{Loader, SideRequirement};

/// 新建改判默认限定在当前版本与加载器，历史无字段记录单独迁移为全版本。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OverrideScope {
    File,
    #[default]
    VersionLoader,
    All,
}

fn legacy_scope() -> OverrideScope {
    OverrideScope::All
}

/// 一条人工改判；非本作用域使用的上下文不影响记录身份。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OverrideEntry {
    #[serde(default)]
    pub mod_id: String,
    pub requirement: SideRequirement,
    #[serde(default = "legacy_scope")]
    pub scope: OverrideScope,
    #[serde(default)]
    pub mod_version: Option<String>,
    #[serde(default)]
    pub loader: Option<Loader>,
    /// 文件内容的完整 SHA-256，不接受时间戳或局部指纹。
    #[serde(default)]
    pub file_sha256: Option<String>,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub last_used_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OverrideScopeError {
    #[error("模组 ID 不能为空，请重新扫描后再改判。")]
    EmptyModId,
    #[error("当前模组缺少明确版本，不能保存版本与加载器作用域；请补齐信息或明确选择全部版本。")]
    MissingVersion,
    #[error("当前模组缺少明确加载器，不能保存版本与加载器作用域；请重新扫描或明确选择全部版本。")]
    MissingLoader,
    #[error("文件作用域需要完整 SHA-256 内容摘要，请重新扫描后再改判。")]
    InvalidFileHash,
}

impl OverrideEntry {
    /// 检查作用域所需的真实上下文，不把信息不足降级成全版本记录。
    pub fn validate_scope(&self) -> Result<(), OverrideScopeError> {
        if self.mod_id.trim().is_empty() {
            return Err(OverrideScopeError::EmptyModId);
        }
        match self.scope {
            OverrideScope::All => Ok(()),
            OverrideScope::VersionLoader => {
                if self
                    .mod_version
                    .as_deref()
                    .is_none_or(|value| value.trim().is_empty())
                {
                    return Err(OverrideScopeError::MissingVersion);
                }
                if self.loader.is_none_or(|value| value == Loader::Unknown) {
                    return Err(OverrideScopeError::MissingLoader);
                }
                Ok(())
            }
            OverrideScope::File => {
                if self
                    .file_sha256
                    .as_deref()
                    .is_none_or(|value| !valid_sha256(value))
                {
                    return Err(OverrideScopeError::InvalidFileHash);
                }
                Ok(())
            }
        }
    }

    /// 记录标识不使用分隔符拼接，避免 ID、版本包含分隔符时碰撞。
    pub fn record_key(&self) -> String {
        match self.scope {
            OverrideScope::All => serde_json::json!([self.mod_id, "all"]).to_string(),
            OverrideScope::VersionLoader => {
                serde_json::json!([self.mod_id, "version-loader", self.mod_version, self.loader])
                    .to_string()
            }
            OverrideScope::File => serde_json::json!([
                self.mod_id,
                "file",
                self.file_sha256
                    .as_ref()
                    .map(|value| value.to_ascii_lowercase())
            ])
            .to_string(),
        }
    }
}

fn valid_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// 对外始终序列化成数组，同 ID 的不同作用域记录互不覆盖。
#[derive(Debug, Clone, Default, Serialize)]
#[serde(into = "Vec<OverrideEntry>")]
pub struct OverrideTable {
    entries: BTreeMap<String, OverrideEntry>,
}

impl<'de> Deserialize<'de> for OverrideTable {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Shape {
            List(Vec<OverrideEntry>),
            Map(BTreeMap<String, OverrideEntry>),
        }
        let list = match Shape::deserialize(deserializer)? {
            Shape::List(list) => list,
            Shape::Map(map) => map
                .into_iter()
                .map(|(key, mut entry)| {
                    if entry.mod_id.is_empty() {
                        entry.mod_id = key;
                    }
                    entry
                })
                .collect(),
        };
        let mut table = Self::default();
        for entry in list {
            entry.validate_scope().map_err(serde::de::Error::custom)?;
            table.entries.insert(entry.record_key(), entry);
        }
        Ok(table)
    }
}

impl From<OverrideTable> for Vec<OverrideEntry> {
    fn from(table: OverrideTable) -> Self {
        table.entries.into_values().collect()
    }
}

impl From<Vec<OverrideEntry>> for OverrideTable {
    fn from(list: Vec<OverrideEntry>) -> Self {
        let mut table = Self::default();
        for entry in list {
            table.entries.insert(entry.record_key(), entry);
        }
        table
    }
}

impl OverrideTable {
    /// 兼容原调用；新建入口须先调用 validate_scope，不完整记录绝不会参与 resolve。
    pub fn insert(&mut self, mut entry: OverrideEntry) {
        if entry.created_at.is_empty() {
            entry.created_at = crate::now_iso8601();
        }
        if let Some(hash) = entry.file_sha256.as_mut() {
            hash.make_ascii_lowercase();
        }
        self.entries.insert(entry.record_key(), entry);
    }

    /// 只保留同一精确记录的备注及时间，不从其他作用域借用依据。
    pub fn upsert_keeping_note(&mut self, mut next: OverrideEntry) -> OverrideEntry {
        let key = next.record_key();
        if let Some(old) = self.entries.get(&key) {
            if next.note.is_empty() && !old.note.is_empty() {
                next.note.clone_from(&old.note);
            }
            if next.created_at.is_empty() {
                next.created_at.clone_from(&old.created_at);
            }
            if next.last_used_at.is_none() {
                next.last_used_at.clone_from(&old.last_used_at);
            }
        }
        self.insert(next.clone());
        self.entries.get(&key).cloned().unwrap_or(next)
    }

    /// 精确文件优先，其次版本与加载器，最后才考虑显式全版本记录。
    pub fn resolve(
        &self,
        mod_id: &str,
        mod_version: &str,
        loader: Loader,
        file_sha256: Option<&str>,
    ) -> Option<&OverrideEntry> {
        let file = file_sha256
            .filter(|hash| valid_sha256(hash))
            .and_then(|hash| {
                let key =
                    serde_json::json!([mod_id, "file", hash.to_ascii_lowercase()]).to_string();
                self.entries.get(&key)
            });
        if let Some(entry) = file.filter(|entry| entry.validate_scope().is_ok()) {
            return Some(entry);
        }
        if !mod_version.trim().is_empty() && loader != Loader::Unknown {
            let key =
                serde_json::json!([mod_id, "version-loader", mod_version, loader]).to_string();
            if let Some(entry) = self
                .entries
                .get(&key)
                .filter(|entry| entry.validate_scope().is_ok())
            {
                return Some(entry);
            }
        }
        self.get(mod_id)
    }

    /// 无上下文的旧接口仅返回全版本记录，不会把某版本记录宽化到全部版本。
    pub fn get(&self, mod_id: &str) -> Option<&OverrideEntry> {
        self.entries
            .get(&serde_json::json!([mod_id, "all"]).to_string())
    }

    pub fn get_record(&self, record_key: &str) -> Option<&OverrideEntry> {
        self.entries.get(record_key)
    }

    pub fn remove_record(&mut self, record_key: &str) -> bool {
        self.entries.remove(record_key).is_some()
    }

    /// 旧接口保留按 ID 全部撤销的含义；设置页删除单行使用 remove_record。
    pub fn remove(&mut self, mod_id: &str) -> bool {
        let before = self.entries.len();
        self.entries.retain(|_, entry| entry.mod_id != mod_id);
        self.entries.len() != before
    }

    /// 旧调用没有作用域上下文，只触碰全版本记录。
    pub fn touch_used(&mut self, used: &HashSet<&str>, now: &str, touched: &AtomicUsize) {
        for entry in self.entries.values_mut() {
            if entry.scope == OverrideScope::All && used.contains(entry.mod_id.as_str()) {
                entry.last_used_at = Some(now.to_string());
                touched.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    pub fn touch_records(&mut self, used: &HashSet<&str>, now: &str, touched: &AtomicUsize) {
        for (key, entry) in &mut self.entries {
            if used.contains(key.as_str()) {
                entry.last_used_at = Some(now.to_string());
                touched.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn list(&self) -> Vec<&OverrideEntry> {
        let mut all: Vec<_> = self.entries.values().collect();
        all.sort_by(|left, right| right.created_at.cmp(&left.created_at));
        all
    }
}
