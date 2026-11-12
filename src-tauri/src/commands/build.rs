//! 服务端构建编排。

use super::RUN_SEQ;
use crate::{AppState, store::SavedResult};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use tauri::{Emitter, State};
use triage_core::SideRequirement;

/* ───────────────────────── 构建 ───────────────────────── */

#[derive(Deserialize)]
pub struct BuildRequest {
    pub client_root: String,
    pub out_dir: String,
    #[serde(default)]
    pub world_name: Option<String>,
    pub loader: triage_core::Loader,
    #[serde(default)]
    pub loader_version: Option<String>,
    #[serde(default)]
    pub game_version: Option<String>,
    pub java_path: String,
    #[serde(default)]
    pub copy_dirs: Vec<String>,
    /// 已明确选择复制目录；为真时空列表表示不复制任何目录。
    #[serde(default)]
    pub copy_dirs_resolved: bool,
    /// 复制规格（新）。为空表示沿用 `copy_dirs` 的等价规格
    #[serde(default)]
    pub copy_specs: Vec<triage_config::CopySpec>,
    pub jvm: triage_config::JvmConfig,
    pub properties: triage_config::ServerPropertiesDefaults,
    #[serde(default)]
    pub verify_launch: bool,
    /// 开服检测：真的跑一次服务端，失败时把日志与诊断交出来。
    ///
    /// 与 `verify_launch` 的区别在**失败之后怎么办**：
    /// `verify_launch` 只回报一个布尔（能不能开服），
    /// 这个开关还要求把「为什么开不了」整理成能直接问 AI 的一页。
    /// 两者共用同一次启动，不重复跑。
    #[serde(default)]
    pub check_launch: bool,
    #[serde(default)]
    pub zip_after: bool,
    /// 仅输出压缩包，构建目录使用独立临时目录。
    #[serde(default)]
    pub zip_only: bool,
    /// 服务端图标（`server-icon.png`）的来源图片路径。
    ///
    /// 为空表示不生成——刻意不内置默认图：作者没选图标说明他不在乎，
    /// 塞一张无关的默认图反而让人以为是自己的。
    #[serde(default)]
    pub server_icon: Option<String>,
    /// 勾选「同意 EULA」。开启启动验证时只有它能让服务端真的跑完一次。
    #[serde(default)]
    pub accept_eula: bool,
    /// 用户已知风险、坚持用这个 Java 继续。
    ///
    /// 这是 Java 版本**阻断的逃生舱**，不是绕过校验的后门：
    /// 本机只装了低版本 Java、或用户明确知道自己要用哪个运行时（比如
    /// 想用 Java 22 开 1.20.1 的服）时，得有一条能走下去的路，
    /// 否则他会被永久卡在预检查这一步。为 `true` 时跳过阻断，
    /// 把原来那条警告原样写进 `warnings`，用户仍能看到风险提示。
    #[serde(default)]
    pub accept_java_risk: bool,
    /// 用户明确确认将待确认项一起复制；不改变分类标签及证据。
    #[serde(default)]
    pub include_unresolved: bool,
    /// 确认所对应的完整扫描标识，必须与后端保存结果一致。
    #[serde(default)]
    pub classification_run_id: Option<u64>,
    #[serde(default)]
    pub classification_finished_at: Option<String>,
    /// 前端提供的模组名单；命令入口仍按后端完整分类重新校验和推导。
    #[serde(default)]
    pub server_mods: Vec<String>,
    /// 已提供完整分类名单；为真时空列表也有明确含义，不再回退。
    #[serde(default)]
    pub server_mods_resolved: bool,

    /// 命令层在解析扫描结果时累积的警告（不从前端传，不序列化）。
    #[serde(skip)]
    pub scan_warnings: Vec<String>,
    #[serde(skip)]
    pub jar_digests: Option<std::collections::BTreeMap<String, String>>,
}

pub(super) fn validate_world_copy_specs(
    specs: &[triage_config::CopySpec],
    client: &std::path::Path,
    output: &std::path::Path,
) -> Result<(), String> {
    let saves_real = crate::path_probe::resolve_path(&client.join("saves"))?;
    let world_real = crate::path_probe::resolve_path(&output.join("World"))?;
    for spec in specs {
        let source = spec.source.replace('\\', "/");
        let target = spec.target().replace('\\', "/");
        let source_first = source
            .split('/')
            .find(|s| !s.is_empty() && *s != ".")
            .unwrap_or("");
        let target_first = target
            .split('/')
            .find(|s| !s.is_empty() && *s != ".")
            .unwrap_or("");
        let source_real = crate::path_probe::resolve_path(&client.join(&source))?;
        let target_real = crate::path_probe::resolve_path(&output.join(&target))?;
        if source_first.is_empty()
            || source_first.eq_ignore_ascii_case("saves")
            || crate::path_probe::contains_path(&saves_real, &source_real)
        {
            return Err(
                "选择存档时不能同时复制 saves 或整个客户端目录，请取消对应复制目录选择。".into(),
            );
        }
        if target_first.is_empty()
            || target_first.eq_ignore_ascii_case("World")
            || crate::path_probe::contains_path(&world_real, &target_real)
            || crate::path_probe::contains_path(&target_real, &world_real)
        {
            return Err("复制规格不能写入输出根目录或 World，请修改目标路径。".into());
        }
    }
    Ok(())
}

pub(super) fn preflight_world(
    client: &std::path::Path,
    world_name: Option<&str>,
    specs: &[triage_config::CopySpec],
    output: &std::path::Path,
    cancel: &dyn Fn() -> bool,
    scan_tree: bool,
) -> Result<Option<PathBuf>, String> {
    let Some(name) = world_name else {
        return Ok(None);
    };
    crate::builder::reject_world_link_ancestors(output)?;
    triage_config::copyspec::validate_all(specs)?;
    validate_world_copy_specs(specs, client, output)?;
    let source = crate::builder::validate_world(client, name, cancel, scan_tree)?;
    let src_real = crate::path_probe::resolve_path(&source)?;
    let out_real = crate::path_probe::resolve_path(output)?;
    if crate::path_probe::contains_path(&src_real, &out_real)
        || crate::path_probe::contains_path(&out_real, &src_real)
    {
        return Err("输出路径与原存档重叠，请选择独立目录。".into());
    }
    match std::fs::symlink_metadata(output) {
        Ok(meta) if !meta.is_dir() || crate::builder::world_is_link(&meta) => {
            return Err("输出路径不是安全的普通目录。".into());
        }
        Ok(_) => {
            for item in std::fs::read_dir(output).map_err(|e| format!("无法检查输出目录：{e}"))?
            {
                let item = item.map_err(|e| format!("无法检查输出目录：{e}"))?;
                if item
                    .file_name()
                    .to_string_lossy()
                    .eq_ignore_ascii_case("World")
                {
                    return Err("输出目录已存在 World（含大小写变体或链接），为保护数据已停止，请选择其他输出目录。".into());
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("无法检查输出目录：{e}")),
    }
    Ok(Some(source))
}

pub(super) fn validate_mods_copy_specs(
    specs: &[triage_config::CopySpec],
    output: &std::path::Path,
) -> Result<(), String> {
    triage_config::copyspec::validate_all(specs)?;
    let mods = crate::path_probe::resolve_path(&output.join("mods"))?;
    for spec in specs {
        let target = spec.target().replace('\\', "/");
        let resolved = crate::path_probe::resolve_path(&output.join(target))?;
        if crate::path_probe::contains_path(&mods, &resolved)
            || crate::path_probe::contains_path(&resolved, &mods)
        {
            return Err("复制规格可能写入服务端 mods，请修改目标路径后重试。".into());
        }
    }
    Ok(())
}

pub(super) fn build_copy_specs(req: &BuildRequest) -> Vec<triage_config::CopySpec> {
    triage_config::resolve_copy_specs(&req.copy_specs, &req.copy_dirs, req.copy_dirs_resolved)
}

/// 从后端完整分类推导名单，前端的名单和零名单都不能绕过待确认检查。
pub(super) fn resolve_saved_build_mods(
    req: &mut BuildRequest,
    saved: &SavedResult,
    overrides: &triage_config::OverrideTable,
    latest_scan: u64,
) -> Result<(), String> {
    let expected_mods =
        crate::path_probe::resolve_path(&PathBuf::from(&req.client_root).join("mods"))?;
    let client = crate::path_probe::resolve_path(&PathBuf::from(&req.client_root))?;
    let saved_dir = crate::path_probe::resolve_path(&PathBuf::from(&saved.directory))?;
    if saved.cancelled || saved.profiles.is_empty() {
        return Err("分类结果不完整，请先完成当前实例的模组分类。".into());
    }
    if saved_dir != expected_mods && saved_dir != client {
        return Err("分类目录与当前实例不一致，请重新分类后再生成。".into());
    }
    if latest_scan != 0 && latest_scan != saved.run_id {
        return Err("分类结果已失效，请完成本轮分类后重新确认。".into());
    }
    let requirements: Vec<_> = saved
        .profiles
        .iter()
        .map(|profile| {
            let requirement = overrides.get(&profile.mod_id).map_or_else(
                || {
                    // 已撤销的人工结论不能重新当作自动基线使用。
                    if profile.overridden
                        || profile
                            .verdict
                            .supporting
                            .iter()
                            .chain(&profile.verdict.dissenting)
                            .chain(&profile.verdict.inconclusive)
                            .any(|evidence| evidence.provider == "manual")
                    {
                        SideRequirement::Unresolved
                    } else {
                        profile.verdict.requirement
                    }
                },
                |entry| entry.requirement,
            );
            (profile, requirement)
        })
        .collect();
    let pending = requirements
        .iter()
        .any(|(_, side)| *side == SideRequirement::Unresolved);
    if pending
        && (!req.include_unresolved
            || latest_scan == 0
            || req.classification_run_id != Some(saved.run_id)
            || req.classification_finished_at.as_deref() != Some(saved.finished_at.as_str()))
    {
        return Err("存在待确认模组，请完成当前实例分类并明确确认保留待确认项后再生成。".into());
    }
    req.server_mods = requirements
        .into_iter()
        .filter(|(_, side)| {
            *side == SideRequirement::BothSides
                || (req.include_unresolved && *side == SideRequirement::Unresolved)
        })
        .map(|(profile, _)| profile.file_name.clone())
        .collect();
    req.server_mods_resolved = true;
    Ok(())
}

pub(super) fn validate_scanned_mods(
    mods_dir: &std::path::Path,
    profiles: &[triage_core::ModProfile],
) -> Result<(), String> {
    let mut scanned: Vec<_> = profiles
        .iter()
        .map(|profile| (profile.file_name.clone(), profile.file_size))
        .collect();
    let mut current = Vec::new();
    let entries = std::fs::read_dir(mods_dir)
        .map_err(|e| format!("无法检查客户端模组目录，请重新分类：{e}"))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("无法检查客户端模组目录，请重新分类：{e}"))?;
        let path = entry.path();
        if !path
            .extension()
            .and_then(|value| value.to_str())
            .is_some_and(|value| value.eq_ignore_ascii_case("jar"))
        {
            continue;
        }
        let metadata = std::fs::metadata(&path)
            .map_err(|e| format!("无法检查模组 {}，请重新分类：{e}", path.display()))?;
        if metadata.is_file() {
            current.push((
                entry.file_name().to_string_lossy().into_owned(),
                metadata.len(),
            ));
        }
    }
    scanned.sort_unstable();
    current.sort_unstable();
    if scanned != current {
        return Err("客户端模组文件已变化，请重新分类后再生成。".into());
    }
    Ok(())
}

pub(super) fn existing_mod_matches(
    path: &std::path::Path,
    expected: &str,
    cancel: &dyn Fn() -> bool,
) -> Result<bool, String> {
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("检查现有模组失败：{e}")),
        Ok(meta) if !meta.is_file() || meta.file_type().is_symlink() => Err(format!(
            "目标模组 {} 不是普通文件，已保留。",
            path.display()
        )),
        Ok(_) => {
            if crate::scanner::digest_file(path, cancel)? != expected {
                return Err(format!(
                    "目标模组 {} 与分类内容不同，已保留原文件；请检查或选择空目录。",
                    path.display()
                ));
            }
            Ok(true)
        }
    }
}

pub(super) fn copy_verified_mod(
    src: &std::path::Path,
    dst: &std::path::Path,
    expected: &str,
    cancel: &dyn Fn() -> bool,
) -> Result<(), String> {
    use sha2::{Digest, Sha256};
    use std::io::{Read, Write};
    let mut input = std::fs::File::open(src).map_err(|e| format!("读取模组失败：{e}"))?;
    let (temp, mut output) =
        crate::output::open_unique_temp(dst).map_err(|e| format!("创建临时文件失败：{e}"))?;
    let result = (|| {
        let mut hash = Sha256::new();
        let mut buf = vec![0u8; 65536];
        loop {
            if cancel() {
                return Err("操作已取消。".to_owned());
            }
            let n = input
                .read(&mut buf)
                .map_err(|e| format!("读取模组失败：{e}"))?;
            if n == 0 {
                break;
            }
            output
                .write_all(&buf[..n])
                .map_err(|e| format!("复制模组失败：{e}"))?;
            hash.update(&buf[..n]);
        }
        output.flush().map_err(|e| format!("写入模组失败：{e}"))?;
        let mut actual = String::with_capacity(64);
        for byte in hash.finalize() {
            use std::fmt::Write as _;
            write!(actual, "{byte:02x}").expect("写入字符串不会失败");
        }
        if actual != expected {
            return Err("模组内容已变化，请重新分类。".into());
        }
        if cancel() {
            return Err("操作已取消。".into());
        }
        std::fs::hard_link(&temp, dst).map_err(|e| format!("发布模组失败：{e}"))?;
        Ok(())
    })();
    drop(output);
    let _ = std::fs::remove_file(&temp);
    result
}

pub(super) fn saved_digests(
    saved: &SavedResult,
) -> Result<std::collections::BTreeMap<String, String>, String> {
    saved
        .jar_digests
        .clone()
        .ok_or_else(|| "旧分类结果缺少文件身份，请重新完整分类后再生成。".into())
}

pub(super) fn validate_snapshot(
    dir: &std::path::Path,
    expected: &std::collections::BTreeMap<String, String>,
    cancel: &dyn Fn() -> bool,
) -> Result<(), String> {
    if crate::scanner::jar_snapshot(dir, cancel)? != *expected {
        return Err("客户端模组文件已变化，请重新分类后再生成。".into());
    }
    Ok(())
}

/// 缺省空名单才允许兼容回退，明确空名单不能被解释成「复制全部」。
pub(super) fn server_mods_need_fallback(server_mods: &[String], resolved: bool) -> bool {
    !resolved && server_mods.is_empty()
}

pub(super) fn select_build_mods(
    jars: Vec<PathBuf>,
    wanted: &[String],
    resolved: bool,
) -> Vec<PathBuf> {
    if server_mods_need_fallback(wanted, resolved) {
        return jars;
    }
    jars.into_iter()
        .filter(|path| {
            let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase());
            name.is_some_and(|name| wanted.iter().any(|w| w.to_lowercase() == name))
        })
        .collect()
}

/// 明确零模组也不能代替用户清空旧目录，但必须提示已有 jar 仍会留在服务端。
pub(super) fn empty_selection_existing_mods_warning(mods_dir: &std::path::Path) -> Option<String> {
    match std::fs::read_dir(mods_dir) {
        Ok(entries) => entries
            .flatten()
            .map(|entry| entry.path())
            .any(|path| {
                path.is_file()
                    && path.extension().and_then(|s| s.to_str())
                        .is_some_and(|s| s.eq_ignore_ascii_case("jar"))
            })
            .then(|| "分类结果中没有需要复制到服务端的模组，但输出目录已有 jar，已原样保留。若需要不含模组的服务端，请选择新的空目录或手动清理旧模组。".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => Some(format!("本轮无需复制模组，但无法检查输出目录中的旧模组：{e}。请手动确认已有文件。")),
    }
}

/// 构建阶段。与前端 `BuildStage` 联合类型逐个对齐（`kind` 用 kebab-case）。
#[derive(Serialize, Clone)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum BuildStage {
    Precheck {
        message: String,
    },
    ResolveLoader {
        loader: triage_core::Loader,
    },
    DownloadInstaller {
        url: String,
        done: u64,
        total: u64,
    },
    InstallServer {
        message: String,
    },
    CopyMods {
        done: usize,
        total: usize,
    },
    CopyConfigs {
        done: usize,
        total: usize,
        current: String,
    },
    WriteScripts {
        message: String,
    },
    FirstLaunch {
        message: String,
    },
    VerifyLaunch {
        message: String,
    },
    Packaging {
        message: String,
    },
    Done {
        out_dir: String,
        zip: Option<String>,
    },
    Failed {
        stage_label: String,
        error: String,
        retryable: bool,
    },
}

#[derive(Serialize)]
pub struct BuildResult {
    pub run_id: u64,
    pub out_dir: String,
    pub zip_path: Option<String>,
    pub copied_mods: usize,
    pub copied_configs: usize,
    pub warnings: Vec<String>,
    /// 是否真的启动验证过并等到就绪标志。没验证过、或只跑了首次启动，都是 false
    pub launch_verified: bool,
    /// 启动验证日志，失败时这是唯一有用的排查入口
    pub launch_log: Option<String>,
    /// 开服检测：真的跑了一次服务端并失败了
    pub launch_failed: bool,
    /// 失败诊断。只有 `launch_failed` 为 true 时才有值。
    ///
    /// 界面上会把它铺成一整页，让用户能把日志与关键行一起复制去问 AI。
    pub diagnosis: Option<LaunchDiagnosis>,
}

/// 开服检测失败的结构化诊断，直接映射到前端那一页。
#[derive(Serialize)]
pub struct LaunchDiagnosis {
    /// 故障类别标识，用于界面选图标与配色
    pub kind: String,
    /// 故障类别的中文标题
    pub title: String,
    /// 一句话说清发生了什么
    pub summary: String,
    /// 下一步该怎么做（能直接执行的动作，不是「请检查」）
    pub advice: String,
    /// 从日志里抽出的关键行，已去重限长
    pub highlights: Vec<String>,
    /// 日志里点名到的模组
    pub mods: Vec<String>,
    /// 日志全文（带长度上限，见 `read_log_for_report`）
    pub log_text: String,
    /// 日志文件在磁盘上的路径，用户也可以直接打开它
    pub log_path: String,
}

impl LaunchDiagnosis {
    /// 从诊断结果 + 日志原文组装成前端结构。
    fn build(d: crate::diagnose::Diagnosis, log_text: String, log_path: String) -> Self {
        Self {
            kind: format!("{:?}", d.kind),
            title: d.kind.title().to_string(),
            summary: d.summary,
            advice: d.kind.advice().to_string(),
            highlights: d.highlights,
            mods: d.mods,
            log_text,
            log_path,
        }
    }
}

/// 构建服务端。
///
/// 完整流水线：预检查 → 解析加载器版本 → 下载并运行官方安装器
/// → 按分类结果复制模组 → 复制配置目录 → 写启动文件
/// → （可选）首次启动 + 验证启动 → （可选）打包 zip。
///
/// 每个阶段失败都返回能在当前界面直接看懂的失败原因，并保留已完成的产物，
/// 用户修好问题后重新点构建即可从该阶段继续，不需要从头再来。
#[tauri::command]
pub async fn start_build(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    request: BuildRequest,
) -> Result<BuildResult, String> {
    /*
     * ⚠ **重入保护。**
     *
     * 前端「开始搭建」的禁用只依赖前端状态。而双击、或构建中重开窗口
     * 后再点一次，都会发来第二个 `start_build`：两个 Java 安装器
     * 同时往同一个 `out_dir` 写、两个 `pack_zip` 同时写同一个 zip，
     * 最后各自返回「成功」——用户拿到一个内容不确定的目录。
     *
     * 用 RAII guard 而不是手写「开头 set、结尾 clear」：本函数有
     * 十几条提前返回路径（预检查失败、取消、安装失败…），漏一条就会
     * 让后续构建被永久拒绝。Drop 在任何退出路径上都会复位。
     */
    let Some(_build_running) = crate::BuildRunningGuard::try_acquire(state.build_running()) else {
        return Err("上一次构建还没结束，请等它完成或先点「停止」。".into());
    };

    let Some(_apply_guard) = crate::ApplyRunningGuard::try_acquire(state.apply_running()) else {
        return Err("正在复制分类结果，请等待复制完成后再生成。".into());
    };

    let run_id = RUN_SEQ.fetch_add(1, Ordering::SeqCst) + 1;
    state.build_cancel().store(false, Ordering::SeqCst);

    // 无论调用方是否提供名单，都由后端核对完整分类与本次确认。
    // 与扫描共用运行保护，防止校验后启动重扫导致确认在复制前过期。
    let Some(_scan_guard) = crate::ScanRunningGuard::try_acquire(state.scan_running()) else {
        return Err("正在分类，请等待分类完成后重新确认并生成。".into());
    };
    let app_cb = app.clone();
    let emit = move |stage: BuildStage| {
        let _ = app_cb.emit("build-progress", BuildProgressPayload { run_id, stage });
    };
    emit(BuildStage::Precheck {
        message: "检查模组身份".into(),
    });
    let mut req = request;
    let saved = state
        .store()
        .load_result()
        .ok_or("没有可用的完整分类结果，请先完成当前实例的模组分类。")?;
    resolve_saved_build_mods(
        &mut req,
        &saved,
        &state.config().overrides,
        super::scan::current_scan_run_id(),
    )?;

    let expected = saved_digests(&saved)?;
    let mods_dir = PathBuf::from(&req.client_root).join("mods");
    let profiles = saved.profiles.clone();
    let check_expected = expected.clone();
    let check_cancel = state.build_cancel().clone();
    tokio::task::spawn_blocking(move || {
        validate_scanned_mods(&mods_dir, &profiles)?;
        validate_snapshot(&mods_dir, &check_expected, &|| {
            check_cancel.load(Ordering::SeqCst)
        })
    })
    .await
    .map_err(|e| format!("检查模组身份失败：{e}"))??;
    req.jar_digests = Some(expected);

    let cancel_flag = std::sync::Arc::clone(state.build_cancel());
    let cancel: crate::scanner::CancelFn =
        std::sync::Arc::new(move || cancel_flag.load(Ordering::SeqCst));

    // 构建里既有阻塞文件操作，又有异步下载和子进程；整体放进 async 流程，
    // 阻塞部分各自用 spawn_blocking 包起来，避免占住运行时线程。
    let requested_out_dir = req.out_dir.clone();
    let result = build_server(req, emit, app.clone(), run_id, cancel).await?;

    let mut out = result;
    out.run_id = run_id;

    // 记住输出目录；客户端根目录单独记，别覆盖成输出目录
    state.mutate_config(|c| {
        c.paths.last_build_dir = Some(requested_out_dir);
    });

    Ok(out)
}

/// 构建进度事件。
#[derive(Serialize, Clone)]
pub struct BuildProgressPayload {
    pub run_id: u64,
    pub stage: BuildStage,
}

/// 构建输入校验的结果。
#[derive(Debug, PartialEq, Eq)]
pub(super) enum JavaCheck {
    /// 版本够用，什么都不用说
    Ok,
    /// 能继续，但要让用户知道风险（目前只有「版本偏高」与「用户已确认风险」两种）
    Warn(String),
    /// 必须停下，附可操作的错误文案
    Blocked(String),
}

/// 加载器是否是本程序支持自动生成服务端的那几种。
///
/// 只有 Fabric / Forge / NeoForge 有可用的官方服务端安装方式。
/// Quilt 没有官方服务端安装器；Unknown 连该下哪个安装器都不知道。
///
/// 返回 `Err` 时要给**用户能读懂并且能照做**的话，不是「不支持的加载器」。
pub(super) fn check_loader_supported(loader: triage_core::Loader) -> Result<(), String> {
    match loader {
        triage_core::Loader::Fabric
        | triage_core::Loader::Forge
        | triage_core::Loader::NeoForge => Ok(()),
        triage_core::Loader::Quilt => Err(
            "本程序不支持 Quilt 服务端，只能复制模组，需要你自己安装 Quilt 服务端。".to_string(),
        ),
        triage_core::Loader::Unknown => Err(
            "没能识别出加载器，无法自动生成正确的服务端。请先确认这个整合包的加载器。".to_string(),
        ),
    }
}

/// 校验选中的 Java 是否够跑这个游戏版本的服务端。
///
/// **这是最容易「差一个小版本就崩」的地方**：1.20.4 要 17、1.20.5 起要 21。
/// 用 17 去开 1.20.6 的服，服务端在启动阶段就退出，报的是 Java 自己的
/// `UnsupportedClassVersionError`，用户很难把它和「选错 Java」联系起来。
///
/// 这里只负责**取数**：从游戏版本算要求、从 java.exe 读出实际主版本，
/// 然后把判断交给纯函数 [`judge_java_major`]。分成两层是因为取数要跑
/// 一次 `java -version` 子进程，而「拦还是放」的判断必须能被测试逐个断言——
/// 一台没装 Java 17 的机器上，测不了「Java 17 开 1.20.6 会被拦住」。
pub(super) fn check_java_version(
    game_version: &str,
    java: &std::path::Path,
    accept_risk: bool,
) -> JavaCheck {
    let required = crate::builder::required_java_for(game_version);
    let runtime = crate::java::inspect(java, "manual");
    if runtime.as_ref().is_some_and(|runtime| runtime.arch == "32") {
        return judge_java_architecture(accept_risk);
    }
    judge_java_major(
        game_version,
        required,
        runtime.map(|runtime| runtime.major),
        accept_risk,
    )
}

/// 32 位 Java 需要独立风险确认，不能仅凭主版本显示适配。
pub(super) fn judge_java_architecture(accept_risk: bool) -> JavaCheck {
    let message = "当前选择的是 32 位 Java，地址空间有限，可能无法分配服务端所需内存。建议安装并选择与游戏版本匹配的 64 位 JDK。";
    if accept_risk {
        JavaCheck::Warn(format!(
            "{message}你已确认承担风险继续；本程序不会替换 Java。"
        ))
    } else {
        JavaCheck::Blocked(format!("{message}如确需继续，请先明确确认 Java 风险。"))
    }
}

/// 根据要求版本与实际版本决定「放行 / 警告 / 阻断」。
///
/// 三种出口：
/// - 版本够用 → `Ok`
/// - 版本偏低 → `Blocked`（文案给出可执行的三条路），除非 `accept_risk`
/// - 版本偏高 → `Warn`。**这个方向不阻断**：向后兼容是常态，
///   拦下来会挡住「用 Java 21 跑 1.20.1」这种最常见的好路径。
///
/// 任一版本号取不到时都返回 `Ok`（既不猜也不阻断）：
/// 那时任何阈值都是编的，而阻断是破坏性操作。
pub(super) fn judge_java_major(
    game_version: &str,
    required: Option<u32>,
    actual: Option<u32>,
    accept_risk: bool,
) -> JavaCheck {
    let (Some(required), Some(actual)) = (required, actual) else {
        return JavaCheck::Ok;
    };

    // 用 match 的 guard 而不是 if-else 链：四种情况的**优先级**在这里是
    // 判定语义的一部分（低于要求 > 高于要求 > 正好相等），
    // 写成 guard 后一眼能看出「先比下界、再比上界」，也满足 clippy 的
    // `if_same_then_else` / `manual_let_else` 系列规则。
    match actual.cmp(&required) {
        std::cmp::Ordering::Less => {
            let baseline = format!(
                "Minecraft {game_version} 需要 Java {required}，当前选择的是 Java {actual}。"
            );

            if accept_risk {
                JavaCheck::Warn(format!(
                    "{baseline}你已确认要承担风险继续，程序不再阻断。\
                     服务端很可能在启动阶段直接退出（报 UnsupportedClassVersionError）。\
                     若启动验证失败，优先换成 Java {required} 或更高版本再试。"
                ))
            } else {
                JavaCheck::Blocked(format!(
                    "{baseline}请重新选择 Java {required} 或更高版本。\
                     下一步：安装 Java {required} 或更高版本的 64 位 JDK，\
                     然后点击「重新扫描」；也可以直接手动指定 java.exe。"
                ))
            }
        }
        std::cmp::Ordering::Greater => JavaCheck::Warn(format!(
            "选中的 Java {actual} 高于 Minecraft {game_version} 要求的 Java {required}。\
             多数情况下可以正常运行；若启动验证失败，优先换成 Java {required} 再试。"
        )),
        std::cmp::Ordering::Equal => JavaCheck::Ok,
    }
}

/// 某个阶段失败时：先发一条失败事件，再把错误原样交回调用方。
///
/// 单独抽出来是因为每个阶段的失败处理都一样，
/// 复制粘贴六遍迟早会漏掉某一次 emit，界面就会卡在「进行中」。
pub(super) fn stage_fail(emit: &impl Fn(BuildStage), stage_label: &str, message: String) -> String {
    emit(BuildStage::Failed {
        stage_label: stage_label.to_string(),
        error: message.clone(),
        retryable: true,
    });
    message
}

pub(super) fn validate_zip_staging_base(
    base: &std::path::Path,
    client: &std::path::Path,
) -> Result<(), String> {
    let base = crate::path_probe::resolve_path(base)?;
    let client = crate::path_probe::resolve_path(client)?;
    if crate::path_probe::contains_path(&client, &base) {
        return Err("系统临时目录位于客户端实例中，请调整系统临时目录后重试。".into());
    }
    Ok(())
}

pub(super) fn create_zip_staging(
    base: &std::path::Path,
    run_id: u64,
    client: Option<&std::path::Path>,
) -> Result<PathBuf, String> {
    for attempt in 0..1000 {
        let path = base.join(format!(
            "modtriage-build-{}-{run_id}-{attempt}",
            std::process::id()
        ));
        if let Some(client) = client {
            if let Some(message) = out_dir_overlaps_client(&path, client) {
                return Err(message);
            }
            validate_build_real_paths(&path, client)?;
        }
        match std::fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(format!("创建临时目录失败：{e}")),
        }
    }
    Err("临时目录重名过多，请检查系统临时目录。".into())
}

pub(super) fn cleanup_zip_staging(
    staging: &std::path::Path,
    zip_path: Option<&str>,
) -> Result<Option<String>, String> {
    if zip_path.is_none() {
        return Err(format!(
            "未能生成压缩包；临时文件保留在：{}",
            staging.display()
        ));
    }
    Ok(std::fs::remove_dir_all(staging).err().map(|e| {
        format!(
            "压缩包已生成，但未能清理临时目录 {}：{e}",
            staging.display()
        )
    }))
}

pub(super) async fn preflight_zip_only(
    req: &BuildRequest,
    cancel: crate::scanner::CancelFn,
) -> Result<(), String> {
    let output = PathBuf::from(&req.out_dir);
    let client = PathBuf::from(&req.client_root);
    crate::path_probe::validate_empty_server_output(&output)?;
    if !client.is_dir() {
        return Err(format!("客户端目录不存在：{}", client.display()));
    }
    let java = PathBuf::from(&req.java_path);
    if !java.is_file() {
        return Err(format!("Java 不存在：{}", java.display()));
    }
    let version = req
        .game_version
        .as_deref()
        .filter(|v| !v.trim().is_empty())
        .ok_or("没有识别出游戏版本，无法下载对应加载器。")?;
    check_loader_supported(req.loader)?;
    if let Some(message) = out_dir_overlaps_client(&output, &client) {
        return Err(message);
    }
    validate_build_real_paths(&output, &client)?;
    validate_mods_copy_specs(&build_copy_specs(req), &output)?;
    if let Some(name) = req.world_name.clone() {
        let client = client.clone();
        let output = output.clone();
        let specs = build_copy_specs(req);
        let cancel = cancel.clone();
        tokio::task::spawn_blocking(move || {
            preflight_world(&client, Some(&name), &specs, &output, cancel.as_ref(), true)
        })
        .await
        .map_err(|e| format!("存档预检查任务失败：{e}"))??;
    }
    if cancel() {
        return Err("构建已取消。".into());
    }
    if let JavaCheck::Blocked(message) = check_java_version(version, &java, req.accept_java_risk) {
        return Err(message);
    }
    if cancel() {
        return Err("构建已取消。".into());
    }
    crate::path_probe::validate_empty_server_output(&output)
}

pub(super) async fn build_server(
    mut req: BuildRequest,
    emit: impl Fn(BuildStage) + Send + Sync,
    app_for_progress: tauri::AppHandle,
    run_id: u64,
    cancel: crate::scanner::CancelFn,
) -> Result<BuildResult, String> {
    let output = PathBuf::from(&req.out_dir);
    crate::path_probe::validate_empty_server_output(&output)
        .map_err(|e| stage_fail(&emit, "预检查", e))?;
    let copy_emit: std::sync::Arc<dyn Fn(BuildStage) + Send + Sync> =
        std::sync::Arc::new(move |stage| {
            let _ = app_for_progress.emit("build-progress", BuildProgressPayload { run_id, stage });
        });
    if !req.zip_only {
        return build_server_inner(req, &emit, copy_emit, run_id, cancel, None).await;
    }
    preflight_zip_only(&req, cancel.clone())
        .await
        .map_err(|e| stage_fail(&emit, "预检查", e))?;
    let temp_base = std::env::temp_dir();
    let client = PathBuf::from(&req.client_root);
    validate_zip_staging_base(&temp_base, &client).map_err(|e| stage_fail(&emit, "预检查", e))?;
    if cancel() {
        return Err(stage_fail(&emit, "准备目录", "构建已取消。".into()));
    }
    std::fs::create_dir_all(&output)
        .map_err(|e| stage_fail(&emit, "准备目录", format!("创建输出目录失败：{e}")))?;
    crate::path_probe::validate_empty_server_output(&output)
        .map_err(|e| stage_fail(&emit, "准备目录", e))?;
    let staging = create_zip_staging(&temp_base, run_id, Some(&client))
        .map_err(|e| stage_fail(&emit, "准备目录", e))?;
    req.out_dir = staging.display().to_string();
    req.zip_after = true;
    let result =
        build_server_inner(req, &emit, copy_emit, run_id, cancel.clone(), Some(&output)).await;
    match result {
        Err(e) => Err(stage_fail(
            &emit,
            "生成服务端",
            format!("{e}；临时文件保留在：{}", staging.display()),
        )),
        Ok(mut result) => {
            if cancel() {
                return Err(stage_fail(
                    &emit,
                    "打包",
                    format!(
                        "构建已取消；临时文件保留在：{}；已生成的压缩包：{}",
                        staging.display(),
                        result.zip_path.as_deref().unwrap_or("无")
                    ),
                ));
            }
            finalize_zip_only_result(&mut result, &staging, &output).map_err(|e| {
                stage_fail(
                    &emit,
                    "打包",
                    format!("{e}。{}", result.warnings.join("；")),
                )
            })?;
            if !result.launch_failed {
                emit(BuildStage::Done {
                    out_dir: result.out_dir.clone(),
                    zip: result.zip_path.clone(),
                });
            }
            Ok(result)
        }
    }
}

/// 验证失败时保留暂存目录中的日志；成功才清理并移除已失效的日志路径。
pub(super) fn finalize_zip_only_result(
    result: &mut BuildResult,
    staging: &std::path::Path,
    output: &std::path::Path,
) -> Result<(), String> {
    if result.launch_failed {
        result.warnings.push(format!(
            "启动验证失败，压缩包不是已验证成功的服务端；诊断日志与临时文件保留在：{}",
            staging.display()
        ));
    } else {
        if let Some(warning) = cleanup_zip_staging(staging, result.zip_path.as_deref())? {
            result.warnings.push(warning);
        }
        result.launch_log = None;
        if let Some(diagnosis) = &mut result.diagnosis {
            diagnosis.log_path.clear();
        }
    }
    result.out_dir = output.display().to_string();
    Ok(())
}

pub(super) fn accept_eula(path: &std::path::Path) -> Result<(), String> {
    let body =
        "# 使用本服务端即表示你同意 Minecraft EULA：https://aka.ms/MinecraftEULA\neula=true\n";
    match std::fs::read_to_string(path) {
        Ok(existing) => {
            if existing.lines().any(|line| line.trim() == "eula=true") {
                return Ok(());
            }
            use std::io::Write;
            let (temporary, mut file) = crate::output::open_unique_temp(path)
                .map_err(|e| format!("准备更新 eula.txt 失败：{e}"))?;
            let result = file.write_all(body.as_bytes()).and_then(|()| {
                drop(file);
                std::fs::rename(&temporary, path)
            });
            if result.is_err() {
                let _ = std::fs::remove_file(&temporary);
            }
            result.map_err(|e| format!("更新 eula.txt 失败：{e}"))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            use std::io::Write;
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)
                .map_err(|e| format!("创建 eula.txt 失败：{e}"))?;
            file.write_all(body.as_bytes())
                .map_err(|e| format!("写入 eula.txt 失败：{e}"))
        }
        Err(e) => Err(format!("读取 eula.txt 失败，原文件未修改：{e}")),
    }
}

pub(super) fn prepare_build_directories(
    output: &std::path::Path,
    cancel: &dyn Fn() -> bool,
) -> Result<(), String> {
    if cancel() {
        return Err("构建已取消。".into());
    }
    std::fs::create_dir_all(output)
        .map_err(|e| format!("创建目录失败 {}：{e}", output.display()))?;
    crate::path_probe::validate_empty_server_output(output)?;
    let paths = crate::builder::server_paths(output);
    for dir in [&paths.mods, &paths.config] {
        if cancel() {
            return Err("构建已取消。".into());
        }
        std::fs::create_dir(dir).map_err(|e| format!("创建目录失败 {}：{e}", dir.display()))?;
    }
    Ok(())
}

type InstallFuture<'a> =
    std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send + 'a>>;
pub(super) struct BuildServices {
    pub install: for<'a> fn(crate::installer::InstallRequest<'a>) -> InstallFuture<'a>,
    pub launch_budget: Option<std::time::Duration>,
}

pub(super) async fn build_server_inner(
    req: BuildRequest,
    emit: impl Fn(BuildStage) + Send + Sync,
    copy_emit: std::sync::Arc<dyn Fn(BuildStage) + Send + Sync>,
    run_id: u64,
    cancel: crate::scanner::CancelFn,
    zip_output: Option<&std::path::Path>,
) -> Result<BuildResult, String> {
    build_server_inner_with_services(
        req,
        emit,
        copy_emit,
        run_id,
        cancel,
        zip_output,
        BuildServices {
            install: |request| Box::pin(crate::installer::install(request)),
            launch_budget: None,
        },
    )
    .await
}

/// 下载与进度是外部边界；编排和所有成功出口在生产与受控回归中共用。
pub(super) async fn build_server_inner_with_services(
    req: BuildRequest,
    emit: impl Fn(BuildStage) + Send + Sync,
    copy_emit: std::sync::Arc<dyn Fn(BuildStage) + Send + Sync>,
    _run_id: u64,
    cancel: crate::scanner::CancelFn,
    zip_output: Option<&std::path::Path>,
    services: BuildServices,
) -> Result<BuildResult, String> {
    use crate::builder::server_paths;

    crate::path_probe::validate_empty_server_output(std::path::Path::new(&req.out_dir))
        .map_err(|e| stage_fail(&emit, "预检查", e))?;
    if let Some(output) = zip_output {
        crate::path_probe::validate_empty_server_output(output)
            .map_err(|e| stage_fail(&emit, "预检查", e))?;
    }
    let mut warnings: Vec<String> = Vec::new();
    // 命令层解析扫描结果时累积的警告先带进来，
    // 否则「上次结果目录对不上」这类提示会在这里被丢掉
    warnings.extend(req.scan_warnings.iter().cloned());
    let mut launch_verified = false;
    let mut launch_log: Option<String> = None;
    // 开服检测：真的跑了一次服务端但没起来。与「启动验证通过」互斥。
    let mut launch_failed = false;
    let mut diagnosis: Option<LaunchDiagnosis> = None;

    // ── 预检查 ──
    emit(BuildStage::Precheck {
        message: "检查输入目录".into(),
    });

    let client = PathBuf::from(&req.client_root);
    if !client.is_dir() {
        let msg = format!("客户端目录不存在：{}", client.display());
        return Err(stage_fail(&emit, "预检查", msg));
    }

    let java = PathBuf::from(&req.java_path);
    if !java.is_file() {
        let msg = format!("Java 不存在：{}", java.display());
        return Err(stage_fail(&emit, "预检查", msg));
    }

    let Some(game_version) = req.game_version.clone().filter(|v| !v.trim().is_empty()) else {
        let msg = format!(
            "没有识别出游戏版本，无法下载对应加载器。\
             已按顺序查过这些位置：{}\n\
             你的启动器一般不生成 minecraftinstance.json（那是 CurseForge 专用格式），\
             常见情况是选到了层级不对的目录——请选到实例本身，\
             也就是里面有 `mods` 和 `<实例名>.json` 的那一层（例如 \
             `.minecraft/versions/实例名`），而不是上层的 `.minecraft`。",
            crate::builder::manifest_search_hint(&PathBuf::from(&req.client_root))
        );
        return Err(stage_fail(&emit, "预检查", msg));
    };

    // ── 加载器前置拦截（P2）+ Java 版本阻断（P0）──
    //
    // 两条判定都抽成纯函数，`build_server` 只负责把结论翻译成阶段事件。
    // 抽出来的理由很实际：这两条是「拦还是放」的许可判断，必须能被测试
    // 逐个断言；而 `build_server` 里带着 Tauri 的 emit 与 spawn_blocking，
    // 在单测里根本跑不起来。
    if let Err(msg) = check_loader_supported(req.loader) {
        return Err(stage_fail(&emit, "预检查", msg));
    }

    match check_java_version(&game_version, &java, req.accept_java_risk) {
        JavaCheck::Blocked(msg) => return Err(stage_fail(&emit, "预检查", msg)),
        JavaCheck::Warn(w) => warnings.push(w),
        JavaCheck::Ok => {}
    }

    let out_dir = PathBuf::from(&req.out_dir);

    /*
     * ⚠⚠ **输出目录不得与客户端实例重叠。** ⚠⚠
     *
     * 两个目录选择器在界面上相邻，把「服务端输出」误填成客户端实例根
     * 是很容易发生的操作。一旦重叠，后果不是「多几个文件」而是**数据损坏**：
     *
     *   1. 服务端 mods 路径 = `out_dir/mods`，正好就是客户端的 `mods/`；
     *   2. 第一次构建把 `.modtriage-mods.json` 写进**客户端的** mods；
     *   3. 第二次构建改了名单 → `prune_stale_mods` 按清单删掉
     *      客户端 `mods/` 里「本轮不需要」的 jar。
     *
     * 而项目的第一条硬约束是「**只复制，不动原文件**」。原 mods 目录
     * 永远不该被写、被删——这条拦截就是为了守住它。
     *
     * 同时检查字面路径和真实路径，防止上级路径及目录链接产生别名。
     */
    if let Some(msg) = out_dir_overlaps_client(&out_dir, &client) {
        return Err(stage_fail(&emit, "预检查", msg));
    }
    validate_build_real_paths(&out_dir, &client).map_err(|e| stage_fail(&emit, "预检查", e))?;
    validate_mods_copy_specs(&build_copy_specs(&req), &out_dir)
        .map_err(|e| stage_fail(&emit, "预检查", e))?;
    let selected_world = if let Some(name) = req.world_name.clone() {
        let check_client = client.clone();
        let check_output = out_dir.clone();
        let check_specs = build_copy_specs(&req);
        let check_cancel = cancel.clone();
        tokio::task::spawn_blocking(move || {
            preflight_world(
                &check_client,
                Some(&name),
                &check_specs,
                &check_output,
                check_cancel.as_ref(),
                true,
            )
        })
        .await
        .map_err(|e| stage_fail(&emit, "预检查", format!("存档预检查任务失败：{e}")))?
        .map_err(|e| stage_fail(&emit, "预检查", e))?
    } else {
        None
    };

    crate::path_probe::validate_empty_server_output(&out_dir)
        .map_err(|e| stage_fail(&emit, "预检查", e))?;

    emit(BuildStage::ResolveLoader { loader: req.loader });

    // ── 建目录 ──
    let paths = server_paths(&out_dir);
    let mk = paths.out_dir.clone();
    let prepare_cancel = cancel.clone();
    tokio::task::spawn_blocking(move || prepare_build_directories(&mk, prepare_cancel.as_ref()))
        .await
        .map_err(|e| stage_fail(&emit, "准备目录", format!("准备目录时出错：{e}")))?
        .map_err(|e| stage_fail(&emit, "准备目录", e))?;
    validate_build_real_paths(&out_dir, &client).map_err(|e| stage_fail(&emit, "准备目录", e))?;
    if let Some(world) = selected_world {
        let target = out_dir.join("World");
        let copy_cancel = cancel.clone();
        let check_client = client.clone();
        let check_output = out_dir.clone();
        let check_specs = build_copy_specs(&req);
        let name = req.world_name.clone();
        tokio::task::spawn_blocking(move || {
            preflight_world(
                &check_client,
                name.as_deref(),
                &check_specs,
                &check_output,
                copy_cancel.as_ref(),
                false,
            )?;
            crate::builder::copy_world(&world, &target, copy_cancel.as_ref())
        })
        .await
        .map_err(|e| stage_fail(&emit, "复制存档", format!("复制存档任务失败：{e}")))?
        .map_err(|e| {
            stage_fail(
                &emit,
                "复制存档",
                format!("{e}。若已生成部分 World，请重新选择输出目录或手动检查；原存档未修改。"),
            )
        })?;
        warnings.push(
            "已复制存档并跳过 session.lock；请在复制前关闭游戏，避免存档处于写入状态。".into(),
        );
    }

    // ── 安装加载器本体 ──
    // 服务端能开起来的前提是加载器先装好。以前这一步被跳过，
    // 生成的目录看起来齐全但实际开不了服。
    if cancel() {
        let msg = "构建已取消".to_string();
        return Err(stage_fail(&emit, "安装加载器", msg));
    }

    {
        let install_emit = &emit;
        let progress = move |msg: &str| {
            install_emit(BuildStage::InstallServer {
                message: msg.to_string(),
            });
        };
        // 下载进度单独走一条事件，界面能看到百分比。
        //
        // 这条回调之前只是被构造出来、从未传下去（`let _ = &dl_emit_progress;`），
        // 于是 `DownloadInstaller` 事件一次都没发过，前端那段百分比计算
        // 全在算空气——Forge 首次安装要拉几百个依赖、跑十几分钟，
        // 用户全程只看到卡在「安装服务端」不动。
        let dl_emit_progress = move |done: u64, total: u64| {
            install_emit(BuildStage::DownloadInstaller {
                url: String::new(),
                done,
                total,
            });
        };

        let cancel_ref: &(dyn Fn() -> bool + Send + Sync) = cancel.as_ref();
        (services.install)(crate::installer::InstallRequest {
            loader: req.loader,
            game_version: &game_version,
            loader_version: req.loader_version.as_deref(),
            java: &java,
            out_dir: &out_dir,
            cancel: cancel_ref,
            progress: &progress,
            on_bytes: &dl_emit_progress,
        })
        .await
        .map_err(|e| stage_fail(&emit, "安装加载器", e))?;
    }

    // ── 复制模组 ──
    // 只复制「两端都需要」的那些。判定不在这里做，依据是分类结果——
    // 用户已经看过证据链、也可能手动改判过。只有未确认名单的旧调用
    // 才在空名单时复制全部并警告；已确认的空名单表示明确不复制模组。
    let client_mods = client.join("mods");
    let copied_mods;
    if req.server_mods_resolved
        && req.server_mods.is_empty()
        && let Some(warning) = empty_selection_existing_mods_warning(&paths.mods)
    {
        warnings.push(warning);
    }

    if client_mods.is_dir() {
        let wanted = req.server_mods.clone();
        if server_mods_need_fallback(&wanted, req.server_mods_resolved) {
            warnings.push(
                "没有可用的分类结果，已复制全部模组。建议先跑一次分类，只装服务端需要的那些。"
                    .into(),
            );
        }
        let mods_resolved = req.server_mods_resolved;
        let expected_digests = req
            .jar_digests
            .clone()
            .ok_or("缺少模组身份，请重新完整分类。")?;
        let copy_paths = paths.mods.clone();
        let wanted_for_copy = wanted.clone();
        let client_mods_for_copy = client_mods.clone();
        let cancel_copy = std::sync::Arc::new({
            let c = std::sync::Arc::clone(&cancel);
            move || c()
        });
        // 进度事件需要一个自己拥有所有权的闭包：spawn_blocking 里的任务必须 'static
        let emit_copy = copy_emit.clone();

        // 复制结果带回来的额外信息：既有数量，也有需要让用户知道的情况
        let copied = tokio::task::spawn_blocking(
            move || -> Result<(usize, usize, Option<String>, ModsPruneResult), String> {
                validate_snapshot(&client_mods_for_copy, &expected_digests, cancel_copy.as_ref())?;
                let jars: Vec<PathBuf> = std::fs::read_dir(&client_mods_for_copy)
                    .map_err(|e| format!("读取 mods 失败：{e}"))?
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| {
                        p.is_file()
                            && p.extension()
                                .and_then(|x| x.to_str())
                                .is_some_and(|x| x.eq_ignore_ascii_case("jar"))
                    })
                    .collect();

                let selected = select_build_mods(jars, &wanted_for_copy, mods_resolved);

                // 名单非空却一个都没匹配上：说明名单和当前 mods 目录对不上。
                // 以前这条路径静默通过，用户拿到一个没有任何模组的服务端，
                // 界面上却显示构建成功。
                let mismatch = if !wanted_for_copy.is_empty() && selected.is_empty() {
                    Some(format!(
                        "分类结果里的 {} 个模组在客户端 mods 目录里一个都没找到，\
                         这次生成的服务端不会包含任何模组。请确认选的是同一个整合包，或重新跑一次分类。",
                        wanted_for_copy.len()
                    ))
                } else {
                    None
                };

                let pruned = preserve_existing_mods(&copy_paths);
                let total = selected.len();
                let mut n = 0usize;
                let mut skipped = 0usize;
                for (i, src) in selected.iter().enumerate() {
                    if cancel_copy() {
                        return Err("操作已取消，未清理旧模组。".into());
                    }
                    emit_copy(BuildStage::CopyMods { done: i, total });

                    let Some(name) = src.file_name() else {
                        continue;
                    };
                    let dst = copy_paths.join(name);
                    let key = name.to_str().ok_or("模组文件名不是有效 UTF-8。")?;
                    let expected = expected_digests.get(key).ok_or("模组身份缺失，请重新分类。")?;
                    if existing_mod_matches(&dst, expected, cancel_copy.as_ref())? {
                        skipped += 1;
                        continue;
                    }
                    copy_verified_mod(src, &dst, expected, cancel_copy.as_ref())?;
                    n += 1;
                }

                if cancel_copy() { return Err("操作已取消，未清理旧模组。".into()); }
                validate_snapshot(&client_mods_for_copy, &expected_digests, cancel_copy.as_ref())?;
                Ok((n, skipped, mismatch, pruned))
            },
        )
        .await
        .map_err(|e| stage_fail(&emit, "复制模组", format!("复制模组时出错：{e}")))??;

        copied_mods = copied.0;
        if copied.1 > 0 {
            warnings.push(format!(
                "服务端 mods 目录里已有 {} 个同名文件，本次跳过（未覆盖）。如需替换请先手动清理。",
                copied.1
            ));
        }
        if let Some(msg) = copied.2 {
            warnings.push(msg);
        }
        if copied.3.removed > 0 {
            // 清理残留是正常行为，但要告诉用户——否则他会疑惑
            // 「我明明没删，为什么目录里少了个 jar」
            warnings.push(format!(
                "已清理 {} 个上一轮放进服务端、但这次不再需要的模组（多为改判为「仅客户端」或「待确认」的条目）。",
                copied.3.removed
            ));
        }
        warnings.extend(copied.3.warnings.iter().take(5).cloned());
        if copied.3.warnings.len() > 5 {
            warnings.push(format!(
                "模组复制或清理还有 {} 条警告（其余略）。请检查目标目录权限与文件占用。",
                copied.3.warnings.len() - 5
            ));
        }
    } else {
        return Err("客户端 mods 目录已不存在，请重新分类；旧模组未清理。".into());
    }

    // ── 复制配置目录（按规格装配）──
    //
    // 这里走「规格」而不是「目录名列表」，但**默认行为逐字不变**：
    // 前端只传目录名时，它们被转成 `source=名字, destination=名字, 无过滤`
    // 的等价规格，效果与旧代码完全一致。
    //
    // 规格带来的三件旧表达力做不到的事：换落点、按模式裁剪、全局过滤。
    let mut copied_configs = 0usize;
    let specs = build_copy_specs(&req);

    // 先整体校验：一条规格越界就整体拒绝，不要「复制了一半才报错」
    if let Err(e) = triage_config::copyspec::validate_all(&specs) {
        return Err(stage_fail(&emit, "复制配置", e));
    }

    let total_specs = specs.len();
    for (i, spec) in specs.iter().enumerate() {
        if cancel() {
            return Err(stage_fail(
                &emit,
                "复制配置",
                "构建已取消，已生成内容可能不完整，已原样保留。".into(),
            ));
        }
        emit(BuildStage::CopyConfigs {
            done: i,
            total: total_specs,
            current: spec.source.clone(),
        });

        let src = if spec.source.trim().is_empty() {
            client.clone()
        } else {
            client.join(&spec.source)
        };
        if !src.is_dir() {
            continue;
        }
        let dst = out_dir.join(spec.target());
        match copy_spec_tree(&src, &dst, spec, &*cancel, &client, &out_dir) {
            Ok((n, failures)) => {
                copied_configs += n;
                /*
                 * ⚠ 单个文件复制失败必须进 warnings。
                 *
                 * 原实现只 `if copy(..).is_ok() { count += 1 }`——失败的文件
                 * 既不在目标里、也不在任何提示里，而 `copied_configs`
                 * 仍是个看起来正常的数字。用户开服后才发现某个模组的配置
                 * 缺失，却没有任何线索指向「复制失败过」。
                 *
                 * 只报前若干条：某个目录整体不可读时可能有上千条，
                 * 全塞进 warnings 会把界面刷爆，反而什么都看不见。
                 */
                const MAX_SHOWN: usize = 5;
                for f in failures.iter().take(MAX_SHOWN) {
                    warnings.push(format!("复制 {} 时有文件失败：{f}", spec.source));
                }
                if failures.len() > MAX_SHOWN {
                    warnings.push(format!(
                        "复制 {} 时还有 {} 个文件失败（其余略）。请检查目标磁盘空间与文件占用。",
                        spec.source,
                        failures.len() - MAX_SHOWN
                    ));
                }
            }
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::Interrupted | std::io::ErrorKind::PermissionDenied
                ) =>
            {
                return Err(stage_fail(
                    &emit,
                    "复制配置",
                    format!("复制配置已停止：{e}；已生成内容可能不完整，已原样保留。"),
                ));
            }
            Err(e) => warnings.push(format!("复制 {} 失败：{e}", spec.source)),
        }
    }

    if cancel() {
        return Err(stage_fail(
            &emit,
            "复制配置",
            "构建已取消，未继续写入启动文件。".into(),
        ));
    }

    // ── 写文件 ──
    //
    // 已有输出目录中的配置和脚本可能被更新，预检查会明确提醒。
    emit(BuildStage::WriteScripts {
        message: "写入 eula、server.properties 与启动脚本".into(),
    });

    // eula.txt：只有用户勾了「同意 EULA」才写。
    //
    // **绝不主动写 eula=false**：那个字段是 `#[serde(default)] bool`，
    // 前端漏传、旧前端、用户重开页面都会让它变成 false。如果这时写
    // eula=false，一个上周还开得好好的服务端会突然要求重新同意 EULA，
    // 用户第二天双击启动就懵了。不写等于「没表态」，服务端自己会处理。
    if req.accept_eula {
        accept_eula(&paths.eula).map_err(|e| stage_fail(&emit, "写启动文件", e))?;
    } else if !paths.eula.is_file() {
        warnings.push(
            "没有勾选同意 EULA，eula.txt 未生成。启动前需要你自己在 eula.txt 里写入 eula=true。"
                .into(),
        );
    }

    // server.properties：存在就按设置合并（只改用户暴露的那几项，其余保留），
    // 不存在才整份写默认值。之前是每次整份覆盖，把服务端生成的上百项清空。
    if paths.properties.is_file() {
        if let Err(e) =
            merge_properties(&paths.properties, &req.properties, req.world_name.is_some())
        {
            if req.world_name.is_some() {
                return Err(stage_fail(
                    &emit,
                    "写启动文件",
                    format!("更新 server.properties 失败：{e}"),
                ));
            }
            warnings.push(format!("更新 server.properties 失败：{e}"));
        }
    } else {
        let mut rendered = req.properties.render();
        if req.world_name.is_some() {
            rendered.push_str("\nlevel-name=World\n");
        }
        std::fs::write(&paths.properties, rendered).map_err(|e| {
            stage_fail(
                &emit,
                "写启动文件",
                format!("写入 server.properties 失败：{e}"),
            )
        })?;
    }

    // JVM 参数写进 user_jvm_args.txt：三种加载器都读这个文件，
    // 这样用户以后想改内存只需要改这一个文本文件。
    //
    // 已存在时**不覆盖**：用户按自己机器的内存手改过 -Xmx，
    // 覆盖回默认的 8G 可能让 8G 内存的机器直接 OOM。
    if !paths.jvm_args.is_file() {
        let jvm_args = req.jvm.expand();
        std::fs::write(&paths.jvm_args, jvm_args.join("\n") + "\n").map_err(|e| {
            stage_fail(
                &emit,
                "写启动文件",
                format!("写入 user_jvm_args.txt 失败：{e}"),
            )
        })?;
    }

    // 启动脚本：用用户选中的那个 java，而不是让系统 PATH 去猜。
    // 与 launch.rs 的启动验证共用同一套参数拼装，避免「验证用一个 java、
    // 交付的脚本用另一个」。
    //
    // 脚本**每次重写**：它完全由程序生成（依赖选中的 java 与
    // win_args 路径），用户不该手改它；留着旧的反而会让脚本指向错的 java。
    //
    // 三平台一起写：包是要发给别人的，作者的机器是 Windows，
    // 拿到包的人可能开在 Linux 上。探测当前平台等于替对方做决定。
    let scripts = crate::scripts::build_all(req.loader, &java, &out_dir);
    for (name, body) in [
        (crate::scripts::BAT_NAME, &scripts.bat),
        (crate::scripts::SH_NAME, &scripts.sh),
        (crate::scripts::PS1_NAME, &scripts.ps1),
    ] {
        // 换行符按后缀定，不看模板内容——内容可能被任何编辑器改过。
        // `to_file_bytes` 同时负责 `.ps1` 的 UTF-8 BOM：PowerShell 5.1
        // 在没有 BOM 时按系统 ANSI 代码页（中文 Windows 上是 GBK）解码脚本，
        // 中文注释会变乱码并触发语法错误，整个脚本一行都跑不了。
        let bytes = crate::scripts::to_file_bytes(body, name);
        let path = out_dir.join(name);
        std::fs::write(&path, bytes)
            .map_err(|e| stage_fail(&emit, "写启动文件", format!("写入 {name} 失败：{e}")))?;
    }
    // 兼容旧路径常量：`启动服务器.bat` 就是上面写的那一份
    debug_assert_eq!(paths.launch_bat, out_dir.join(crate::scripts::BAT_NAME));

    // variables.txt：三份脚本共读的单一可调面。
    //
    // **已存在时不覆盖**：用户按自己机器的内存改过 `XMX`，
    // 覆盖回默认值可能让 8G 内存的机器直接 OOM。
    // 这一点与 user_jvm_args.txt 的处置一致。
    if paths.variables.is_file() {
        // 已经存在就只做**校验**，不覆盖。校验的目的是尽早告诉用户
        // 「你写的 XMX 我读不懂」——脚本那边会静默退回默认值，
        // 用户会以为改生效了，实际还是旧内存。
        let existing = std::fs::read_to_string(&paths.variables).unwrap_or_default();
        for key in ["XMS", "XMX"] {
            if let Some(raw) = crate::variables::read_key(&existing, key)
                && crate::variables::normalize_memory(&raw).is_none()
            {
                warnings.push(format!(
                    "variables.txt 里的 {key}={raw} 读不懂（要写成 2G 或 512M 这样）。\
                     启动脚本会自动退回默认值，所以你改的这项不会生效。"
                ));
            }
        }
    } else {
        let vars = crate::variables::LaunchVariables {
            default_java: java.display().to_string(),
            xms: req.jvm.xms.clone(),
            xmx: req.jvm.xmx.clone(),
            extra_args: req.jvm.extra_args.clone(),
            port: req.properties.port,
            auto_restart: false,
            motd: req.properties.motd.clone(),
        };
        std::fs::write(&paths.variables, crate::variables::render(&vars)).map_err(|e| {
            stage_fail(&emit, "写启动文件", format!("写入 variables.txt 失败：{e}"))
        })?;
    }

    // server-icon.png：**只在用户指定时才生成**。不内置默认图——
    // 作者没选图标说明他不在乎，塞一张无关的默认图反而让人以为是自己的。
    if let Some(icon_src) = req.server_icon.as_deref().filter(|s| !s.trim().is_empty()) {
        match crate::icon::make_server_icon(std::path::Path::new(icon_src), &out_dir) {
            Ok(_) => {}
            Err(e) => warnings.push(format!("服务端图标没有生成：{e}")),
        }
    }

    // ── 启动验证（默认关闭）──
    // 开服检测与启动验证共用同一次启动：两者都要「真的跑一次服务端」，
    // 跑两次既慢又会让第二次受第一次残留影响（世界已生成、日志被覆盖）。
    // 任一开关打开就执行，区别只在失败后交出的东西多不多。
    if req.verify_launch || req.check_launch {
        if req.accept_eula {
            emit(BuildStage::FirstLaunch {
                message: "第一次启动：补齐默认配置并等待服务端就绪".into(),
            });
            let cancel_ref: &(dyn Fn() -> bool + Send + Sync) = cancel.as_ref();
            // 进度回调借用 emit：run_once 只是同步调用它，不需要 'static
            let progress_first = |msg: &str| {
                emit(BuildStage::FirstLaunch {
                    message: msg.to_string(),
                });
            };

            let first = if let Some(budget) = services.launch_budget {
                crate::launch::run_once_with_budget(
                    &java,
                    &out_dir,
                    req.loader,
                    false,
                    cancel_ref,
                    &progress_first,
                    Some(budget),
                )
                .await
            } else {
                crate::launch::run_once(
                    &java,
                    &out_dir,
                    req.loader,
                    false,
                    cancel_ref,
                    &progress_first,
                )
                .await
            }
            .map_err(|e| stage_fail(&emit, "首次启动", e))?;

            // 首启失败也提供诊断，不能用第二次启动掩盖第一次失败。
            let outcome = if first.failure.is_some() {
                first
            } else {
                merge_properties(&paths.properties, &req.properties, req.world_name.is_some())
                    .map_err(|e| {
                        stage_fail(
                            &emit,
                            "首次启动",
                            format!("合并 server.properties 失败：{e}"),
                        )
                    })?;
                emit(BuildStage::VerifyLaunch {
                    message: "第二次启动：等待服务端就绪".into(),
                });
                let progress_verify = |msg: &str| {
                    emit(BuildStage::VerifyLaunch {
                        message: msg.to_string(),
                    });
                };
                if let Some(budget) = services.launch_budget {
                    crate::launch::run_once_with_budget(
                        &java,
                        &out_dir,
                        req.loader,
                        true,
                        cancel_ref,
                        &progress_verify,
                        Some(budget),
                    )
                    .await
                } else {
                    crate::launch::run_once(
                        &java,
                        &out_dir,
                        req.loader,
                        true,
                        cancel_ref,
                        &progress_verify,
                    )
                    .await
                }
                .map_err(|e| stage_fail(&emit, "验证启动", e))?
            };

            launch_failed = outcome.failure.is_some() || !outcome.reached_done;
            launch_verified = outcome.reached_done && !launch_failed;
            launch_log = Some(outcome.log_path.clone());
            if launch_failed {
                let reason = outcome.failure.as_deref().unwrap_or("服务端未报告就绪。");
                let log_text = read_log_for_report(&outcome.log_path);
                if let Some(mut d) = crate::diagnose::diagnose(&log_text, false) {
                    d.summary = format!("{reason} {}", d.summary);
                    warnings.push(format!("开服检测失败：{}", d.summary));
                    diagnosis = Some(LaunchDiagnosis::build(
                        d,
                        log_text,
                        outcome.log_path.clone(),
                    ));
                }
            }
        } else {
            warnings.push(
                "没有勾选同意 EULA，已跳过启动验证与开服检测。服务端第一次启动会停在 EULA 确认并退出。"
                    .into(),
            );
        }
    }

    if cancel() {
        return Err(stage_fail(
            &emit,
            "生成服务端",
            "构建已取消，未继续写入生成清单。".into(),
        ));
    }

    // 服务端本体缺失时给出明确提示，而不是假装能开
    if !has_server_jar(&out_dir, req.loader) {
        warnings.push(format!(
            "没有找到 {} 服务端本体的可执行文件。请手动运行一次官方安装器，或用官方安装器生成 {}",
            req.loader.label(),
            loader_jar_hint(req.loader)
        ));
    }

    // ── 账本与版本变更 ──
    //
    // 顺序是刻意的：**先读旧账本，再写新账本**。
    // 反过来会把旧账本覆盖掉，于是永远无法知道上一版产出了什么、
    // 也无法告诉用户「你改过这些文件」。
    //
    // 这一轮只做「写清单 + 保护 + 报告」，**不删除**任何东西。
    // 删除（prune）等账本跑稳一两轮之后再单独开。
    {
        let previous = crate::manifest::Manifest::read_from(&out_dir);

        // 版本变更：不自动清空重装，只如实告诉用户，让他决定是否换个空目录
        let change = crate::manifest::compare_versions(
            previous.as_ref(),
            &game_version,
            req.loader.label(),
            req.loader_version.as_deref(),
        );
        if change.needs_confirm()
            && let crate::manifest::VersionChange::Changed { detail } = &change
        {
            warnings.push(format!(
                "输出目录里上一份服务端是另一个版本（{detail}）。\
                 本次会按新版本生成，但**不会**删除旧版本留下的文件。\
                 如果两者混在一起导致开不了服，请换一个空目录重新生成。"
            ));
        }

        // 用户改过的文件：告诉他们「这次会覆盖掉你改过的东西」
        if let Some(prev) = &previous {
            let modified = crate::manifest::user_modified(prev, &out_dir);
            if !modified.is_empty() {
                let shown = modified
                    .iter()
                    .take(5)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("、");
                let more = if modified.len() > 5 {
                    format!(" 等 {} 个", modified.len())
                } else {
                    String::new()
                };
                warnings.push(format!(
                    "这些文件你手动改过，本次可能已按设置覆盖：{shown}{more}。\
                     不想被覆盖的话，下次把它们放到输出目录之外再改。"
                ));
            }
        }

        // 写新账本：把输出目录下**除账本自身以外**的所有文件记进去
        let all = collect_files_for_manifest(&out_dir);
        let fingerprints = crate::manifest::fingerprint_files(&out_dir, &all);
        let manifest = crate::manifest::Manifest::new(
            &game_version,
            req.loader.label(),
            req.loader_version.as_deref(),
            fingerprints,
        );
        if let Err(e) = manifest.write_to(&out_dir) {
            warnings.push(format!("写入生成清单 manifest.json 失败：{e}"));
        }
    }

    // ── 打包 ──
    let zip_path = if req.zip_after {
        if cancel() {
            return Err(stage_fail(
                &emit,
                "打包",
                format!(
                    "构建已取消，未生成压缩包；已生成的文件保留在：{}",
                    out_dir.display()
                ),
            ));
        }
        emit(BuildStage::Packaging {
            message: "打包 zip".into(),
        });
        let out_for_zip = out_dir.clone();
        let zip_output = zip_output.map(std::path::Path::to_path_buf);
        let zip_cancel = cancel.clone();
        match tokio::task::spawn_blocking(move || {
            if let Some(output) = zip_output {
                crate::path_probe::validate_empty_server_output(&output)?;
                let name = output.file_name().ok_or("输出目录缺少名称。")?;
                crate::builder::pack_zip_named_cancellable(
                    &out_for_zip,
                    &output.join(name),
                    zip_cancel.as_ref(),
                )
            } else {
                crate::builder::pack_zip(&out_for_zip, zip_cancel.as_ref())
            }
        })
        .await
        {
            Ok(Ok(p)) => Some(p.display().to_string()),
            Ok(Err(e)) => {
                return Err(stage_fail(
                    &emit,
                    "打包",
                    format!("打包失败：{e}；已生成的文件保留在：{}", out_dir.display()),
                ));
            }
            Err(e) => {
                return Err(stage_fail(
                    &emit,
                    "打包",
                    format!(
                        "打包任务失败：{e}；已生成的文件保留在：{}",
                        out_dir.display()
                    ),
                ));
            }
        }
    } else {
        None
    };

    if cancel() {
        return Err(stage_fail(
            &emit,
            "打包",
            format!(
                "构建已取消；已生成的文件保留在：{}；已生成的压缩包：{}",
                out_dir.display(),
                zip_path.as_deref().unwrap_or("无")
            ),
        ));
    }
    let out_str = out_dir.display().to_string();
    if launch_failed {
        stage_fail(
            &emit,
            "验证启动",
            diagnosis.as_ref().map_or_else(
                || "服务端未通过启动验证，请查看启动验证日志。".into(),
                |d| d.summary.clone(),
            ),
        );
    }
    if zip_output.is_none() && !launch_failed {
        emit(BuildStage::Done {
            out_dir: out_str.clone(),
            zip: zip_path.clone(),
        });
    }

    Ok(BuildResult {
        run_id: 0,
        out_dir: out_str,
        zip_path,
        copied_mods,
        copied_configs,
        warnings,
        launch_verified,
        launch_log,
        launch_failed,
        diagnosis,
    })
}

/// 列出输出目录下所有文件，供写账本用。
///
/// 三个刻意的取舍：
/// - **排除账本自身**：把 manifest 记进 manifest 会让它自己每轮都变，
///   而且算指纹时读到的是上一版的内容，永远对不上。
/// - **跳过 `.modtriage-mods.json`**：那是 mods 目录自己的清单，
///   同样由程序维护，记进总账本没有意义。
/// - **用栈而不是递归**：服务端目录可能很深（`libraries/`），
///   递归在极端情况下会把调用栈打爆。
///
/// 跳过符号链接与非常规文件：读它们可能永久阻塞（命名管道），
/// 也可能指到目录之外。
pub(super) fn collect_files_for_manifest(out_dir: &std::path::Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let mut stack = vec![out_dir.to_path_buf()];

    while let Some(cur) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&cur) else {
            continue;
        };
        for e in entries.flatten() {
            let p = e.path();
            // 用 symlink_metadata：跟随链接可能在坏链接上报错，
            // 也可能读到目录之外
            let Ok(meta) = std::fs::symlink_metadata(&p) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                stack.push(p);
                continue;
            }
            if !meta.is_file() {
                continue;
            }

            let name = p.file_name().map(|n| n.to_string_lossy().to_string());
            if let Some(name) = name
                && (name == crate::manifest::MANIFEST_NAME || name == MODS_MANIFEST)
            {
                continue;
            }
            out.push(p);
        }
    }

    out
}
///
/// 两个上限一起生效：
/// - **字节上限**：日志文件本身有 8 MB 上限，但这里再夹一次，
///   防止历史遗留的超大日志把整页界面拖垮；
/// - **从尾部取**：失败原因几乎总在最后——前面的 `Loading mods` 对定位没帮助，
///   而 `Caused by:` 那一串总在收尾处。
///
/// 读不出来时返回一句说明而不是空串：空串会让界面显示「日志为空」，
/// 用户会以为程序没写日志，实际可能是文件被占用或权限不足。
pub(super) fn read_log_for_report(path: &str) -> String {
    /// 交给界面的日志最大字节数。
    const REPORT_LIMIT_BYTES: usize = 512 * 1024;

    let data = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) => {
            return format!("（无法读取日志文件 {path}：{e}。下一步：手动打开该文件查看。）");
        }
    };

    // 超长时从尾部取：开服失败的根因在最后，不在前几千行加载信息里
    let slice = if data.len() > REPORT_LIMIT_BYTES {
        &data[data.len() - REPORT_LIMIT_BYTES..]
    } else {
        &data[..]
    };

    let mut text = String::from_utf8_lossy(slice).into_owned();

    // 从中间截断可能切在一个多字节字符中间，lossy 会留下替换符；
    // 去掉开头的残字，避免第一行是乱码。
    if data.len() > REPORT_LIMIT_BYTES {
        if let Some(pos) = text.find('\n') {
            text = text[pos + 1..].to_string();
        }
        text.insert_str(
            0,
            "（日志过长，以下只保留最后一部分，失败原因通常在末尾）\n\n",
        );
    }

    text
}

/// 复制模组时记录「本次写了哪些文件」的清单文件名。
///
/// 放在 mods 目录里，用来区分「程序放的 jar」与「用户自己放的 jar」。
/// 只删清单里记过、而本次不再需要的文件，绝不碰用户手工放进去的。
pub(super) const MODS_MANIFEST: &str = ".modtriage-mods.json";

/// 清掉上一轮由本程序写入、这一轮不再需要的 jar，并更新清单。
///
/// 返回删掉的个数。
///
/// 为什么需要：把某个模组从「两端都需要」改判成「仅客户端」后重新构建，
/// 旧 jar 会一直留在服务端 `mods/` 里。而项目文档反复强调「待确认/仅客户端的
/// 模组装进服务端会把一个本来能开的服拖成启动失败」——留着旧 jar 等于
/// 让改判失效。
///
/// 安全性：只处理清单里出现过的文件名。用户手工拖进 `mods/` 的 jar
/// 不在清单里，永远不会被删。
/// 判断服务端输出目录是否与客户端实例重叠，重叠则返回一句可读的拒绝原因。
///
/// ── 为什么必须是硬拒绝而不是警告 ──
///
/// 重叠时服务端的 `mods/` 就是客户端的 `mods/`。而构建流程里有一步
/// `prune_stale_mods`：它会按上一轮的清单删掉「本轮不再需要」的 jar。
/// 也就是说第二次构建会**删掉原整合包的模组**——直接违反项目第一条
/// 硬约束「只复制，不动原文件」。
///
/// 警告做不到这件事：用户点了「开始搭建」就已经默认接受提示，
/// 而删文件发生在几十秒之后，那时他早就不看警告了。
///
/// ── 判据 ──
///
/// 「相等」或「互为祖先」。三种都算重叠：
/// - `out == client`；
/// - `out` 是 `client` 的子目录（例如填成 `client/mods`）；
/// - `out` 是 `client` 的父目录（例如填成整合包根的上层）。
///
/// 第三种同样危险：服务端会把自己的 `mods/` 建在客户端实例旁边，
/// 虽然不直接删客户端的 jar，但「输出目录包含客户端实例」意味着
/// 后续任何清理都会波及它，而且用户几乎必然是选错了。
///
/// ⚠ 比较用 `Path::starts_with`（按**路径段**匹配，不是字符串前缀），
/// 所以 `D:\a\mods2` 不会被误判成 `D:\a\mods` 的子目录。
pub(super) fn out_dir_overlaps_client(
    out: &std::path::Path,
    client: &std::path::Path,
) -> Option<String> {
    let same = out == client;
    let out_inside_client = out.starts_with(client);
    let client_inside_out = client.starts_with(out);

    if !(same || out_inside_client || client_inside_out) {
        return None;
    }

    Some(format!(
        "服务端输出目录不能和客户端实例重叠。\n\
         客户端实例：{}\n\
         输出目录：{}\n\
         重叠时构建会往原整合包里写清单，并在下一次构建时删掉里面的模组——\
         这违反「只复制、不动原文件」。请换一个独立目录（例如放在客户端实例旁边的 \
         「服务端」文件夹）。",
        client.display(),
        out.display()
    ))
}

pub(super) fn validate_build_real_paths(
    out: &std::path::Path,
    client: &std::path::Path,
) -> Result<(), String> {
    let out_real = crate::path_probe::resolve_path(out)?;
    let client_real = crate::path_probe::resolve_path(client)?;
    let target_mods = crate::path_probe::resolve_path(&out.join("mods"))?;
    let client_mods = crate::path_probe::resolve_path(&client.join("mods"))?;
    let overlap = |a: &std::path::Path, b: &std::path::Path| {
        crate::path_probe::contains_path(a, b) || crate::path_probe::contains_path(b, a)
    };
    if overlap(&out_real, &client_real) || overlap(&target_mods, &client_mods) {
        return Err("服务端输出路径与客户端实例或原始模组目录重叠，请选择独立目录。".into());
    }
    for name in [
        "config",
        "defaultconfigs",
        "libraries",
        "eula.txt",
        "server.properties",
        "variables.txt",
        "user_jvm_args.txt",
        "启动服务器.bat",
        "启动服务器.sh",
        "启动服务器.ps1",
    ] {
        let target = crate::path_probe::resolve_path(&out.join(name))?;
        if crate::path_probe::contains_path(&client_real, &target) {
            return Err(format!("输出路径 {name} 指向客户端实例，请检查目录链接。"));
        }
    }
    Ok(())
}

#[cfg(all(test, windows))]
mod real_path_tests {
    use super::{copy_spec_tree, validate_build_real_paths};
    #[test]
    fn 配置复制不会通过硬链接修改原模组() {
        let root =
            std::env::temp_dir().join(format!("modtriage_build_hardlink_{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let client = root.join("client");
        let src = client.join("config");
        let mods = client.join("mods");
        let dest = root.join("server").join("config");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&mods).unwrap();
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(src.join("x.toml"), b"new").unwrap();
        std::fs::write(mods.join("original.jar"), b"original").unwrap();
        std::fs::hard_link(mods.join("original.jar"), dest.join("x.toml")).unwrap();
        let spec = triage_config::CopySpec::from_dir_name("config");
        let result =
            copy_spec_tree(&src, &dest, &spec, &|| false, &client, &root.join("server")).unwrap();
        assert_eq!(result.0, 1);
        assert_eq!(
            std::fs::read(mods.join("original.jar")).unwrap(),
            b"original"
        );
        assert_eq!(std::fs::read(dest.join("x.toml")).unwrap(), b"new");
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn 构建路径拒绝目录联接及模组联接() {
        let root =
            std::env::temp_dir().join(format!("modtriage_build_alias_{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let client = root.join("client");
        std::fs::create_dir_all(client.join("mods")).unwrap();
        let alias = root.join("alias");
        let link = |target: &std::path::Path, name: &std::path::Path| {
            let result = crate::proc::hidden("cmd.exe")
                .args(["/C", "mklink", "/J"])
                .arg(name)
                .arg(target)
                .status()
                .unwrap();
            assert!(result.success());
        };
        link(&client, &alias);
        assert!(validate_build_real_paths(&alias, &client).is_err());
        std::fs::remove_dir(&alias).unwrap();
        let out = root.join("server");
        std::fs::create_dir(&out).unwrap();
        link(&client.join("mods"), &out.join("mods"));
        assert!(validate_build_real_paths(&out, &client).is_err());
        std::fs::remove_dir(out.join("mods")).unwrap();
        assert!(validate_build_real_paths(&out, &client).is_ok());
        std::fs::remove_dir_all(root).unwrap();
    }
}

pub(super) struct ModsPruneResult {
    pub(super) removed: usize,
    pub(super) warnings: Vec<String>,
}

pub(super) fn preserve_existing_mods(mods_dir: &std::path::Path) -> ModsPruneResult {
    let mut warnings = Vec::new();
    match std::fs::read_dir(mods_dir) {
        Ok(entries) => {
            for entry in entries {
                match entry {
                    Ok(entry)
                        if entry
                            .path()
                            .extension()
                            .is_some_and(|ext| ext.eq_ignore_ascii_case("jar")) =>
                    {
                        warnings.push(
                            "为保护已有内容，本次未自动清理旧模组；请检查后手动处理。".into(),
                        );
                        break;
                    }
                    Ok(_) => {}
                    Err(error) => {
                        warnings.push(format!("无法检查已有模组，未自动清理：{error}"));
                        break;
                    }
                }
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => warnings.push(format!("无法检查已有模组，未自动清理：{error}")),
    }
    let manifest = mods_dir.join(MODS_MANIFEST);
    match std::fs::symlink_metadata(&manifest) {
        Ok(meta) if !meta.is_file() || crate::builder::world_is_link(&meta) => {
            warnings.push("旧模组清单不是普通文件，已保留，不作为清理依据。".into());
        }
        Ok(meta) if meta.len() > 1_048_576 => {
            warnings.push("旧模组清单超过大小限制，已保留，不作为清理依据。".into());
        }
        Ok(_) => {
            use std::io::Read;
            let contents = std::fs::File::open(&manifest).and_then(|file| {
                let mut bytes = Vec::new();
                file.take(1_048_577).read_to_end(&mut bytes)?;
                Ok(bytes)
            });
            match contents {
                Ok(bytes) if bytes.len() > 1_048_576 => {
                    warnings.push("旧模组清单超过大小限制，已保留，不作为清理依据。".into());
                }
                Ok(bytes) if serde_json::from_slice::<Vec<String>>(&bytes).is_ok() => {
                    if !warnings.is_empty() {
                        warnings.push(
                            "旧模组清单只记录文件名，无法确认文件身份；清单及旧模组均已保留。"
                                .into(),
                        );
                    }
                }
                Ok(_) => warnings.push("模组清单格式无法确认，清单及旧模组均已保留。".into()),
                Err(error) => {
                    warnings.push(format!("无法读取旧模组清单，清单及旧模组均已保留：{error}"));
                }
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => warnings.push(format!("无法检查旧模组清单，清单及旧模组均已保留：{error}")),
    }
    ModsPruneResult {
        removed: 0,
        warnings,
    }
}

/// 清单只接受单层 jar 文件名，不允许通过绝对路径或分隔符越出 mods。
#[cfg(test)]
pub(super) fn managed_mod_name(name: &str) -> bool {
    !name.contains(['/', '\\', ':', '\0'])
        && matches!(
            std::path::Path::new(name).components().next(),
            Some(std::path::Component::Normal(_))
        )
        && std::path::Path::new(name)
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.eq_ignore_ascii_case("jar"))
}

#[cfg(test)]
pub(super) fn prune_stale_mods(
    mods_dir: &std::path::Path,
    keep: &[PathBuf],
    written: &[PathBuf],
) -> ModsPruneResult {
    let manifest = mods_dir.join(MODS_MANIFEST);
    let mut warnings = Vec::new();

    // 清单必须是普通文件，防止跟随链接读取或覆盖 mods 之外的文件。
    if std::fs::symlink_metadata(&manifest)
        .is_ok_and(|m| !m.is_file() || m.file_type().is_symlink())
    {
        return ModsPruneResult {
            removed: 0,
            warnings: vec!["模组清单不是普通文件，已跳过清理和清单更新。".into()],
        };
    }

    // 首次构建或内容损坏时不删任何东西；读取失败则保留原清单并报告。
    let previous: Vec<String> = match std::fs::read_to_string(&manifest) {
        Ok(text) => match serde_json::from_str(&text) {
            Ok(names) => names,
            Err(e) => {
                warnings.push(format!("模组清单无法解析，已跳过清理：{e}"));
                Vec::new()
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => {
            warnings.push(format!("无法读取模组清单，已跳过清理：{e}"));
            return ModsPruneResult {
                removed: 0,
                warnings,
            };
        }
    };

    // 本次保留下来的文件名（小写比较，符合 Windows 习惯）
    let keep_names: std::collections::HashSet<String> = keep
        .iter()
        .filter_map(|p| p.file_name())
        .map(|n| n.to_string_lossy().to_lowercase())
        .collect();

    /*
     * ⚠⚠ **空名单保护：这一轮什么都没要 ≠ 上一轮的东西都不要。** ⚠⚠
     *
     * 调用方在「名单非空但一个都没匹配上」时会传一个空 `keep`
     * （名单与当前 mods 目录对不上，通常是换了整合包但忘了重扫）。
     * 原来这里照常往下走，`previous` 里每一条都判为残留 → 把上一轮
     * 全部 jar 删光，而构建照样返回「成功」。用户拿到一个空的服务端
     * 目录，上一版还能开服的东西没了。
     *
     * 现在的语义：
     *   - `keep` 非空 → 正常清理（这是常规路径，改判后旧 jar 要清掉）；
     *   - `keep` 为空但上一轮清单也空 → 无事可做，只写新清单；
     *   - `keep` 为空而上一轮有东西 → **一个都不删**，原样保留清单。
     *     真要清空必须由用户显式操作，不能靠一次「对不上」的构建顺手完成。
     */
    if keep_names.is_empty() && !previous.is_empty() {
        tracing::warn!(
            dir = %mods_dir.display(),
            previous = previous.len(),
            "本轮没有任何模组要保留，跳过清理（避免误删上一轮的服务端模组）"
        );
        return ModsPruneResult {
            removed: 0,
            warnings,
        };
    }

    let mut pruned = 0usize;
    let mut current = Vec::new();
    for name in &previous {
        if !managed_mod_name(name) {
            warnings.push(format!("模组清单含无效文件名，已忽略：{name}"));
            continue;
        }
        let target = mods_dir.join(name);
        match std::fs::symlink_metadata(&target) {
            Ok(meta) if meta.is_file() && !meta.file_type().is_symlink() => {}
            Ok(_) => continue,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => {
                warnings.push(format!("无法检查上一轮模组 {name}，已保留：{e}"));
                current.push(name.clone());
                continue;
            }
        }
        if keep_names.contains(&name.to_lowercase()) {
            current.push(name.clone());
            continue;
        }
        match std::fs::remove_file(&target) {
            Ok(()) => {
                pruned += 1;
                tracing::info!(file = %name, "清理上一轮残留的模组");
            }
            Err(e) => {
                warnings.push(format!("清理上一轮模组 {name} 失败，已保留：{e}"));
                current.push(name.clone());
            }
        }
    }

    // 只认领本轮确实写成功的文件。跳过的同名文件可能由用户放入，不能领为己有。
    for path in written {
        if path.parent() != Some(mods_dir) {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if managed_mod_name(name)
            && std::fs::symlink_metadata(path)
                .is_ok_and(|m| m.is_file() && !m.file_type().is_symlink())
            && !current.iter().any(|n| n.eq_ignore_ascii_case(name))
        {
            current.push(name.to_string());
        }
    }
    if let Ok(text) = serde_json::to_string_pretty(&current)
        && let Err(e) = std::fs::write(&manifest, text)
    {
        warnings.push(format!(
            "更新模组清单失败：{e}。下次构建可能无法清理旧模组。"
        ));
    }

    ModsPruneResult {
        removed: pruned,
        warnings,
    }
}

/// 按规格递归复制。
///
/// 与 `copy_tree` 的差别只有两处：**过滤**与**换落点**。
/// 落点由调用方算好（`dst` 已经是目标目录），这里只管「哪些文件搬」。
///
/// 过滤用相对路径匹配（相对 `src`），这样 `include: ["toml"]` 这种写法
/// 在任意子目录里都能命中，用户不必写全路径。
///
/// 返回 `(复制成功的个数, 失败清单)`。
///
/// ⚠ **失败必须交出去，不能只返回一个成功计数。**
/// 原来这里是 `if std::fs::copy(..).is_ok() { count += 1 }`，
/// 磁盘满、文件被占用、路径过长时那些文件**既不在目标里、也不在警告里**，
/// 而 `copied_configs` 仍是一个看起来正常的数字。用户开服后才发现
/// 某个模组的配置缺失，且没有任何线索指向「复制失败过」。
pub(super) fn copy_spec_tree(
    src: &std::path::Path,
    dst: &std::path::Path,
    spec: &triage_config::CopySpec,
    cancel: &(dyn Fn() -> bool + Send + Sync),
    client: &std::path::Path,
    output_root: &std::path::Path,
) -> std::io::Result<(usize, Vec<String>)> {
    let client_real = crate::path_probe::resolve_path(client).map_err(std::io::Error::other)?;
    let mods_real = crate::path_probe::resolve_path(&output_root.join("mods"))
        .map_err(std::io::Error::other)?;
    let check_target = |target: &std::path::Path| -> std::io::Result<()> {
        let real = crate::path_probe::resolve_path(target).map_err(std::io::Error::other)?;
        if crate::path_probe::contains_path(&mods_real, &real) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "配置目标指向服务端模组目录",
            ));
        }
        if crate::path_probe::contains_path(&client_real, &real) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "配置目标指向客户端实例",
            ));
        }
        Ok(())
    };
    if cancel() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Interrupted,
            "构建已取消",
        ));
    }
    check_target(dst)?;
    std::fs::create_dir_all(dst)?;
    let mut count = 0;
    let mut failures: Vec<String> = Vec::new();

    // 用栈而不是递归：`config/` 可能很深（某些整合包上千个子目录）
    let mut stack = vec![src.to_path_buf()];
    while let Some(cur) = stack.pop() {
        /*
         * ⚠ 取消检查放在**每处理完一个目录**的边界上。
         *
         * 原来这个函数完全没有取消检查：用户点了「停止构建」时若正处在
         * 复制 `config/` 阶段（某些整合包上千个子文件），程序会继续跑完，
         * 取消按钮变成「只是把状态改成取消中」。
         *
         * 粒度选「一个目录」而不是「一个文件」：`read_dir` + 逐个 copy
         * 通常只有几毫秒，再细就到不了收益；而一个目录边界足以把
         * 最坏等待从「几分钟」压到「毫秒级」。
         */
        if cancel() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "构建已取消",
            ));
        }
        let Ok(entries) = std::fs::read_dir(&cur) else {
            continue;
        };
        for entry in entries.flatten() {
            if cancel() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::Interrupted,
                    "构建已取消",
                ));
            }
            let from = entry.path();
            let Ok(meta) = std::fs::symlink_metadata(&from) else {
                continue;
            };
            // 跳过符号链接：跟随它可能指到源目录之外，也可能成环
            if meta.file_type().is_symlink() {
                continue;
            }

            let Ok(rel) = from.strip_prefix(src) else {
                continue;
            };
            let rel_str = rel.to_string_lossy().replace('\\', "/");

            if meta.is_dir() {
                /*
                 * ⚠ 目录用 `should_descend`（只查 exclude），**不用 `matches`**。
                 *
                 * `matches` 的 include 是「路径里含该子串」。目录名通常不含
                 * 文件扩展名，于是 `include: ["toml"]` 会把每一个子目录都
                 * 判成不匹配 → 整棵树被剪掉，一个文件都不复制，而构建报成功。
                 * 那正是这个特性最核心的用法，却完全不工作。
                 */
                if spec.should_descend(&rel_str) {
                    stack.push(from);
                }
                continue;
            }
            if !meta.is_file() {
                continue;
            }
            if !spec.matches(&rel_str) {
                continue;
            }

            let to = dst.join(rel);
            check_target(&to)?;
            if let Some(parent) = to.parent()
                && let Err(e) = std::fs::create_dir_all(parent)
            {
                failures.push(format!("{rel_str}：建目录失败 {e}"));
                continue;
            }
            check_target(&to)?;
            // 与分类复制共用同一实现：残留的临时文件不该让这个文件永远复制不成功。
            let (temporary, mut output) = match crate::output::open_unique_temp(&to) {
                Ok(pair) => pair,
                Err(e) => {
                    failures.push(format!("{rel_str}：{e}"));
                    continue;
                }
            };
            let result = {
                let copied = std::fs::File::open(&from)
                    .and_then(|mut input| std::io::copy(&mut input, &mut output));
                drop(output);
                match copied {
                    Ok(_) => {
                        if cancel() {
                            let _ = std::fs::remove_file(&temporary);
                            return Err(std::io::Error::new(
                                std::io::ErrorKind::Interrupted,
                                "构建已取消",
                            ));
                        }
                        check_target(&to)?;
                        let result = std::fs::rename(&temporary, &to);
                        if result.is_err() {
                            let _ = std::fs::remove_file(&temporary);
                        }
                        result
                    }
                    Err(e) => {
                        let _ = std::fs::remove_file(&temporary);
                        Err(e)
                    }
                }
            };
            match result {
                Ok(()) => count += 1,
                Err(e) => failures.push(format!("{rel_str}：{e}")),
            }
        }
    }

    if cancel() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Interrupted,
            "构建已取消",
        ));
    }
    Ok((count, failures))
}

/// 把用户的设置合并进服务端自己生成的 `server.properties`。
///
/// 只覆盖用户显式暴露的那几项，其余键（服务端跑起来后自己写的一堆）
/// 原样保留——直接整份重写会把它们全删掉。
///
/// **读失败不能当成空文件。** 曾经这里是 `read_to_string(..).unwrap_or_default()`，
/// 权限不足、文件被服务端进程占用、或内容含非法 UTF-8 时，`existing` 变成空串，
/// 于是整份文件被重写成那六行——服务端生成的上百项配置（difficulty、
/// spawn-protection、pvp、enable-command-block……）全没了，下次启动重新生成默认值。
/// 现在只有「文件确实不存在」才当空处理，其余错误如实返回。
pub(super) fn merge_properties(
    path: &std::path::Path,
    want: &triage_config::ServerPropertiesDefaults,
    use_world: bool,
) -> std::io::Result<()> {
    let existing = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };

    let mut desired: Vec<(&str, String)> = vec![
        ("server-port", want.port.to_string()),
        ("max-players", want.max_players.to_string()),
        ("view-distance", want.view_distance.to_string()),
        ("simulation-distance", want.simulation_distance.to_string()),
        ("online-mode", want.online_mode.to_string()),
        // properties 用反斜杠做转义符，用户 motd 里的 `\` 必须先转义，
        // 否则 `我的服务器\新周目` 会被解析成「我的服务器」+ 换行转义。
        (
            "motd",
            want.motd.replace('\\', "\\\\").replace(['\n', '\r'], " "),
        ),
    ];
    if use_world {
        desired.push(("level-name", "World".into()));
    }

    let mut lines: Vec<String> = Vec::new();
    let mut seen: Vec<&str> = Vec::new();

    for line in existing.lines() {
        let key = line
            .trim_start()
            .split(['=', ':', ' ', '\t'])
            .next()
            .unwrap_or("");
        match desired.iter().find(|(k, _)| *k == key) {
            Some((k, v)) => {
                lines.push(format!("{k}={v}"));
                seen.push(k);
            }
            None => lines.push(line.to_string()),
        }
    }

    for (k, v) in &desired {
        if !seen.contains(k) {
            lines.push(format!("{k}={v}"));
        }
    }

    std::fs::write(path, lines.join("\n") + "\n")
}

pub(super) fn has_server_jar(dir: &std::path::Path, loader: triage_core::Loader) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };

    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().to_lowercase();
        match loader {
            triage_core::Loader::Forge | triage_core::Loader::NeoForge => {
                if name == "run.bat" || name.starts_with("forge-") || name.starts_with("neoforge-")
                {
                    return true;
                }
            }
            _ => {
                if name.starts_with("fabric-server") || name == "server.jar" {
                    return true;
                }
            }
        }
    }
    false
}

pub(super) fn loader_jar_hint(loader: triage_core::Loader) -> &'static str {
    match loader {
        triage_core::Loader::Forge => "forge-<版本>-installer.jar",
        triage_core::Loader::NeoForge => "neoforge-<版本>-installer.jar",
        triage_core::Loader::Fabric => "fabric-server-launch.jar",
        _ => "服务端 jar",
    }
}

#[tauri::command]
pub fn cancel_build(state: State<'_, AppState>) -> bool {
    !state.build_cancel().swap(true, Ordering::SeqCst)
}
