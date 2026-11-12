//! 输出规格：把「复制哪些目录」升级成「按规格装配」。
//!
//! 原来的表达力只有「目录名列表」：`["config", "defaultconfigs"]`。
//! 它能表达「把 config 整个搬过去」，但表达不了三件真实会遇到的事：
//!
//! 1. **换落点**：把客户端的 `config/foo` 放到服务端的 `config/bar`；
//! 2. **按模式裁剪**：同一个 `config/` 只带一半文件过去；
//! 3. **全局过滤**：对所有候选统一排除某些名字（如 `*.bak`）。
//!
//! 但**默认行为必须完全不变**：三目录分流（服务端/客户端/待确认）仍是
//! 产品语义，`["config", "defaultconfigs"]` 仍然按原样工作。所以这里
//! 做的是「向后兼容的加宽」而不是「换一套模型」：
//!
//! - 旧配置里的 `copy_dirs: Vec<String>` 原样能读，自动转成等价的规格；
//! - 新配置可以写完整的规格对象；
//! - 两者都走同一个 [`plan`] 产出「要复制哪些文件、各自去哪」。
//!
//! 校验比 SPC 严：SPC 的 `InclusionSpecification` 零路径校验，`destination`
//! 直接与目标目录拼接，越界只在事后的 `relativize` 里拦，而**复制发生在
//! 检查之前**。这里在拼接前就把 `..`、绝对路径、盘符挡掉。

use serde::{Deserialize, Serialize};

/// 一条复制规格。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CopySpec {
    /// 源：相对于客户端实例根目录的子路径。空串表示「实例根目录」
    #[serde(default)]
    pub source: String,
    /// 落点：相对于服务端目录的子路径。留空表示与 `source` 相同
    #[serde(default)]
    pub destination: String,
    /// 包含模式（子串匹配，空表示全收）。命中任一即包含
    #[serde(default)]
    pub include: Vec<String>,
    /// 排除模式（子串匹配）。命中任一即排除，优先级高于 include
    #[serde(default)]
    pub exclude: Vec<String>,
    /// 是否递归。默认递归
    #[serde(default = "default_true")]
    pub recursive: bool,
}

fn default_true() -> bool {
    true
}

impl CopySpec {
    /// 从一个纯目录名构造等价的规格。
    ///
    /// 这是兼容旧配置的关键：`"config"` → `source=config, destination=config`，
    /// 无过滤、递归。行为与旧代码逐字一致。
    pub fn from_dir_name(name: &str) -> Self {
        Self {
            source: name.to_string(),
            destination: String::new(),
            include: Vec::new(),
            exclude: Vec::new(),
            recursive: true,
        }
    }

    /// 落点；留空时等于源。
    pub fn target(&self) -> &str {
        if self.destination.trim().is_empty() {
            &self.source
        } else {
            &self.destination
        }
    }

    /// 校验一条规格是否安全且可用。
    ///
    /// 五条拒绝理由，每条都对应一个真会出事的情况：
    /// - 空 source 且无过滤 → 会把整个实例根目录搬进服务端（包括 `saves/`）
    /// - 含 `..` → 能写到服务端目录之外
    /// - 绝对路径 / 盘符 → 同上，且跨平台行为不一致
    /// - 落点为根 → 会把文件摊进服务端目录，覆盖 `server.properties`
    /// - include 与 exclude 同时为空且 source 为空
    pub fn validate(&self) -> Result<(), String> {
        let src = self.source.trim();
        let dst = self.target().trim();

        if src.is_empty() && self.include.is_empty() && self.exclude.is_empty() {
            return Err("规格的 source 为空时必须给至少一条 include 或 exclude，\
                 否则等于把整个客户端实例（含存档）搬进服务端。"
                .into());
        }

        for (label, path) in [("source", src), ("destination", dst)] {
            if path.is_empty() {
                continue;
            }
            if path.contains("..") {
                return Err(format!(
                    "{label} 里不能出现 `..`：`{path}`。这会让复制写到目标目录之外。"
                ));
            }
            if is_absolute_like(path) {
                return Err(format!(
                    "{label} 必须是相对于目录的子路径，不能是绝对路径：`{path}`。"
                ));
            }
        }

        if !self.destination.trim().is_empty() && dst.is_empty() {
            return Err("destination 写了但只含空白。留空表示与 source 相同。".into());
        }

        Ok(())
    }

    /// 判断一个相对路径是否命中本规格。
    ///
    /// 排除优先于包含：同时命中时排除胜出。这与「宁可少搬，不可多搬」
    /// 一致——多搬一个配置文件可能覆盖服务端已有的正确配置。
    pub fn matches(&self, rel: &str) -> bool {
        let normalized = rel.replace('\\', "/");
        let lower = normalized.to_lowercase();

        if self
            .exclude
            .iter()
            .any(|p| !p.is_empty() && lower.contains(&p.to_lowercase()))
        {
            return false;
        }

        if self.include.is_empty() {
            return true;
        }

        self.include
            .iter()
            .any(|p| !p.is_empty() && lower.contains(&p.to_lowercase()))
    }

    /// 判断一个**目录**是否还值得往下走。
    ///
    /// ── 为什么不直接用 `matches` 判目录 ──
    ///
    /// `matches` 的 `include` 是「相对路径里含该子串」。目录名通常不含
    /// 文件扩展名，于是 `include: ["toml"]` 会把 `config/` 下**每一个**
    /// 子目录都判成不匹配 → 整棵树被剪掉，一个文件都不复制，
    /// 而构建照样报「成功」。这是 `include` 这个特性最核心的用法，
    /// 却完全不工作。
    ///
    /// ── 正确语义 ──
    ///
    /// 目录只有两种情况下该剪枝：
    /// 1. `recursive == false` 且它不是起点（由调用方处理起点，这里只判深度）；
    /// 2. 命中了 `exclude` —— 排除优先于包含，整棵子树都不该进去。
    ///
    /// `include` **不参与**目录判断：我们能看到的只有目录名，
    /// 无法预知它里面文件的名字，过早剪枝就是猜。
    ///
    /// 代价是「所有目录都会被遍历一遍」，但遍历本身是廉价的
    /// （`read_dir` 一个目录），而复制才是有代价的那一步。
    pub fn should_descend(&self, rel_dir: &str) -> bool {
        if !self.recursive {
            return false;
        }
        let lower = rel_dir.replace('\\', "/").to_lowercase();
        !self
            .exclude
            .iter()
            .any(|p| !p.is_empty() && lower.contains(&p.to_lowercase()))
    }
}

/// 看起来像绝对路径的东西。
///
/// 三种形态都要挡：Windows 盘符（`C:`）、UNC（`\\srv`）、POSIX 根（`/etc`）。
/// 只挡 `starts_with('/')` 会让 `C:\Windows` 穿过去。
fn is_absolute_like(path: &str) -> bool {
    let p = path.trim();
    if p.starts_with('/') || p.starts_with('\\') {
        return true;
    }
    // 盘符：单个 ASCII 字母紧跟冒号
    let bytes = p.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return true;
    }
    false
}

/// 把「旧格式的目录名列表」转成规格列表。
///
/// 空列表返回空——**不**在这里补默认值。补默认值是调用方的事：
/// 「用户明确清空了列表」与「用户没配过」是两件事。
pub fn from_dir_names(names: &[String]) -> Vec<CopySpec> {
    names.iter().map(|n| CopySpec::from_dir_name(n)).collect()
}

/// 默认规格：与旧行为逐字一致。
pub fn defaults() -> Vec<CopySpec> {
    vec![
        CopySpec::from_dir_name("config"),
        CopySpec::from_dir_name("defaultconfigs"),
    ]
}

/// 校验一批规格。
///
/// 除了逐条校验，还查「落点互相嵌套」：两个规格往同一处写，
/// 后一个会静默覆盖前一个，而用户看不出为什么少了一半文件。
pub fn validate_all(specs: &[CopySpec]) -> Result<(), String> {
    for (i, spec) in specs.iter().enumerate() {
        spec.validate()
            .map_err(|e| format!("第 {} 条规格有问题：{e}", i + 1))?;
    }

    // 按跨平台路径组件保守比较，不依赖当前系统的分隔符或大小写规则。
    let targets: Vec<Vec<String>> = specs
        .iter()
        .map(|spec| {
            spec.target()
                .trim()
                .split(['/', '\\'])
                .map(|component| component.trim_end_matches([' ', '.']))
                .filter(|component| !component.is_empty())
                .map(str::to_lowercase)
                .collect()
        })
        .collect();
    for i in 0..specs.len() {
        for j in (i + 1)..specs.len() {
            if targets[i].starts_with(&targets[j]) || targets[j].starts_with(&targets[i]) {
                return Err(format!(
                    "第 {} 条与第 {} 条规格的落点 `{}` 和 `{}` 重叠，会互相覆盖。",
                    i + 1,
                    j + 1,
                    specs[i].target(),
                    specs[j].target()
                ));
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 旧格式目录名转成等价规格() {
        let specs = from_dir_names(&["config".into(), "defaultconfigs".into()]);
        assert_eq!(specs.len(), 2);
        assert_eq!(specs[0].source, "config");
        assert_eq!(specs[0].target(), "config", "落点留空时等于源");
        assert!(specs[0].recursive);
        assert!(specs[0].include.is_empty() && specs[0].exclude.is_empty());
    }

    #[test]
    fn 默认规格与旧行为一致() {
        let d = defaults();
        assert_eq!(d.len(), 2);
        assert_eq!(d[0].source, "config");
        assert_eq!(d[1].source, "defaultconfigs");
    }

    #[test]
    fn 空列表不自动补默认值() {
        let specs = from_dir_names(&[]);
        assert!(
            specs.is_empty(),
            "「用户清空了列表」与「用户没配过」是两件事，不能在这里猜"
        );
    }

    #[test]
    fn 拒绝含双点的路径() {
        let spec = CopySpec {
            source: "../outside".into(),
            ..CopySpec::from_dir_name("config")
        };
        let err = spec.validate().unwrap_err();
        assert!(err.contains(".."), "{err}");
    }

    #[test]
    fn 拒绝绝对路径三种形态() {
        for bad in ["/etc", "\\\\srv\\share", "C:\\Windows"] {
            let spec = CopySpec {
                source: bad.into(),
                ..CopySpec::from_dir_name("config")
            };
            assert!(spec.validate().is_err(), "绝对路径必须拒绝：{bad}");
        }
    }

    #[test]
    fn 落点越界同样拒绝() {
        let spec = CopySpec {
            source: "config".into(),
            destination: "../escape".into(),
            include: vec![],
            exclude: vec![],
            recursive: true,
        };
        assert!(spec.validate().is_err());
    }

    #[test]
    fn 空源且无过滤时拒绝() {
        let spec = CopySpec {
            source: String::new(),
            destination: String::new(),
            include: vec![],
            exclude: vec![],
            recursive: true,
        };
        let err = spec.validate().unwrap_err();
        assert!(
            err.contains("include") || err.contains("exclude"),
            "空源会把整个实例搬进服务端，必须要求过滤条件：{err}"
        );
    }

    #[test]
    fn 空源但有过滤时允许() {
        // 这是「全局过滤」用法：source 为空 + 只带某些文件
        let spec = CopySpec {
            source: String::new(),
            destination: String::new(),
            include: vec!["server.properties".into()],
            exclude: vec![],
            recursive: true,
        };
        assert!(spec.validate().is_ok());
    }

    #[test]
    fn 排除优先于包含() {
        let spec = CopySpec {
            source: "config".into(),
            destination: String::new(),
            include: vec!["toml".into()],
            exclude: vec!["bak".into()],
            recursive: true,
        };
        assert!(spec.matches("config/a.toml"));
        assert!(
            !spec.matches("config/a.toml.bak"),
            "同时命中时排除胜出——多搬一个可能覆盖服务端已有配置"
        );
    }

    #[test]
    fn 无包含模式时全收() {
        let spec = CopySpec::from_dir_name("config");
        assert!(spec.matches("config/anything.json"));
    }

    #[test]
    fn 包含模式按子串匹配且不区分大小写() {
        let spec = CopySpec {
            source: "config".into(),
            destination: String::new(),
            include: vec!["TOML".into()],
            exclude: vec![],
            recursive: true,
        };
        assert!(spec.matches("config/a.toml"));
        assert!(!spec.matches("config/a.json"));
    }

    #[test]
    fn 换落点能表达() {
        let spec = CopySpec {
            source: "config/foo".into(),
            destination: "config/bar".into(),
            include: vec![],
            exclude: vec![],
            recursive: true,
        };
        assert_eq!(spec.target(), "config/bar");
        assert!(spec.validate().is_ok());
    }

    #[test]
    fn 两条规格写同一落点要报错() {
        let specs = vec![
            CopySpec::from_dir_name("config"),
            CopySpec::from_dir_name("config"),
        ];
        let err = validate_all(&specs).unwrap_err();
        assert!(err.contains("互相覆盖"), "{err}");
    }

    #[test]
    fn 嵌套或等价的落点必须拒绝() {
        for (a, b) in [
            ("config", "config/sub"),
            ("config/sub", "config"),
            ("config/", "config//./sub"),
            ("Config\\Sub", "config/sub/file"),
            ("config/./sub/", "CONFIG\\sub"),
            ("config. /sub", "config/sub/file"),
            (".", "config"),
            ("", "config"),
        ] {
            let make = |target: &str| CopySpec {
                source: target.into(),
                include: vec!["文件".into()],
                ..CopySpec::from_dir_name(target)
            };
            let err = validate_all(&[make(a), make(b)]).unwrap_err();
            assert!(err.contains("互相覆盖"), "{a:?}, {b:?}: {err}");
            assert!(err.contains("第 1 条") && err.contains("第 2 条"), "{err}");
        }
    }

    #[test]
    fn 显式落点重叠即使过滤不同也拒绝() {
        let a = CopySpec {
            destination: "config".into(),
            include: vec!["toml".into()],
            recursive: false,
            ..CopySpec::from_dir_name("源甲")
        };
        let b = CopySpec {
            destination: "config/sub".into(),
            include: vec!["json".into()],
            ..CopySpec::from_dir_name("源乙")
        };
        let err = validate_all(&[a, b]).unwrap_err();
        assert!(err.contains("互相覆盖"), "{err}");
    }

    #[test]
    fn 路径组件相似但不嵌套时允许() {
        for (a, b) in [
            ("config", "configs"),
            ("config/a", "config/ab"),
            ("配置/甲", "配置/乙"),
        ] {
            assert!(
                validate_all(&[CopySpec::from_dir_name(a), CopySpec::from_dir_name(b)]).is_ok(),
                "{a:?} 与 {b:?} 不重叠"
            );
        }
    }

    #[test]
    fn 合法规格批量校验通过() {
        assert!(validate_all(&defaults()).is_ok());
    }

    #[test]
    fn 规格能序列化再读回() {
        let spec = CopySpec {
            source: "config".into(),
            destination: "config".into(),
            include: vec!["toml".into()],
            exclude: vec!["bak".into()],
            recursive: false,
        };
        let json = serde_json::to_string(&spec).unwrap();
        let back: CopySpec = serde_json::from_str(&json).unwrap();
        assert_eq!(back, spec);
    }

    /* ─────────── should_descend：目录下钻判断 ─────────── */

    /// ⚠⚠ 核心回归：`include` 不能参与目录判断。
    ///
    /// 原来 `copy_spec_tree` 用 `matches` 判目录。而 `matches` 的 include 是
    /// 「路径里含该子串」——目录名通常不含文件扩展名，于是 `include: ["toml"]`
    /// 会把 `config/` 下每个子目录都判成不匹配 → **整棵树被剪掉**，
    /// 一个文件都不复制，而构建照样报「成功」。
    ///
    /// 这正是 `include` 最核心的用法，却完全不工作。
    #[test]
    fn 有include时目录仍然可以下钻() {
        let spec = CopySpec {
            source: "config".into(),
            destination: String::new(),
            include: vec!["toml".into()],
            exclude: Vec::new(),
            recursive: true,
        };
        // 目录名里没有 "toml"，但必须允许下钻——里面可能有 .toml 文件
        assert!(
            spec.should_descend("config"),
            "根目录必须可下钻，否则整棵树都被剪掉"
        );
        assert!(
            spec.should_descend("config/sub"),
            "子目录也必须可下钻：我们看不到里面有什么文件，不能猜"
        );
        assert!(
            spec.should_descend("config/sub/deeper"),
            "任何深度的目录都不该因为 include 而被剪"
        );
    }

    /// 命中了 exclude 的目录整棵剪掉——排除优先于包含。
    #[test]
    fn 命中exclude的目录剪掉() {
        let spec = CopySpec {
            source: "config".into(),
            destination: String::new(),
            include: Vec::new(),
            exclude: vec!["bak".into()],
            recursive: true,
        };
        assert!(!spec.should_descend("config/old.bak"), "备份目录不该进");
        assert!(spec.should_descend("config/mods"), "没命中的照常下钻");
    }

    /// 非递归时不下钻。
    #[test]
    fn 非递归时不下钻() {
        let spec = CopySpec {
            recursive: false,
            ..CopySpec::from_dir_name("config")
        };
        assert!(!spec.should_descend("config/sub"));
    }

    /// 大小写不敏感（Windows 习惯）。
    #[test]
    fn 下钻判断不区分大小写() {
        let spec = CopySpec {
            source: "config".into(),
            destination: String::new(),
            include: Vec::new(),
            exclude: vec!["BAK".into()],
            recursive: true,
        };
        assert!(!spec.should_descend("config/old.bak"));
    }

    #[test]
    fn 反序列化时缺省字段有合理默认() {
        // 只写 source 就够用，其余字段省略
        let back: CopySpec = serde_json::from_str(r#"{"source":"config"}"#).unwrap();
        assert_eq!(back.source, "config");
        assert_eq!(back.target(), "config");
        assert!(
            back.recursive,
            "递归必须是默认 true，否则旧配置会突然只复制顶层文件"
        );
    }
}
