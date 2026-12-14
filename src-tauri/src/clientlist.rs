//! 内置客户端名单：仅内置条目精确命中模组 ID 或 `provides` 别名可参与裁决。
//! 文件名、显示名、子串命中与个人学习只作提示，标记为例外的条目不参与匹配。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// 名单文件名，放在数据目录下。
pub const LIST_FILE_NAME: &str = "client-mods.json";

const VERIFIED_CLIENT_FILES: &[(&str, &str, &str)] = &[(
    "toadlib",
    "117fb312b170b5b38f1cd24ca51630737a9846412d3d14e69c2381b7c68b22dd",
    "该 NeoForge 文件在专用服务端构造 ToadLib 时加载客户端配置类，导致启动失败",
)];

/// 一条名单条目。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// 用于匹配的关键词。**小写**，匹配时按子串比较
    pub key: String,
    /// 这条从哪里来：`builtin` / `learned` / `manual`
    #[serde(default = "default_source")]
    pub source: String,
    /// 人读的说明，出现在证据里
    #[serde(default)]
    pub note: String,
    /// 反向例外：为 true 时这条**永不命中**
    ///
    /// 用户标了它，说明这个模组被误伤过。保留条目而不是删掉，
    /// 是为了让它下次更新名单时不会被重新加回来。
    #[serde(default)]
    pub excepted: bool,
}

fn default_source() -> String {
    "builtin".to_string()
}

/// 名单本体。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ClientModList {
    /// 名单格式版本
    #[serde(default = "default_version")]
    pub version: u32,
    /// 是否启用。用户可关
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    /// 条目
    #[serde(default)]
    pub entries: Vec<Entry>,
}

fn default_version() -> u32 {
    1
}

fn default_enabled() -> bool {
    true
}

/// 一次命中的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    /// 命中的关键词
    pub key: String,
    /// 命中方式：`file-name` / `mod-id` / `provides` / `display-name`
    pub via: String,
    /// 内置表中的键与归档身份精确匹配。
    pub exact_builtin_identity: bool,
    /// 人读的理由
    pub rationale: String,
}

impl Hit {
    fn new(entry: &Entry, via: &str, exact_builtin_identity: bool) -> Self {
        let label = match entry.source.as_str() {
            "builtin" => "内置名单",
            "learned" => "个人学习名单",
            _ => "个性化名单",
        };
        let mut rationale = format!("命中{label}（按 {via} 匹配「{}」）", entry.key);
        if !entry.note.trim().is_empty() {
            use std::fmt::Write as _;
            let _ = write!(rationale, "：{}", entry.note);
        }
        Self {
            key: entry.key.clone(),
            via: via.into(),
            exact_builtin_identity,
            rationale,
        }
    }
}

pub(crate) struct EffectiveClientList {
    pub list: ClientModList,
    pub source: &'static str,
    pub warning: Option<String>,
}

impl ClientModList {
    pub(crate) fn verified_client_file(
        &self,
        profile: &triage_core::ModProfile,
    ) -> Option<&'static str> {
        if !self.enabled
            || !profile.readable
            || !profile.descriptor_read
            || !profile.warnings.is_empty()
            || profile.loader != triage_core::Loader::NeoForge
            || profile.nested_jars != 0
            || !profile.bundled_mods.is_empty()
            || self.entries.iter().any(|entry| {
                entry.excepted && entry.key.trim().eq_ignore_ascii_case(&profile.mod_id)
            })
        {
            return None;
        }
        let digest = profile.file_sha256.as_deref()?;
        VERIFIED_CLIENT_FILES
            .iter()
            .find_map(|(id, expected, reason)| {
                (profile.mod_id == *id && digest.eq_ignore_ascii_case(expected)).then_some(*reason)
            })
    }

    fn load(data_dir: &Path) -> std::io::Result<Option<Self>> {
        let bytes = match std::fs::read(data_dir.join(LIST_FILE_NAME)) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))
    }

    pub(crate) fn load_effective(data_dir: &Path) -> EffectiveClientList {
        let (list, source, warning) = match Self::load(data_dir) {
            Ok(Some(list)) => (list, "custom", None),
            Ok(None) => (Self::builtin(), "builtin", None),
            Err(error) => (
                Self::builtin(),
                "builtin",
                Some(format!(
                    "个性化客户端名单不可用，当前使用内置名单。原文件保留：{error}。请修复原文件或确认恢复内置名单。"
                )),
            ),
        };
        EffectiveClientList {
            list,
            source,
            warning,
        }
    }

    pub(crate) fn load_for_update(data_dir: &Path) -> std::io::Result<Self> {
        Ok(Self::load(data_dir)?.unwrap_or_else(Self::builtin))
    }

    /// 显式恢复前备份损坏的内容；无权读取时不覆盖原件。
    pub(crate) fn reset_to_builtin(data_dir: &Path) -> std::io::Result<()> {
        if let Err(error) = Self::load(data_dir) {
            if error.kind() != std::io::ErrorKind::InvalidData {
                return Err(error);
            }
            let path = data_dir.join(LIST_FILE_NAME);
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            let backup = data_dir.join(format!(
                "{LIST_FILE_NAME}.corrupt-{stamp}-{}",
                std::process::id()
            ));
            let mut source = std::fs::File::open(path)?;
            let mut target = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(backup)?;
            std::io::copy(&mut source, &mut target)?;
            target.sync_all()?;
        }
        Self::builtin().save(data_dir).map(|_| ())
    }

    /// 落盘。
    pub fn save(&self, data_dir: &Path) -> std::io::Result<PathBuf> {
        std::fs::create_dir_all(data_dir)?;
        let path = data_dir.join(LIST_FILE_NAME);
        let text = serde_json::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        let mut staged = crate::path_safety::StagedFile::create(&path, ".writing")?;
        staged.write_all(text.as_bytes())?;
        staged.publish(&path, crate::path_safety::PublishMode::Replace)?;
        Ok(path)
    }

    #[cfg(test)]
    fn empty() -> Self {
        Self {
            version: default_version(),
            enabled: true,
            entries: Vec::new(),
        }
    }

    /// 匹配一个模组。
    ///
    /// 先找内置键的归档身份精确命中，再按模组 ID、别名、文件名、显示名找提示。
    ///
    /// `excepted` 的条目永不命中——这是误伤的出口。
    pub fn match_mod(
        &self,
        mod_id: &str,
        provides: &[String],
        display_name: &str,
        file_name: &str,
    ) -> Option<Hit> {
        if !self.enabled
            || self.entries.is_empty()
            || (!mod_id.trim().is_empty()
                && self.entries.iter().any(|entry| {
                    entry.excepted && entry.key.trim().eq_ignore_ascii_case(mod_id.trim())
                }))
        {
            return None;
        }

        for (via, identity) in std::iter::once(("mod-id", mod_id))
            .chain(provides.iter().map(|alias| ("provides", alias.as_str())))
        {
            if let Some(entry) = self.entries.iter().find(|entry| {
                !entry.excepted
                    && entry.source == "builtin"
                    && entry.key.trim().eq_ignore_ascii_case(identity.trim())
                    && BUILTIN_ENTRIES
                        .iter()
                        .any(|(key, _)| key.eq_ignore_ascii_case(entry.key.trim()))
            }) {
                return Some(Hit::new(entry, via, true));
            }
        }

        // 候选顺序只用于决定展示哪一条提示。
        let mut candidates: Vec<(&str, String)> = Vec::new();
        if !mod_id.trim().is_empty() {
            candidates.push(("mod-id", mod_id.trim().to_lowercase()));
        }
        for p in provides {
            if !p.trim().is_empty() {
                candidates.push(("provides", p.trim().to_lowercase()));
            }
        }
        if !file_name.trim().is_empty() {
            candidates.push(("file-name", file_name.trim().to_lowercase()));
        }
        if !display_name.trim().is_empty() {
            candidates.push(("display-name", display_name.trim().to_lowercase()));
        }

        // 每个条目的小写键只算一次，避免在 4 个候选 × 名单长度的内层循环里
        // 反复分配同一份字符串。
        let entry_keys: Vec<String> = self
            .entries
            .iter()
            .map(|entry| entry.key.trim().to_lowercase())
            .collect();
        for (via, haystack) in candidates {
            for (entry, key) in self.entries.iter().zip(&entry_keys) {
                if entry.excepted || entry.key.trim().is_empty() {
                    continue;
                }
                if !haystack.contains(key) {
                    continue;
                }
                return Some(Hit::new(entry, via, false));
            }
        }

        None
    }

    /// 学习一条：用户把这个模组改判成「仅客户端」时调用。
    ///
    /// 用 `mod_id` 而不是文件名作为 key：文件名带版本号，换个版本就失效；
    /// 模组 ID 是稳定的。
    ///
    /// 已存在同 key 的条目不重复添加，只把它从「例外」里移出来——
    /// 用户改判说明这条名单是**对的**，之前标的例外应当失效。
    pub fn learn(&mut self, mod_id: &str, display_name: &str) {
        let key = mod_id.trim().to_lowercase();
        if key.len() < 2 {
            return;
        }

        if let Some(existing) = self.entries.iter_mut().find(|e| e.key == key) {
            existing.excepted = false;
            if existing.source != "manual" {
                existing.source = "learned".into();
            }
            return;
        }

        self.entries.push(Entry {
            key,
            source: "learned".into(),
            note: if display_name.trim().is_empty() {
                "你手动改判过这个模组".into()
            } else {
                format!("你手动把「{}」改判成仅客户端", display_name.trim())
            },
            excepted: false,
        });
    }

    /// 标一条反向例外：这个模组被名单误伤过。
    ///
    /// 不存在就新建一条 `excepted = true` 的条目；存在就翻成例外。
    #[cfg(test)]
    pub fn except(&mut self, mod_id: &str) {
        let key = mod_id.trim().to_lowercase();
        if key.len() < 2 {
            return;
        }
        if let Some(existing) = self.entries.iter_mut().find(|e| e.key == key) {
            existing.excepted = true;
            return;
        }
        self.entries.push(Entry {
            key,
            source: "manual".into(),
            note: "这个模组被名单误伤过，已标为例外".into(),
            excepted: true,
        });
    }

    /// 统计：有效条目 / 例外条目。
    pub fn stats(&self) -> (usize, usize) {
        let active = self.entries.iter().filter(|e| !e.excepted).count();
        (active, self.entries.len() - active)
    }

    /// 内置名单：只收**公认只在客户端起作用**的模组。
    ///
    /// 只在归档身份精确命中时作为侧别证据。
    pub fn builtin() -> Self {
        Self {
            version: default_version(),
            enabled: true,
            entries: BUILTIN_ENTRIES
                .iter()
                .map(|(key, note)| Entry {
                    key: (*key).to_string(),
                    source: "builtin".into(),
                    note: (*note).to_string(),
                    excepted: false,
                })
                .collect(),
        }
    }

    /// 按关键词去重合并，只添加本名单没有的条目，不改动说明和例外。
    #[cfg(test)]
    pub fn merge_missing(&mut self, other: &ClientModList) -> usize {
        let mut existing: std::collections::BTreeSet<String> =
            self.entries.iter().map(|e| e.key.clone()).collect();
        let mut added = 0usize;
        for entry in &other.entries {
            if existing.contains(&entry.key) {
                continue;
            }
            existing.insert(entry.key.clone());
            self.entries.push(entry.clone());
            added += 1;
        }
        added
    }
}

const BUILTIN_ENTRIES: &[(&str, &str)] = &[
    ("sodium", "渲染优化，服务端无渲染"),
    ("iris", "光影，纯客户端"),
    ("optifine", "渲染优化，纯客户端"),
    ("embeddium", "渲染优化，纯客户端"),
    ("rubidium", "渲染优化，纯客户端"),
    ("oculus", "光影，纯客户端"),
    ("jei", "物品查看界面，服务端无界面"),
    ("rei", "配方查看界面，纯客户端"),
    ("emi", "配方查看界面，纯客户端"),
    ("wthit", "信息显示，纯客户端"),
    ("jade", "信息显示，纯客户端"),
    ("journeymap", "小地图，纯客户端"),
    ("xaeros", "小地图，纯客户端"),
    ("minimap", "小地图，纯客户端"),
    ("modmenu", "模组菜单，纯客户端"),
    ("cloth-config", "配置界面库，服务端通常不需要"),
    ("controlling", "按键绑定界面，纯客户端"),
    ("appleskin", "饥饿值显示，纯客户端"),
    ("betterf3", "调试界面，纯客户端"),
    ("zoomify", "缩放，纯客户端"),
    ("sodium-extra", "渲染附加，纯客户端"),
    ("entityculling", "渲染剔除，纯客户端"),
    ("no-telemetry", "关闭遥测，纯客户端"),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "modtriage_clientlist_{}_{}_{}",
            tag,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn 按文件名命中() {
        let list = ClientModList::builtin();
        let hit = list
            .match_mod("", &[], "", "sodium-fabric-0.5.8.jar")
            .expect("应当命中");
        assert_eq!(hit.via, "file-name");
        assert!(hit.rationale.contains("sodium"));
    }

    #[test]
    fn 按模组_id_命中且优先于文件名() {
        let list = ClientModList::builtin();
        let hit = list
            .match_mod("sodium", &[], "Sodium", "whatever.jar")
            .expect("应当命中");
        assert_eq!(hit.via, "mod-id", "模组 ID 比文件名准，应当优先");
    }

    #[test]
    fn 按_provides_别名命中() {
        let list = ClientModList::builtin();
        let hit = list
            .match_mod("some-lib", &["journeymap".into()], "", "")
            .expect("应当命中");
        assert_eq!(hit.via, "provides");
    }

    #[test]
    fn 按显示名命中() {
        let list = ClientModList::builtin();
        let hit = list.match_mod("", &[], "JourneyMap", "").expect("应当命中");
        assert_eq!(hit.via, "display-name");
    }

    #[test]
    fn 只有已知内置键的精确模组身份能升档() {
        let mut list = ClientModList::builtin();
        list.learn("learned", "已学习模组");
        list.entries.push(Entry {
            key: "custom".into(),
            source: "builtin".into(),
            note: String::new(),
            excepted: false,
        });
        for (id, aliases, name, file, expected) in [
            (" APPLESKIN ", vec![], "", "", true),
            ("learned", vec!["appleskin".into()], "", "", true),
            ("appleskin-addon", vec![], "", "", false),
            ("other", vec!["appleskin-addon".into()], "", "", false),
            ("other", vec![], "AppleSkin", "", false),
            ("other", vec![], "", "appleskin-neoforge.jar", false),
            ("learned", vec![], "", "", false),
            ("custom", vec![], "", "", false),
        ] {
            let hit = list
                .match_mod(id, &aliases, name, file)
                .expect("存在可展示的名单证据");
            assert_eq!(hit.exact_builtin_identity, expected, "{id} {name} {file}");
        }
        list.except("other");
        assert!(
            list.match_mod("other", &["appleskin".into()], "AppleSkin", "appleskin.jar")
                .is_none()
        );
        list.except("appleskin");
        assert!(
            list.match_mod("appleskin", &[], "AppleSkin", "appleskin.jar")
                .is_none()
        );
        list.learn("appleskin", "AppleSkin");
        assert!(
            !list
                .match_mod("appleskin", &[], "", "")
                .unwrap()
                .exact_builtin_identity
        );
    }

    #[test]
    fn 不认识的不命中() {
        let list = ClientModList::builtin();
        assert!(
            list.match_mod("create", &[], "Create", "create-1.20.1.jar")
                .is_none()
        );
    }

    #[test]
    fn 关闭后完全不命中() {
        let mut list = ClientModList::builtin();
        list.enabled = false;
        assert!(
            list.match_mod("sodium", &[], "", "").is_none(),
            "用户关掉名单后必须彻底不生效"
        );
    }

    #[test]
    fn 空名单不命中() {
        let list = ClientModList {
            version: 1,
            enabled: true,
            entries: vec![],
        };
        assert!(list.match_mod("sodium", &[], "", "").is_none());
    }

    #[test]
    fn 例外条目不命中() {
        let mut list = ClientModList::builtin();
        list.except("sodium");
        assert!(
            list.match_mod("sodium", &[], "", "sodium.jar").is_none(),
            "标了例外的模组必须永不命中，这是误伤的出口"
        );
    }

    #[test]
    fn 例外后学习能把它恢复() {
        let mut list = ClientModList::builtin();
        list.except("sodium");
        assert!(list.match_mod("sodium", &[], "", "").is_none());

        // 用户后来明确把它改判成仅客户端，说明名单是对的
        list.learn("sodium", "Sodium");
        assert!(
            list.match_mod("sodium", &[], "", "").is_some(),
            "改判应当让例外失效"
        );
    }

    #[test]
    fn 学习新条目能被后续命中() {
        let mut list = ClientModList::builtin();
        assert!(list.match_mod("my-hud", &[], "", "").is_none());

        list.learn("my-hud", "我的界面");
        let hit = list.match_mod("my-hud", &[], "", "").expect("学习后应命中");
        assert_eq!(hit.via, "mod-id");
        assert!(hit.rationale.contains("我的界面"));
    }

    #[test]
    fn 学习不重复添加同一条() {
        let mut list = ClientModList::builtin();
        list.learn("my-hud", "A");
        list.learn("my-hud", "B");
        let count = list.entries.iter().filter(|e| e.key == "my-hud").count();
        assert_eq!(count, 1, "同一模组只该有一条");
    }

    #[test]
    fn 学习太短的名字无效() {
        let mut list = ClientModList::builtin();
        let before = list.entries.len();
        list.learn("x", "");
        list.learn("", "");
        assert_eq!(list.entries.len(), before, "单字符 key 会误伤大量模组");
    }

    #[test]
    fn 大小写不影响匹配() {
        let list = ClientModList::builtin();
        assert!(list.match_mod("SODIUM", &[], "", "").is_some());
        assert!(list.match_mod("", &[], "", "SODIUM.JAR").is_some());
    }

    #[test]
    fn 统计有效与例外() {
        // stats 返回 (有效条目, 例外条目)，不是 (有效, 总数)
        let mut list = ClientModList::builtin();
        let total = list.entries.len();
        let (active, excepted) = list.stats();
        assert_eq!(active, total, "内置名单初始全是有效条目");
        assert_eq!(excepted, 0, "内置名单初始没有例外");

        // 给已有条目标例外：总数不变，有效减一、例外加一
        list.except("sodium");
        let (active2, excepted2) = list.stats();
        assert_eq!(list.entries.len(), total, "标已有条目为例外不该增加条目");
        assert_eq!(active2, active - 1);
        assert_eq!(excepted2, 1);

        // 给不存在的模组标例外：会新建一条例外条目
        list.except("never-heard-of-it");
        let (active3, excepted3) = list.stats();
        assert_eq!(list.entries.len(), total + 1, "新 key 会新增一条例外条目");
        assert_eq!(active3, active - 1, "新增的是例外，有效数不变");
        assert_eq!(excepted3, 2);
    }

    #[test]
    fn 落盘再读回() {
        let dir = temp_dir("roundtrip");
        let mut list = ClientModList::builtin();
        list.learn("my-mod", "我的模组");
        list.except("iris");
        list.save(&dir).unwrap();

        let back = ClientModList::load(&dir).unwrap().unwrap();
        assert!(back.enabled);
        assert_eq!(back.entries.len(), list.entries.len());
        assert!(
            back.match_mod("my-mod", &[], "", "").is_some(),
            "学习结果必须能持久化"
        );
        assert!(
            back.match_mod("iris", &[], "", "").is_none(),
            "例外也必须能持久化"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 首次缺失使用内置而自定义空名单不回退() {
        let dir = temp_dir("missing");
        let loaded = ClientModList::load_effective(&dir);
        assert_eq!(loaded.source, "builtin");
        assert_eq!(
            loaded.list.entries.len(),
            ClientModList::builtin().entries.len()
        );
        assert!(loaded.warning.is_none());
        ClientModList::empty().save(&dir).unwrap();
        let loaded = ClientModList::load_effective(&dir);
        assert_eq!(loaded.source, "custom");
        assert_eq!(loaded.list.entries.len(), 0);
        assert!(loaded.warning.is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn 名单损坏持续提示并在明确重置时备份原件() {
        for (tag, bytes) in [
            ("broken", b"{ broken json".as_slice()),
            ("invalid_utf8", b"\xff\xfe".as_slice()),
        ] {
            let dir = temp_dir(tag);
            let path = dir.join(LIST_FILE_NAME);
            std::fs::write(&path, bytes).unwrap();
            for _ in 0..2 {
                let loaded = ClientModList::load_effective(&dir);
                assert_eq!(loaded.source, "builtin");
                assert!(loaded.warning.unwrap().contains("原文件保留"));
            }
            assert!(ClientModList::load_for_update(&dir).is_err());
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
            ClientModList::reset_to_builtin(&dir).unwrap();
            assert!(ClientModList::load_effective(&dir).warning.is_none());
            let backup = std::fs::read_dir(&dir)
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .find(|name| {
                    name.file_name()
                        .unwrap()
                        .to_string_lossy()
                        .starts_with("client-mods.json.corrupt-")
                })
                .unwrap();
            assert_eq!(std::fs::read(backup).unwrap(), bytes);
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[test]
    fn 保存替换旧名单且不遗留本次临时文件() {
        let dir = temp_dir("atomic_replace");
        let mut list = ClientModList::builtin();
        list.save(&dir).unwrap();
        list.learn("new-client", "新的客户端模组");
        list.save(&dir).unwrap();
        assert!(
            ClientModList::load(&dir)
                .unwrap()
                .unwrap()
                .match_mod("new-client", &[], "", "")
                .is_some()
        );
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 临时文件创建失败不截断已有名单() {
        let dir = temp_dir("atomic_blocked");
        let list = ClientModList::builtin();
        let path = list.save(&dir).unwrap();
        let original = std::fs::read(&path).unwrap();
        for attempt in 0..100 {
            let suffix = if attempt == 0 {
                ".writing".into()
            } else {
                format!(".writing{attempt}")
            };
            std::fs::write(dir.join(format!("{LIST_FILE_NAME}{suffix}")), b"occupied").unwrap();
        }
        assert!(ClientModList::empty().save(&dir).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 发布失败清理本次临时文件且保留目标() {
        let dir = temp_dir("rename_blocked");
        std::fs::create_dir_all(dir.join(LIST_FILE_NAME)).unwrap();
        assert!(ClientModList::builtin().save(&dir).is_err());
        assert!(dir.join(LIST_FILE_NAME).is_dir());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 合并只加新条目不动已有() {
        let mut local = ClientModList::builtin();
        local.except("iris"); // 本地标过例外
        local.entries.push(Entry {
            key: "local-only".into(),
            source: "manual".into(),
            note: "我自己加的".into(),
            excepted: false,
        });

        let remote = ClientModList {
            version: 1,
            enabled: true,
            entries: vec![
                // 远端也有 iris，但没标例外——不该覆盖本地的例外
                Entry {
                    key: "iris".into(),
                    source: "builtin".into(),
                    note: "远端版本".into(),
                    excepted: false,
                },
                Entry {
                    key: "new-from-remote".into(),
                    source: "builtin".into(),
                    note: "新条目".into(),
                    excepted: false,
                },
            ],
        };

        let added = local.merge_missing(&remote);
        assert_eq!(added, 1, "只该加真正新的那一条");

        let iris = local.entries.iter().find(|e| e.key == "iris").unwrap();
        assert!(iris.excepted, "远端不能覆盖本地标的例外");
        assert!(local.match_mod("new-from-remote", &[], "", "").is_some());
        assert!(
            local.entries.iter().any(|e| e.key == "local-only"),
            "本地自己的条目不能丢"
        );
    }

    #[test]
    fn 内置名单不含服务端常见模组() {
        // 这些一旦进了名单就会造成漏装，属于必须守住的底线
        let list = ClientModList::builtin();
        for server_mod in ["create", "mekanism", "thermal", "farmersdelight"] {
            assert!(
                list.match_mod(server_mod, &[], "", "").is_none(),
                "{server_mod} 是服务端必需的，绝不能进客户端名单"
            );
        }
    }
}
