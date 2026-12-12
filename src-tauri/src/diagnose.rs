//! 开服检测结果诊断：把一坨服务端日志读成「哪里出了问题、该问谁」。
//!
//! 目的不是替用户修 bug，而是**把能直接粘给 AI 的证据整理好**。
//! 用户跑完一次开服检测，多数时候看不懂 `NoClassDefFoundError` 那一长串栈，
//! 只能截图问人；这里做三件事：
//!
//! 1. 认出最常见的四类故障，给出人话描述；
//! 2. 抽出「出事的那几行」而不是几千行原文（但保留全文供复制）；
//! 3. 把模组名从日志里反解出来，让「谁缺了 / 谁和谁冲突」有具体名字。
//!
//! 文本诊断为纯函数；失败后的可选候选定位只读输出目录，不运行或修改模组。

#[path = "diagnose/kubejs.rs"]
mod kubejs;
pub(crate) use kubejs::kubejs_location;
#[path = "diagnose/mixin.rs"]
mod mixin;
pub use mixin::MixinCandidate;

/// 一次开服检测的故障分类。
///
/// 分类是枚举而不是自由文本：界面上要按类别给不同的「下一步建议」，
/// 自由文本会让调用方只能靠子串匹配猜类别。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureKind {
    /// 缺前置模组：`NoClassDefFoundError` / `Missing or unsupported mandatory dependencies`
    MissingDependency,
    /// 明确的客户端类在专用服务端被加载。
    ClientClassOnServer,
    /// 模组之间冲突或版本不匹配：`Mod resolution encountered` / `Incompatible mod set`
    ModConflict,
    /// 同一报错行给出 KubeJS 脚本及行号。
    ScriptIssue,
    /// Java 版本不对
    WrongJava,
    /// 内存不足
    OutOfMemory,
    /// 端口被占用或监听失败
    PortInUse,
    /// 认不出来，但确实失败了
    Unknown,
}

impl FailureKind {
    /// 界面标题
    pub fn title(self) -> &'static str {
        match self {
            FailureKind::MissingDependency => "缺少前置模组",
            FailureKind::ClientClassOnServer => "客户端类被服务端加载",
            FailureKind::ModConflict => "模组冲突或版本不匹配",
            FailureKind::ScriptIssue => "KubeJS 脚本报错",
            FailureKind::WrongJava => "Java 版本不对",
            FailureKind::OutOfMemory => "内存不足",
            FailureKind::PortInUse => "端口被占用",
            FailureKind::Unknown => "启动失败",
        }
    }

    /// 给用户的下一步建议。
    ///
    /// 每一条都必须能**执行**。写「请检查模组」这种话等于没说。
    pub fn advice(self) -> &'static str {
        match self {
            FailureKind::MissingDependency => {
                "日志里点名的模组没被复制到服务端。用「MC服务器工具」重新跑一次分类，\
                 确认它被判成了「两端都需要」；如果它被判成「仅客户端」，把它手动改判成\
                 「两端都需要」再重新生成。"
            }
            FailureKind::ClientClassOnServer => {
                "核对关键日志及候选模组中被点名的客户端类或 Mixin 配置。候选仅是定位线索，\
                 不能据此直接删除模组；请核实服务端兼容版本及依赖，再人工调整分类后生成。原客户端实例不要改动。"
            }
            FailureKind::ModConflict => {
                "两个模组要求不同版本的同一个前置，或者其中一个与当前加载器版本不兼容。\
                 把日志里点名的模组之一从 mods 目录移走再试一次，能开服就说明是它们互斥。"
            }
            FailureKind::ScriptIssue => {
                "在生成的服务端副本中核对报错行、脚本语法与所需模组。脚本可能负责数据注册；不能确认唯一位置或构建时内容时不隔离。"
            }
            FailureKind::WrongJava => {
                "换一个 Java 再生成：1.16 及更早要 Java 8，1.17 要 16，1.18–1.20.4 要 17，\
                 1.20.5 至 1.21.x 要 21，26.1 和 26.2 要 25。在生成页重新选择 Java 后重试。"
            }
            FailureKind::OutOfMemory => {
                "先核对报错：若是 Java heap space，且系统仍有余量，可适当提高最大堆（Xmx）；\
                 若是无法预留堆空间，请降低 Xmx、释放内存并确认使用 64 位 Java。不要原样反复重启。"
            }
            FailureKind::PortInUse => {
                "服务端要用的端口已被别的进程占着，最常见的是你自己的正式服、另一次启动验证，\
                 或会接管端口的代理组件。先关掉占用方再试；确实要并存，就在本服务端副本的 \
                 server.properties 里改成空闲的 server-port 后重新验证。"
            }
            FailureKind::Unknown => {
                "把下面的日志全文复制给你常用的 AI，说明「这是 Minecraft 服务端开服失败的日志，\
                 请找出原因」。日志里已经包含加载器版本与模组清单。"
            }
        }
    }
}

/// 一次诊断的结果。
#[derive(Debug, Clone)]
pub struct Diagnosis {
    /// 判出来的故障类型
    pub kind: FailureKind,
    /// 一句话说清「发生了什么」
    pub summary: String,
    /// 从日志里抽出的关键行（已去重、已截断）
    pub highlights: Vec<String>,
    /// 日志里点名到的模组标识
    pub mods: Vec<String>,
    /// 只供失败定位，不改变分类，也不证明整个归档仅适用于客户端。
    pub mixin_candidates: Vec<MixinCandidate>,
    pub warnings: Vec<String>,
}

/// 关键行的条数上限。
///
/// 给 AI 的上下文不是越多越好：真正有用的通常就那几行，
/// 混进几百行无关 INFO 反而会把它带偏。
const MAX_HIGHLIGHTS: usize = 40;

/// 单行截断长度。整段异常栈打成一行时，前缀足够定位问题。
const MAX_LINE_CHARS: usize = 400;

/// 判定一份日志是不是「失败」，并给出原因。
///
/// `reached_done` 为 true 时直接返回 `None`：服务端都进主循环了，
/// 日志里那些 `ERROR` 多半是模组自己的无害抱怨，不该报成开服失败。
pub fn diagnose(log_text: &str, reached_done: bool) -> Option<Diagnosis> {
    if reached_done {
        return None;
    }

    let lines: Vec<&str> = log_text.lines().collect();
    let lower_all = log_text.to_lowercase();

    let has_script = lines.iter().any(|line| kubejs::location(line).is_some());
    let kind = classify(&lower_all, has_script);
    let highlights = collect_highlights(&lines, kind);
    let mods = extract_mod_ids(&lines);
    let summary = if kind == FailureKind::ScriptIssue
        && let Some((path, line)) = kubejs_location(log_text)
    {
        format!("KubeJS 在 {path} 第 {line} 行报告错误；请核对下面的原始报错。")
    } else {
        summarize(kind, &mods, &highlights)
    };

    Some(Diagnosis {
        kind,
        summary,
        highlights,
        mods,
        mixin_candidates: Vec::new(),
        warnings: Vec::new(),
    })
}

/// 仅在文本诊断确认未就绪失败后，读取输出 mods 补充候选定位。
///
/// 此函数包含有界阻塞文件读取，异步命令应在 `spawn_blocking` 中调用。
pub fn diagnose_with_mods(
    log_text: &str,
    reached_done: bool,
    mods_dir: &std::path::Path,
) -> Option<Diagnosis> {
    let mut diagnosis = diagnose(log_text, reached_done)?;
    if diagnosis.kind == FailureKind::ClientClassOnServer
        || log_text.to_ascii_lowercase().contains("mixin")
    {
        let report = mixin::locate(log_text, mods_dir);
        diagnosis.mixin_candidates = report.candidates;
        diagnosis.warnings = report.warnings;
    }
    Some(diagnosis)
}

/// 按特征词判断故障类型。
///
/// 判断顺序有讲究：**先认最具体的**。缺前置的日志里通常也含
/// `Exception`、`Error` 这类泛词，先认泛词就永远分不到具体类别。
fn classify(lower: &str, has_script_issue: bool) -> FailureKind {
    // 端口占用：真实绑定端口后最常见，必须先于通用异常判断。
    if lower.contains("failed to bind to port")
        || lower.contains("address already in use")
        || lower.contains("perhaps a server is already running")
    {
        return FailureKind::PortInUse;
    }

    // 内存不足：JVM 自己的措辞，几乎不会误报
    if lower.contains("java.lang.outofmemoryerror")
        || lower.contains("there is insufficient memory")
        || lower.contains("could not reserve enough space for object heap")
    {
        return FailureKind::OutOfMemory;
    }

    // Java 版本：加载器会明确说要求哪个版本
    if lower.contains("unsupportedclassversionerror")
        || lower.contains("has been compiled by a more recent version")
        || lower.contains("requires java")
        || lower.contains("class file version")
        || lower.contains("java version is not supported")
    {
        return FailureKind::WrongJava;
    }

    if has_script_issue {
        return FailureKind::ScriptIssue;
    }

    if lower.lines().any(client_class_failure_line) {
        return FailureKind::ClientClassOnServer;
    }

    // 缺前置：Fabric / Forge / NeoForge 三家的措辞都收
    if lower.contains("missing or unsupported mandatory dependencies")
        || lower.contains("mod requires")
        || lower.contains("requires any version of")
        || lower.contains("requires version")
        || lower.contains("no mods found")
        || lower.contains("modresolutionexception")
        || lower.contains("dependency resolution")
    {
        // 「requires ... but it is not installed」是最典型的缺前置
        if lower.contains("not installed")
            || lower.contains("missing")
            || lower.contains("unmet dependency")
            || lower.contains("no mods found")
        {
            return FailureKind::MissingDependency;
        }
    }

    // 冲突 / 版本不匹配
    if lower.contains("incompatible mod set")
        || lower.contains("mod resolution encountered an error")
        || lower.contains("duplicate mod")
        || lower.contains("two mods provide")
        || lower.contains("conflicting")
        || lower.contains("noclassdeffounderror")
        || lower.contains("noclassdeffound")
    {
        // NoClassDefFoundError 多数是缺前置，但在没有更具体线索时归到这里
        return FailureKind::ModConflict;
    }

    // 兜底：真的没认出来，但日志里有崩溃痕迹就算 Unknown 失败
    if lower.contains("exception")
        || lower.contains("caused by:")
        || lower.contains("failed to start")
        || lower.contains("crash report")
    {
        return FailureKind::Unknown;
    }

    // 一点崩溃痕迹都没有：多半是超时或进程被外部结束
    FailureKind::Unknown
}

/// 类名与加载失败必须出现在同一行；正常启动中提及客户端配置不是失败证据。
fn client_class_failure_line(lower: &str) -> bool {
    let client_class =
        lower.contains("net.minecraft.client.") || lower.contains("net/minecraft/client/");
    let failure = lower.contains("noclassdeffound")
        || lower.contains("classnotfound")
        || lower.contains("attempted to load class")
        || lower.contains("cannot load class")
        || lower.contains("could not find");
    (client_class && failure)
        || (lower.contains("attempted to load class")
            && lower.contains("invalid dist")
            && lower.contains("dedicated_server"))
}

/// 抽出关键行。
///
/// 只保留直接指向问题的行，避免把几万行 INFO 塞给用户。
fn collect_highlights(lines: &[&str], kind: FailureKind) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut seen: Vec<String> = Vec::new();

    for line in lines {
        let lower = line.to_lowercase();

        let hit = match kind {
            FailureKind::MissingDependency => {
                lower.contains("missing")
                    || lower.contains("requires")
                    || lower.contains("dependenc")
                    || lower.contains("not installed")
                    || lower.contains("no mods found")
            }
            FailureKind::ClientClassOnServer => {
                client_class_failure_line(&lower)
                    || lower.contains("mixin")
                    || lower.contains("caused by:")
            }
            FailureKind::ModConflict => {
                lower.contains("conflict")
                    || lower.contains("incompatible")
                    || lower.contains("duplicate")
                    || lower.contains("noclassdef")
                    || lower.contains("no class definition")
                    || lower.contains("resolution encountered")
            }
            FailureKind::WrongJava => {
                lower.contains("unsupportedclassversion")
                    || lower.contains("class file version")
                    || lower.contains("requires java")
                    || lower.contains("java version")
            }
            FailureKind::ScriptIssue => kubejs::location(line).is_some(),
            FailureKind::OutOfMemory => {
                lower.contains("outofmemory")
                    || lower.contains("insufficient memory")
                    || lower.contains("object heap")
            }
            FailureKind::PortInUse => {
                lower.contains("failed to bind")
                    || lower.contains("already in use")
                    || lower.contains("already running")
            }
            FailureKind::Unknown => {
                lower.contains("exception")
                    || lower.contains("error")
                    || lower.contains("caused by")
                    || lower.contains("failed")
                    || lower.contains("crash")
            }
        };

        if !hit {
            continue;
        }

        let trimmed = truncate_line(line.trim());
        if trimmed.is_empty() || seen.contains(&trimmed) {
            continue;
        }
        seen.push(trimmed.clone());
        out.push(trimmed);

        if out.len() >= MAX_HIGHLIGHTS {
            break;
        }
    }

    out
}

/// 截断超长行，按字符而不是字节切——按字节切会把中文切成半个。
fn truncate_line(line: &str) -> String {
    let mut out = String::new();
    for (i, ch) in line.chars().enumerate() {
        if i >= MAX_LINE_CHARS {
            out.push('…');
            return out;
        }
        out.push(ch);
    }
    out
}

/// 从日志里把被点名的模组标识捡出来。
///
/// 只认带 `mod id` / `模组 ID` 这类明确措辞的行，不做模糊猜测——
/// 猜错的名字比没有更糟，用户会照着去删一个无关的模组。
fn extract_mod_ids(lines: &[&str]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();

    for line in lines {
        // 关键词全是 ASCII；只折叠 ASCII 大小写，保留原行的 UTF-8 字节位置。
        let lower = line.to_ascii_lowercase();

        // 常见措辞：
        // - Fabric: `Mod 'sodium' (sodium) requires ...`
        // - Forge: `Mod ID: jei` / `Missing mod: jei`
        // - NeoForge: `Mod 'create' requires ...`
        let candidates: [&str; 3] = ["mod id:", "missing mod:", "mod "];
        for key in candidates {
            let Some(pos) = lower.find(key) else {
                continue;
            };
            let rest = &line[pos + key.len()..];
            let token = rest
                .trim_start()
                .trim_start_matches(['\'', '"', '‘', '“'])
                .split(|c: char| {
                    c.is_whitespace()
                        || c == '\''
                        || c == '"'
                        || c == '`'
                        || c == ','
                        || c == ')'
                        || c == '('
                        || c == ':'
                })
                .next()
                .unwrap_or_default()
                .trim();

            // 过滤掉明显不是模组 ID 的东西：太短、含路径分隔符、纯数字
            if token.len() < 2 || token.len() > 64 {
                continue;
            }
            if token.contains('/') || token.contains('\\') || token.contains('.') {
                continue;
            }
            if token.chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            // 常见英文词不当模组名
            let stop = [
                "the", "mod", "mods", "a", "an", "is", "not", "found", "requires", "required",
                "version", "file", "java", "and", "or",
            ];
            if stop.contains(&token.to_lowercase().as_str()) {
                continue;
            }

            if !out.iter().any(|m: &String| m.eq_ignore_ascii_case(token)) {
                out.push(token.to_string());
            }
            break;
        }
    }

    out
}

/// 生成一句话总结。
fn summarize(kind: FailureKind, mods: &[String], highlights: &[String]) -> String {
    let mod_part = if mods.is_empty() {
        String::new()
    } else {
        let shown = mods.iter().take(3).cloned().collect::<Vec<_>>().join("、");
        if mods.len() > 3 {
            format!("（日志点名：{shown} 等 {} 个）", mods.len())
        } else {
            format!("（日志点名：{shown}）")
        }
    };

    match kind {
        FailureKind::MissingDependency => {
            format!("服务端缺少必需的模组{mod_part}，加载器在初始化阶段就中止了。")
        }
        FailureKind::ClientClassOnServer => {
            format!(
                "日志显示专用服务端尝试加载客户端类{mod_part}。请核对责任模组及其服务端兼容性，不能只按类名直接排除。"
            )
        }
        FailureKind::ModConflict => {
            format!("模组之间无法共存或版本不匹配{mod_part}，加载器拒绝组装。")
        }
        FailureKind::WrongJava => {
            format!("Java 版本与服务端要求的不一致{mod_part}，类文件无法加载。")
        }
        FailureKind::ScriptIssue => {
            "KubeJS 脚本报错，但本轮证据不能确定唯一位置；请逐条核对关键日志。".into()
        }
        FailureKind::OutOfMemory => "Java 分配的堆内存不够，进程在启动阶段被终止。".to_string(),
        FailureKind::PortInUse => {
            "服务端没能绑定监听端口，日志里通常是 FAILED TO BIND 或 Address already in use。"
                .to_string()
        }
        FailureKind::Unknown => {
            if highlights.is_empty() {
                "没有捕获到就绪标志，且日志里没有可识别的报错。可能是停在某个模组的初始化上，\
                 或启动超时。"
                    .to_string()
            } else {
                format!("启动失败{mod_part}，日志里有关键报错行，见下方。")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 客户端类错误必须有同一行加载失败证据() {
        let log = include_str!("../tests/fixtures/diagnosis/client-class.txt");
        let diagnosis = diagnose(log, false).unwrap();
        assert_eq!(diagnosis.kind, FailureKind::ClientClassOnServer);
        assert!(
            diagnosis
                .highlights
                .iter()
                .any(|line| line.contains("DEDICATED_SERVER"))
        );
        for harmless in [
            "[INFO] net.minecraft.client.Minecraft configuration loaded",
            "[INFO] client.mixins.json loaded\n[ERROR] Missing mod: examplelib",
            "java.lang.NoClassDefFoundError: example/common/SomeClass",
        ] {
            assert_ne!(
                diagnose(harmless, false).unwrap().kind,
                FailureKind::ClientClassOnServer
            );
        }
        assert!(diagnose(log, true).is_none());
    }

    /// 就绪时不报失败。
    #[test]
    fn 就绪时不报失败() {
        assert!(diagnose("anything at all", true).is_none());
    }

    #[test]
    fn 识别缺前置() {
        let log = r"
[12:00:01] [main/INFO]: Loading 42 mods
[12:00:02] [main/ERROR]: Mod resolution encountered an error
[12:00:02] [main/ERROR]: Mod 'create' requires any version of flywheel, but it is not installed
";
        let d = diagnose(log, false).unwrap();
        assert_eq!(d.kind, FailureKind::MissingDependency);
        assert!(d.highlights.iter().any(|h| h.contains("flywheel")));
        assert_ne!(d.summary, "");
    }

    #[test]
    fn 识别模组冲突() {
        let log = r"
[12:00:02] [main/ERROR]: Incompatible mod set!
[12:00:02] [main/ERROR]: two mods provide the same id: lib
";
        let d = diagnose(log, false).unwrap();
        assert_eq!(d.kind, FailureKind::ModConflict);
    }

    #[test]
    fn 识别_java_版本不对() {
        let log = "[12:00:00] [main/ERROR]: java.lang.UnsupportedClassVersionError: \
                   net/minecraftforge/fml/loading/FMLModLoader has been compiled by a more \
                   recent version of the Java Runtime (class file version 61.0)";
        let d = diagnose(log, false).unwrap();
        assert_eq!(d.kind, FailureKind::WrongJava);
    }

    #[test]
    fn 识别内存不足() {
        let log = "Error occurred during initialization of VM\n\
                   Could not reserve enough space for object heap";
        let d = diagnose(log, false).unwrap();
        assert_eq!(d.kind, FailureKind::OutOfMemory);
    }

    #[test]
    fn 关键行去重并且有条数上限() {
        let mut log = String::new();
        for i in 0..100 {
            log.push_str(&format!("[12:00:{i:02}] [main/ERROR]: Missing mod: jei\n"));
        }
        let d = diagnose(&log, false).unwrap();
        assert!(
            d.highlights.len() <= MAX_HIGHLIGHTS,
            "关键行必须限长，否则粘给 AI 时反而淹没重点"
        );
        // 同一行重复出现只留一条
        let unique: std::collections::HashSet<_> = d.highlights.iter().collect();
        assert_eq!(unique.len(), d.highlights.len());
    }

    #[test]
    fn 抽出被点名的模组() {
        let log = "[main/ERROR]: Mod 'sodium' (sodium) requires any version of fabric, but it is not installed";
        let d = diagnose(log, false).unwrap();
        assert!(
            d.mods.iter().any(|m| m == "sodium"),
            "应当能点出名字，用户才知道去核对哪个模组：{:?}",
            d.mods
        );
    }

    #[test]
    fn 大小写映射改变长度的前缀不会导致诊断崩溃() {
        for prefix in ["ẞ", "İ", "中文ẞİ"] {
            let log = format!("{prefix} MOD ID: sodium requires missing dependency");
            let diagnosis = diagnose(&log, false).expect("未就绪时应返回诊断");
            assert_eq!(diagnosis.mods, vec!["sodium"], "前缀：{prefix}");
        }
    }

    #[test]
    fn 不会把常见英文词当模组名() {
        let log = "[main/ERROR]: Mod requires version 2.0 of something";
        let d = diagnose(log, false).unwrap();
        for bad in ["requires", "version", "the", "mod"] {
            assert!(
                !d.mods.iter().any(|m| m.eq_ignore_ascii_case(bad)),
                "{bad} 不该被当成模组 ID：{:?}",
                d.mods
            );
        }
    }

    #[test]
    fn 超长行按字符截断不切碎中文() {
        let long = "错".repeat(MAX_LINE_CHARS + 50);
        let cut = truncate_line(&long);
        assert!(cut.chars().count() <= MAX_LINE_CHARS + 1);
        assert!(cut.ends_with('…'));
        // 结果是合法 UTF-8 字符串（能构造出来就说明没切碎）
        assert!(cut.chars().all(|c| c == '错' || c == '…'));
    }

    #[test]
    fn 无崩溃痕迹也算失败但归为未知() {
        let log = "[12:00:00] [main/INFO]: Loading mods\n[12:00:30] [main/INFO]: Still loading";
        let d = diagnose(log, false).unwrap();
        assert_eq!(d.kind, FailureKind::Unknown);
        assert_eq!(d.highlights, [] as [String; 0]);
    }

    #[test]
    fn 每类都给得出可执行的建议() {
        for kind in [
            FailureKind::MissingDependency,
            FailureKind::ClientClassOnServer,
            FailureKind::ModConflict,
            FailureKind::WrongJava,
            FailureKind::OutOfMemory,
            FailureKind::ScriptIssue,
            FailureKind::Unknown,
        ] {
            assert!(!kind.advice().is_empty(), "{kind:?} 必须给出可执行建议");
            assert!(!kind.title().is_empty(), "{kind:?} 必须有标题");
        }
    }
}
