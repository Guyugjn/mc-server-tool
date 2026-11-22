//! `variables.txt`：三个平台启动脚本共读的**单一可调面**。
//!
//! 为什么需要它：脚本有三份（`bat` / `sh` / `ps1`）。如果把内存、Java 路径、
//! 端口这些写进三份脚本里，用户改一次要改三处，而且很容易只改了其中一份，
//! 于是「Windows 下能开、Linux 下内存还是 2G」。
//!
//! 设计取舍：
//! - **只收必要项**：内存、Java 路径、端口、是否自动重启、MOTD。
//!   塞进加载器版本、下载地址这类「用户不该改」的东西，只会让脚本多一层
//!   出错可能。
//! - **java 以本文件为准，留空回退内嵌值**：这是用户拍板的口径。
//!   两个来源同时生效会产生「两个真相」，所以明确主从：
//!   `SERVER_JAVA=` 留空 → 用生成时嵌入的绝对路径。
//! - **缺项与格式错都不该让脚本崩**：脚本读不到某个键就用默认值，
//!   而不是停下来报错。用户手改文本打错一个字符就开不了服，是不可接受的。

pub(crate) const LEGACY_EXTRA_WARNING: &str = "variables.txt 中的旧 EXTRA_JVM_ARGS 已不执行；请迁移到 UTF-8 的 user_jvm_args.txt，每行一个 Java 编码参数。原文件已保留。";

/// 一个服务端脚本需要知道的可调项。
///
/// `Java` 用 `Option<String>` 而不是空串：`None` 与「写了但留空」
/// 在语义上是同一件事（都用内嵌默认值），用 `Option` 表达少一层歧义。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchVariables {
    /// 生成时选中的那个 java 的绝对路径，作为回退值
    pub default_java: String,
    /// 最小堆，如 `2G`
    pub xms: String,
    /// 最大堆，如 `8G`
    pub xmx: String,
    /// 服务端端口，仅用于提示（真正的端口在 server.properties 里）
    pub port: u16,
    /// 服务端在异常退出后是否自动重启
    pub auto_restart: bool,
    /// 服务器标语（MOTD）
    pub motd: String,
}

/// 文件头：告诉用户这个文件是干什么的、怎么改、改错了会怎样。
///
/// 这段话不是装饰。用户打开一个 `KEY=VALUE` 的文件，第一反应是「我能改什么」；
/// 不写清楚就会去改 `SERVER_JAVA` 之外的东西，然后疑惑为什么没生效。
const HEADER: &str = "\
# ============================================================
# 服务端启动参数（三个平台的启动脚本都读这一个文件）
#
# 改完直接保存，双击启动脚本即可生效，**不需要重新生成服务端**。
#
# 规则：
#   - 每行一项，格式是 名称=值，等号两边不要留空格
#   - 以 # 开头的行是注释，不会生效
#   - 值留空 = 用程序生成时记下的默认值
#   - 内存留空或格式无效时，保留 user_jvm_args.txt 原有值并提示
#   - 额外 JVM 参数只在 UTF-8 的 user_jvm_args.txt 中修改，每行一个 Java 编码参数
#   - 含空格、#、引号或反斜杠时整项使用双引号；反斜杠和双引号分别写成 \\\\ 和 \\\"
#   - 参数顺序：user_jvm_args.txt → XMS/XMX → 应用入口
# ============================================================
";

/// 生成 `variables.txt` 的完整内容。
pub fn render(vars: &LaunchVariables) -> String {
    let mut out = String::from(HEADER);

    out.push_str(
        "\n# Java 路径。留空就用生成时选中的那个 Java。\n\
         # 换机器或换了 Java 时，把下面这行改成新的 java 绝对路径即可。\n",
    );
    out.push_str("SERVER_JAVA=\n");
    out.push_str(&format!(
        "# 默认 Java（生成时选中）：{0}\n",
        vars.default_java
    ));

    out.push_str(
        "\n# 内存。按自己机器的物理内存调：一般不超过物理内存的一半。\n\
         # 8G 内存的机器写 XMX=4G 比较稳。\n\
         # 格式：正整数加 M 或 G（大小写均可），最大 512G 或 524288M。\n\
         # 合法值覆盖前面的 JVM 参数；无效值只忽略本项并提示。\n",
    );
    out.push_str(&format!("XMS={}\n", vars.xms));
    out.push_str(&format!("XMX={}\n", vars.xmx));

    out.push_str(
        "\n# 服务端异常退出后是否自动重启（1 = 是，0 = 否）。\n\
         # 开着方便挂机，但如果是模组冲突导致启动即崩，会变成无限重启。\n",
    );
    out.push_str(&format!("AUTO_RESTART={}\n", u8::from(vars.auto_restart)));

    out.push_str(
        "\n# 服务器标语（玩家在多人列表里看到的那行字）。\n\
         # 改完还需要同步到 server.properties 的 motd 才会真正显示。\n",
    );
    out.push_str(&format!("MOTD={}\n", vars.motd));

    out.push_str(
        "\n# 提示：真正的服务端端口在 server.properties 的 server-port 里，\n\
         # 不在这里。这里只记一份供自己查看。\n",
    );
    out.push_str(&format!("# PORT={}\n", vars.port));

    out
}

/// 从 `variables.txt` 的内容里读出一个键。
///
/// 三条容错，都是实测会遇到的：
/// - `KEY = VALUE`（等号两边有空格）也要能读出来——用户复制粘贴时常带空格；
/// - 值两侧的空白与引号剥掉；
/// - 键名不区分大小写（`xmx` / `XMX` 都认）。
///
/// 找不到时返回 `None`，由调用方用默认值兜底。
pub fn read_key(text: &str, key: &str) -> Option<String> {
    let want = key.trim().to_lowercase();

    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((k, v)) = trimmed.split_once('=') else {
            continue;
        };
        if k.trim().to_lowercase() != want {
            continue;
        }
        let raw = v.trim();
        let value = raw
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .unwrap_or(raw)
            .trim()
            .to_string();
        // 空值等于「没设」，交给默认值
        if value.is_empty() {
            return None;
        }
        return Some(value);
    }

    None
}

/// 读出有效的内存参数，用于校验。
///
/// 返回规范化后的大写形式（`4g` → `4G`）。无法识别时返回 `None`，
/// 调用方应当**退回默认值而不是报错**——用户打错一个字母不该开不了服。
///
/// ⚠ **必须按字符取最后一位，不能按字节下标切。**
/// 曾经写成 `s.split_at(s.len() - 1)`，而 `len()` 是字节数：
/// 值以多字节字符结尾时（`8G内存`、全角 `４Ｇ`），切片位置落在字符中间，
/// `&str` 的索引会直接 panic。而 release 构建是 `panic = "abort"`，
/// 那不是「报错」，是进程当场消失——恰好违背上面那句「打错一个字母
/// 不该开不了服」的契约。
pub fn normalize_memory(raw: &str) -> Option<String> {
    let s = raw.trim().to_uppercase();
    // 先按字符取最后一位：多字节结尾时 unit 自然不是 M/G，落到 None
    let mut chars = s.chars();
    let unit = chars.next_back()?;
    let num = chars.as_str();
    if !matches!(unit, 'M' | 'G') {
        return None;
    }
    if num.is_empty() || !num.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n: u32 = num.trim_start_matches('0').parse().ok()?;
    // M 与 G 使用同一个 512GiB 上限。
    let limit = if unit == 'G' { 512 } else { 524_288 };
    if n == 0 || n > limit {
        return None;
    }
    Some(format!("{n}{unit}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> LaunchVariables {
        LaunchVariables {
            default_java: "C:/Java/jdk21/bin/java.exe".into(),
            xms: "2G".into(),
            xmx: "8G".into(),
            port: 25565,
            auto_restart: true,
            motd: "我的服务器".into(),
        }
    }

    #[test]
    fn 生成的文本包含全部可调项() {
        let text = render(&sample());
        for key in ["SERVER_JAVA=", "XMS=", "XMX=", "AUTO_RESTART=", "MOTD="] {
            assert!(text.contains(key), "缺少 {key}");
        }
    }

    #[test]
    fn java_默认留空让人用内嵌值() {
        let text = render(&sample());
        // 关键口径：SERVER_JAVA 留空 → 脚本回退到内嵌的绝对路径。
        // 如果这里写成非空，就变成了「两个真相」。
        assert!(
            text.contains("\nSERVER_JAVA=\n"),
            "SERVER_JAVA 必须默认为空，实际：\n{text}"
        );
        assert!(
            text.contains("C:/Java/jdk21/bin/java.exe"),
            "内嵌路径要写在注释里，让用户知道留空会用什么"
        );
    }

    #[test]
    fn 生成的文本能被自己读回() {
        let text = render(&sample());
        assert_eq!(read_key(&text, "XMX").as_deref(), Some("8G"));
        assert_eq!(read_key(&text, "xms").as_deref(), Some("2G"));
        assert_eq!(read_key(&text, "MOTD").as_deref(), Some("我的服务器"));
        assert!(read_key(&text, "EXTRA_JVM_ARGS").is_none());
        assert!(!text.contains("EXTRA_JVM_ARGS="));
    }

    #[test]
    fn 留空的_java_读出来是_none() {
        let text = render(&sample());
        assert!(
            read_key(&text, "SERVER_JAVA").is_none(),
            "留空等于用内嵌值，不能读成空串让脚本拼出空路径"
        );
    }

    #[test]
    fn 等号两边有空格也能读() {
        let text = "XMX = 4G\n";
        assert_eq!(read_key(text, "XMX").as_deref(), Some("4G"));
    }

    #[test]
    fn 值两侧引号会剥掉() {
        assert_eq!(
            read_key("SERVER_JAVA=\"C:/a b/java.exe\"\n", "SERVER_JAVA").as_deref(),
            Some("C:/a b/java.exe")
        );
    }

    #[test]
    fn 键名不区分大小写() {
        assert_eq!(read_key("xmx=4G\n", "XMX").as_deref(), Some("4G"));
    }

    #[test]
    fn 注释行不会当成配置() {
        let text = "# XMX=999G\nXMX=4G\n";
        assert_eq!(read_key(text, "XMX").as_deref(), Some("4G"));
    }

    #[test]
    fn 找不到键时返回_none() {
        assert!(read_key("XMS=2G\n", "XMX").is_none());
    }

    #[test]
    fn 内存规范化() {
        assert_eq!(normalize_memory("4g").as_deref(), Some("4G"));
        assert_eq!(normalize_memory(" 512m ").as_deref(), Some("512M"));
        assert_eq!(normalize_memory("8G").as_deref(), Some("8G"));
    }

    #[test]
    fn 内存写法不合法时返回_none而不是猜() {
        assert!(normalize_memory("8").is_none(), "缺单位不能猜成 8G");
        assert!(normalize_memory("8T").is_none(), "只有 M 和 G 合法");
        assert!(normalize_memory("abc").is_none());
        assert!(normalize_memory("").is_none());
        assert!(normalize_memory("0G").is_none(), "0 内存没有意义");
        assert!(
            normalize_memory("99999G").is_none(),
            "离谱的值要挡掉，否则 JVM 直接起不来且错误不可读"
        );
    }

    /// 以多字节字符结尾的值必须返回 `None`，绝不能 panic。
    ///
    /// 这条守的是「按字符取最后一位」这个实现选择。按字节下标切
    /// （`split_at(s.len() - 1)`）时，`8G内存` 的第 7 字节落在「存」中间，
    /// 而 `panic = "abort"` 下那就是进程消失——用户手改一次 variables.txt
    /// 就能让整个程序没掉，且没有任何可读提示。
    ///
    /// 这类输入在真实使用里很常见：用户按文件头的提示去改内存，
    /// 顺手写了 `XMX=8G内存`、或者用全角输入法打了 `８Ｇ`。
    #[test]
    fn 多字节结尾的内存值返回_none而不是崩() {
        for raw in [
            "8G内存", // 中文注释混进去
            "４Ｇ",   // 全角数字与全角 G
            "8Ｇ",    // 半角数字 + 全角 G
            "２Ｇ",   // 全角数字 + 全角 G
            "8G·",    // 结尾是中文标点
            "G内存",  // 没有数字
        ] {
            assert!(
                normalize_memory(raw).is_none(),
                "{raw} 不是合法内存值，应当返回 None"
            );
        }
    }

    /// 合法的中文上下文不该被误杀：值本身纯 ASCII 时照常识别。
    #[test]
    fn 值本身是_ascii_时正常识别() {
        assert_eq!(normalize_memory("8G").as_deref(), Some("8G"));
        assert_eq!(normalize_memory("16g").as_deref(), Some("16G"));
        assert_eq!(normalize_memory("512m").as_deref(), Some("512M"));
    }

    /// 尾随空白（含全角空格）必须先被 trim 掉，不能算进单位判定。
    ///
    /// 用户从别处粘贴内存值时很容易带上尾随空格；`trim()` 按
    /// `char::is_whitespace` 处理，全角空格 U+3000 也在其中。
    #[test]
    fn 尾随空白不影响判定() {
        assert_eq!(normalize_memory("8G ").as_deref(), Some("8G"));
        assert_eq!(normalize_memory(" 8G\t").as_deref(), Some("8G"));
        assert_eq!(
            normalize_memory("8G\u{3000}").as_deref(),
            Some("8G"),
            "全角空格也是空白，应当被 trim 掉"
        );
    }

    #[test]
    fn 内存单位共享容量上限并拒绝非数字前缀() {
        for (raw, expected) in [
            ("1024m", Some("1024M")),
            ("524288M", Some("524288M")),
            ("512G", Some("512G")),
            ("00064m", Some("64M")),
            ("524289M", None),
            ("513G", None),
            ("+4G", None),
            ("-4G", None),
            ("4G内存", None),
            ("64M & echo 标记", None),
        ] {
            assert_eq!(normalize_memory(raw).as_deref(), expected, "输入：{raw}");
        }
    }

    #[test]
    fn java_单引号属于路径本身而不是配置引号() {
        let value = "中文/Java'; Write-Output '标记'; #/java";
        assert_eq!(
            read_key(&format!("SERVER_JAVA={value}\n"), "SERVER_JAVA").as_deref(),
            Some(value)
        );
    }

    #[test]
    fn 自动重启按_0_1_渲染() {
        let mut v = sample();
        v.auto_restart = false;
        assert!(render(&v).contains("AUTO_RESTART=0"));
        v.auto_restart = true;
        assert!(render(&v).contains("AUTO_RESTART=1"));
    }

    #[test]
    fn 中文_motd_不会被破坏() {
        let text = render(&sample());
        assert_eq!(read_key(&text, "MOTD").as_deref(), Some("我的服务器"));
    }
}
