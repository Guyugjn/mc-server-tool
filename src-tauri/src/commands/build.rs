//! 服务端构建编排。

mod batch;
mod planning;
pub(crate) mod repair;
mod repair_fs;
mod script_inventory;

use super::RUN_SEQ;
use super::build_snapshot::{self, Selection, SnapshotUse, saved_digests, validate_snapshot};
use crate::{AppState, store::SavedResult};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use tauri::{Emitter, Manager, State};

/* ───────────────────────── 构建 ───────────────────────── */

const fn default_include_optional() -> bool {
    true
}

#[tauri::command]
pub(crate) async fn check_install_network(
    loader: triage_core::Loader,
    game_version: String,
    loader_version: Option<String>,
) -> Result<crate::installer::InstallNetworkCheck, String> {
    // 多次切换选项也不能同时启动大量外部检查；检查不占用生成资源。
    static SLOT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    let _permit = SLOT
        .try_acquire()
        .map_err(|_| "已有官方安装网络检查正在进行，请稍后重试。".to_owned())?;
    crate::installer::check_network(loader, &game_version, loader_version.as_deref())
        .await
        .map_err(|error| error.to_string())
}

#[derive(Deserialize)]
pub struct BuildRequest {
    pub client_root: String,
    /// 仅由后端为当前批次分配；即使旧调用方传入，也不采信。
    #[serde(skip)]
    pub(super) out_dir: String,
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
    /// 默认保留服务端可选项；关闭后仍保留实际生成候选的硬依赖。
    #[serde(default = "default_include_optional")]
    pub include_optional: bool,
    /// 用户确认的依赖预检快照；文件、扫描或改判变化后必须重新核对。
    #[serde(default)]
    pub dependency_preflight_token: Option<String>,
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

    /// 只取自本机配置快照，不接受调用方指定镜像策略。
    #[serde(skip)]
    pub installer_mirror: bool,
    /// 仅由已绑定完整分类快照的桌面生成命令启用，外部请求不可设置。
    #[serde(skip)]
    pub(super) bind_repair: bool,
    /// 由后端在验证本轮授权后计数，不采信前端申报。
    #[serde(skip)]
    pub included_unresolved: usize,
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
        let source = copy_source_path(spec);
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
    crate::path_safety::reject_link_ancestors(output)?;
    triage_config::copyspec::validate_all(specs)?;
    validate_world_copy_specs(specs, client, output)?;
    let source = crate::builder::validate_world(client, name, cancel, scan_tree)?;
    let src_real = crate::path_probe::resolve_path(&source)?;
    let out_real = crate::path_probe::resolve_path(output)?;
    if crate::path_probe::contains_path(&src_real, &out_real)
        || crate::path_probe::contains_path(&out_real, &src_real)
    {
        return Err("服务端输出路径与原存档重叠，请检查路径配置后重试。".into());
    }
    match std::fs::symlink_metadata(output) {
        Ok(meta) if !meta.is_dir() || crate::path_safety::is_link_or_reparse(&meta) => {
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
                    return Err("输出目录已存在 World（含大小写变体或链接），为保护数据已停止，请检查本轮批次的文件后重新生成。".into());
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("无法检查输出目录：{e}")),
    }
    Ok(Some(source))
}

fn normalized_copy_root_name(relative: &std::path::Path) -> String {
    let first = relative.components().next().map_or_else(
        || std::borrow::Cow::Borrowed(""),
        |component| component.as_os_str().to_string_lossy(),
    );
    first
        .split(':')
        .next()
        .unwrap_or_default()
        .trim_end_matches([' ', '.'])
        .to_ascii_lowercase()
}

fn is_managed_copy_source(relative: &std::path::Path) -> bool {
    let name = normalized_copy_root_name(relative);
    name == "mods" || crate::builder::LOADER_RUNTIME_DIRS.contains(&name.as_str())
}

fn protected_copy_target(relative: &std::path::Path) -> Option<&'static str> {
    use crate::diagnostic_names::{LOADER_LAUNCH_FILES, MANAGED_LAUNCH_FILES, RECOVERY_NAME};
    let name = normalized_copy_root_name(relative);
    if name.is_empty() || name == "mods" {
        return Some("复制规格可能写入服务端 mods，请修改目标路径后重试。");
    }
    if crate::builder::LOADER_RUNTIME_DIRS.contains(&name.as_str())
        || name == RECOVERY_NAME
        || MANAGED_LAUNCH_FILES.contains(&name.as_str())
        || LOADER_LAUNCH_FILES.contains(&name.as_str())
        || std::path::Path::new(&name)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("jar"))
    {
        return Some("复制规格不能写入加载器管理的运行时目录或启动工件，请修改目标路径后重试。");
    }
    None
}

fn validate_copy_target(
    output: &std::path::Path,
    canonical_output: &std::path::Path,
    target: &std::path::Path,
) -> Result<PathBuf, String> {
    let relative = target
        .strip_prefix(output)
        .map_err(|_| "配置目标不在服务端目录内。")?;
    if let Some(error) = protected_copy_target(relative) {
        return Err(error.into());
    }
    crate::path_safety::reject_link_ancestors(target)?;
    let canonical_target = crate::path_probe::resolve_path(target)?;
    if !crate::path_probe::contains_path(canonical_output, &canonical_target) {
        return Err("配置目标不在服务端目录内。".into());
    }
    let relative: PathBuf = canonical_target
        .components()
        .skip(canonical_output.components().count())
        .collect();
    if let Some(error) = protected_copy_target(&relative) {
        return Err(error.into());
    }
    Ok(canonical_target)
}

pub(super) fn validate_mods_copy_specs(
    specs: &[triage_config::CopySpec],
    output: &std::path::Path,
) -> Result<(), String> {
    triage_config::copyspec::validate_all(specs)?;
    let canonical_output = crate::path_probe::resolve_path(output)?;
    for spec in specs {
        let target = spec.target().replace('\\', "/");
        validate_copy_target(output, &canonical_output, &output.join(target))?;
    }
    Ok(())
}

fn validate_copy_sources(
    specs: &[triage_config::CopySpec],
    client: &std::path::Path,
) -> Result<(), String> {
    let canonical_client = crate::path_probe::resolve_path(client)?;
    for spec in specs {
        validate_copy_source(
            client,
            &canonical_client,
            &client.join(copy_source_path(spec)),
        )?;
    }
    Ok(())
}

fn validate_copy_source(
    client: &std::path::Path,
    canonical_client: &std::path::Path,
    source: &std::path::Path,
) -> Result<(), String> {
    let outside = "配置源指向客户端实例之外";
    let managed = "复制规格不能读取客户端模组或加载器管理的目录，请修改来源路径。";
    let relative = source.strip_prefix(client).map_err(|_| outside)?;
    if is_managed_copy_source(relative) {
        return Err(managed.into());
    }
    crate::path_safety::reject_link_ancestors(source)?;
    let real = crate::path_probe::resolve_path(source)?;
    if !crate::path_probe::contains_path(canonical_client, &real) {
        return Err(outside.into());
    }
    let resolved_relative: PathBuf = real
        .components()
        .skip(canonical_client.components().count())
        .collect();
    if is_managed_copy_source(&resolved_relative) {
        return Err(managed.into());
    }
    Ok(())
}

fn copy_source_path(spec: &triage_config::CopySpec) -> String {
    if spec.source.trim().is_empty() {
        String::new()
    } else {
        spec.source.replace('\\', "/")
    }
}

pub(super) fn build_copy_specs(req: &BuildRequest) -> Vec<triage_config::CopySpec> {
    triage_config::resolve_copy_specs(&req.copy_specs, &req.copy_dirs, req.copy_dirs_resolved)
}

#[cfg(test)]
pub(super) fn resolve_saved_build_mods(
    req: &mut BuildRequest,
    saved: &SavedResult,
    overrides: &triage_config::OverrideTable,
    latest_scan: u64,
) -> Result<(), String> {
    validate_build_snapshot_source(req, saved, latest_scan)?;
    let effective = crate::store::effective_test_result(saved.clone(), overrides);
    let selection =
        build_snapshot::select_profiles(&effective, req.include_unresolved, req.include_optional);
    apply_build_selection(req, saved, latest_scan, &selection)
}

fn validate_build_snapshot_source(
    req: &BuildRequest,
    saved: &SavedResult,
    latest_scan: u64,
) -> Result<PathBuf, String> {
    build_snapshot::validate_source(
        std::path::Path::new(&req.client_root),
        saved,
        latest_scan,
        SnapshotUse::Build,
    )
}

fn apply_build_selection(
    req: &mut BuildRequest,
    saved: &SavedResult,
    latest_scan: u64,
    selection: &Selection<'_>,
) -> Result<(), String> {
    if selection.has_unresolved
        && (!req.include_unresolved
            || latest_scan == 0
            || req.classification_run_id != Some(saved.run_id)
            || req.classification_finished_at.as_deref() != Some(saved.finished_at.as_str()))
    {
        return Err("存在待确认模组，请完成当前实例分类并明确确认保留待确认项后再生成。".into());
    }
    req.included_unresolved = selection
        .candidates
        .iter()
        .filter(|p| p.verdict.requirement == triage_core::SideRequirement::Unresolved)
        .count();
    req.server_mods = selection
        .candidates
        .iter()
        .map(|profile| profile.file_name.clone())
        .collect();
    req.server_mods_resolved = true;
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
            if crate::scan_files::digest_file(path, cancel)? != expected {
                return Err(format!(
                    "目标模组 {} 与分类内容不同，已保留原文件；请检查本轮批次的文件后重新生成。",
                    path.display()
                ));
            }
            Ok(true)
        }
    }
}

fn stream_verified_mod(
    input: &mut std::fs::File,
    size: u64,
    expected: &str,
    cancel: &dyn Fn() -> bool,
    output: &mut impl std::io::Write,
    buffer: &mut [u8],
) -> Result<u64, String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    if size > triage_archive::MAX_ARCHIVE_BYTES {
        return Err("模组大小超过读取上限，请重新扫描。".into());
    }
    let mut hash = Sha256::new();
    let mut input = input.take(size + 1);
    let mut bytes = 0u64;
    loop {
        if cancel() {
            return Err("操作已取消。".into());
        }
        let n = input
            .read(buffer)
            .map_err(|e| format!("读取模组失败：{e}"))?;
        if n == 0 {
            break;
        }
        bytes = bytes.saturating_add(n as u64);
        if bytes > size {
            return Err("模组内容已变化，请重新分类。".into());
        }
        output
            .write_all(&buffer[..n])
            .map_err(|e| format!("复制模组失败：{e}"))?;
        hash.update(&buffer[..n]);
    }
    if bytes != size || crate::output::digest_hex(&hash.finalize()) != expected {
        return Err("模组内容已变化，请重新分类。".into());
    }
    output.flush().map_err(|e| format!("写入模组失败：{e}"))?;
    Ok(bytes)
}

fn prepare_verified_mod(
    root: &crate::scan_files::ScanDirectory,
    src: &std::path::Path,
    dst: &std::path::Path,
    expected: &str,
    cancel: &dyn Fn() -> bool,
    buffer: &mut [u8],
) -> Result<(crate::path_safety::StagedFile, u64), String> {
    if dst.parent().is_none() {
        return Err("目标模组缺少父目录。".into());
    }
    let mut output = crate::path_safety::StagedFile::create(dst, ".copying")
        .map_err(|e| format!("创建模组暂存文件失败：{e}"))?;
    let bytes = crate::scan_files::with_verified_jar(root, src, |file, size| {
        // `StagedFile` 的句柄与 `NamedTempFile::as_file_mut` 同为 &mut File。
        stream_verified_mod(file, size, expected, cancel, output.file(), buffer)
    })?;
    Ok((output, bytes))
}

fn publish_verified_mod(
    staged: crate::path_safety::StagedFile,
    dst: &std::path::Path,
    cancel: &dyn Fn() -> bool,
) -> Result<(), String> {
    if cancel() {
        return Err("操作已取消。".into());
    }
    staged
        .publish(dst, crate::path_safety::PublishMode::NoClobber)
        .map_err(|e| format!("发布模组失败：{e}"))
}

#[cfg(test)]
pub(super) fn copy_verified_mod(
    src: &std::path::Path,
    dst: &std::path::Path,
    expected: &str,
    cancel: &dyn Fn() -> bool,
) -> Result<(), String> {
    let root = crate::scan_files::scan_parent(src)?;
    let (staged, _) =
        prepare_verified_mod(&root, src, dst, expected, cancel, &mut vec![0; 65_536])?;
    publish_verified_mod(staged, dst, cancel)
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
    if resolved {
        let expected: std::collections::HashSet<_> = wanted.iter().map(String::as_str).collect();
        return jars
            .into_iter()
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| expected.contains(name))
            })
            .collect();
    }
    let expected: std::collections::HashSet<_> =
        wanted.iter().map(|name| name.to_lowercase()).collect();
    jars.into_iter()
        .filter(|path| {
            path.file_name()
                .is_some_and(|name| expected.contains(&name.to_string_lossy().to_lowercase()))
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
            .then(|| "分类结果中没有需要复制到服务端的模组，但输出目录已有 jar，已原样保留。若需要不含模组的服务端，请检查本轮批次后重新生成。".into()),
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
    Advisory {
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
        cancelled: bool,
    },
}

#[derive(Serialize)]
pub struct BuildResult {
    pub run_id: u64,
    pub out_dir: String,
    pub zip_path: Option<String>,
    pub install_log: Option<String>,
    pub copied_mods: usize,
    pub included_unresolved: usize,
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
    /// 逐轮启动观察事实；未启用检测时为空，不以最后一轮替代首轮。
    pub launch_attempts: Vec<crate::launch::LaunchOutcome>,
    pub repair_available: bool,
    #[serde(skip)]
    repair_seed: Option<repair::RepairSeed>,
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
    pub mixin_candidates: Vec<crate::diagnose::MixinCandidate>,
    pub warnings: Vec<String>,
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
            mixin_candidates: d.mixin_candidates,
            warnings: d.warnings,
            log_text,
            log_path,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct BuildFailure {
    message: String,
    out_dir: Option<String>,
    install_log: Option<String>,
    launch_attempt: Option<Box<crate::launch::LaunchOutcome>>,
}

impl From<String> for BuildFailure {
    fn from(message: String) -> Self {
        Self {
            message,
            out_dir: None,
            install_log: None,
            launch_attempt: None,
        }
    }
}

/// 构建服务端，每次生成使用独立批次，失败现场不用于重试。
#[tauri::command]
pub async fn start_build(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    request: BuildRequest,
    repairs: State<'_, repair::RepairSlot>,
) -> Result<BuildResult, BuildFailure> {
    let Some(_build_running) = crate::BuildRunningGuard::try_acquire(state.build_running()) else {
        return Err("上一次构建还没结束，请等它完成或先点「停止」。"
            .to_owned()
            .into());
    };

    repairs.clear()?;
    let run_id = RUN_SEQ.fetch_add(1, Ordering::SeqCst) + 1;
    state.build_cancel().store(false, Ordering::SeqCst);

    let terminal = std::sync::atomic::AtomicBool::new(false);
    let launch_failure = std::sync::Mutex::new(None);
    let record_launch_failure = |observation: &crate::launch::LaunchOutcome| {
        *launch_failure
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            Some(Box::new(observation.clone()));
    };
    let app_cb = app.clone();
    let emit = |stage: BuildStage| {
        emit_build_stage(&terminal, stage, |stage| {
            match &stage {
                BuildStage::Done { .. } => tracing::info!(run_id, "生成服务端已完成"),
                BuildStage::Failed {
                    stage_label,
                    cancelled: true,
                    ..
                } => {
                    tracing::info!(run_id, stage = %stage_label, "生成服务端已取消");
                }
                BuildStage::Failed { stage_label, .. } => {
                    tracing::warn!(run_id, stage = %stage_label, "生成服务端未通过当前阶段");
                }
                _ => {}
            }
            if let Err(error) =
                app_cb.emit("build-progress", BuildProgressPayload { run_id, stage })
            {
                tracing::warn!(%error, run_id, "发送构建进度失败");
            }
        });
    };
    let mut batch = None;
    let attempt: Result<BuildResult, String> = async {
        // 与扫描和复制共用资源，防止确认在复制前失效。
        let resources = crate::acquire_operation([
            (
                state.apply_running(),
                "正在复制分类结果，请等待复制完成后再生成。",
            ),
            (
                state.scan_running(),
                "正在分类，请等待分类完成后重新确认并生成。",
            ),
        ])?;
        emit(BuildStage::Precheck {
            message: "检查输入目录".into(),
        });
        let mut req = request;
        validate_local_build_inputs(&req)
            .await
            .map_err(|e| stage_fail(&emit, "预检查", e))?;
        let config = state.config();
        req.installer_mirror = config.server.installer_mirror;
        let overrides = config.overrides;
        let latest_scan = super::scan::current_scan_run_id();
        let preflight_app = app.clone();
        let (mut req, client, saved, expected, overrides, _resources) =
            tokio::task::spawn_blocking(move || {
                let state = preflight_app.state::<AppState>();
                let saved = build_snapshot::load_effective(state.store(), &overrides)?;
                let client = validate_build_snapshot_source(&req, &saved, latest_scan)?;
                let selection = build_snapshot::select_profiles(
                    &saved,
                    req.include_unresolved,
                    req.include_optional,
                );
                apply_build_selection(&mut req, &saved, latest_scan, &selection)?;
                let dependency_report = build_snapshot::report_for_selected_platform(
                    &client,
                    &saved,
                    &overrides,
                    &selection,
                    triage_core::preflight::PlatformVersions {
                        game_version: req.game_version.as_deref(),
                        loader: Some(req.loader),
                        loader_version: req.loader_version.as_deref(),
                    },
                )?;
                build_snapshot::require_preflight_confirmation(
                    &dependency_report,
                    req.dependency_preflight_token.as_deref(),
                )?;
                let expected = saved_digests(&saved)?;
                Ok::<_, String>((req, client, saved, expected, overrides, resources))
            })
            .await
            .map_err(|error| format!("准备生成快照失败：{error}"))??;
        emit(BuildStage::Precheck {
            message: "检查模组身份".into(),
        });
        let mods_dir = PathBuf::from(&req.client_root).join("mods");
        let verification_snapshot = std::sync::Arc::clone(&saved);
        let check_expected = expected.clone();
        let check_cancel = state.build_cancel().clone();
        let (check_cancel, observed) = observed_cancel(std::sync::Arc::new(move || {
            check_cancel.load(Ordering::SeqCst)
        }));
        let initial_verified_bytes = tokio::task::spawn_blocking(move || {
            build_snapshot::validate_current(
                &mods_dir,
                &verification_snapshot.profiles,
                &check_expected,
                &|| check_cancel(),
            )
        })
        .await
        .map_err(|e| format!("检查模组身份失败：{e}"))?
        .map_err(|e| stage_failure(&emit, "检查模组身份", e, observed.load(Ordering::SeqCst)))?;
        tracing::debug!(initial_verified_bytes, "生成初检的源模组读取字节");
        req.jar_digests = Some(expected);
        req.bind_repair = true;

        let cancel_flag = std::sync::Arc::clone(state.build_cancel());
        let cancel: crate::scanner::CancelFn =
            std::sync::Arc::new(move || cancel_flag.load(Ordering::SeqCst));

        let data = state.data_dir().to_path_buf();
        let (allocate_cancel, observed) = observed_cancel(cancel.clone());
        let target = tokio::task::spawn_blocking(move || {
            if allocate_cancel() {
                return Err("构建已取消。".into());
            }
            batch::BuildBatch::allocate(&data, &client, run_id)
        })
        .await
        .map_err(|e| stage_fail(&emit, "准备目录", format!("创建服务端批次任务失败：{e}")))?
        .map_err(|e| stage_failure(&emit, "准备目录", e, observed.load(Ordering::SeqCst)))?;
        let target = batch.insert(target);
        tracing::info!(run_id, batch = ?target.root.file_name(), "已分配生成批次");
        let result = build_server(
            req,
            target,
            &emit,
            app.clone(),
            run_id,
            cancel,
            &record_launch_failure,
        )
        .await?;
        let mut out = result;
        out.run_id = run_id;
        if let Some(seed) = out.repair_seed.take() {
            repairs.register(
                run_id,
                seed,
                saved.profiles.clone(),
                latest_scan,
                &overrides,
            )?;
            out.repair_available = true;
        }

        if !out.launch_failed {
            emit(BuildStage::Done {
                out_dir: out.out_dir.clone(),
                zip: out.zip_path.clone(),
            });
        }
        Ok(out)
    }
    .await;
    if let Err(error) = &attempt
        && !terminal.load(Ordering::SeqCst)
    {
        stage_fail(&emit, "预检查", error.clone());
    }
    match attempt {
        Ok(result) => Ok(result),
        Err(message) => {
            let Some(batch) = batch else {
                return Err(message.into());
            };
            let out_dir = batch::output_folder(&batch.root);
            let install_log = crate::installer::install_log_path(&batch.server)
                .or_else(|| crate::installer::install_log_path(&batch.root));
            Err(BuildFailure {
                message,
                out_dir,
                install_log,
                launch_attempt: launch_failure
                    .into_inner()
                    .unwrap_or_else(std::sync::PoisonError::into_inner),
            })
        }
    }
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
    use crate::builder::{AutoInstallCapability, LoaderCapabilities};
    match LoaderCapabilities::for_loader(loader).auto_install {
        AutoInstallCapability::Supported => Ok(()),
        AutoInstallCapability::UnsupportedQuilt => {
            Err("本程序不支持 Quilt 服务端，只能复制模组，需要你自己安装 Quilt 服务端。".into())
        }
        AutoInstallCapability::UnknownLoader => {
            Err("没能识别出加载器，无法自动生成正确的服务端。请先确认这个整合包的加载器。".into())
        }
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
async fn check_java_version(
    game_version: String,
    java: PathBuf,
    accept_risk: bool,
    cancel: crate::scanner::CancelFn,
) -> Result<JavaCheck, String> {
    if cancel() {
        return Err("构建已取消。".into());
    }
    let required = crate::builder::required_java_for(&game_version);
    let runtime = crate::java::inspect(&java, "manual").await;
    let check = match runtime {
        Ok(runtime) if runtime.arch == "32" => judge_java_architecture(accept_risk),
        Ok(runtime) => judge_java_major(&game_version, required, Some(runtime.major), accept_risk),
        Err(error) => JavaCheck::Warn(error.user_message(&java)),
    };
    if !matches!(check, JavaCheck::Blocked(_)) && cancel() {
        return Err("构建已取消。".into());
    }
    Ok(check)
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

fn emit_build_stage(
    terminal: &std::sync::atomic::AtomicBool,
    stage: BuildStage,
    emit: impl FnOnce(BuildStage),
) {
    let is_terminal = matches!(stage, BuildStage::Done { .. } | BuildStage::Failed { .. });
    if is_terminal {
        if terminal.swap(true, Ordering::SeqCst) {
            return;
        }
    } else if terminal.load(Ordering::SeqCst) {
        return;
    }
    emit(stage);
}

/// 某个阶段失败时：先发一条失败事件，再把错误原样交回调用方。
///
/// 单独抽出来是因为每个阶段的失败处理都一样，
/// 复制粘贴六遍迟早会漏掉某一次 emit，界面就会卡在「进行中」。
pub(super) fn stage_fail(emit: &impl Fn(BuildStage), stage_label: &str, message: String) -> String {
    stage_failure(emit, stage_label, message, false)
}

fn stage_cancelled(emit: &impl Fn(BuildStage), stage_label: &str, message: String) -> String {
    stage_failure(emit, stage_label, message, true)
}

fn stage_failure(
    emit: &impl Fn(BuildStage),
    stage_label: &str,
    message: String,
    cancelled: bool,
) -> String {
    emit(BuildStage::Failed {
        stage_label: stage_label.to_string(),
        error: message.clone(),
        retryable: true,
        cancelled,
    });
    message
}

/// 仅标记本次下层调用实际消费的取消；普通 I/O 错误不会因标志迟到而改判。
fn observed_cancel(
    cancel: crate::scanner::CancelFn,
) -> (
    crate::scanner::CancelFn,
    std::sync::Arc<std::sync::atomic::AtomicBool>,
) {
    let observed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mark = observed.clone();
    (
        std::sync::Arc::new(move || {
            let stop = cancel();
            if stop {
                mark.store(true, Ordering::SeqCst);
            }
            stop
        }),
        observed,
    )
}

#[cfg(test)]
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

#[cfg(test)]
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

#[cfg(test)]
pub(super) async fn preflight_zip_only(
    req: &BuildRequest,
    cancel: crate::scanner::CancelFn,
) -> Result<(), String> {
    let output = PathBuf::from(&req.out_dir);
    let client = PathBuf::from(&req.client_root);
    crate::path_probe::validate_empty_server_output(&output)?;
    let version = validate_local_build_inputs(req).await?;
    let java = PathBuf::from(&req.java_path);
    if let Some(message) = out_dir_overlaps_client(&output, &client) {
        return Err(message);
    }
    validate_build_real_paths(&output, &client)?;
    let specs = build_copy_specs(req);
    validate_mods_copy_specs(&specs, &output)?;
    validate_copy_sources(&specs, &client)?;
    if let Some(name) = req.world_name.clone() {
        let client = client.clone();
        let output = output.clone();
        let cancel = cancel.clone();
        tokio::task::spawn_blocking(move || {
            preflight_world(&client, Some(&name), &specs, &output, cancel.as_ref(), true)
        })
        .await
        .map_err(|e| format!("存档预检查任务失败：{e}"))??;
    }
    // 已确认风险时只会有警告，由内层真实探测并记录；此处只拦截未获同意的风险。
    if req.accept_java_risk {
        if cancel() {
            return Err("构建已取消。".into());
        }
    } else if let JavaCheck::Blocked(message) =
        check_java_version(version.to_owned(), java, false, cancel).await?
    {
        return Err(message);
    }
    crate::path_probe::validate_empty_server_output(&output)
}

async fn build_server(
    mut req: BuildRequest,
    target: &batch::BuildBatch,
    emit: impl Fn(BuildStage) + Send + Sync,
    app_for_progress: tauri::AppHandle,
    run_id: u64,
    cancel: crate::scanner::CancelFn,
    record_launch_failure: &(dyn Fn(&crate::launch::LaunchOutcome) + Send + Sync),
) -> Result<BuildResult, String> {
    req.out_dir = target.server.display().to_string();
    req.zip_after |= req.zip_only;
    let zip_only = req.zip_only;
    let copy_emit: std::sync::Arc<dyn Fn(BuildStage) + Send + Sync> =
        std::sync::Arc::new(move |stage| {
            let _ = app_for_progress.emit("build-progress", BuildProgressPayload { run_id, stage });
        });
    let result = build_server_inner_with_services(
        req,
        &emit,
        copy_emit,
        run_id,
        cancel.clone(),
        Some(&target.root),
        BuildServices {
            install: |request| Box::pin(crate::installer::install(request)),
            launch_budget: None,
            record_launch_failure: Some(record_launch_failure),
        },
    )
    .await?;
    if !zip_only {
        return Ok(result);
    }
    if cancel() {
        return Err(stage_cancelled(
            &emit,
            "打包",
            "构建已取消，已生成的文件保留在本轮输出目录。".into(),
        ));
    }
    let staging = target.server.clone();
    let output = target.root.clone();
    tokio::task::spawn_blocking(move || {
        let mut result = result;
        finalize_zip_only_result(&mut result, &staging, &output)?;
        Ok::<_, String>(result)
    })
    .await
    .map_err(|e| stage_fail(&emit, "打包", format!("整理打包结果任务失败：{e}")))?
    .map_err(|e| stage_fail(&emit, "打包", e))
}
/// 验证失败保留整个暂存目录；成功则单独保留本机诊断，随后清理服务端暂存。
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
        if result
            .zip_path
            .as_deref()
            .is_none_or(|path| !batch::regular_file(std::path::Path::new(path)))
        {
            return Err(format!(
                "未能验证压缩包，服务端文件保留在：{}",
                staging.display()
            ));
        }
        crate::path_safety::reject_link_ancestors(staging)?;
        match preserve_zip_diagnostics(result, staging, output) {
            Ok(()) => {}
            Err(error) => {
                result.warnings.push(format!(
                    "压缩包已生成，但未能单独保存诊断：{error}。原诊断与临时文件保留在：{}",
                    staging.display()
                ));
                result.out_dir = output.display().to_string();
                return Ok(());
            }
        }
        if let Some(warning) = cleanup_zip_staging(staging, result.zip_path.as_deref())? {
            result.warnings.push(warning);
        }
    }
    result.out_dir = output.display().to_string();
    Ok(())
}

fn preserve_zip_diagnostics(
    result: &mut BuildResult,
    staging: &std::path::Path,
    output: &std::path::Path,
) -> Result<(), String> {
    if result.install_log.is_none() && result.launch_attempts.is_empty() {
        return Ok(());
    }
    crate::path_safety::reject_link_ancestors(output)?;
    let target = output.join("本机诊断");
    let temporary =
        tempfile::tempdir_in(output).map_err(|e| format!("创建诊断暂存目录失败：{e}"))?;
    let artifact = |path: &str| -> Result<(PathBuf, String), String> {
        let source = std::path::Path::new(path);
        let name = source.file_name().ok_or("诊断文件缺少名称。")?;
        if source.parent() != Some(staging)
            || !crate::diagnostic_names::is_local_diagnostic(std::path::Path::new(name))
            || !batch::regular_file(source)
        {
            return Err("诊断文件不是本轮输出目录下的普通文件。".into());
        }
        Ok((
            temporary.path().join(name),
            target.join(name).display().to_string(),
        ))
    };
    let copy = |path: &str| -> Result<String, String> {
        let (dest, final_path) = artifact(path)?;
        std::fs::copy(path, dest).map_err(|e| format!("保存批次诊断日志失败：{e}"))?;
        Ok(final_path)
    };
    let install_log = result.install_log.as_deref().map(copy).transpose()?;
    let mut attempts = result.launch_attempts.clone();
    for attempt in &mut attempts {
        let (observation_dest, observation_path) = artifact(&attempt.observation_path)?;
        attempt.log_path = copy(&attempt.log_path)?;
        attempt.observation_path = observation_path;
        let bytes =
            serde_json::to_vec_pretty(attempt).map_err(|e| format!("编码批次观察记录失败：{e}"))?;
        std::fs::write(observation_dest, bytes)
            .map_err(|e| format!("保存批次观察记录失败：{e}"))?;
    }
    if std::fs::symlink_metadata(&target).is_ok() {
        return Err("批次诊断目录已存在，不覆盖。".into());
    }
    std::fs::rename(temporary.path(), target).map_err(|e| format!("发布批次诊断目录失败：{e}"))?;
    result.install_log = install_log;
    result.launch_log = attempts.last().map(|attempt| attempt.log_path.clone());
    result.launch_attempts = attempts;
    Ok(())
}

pub(super) fn accept_eula(path: &std::path::Path) -> Result<(), String> {
    const EULA_LINE: &str = "eula=true";
    const FRESH_BODY: &str =
        "# 使用本服务端即表示你同意 Minecraft EULA：https://aka.ms/MinecraftEULA\neula=true\n";
    match std::fs::read_to_string(path) {
        Ok(existing) => {
            // 已经同意就一个字节都不动：用户可能保留了自定义注释与换行风格。
            if existing.lines().any(|line| line.trim() == "eula=true") {
                return Ok(());
            }
            let newline = if existing.contains("\r\n") {
                "\r\n"
            } else {
                "\n"
            };
            let mut lines: Vec<&str> = existing.split('\n').collect();
            // `split` 会把结尾换行算出一段空串，先摘掉，稍后按原样补回。
            let trailing_newline = lines.len() > 1 && lines.last() == Some(&"");
            if trailing_newline {
                lines.pop();
            }
            let mut found = false;
            let mut body = String::with_capacity(existing.len() + EULA_LINE.len() + 1);
            for (index, raw) in lines.iter().enumerate() {
                let line = raw.strip_suffix('\r').unwrap_or(raw);
                let trimmed = line.trim_start();
                let key = trimmed
                    .split_once('=')
                    .or_else(|| trimmed.split_once(':'))
                    .map(|(key, _)| key.trim());
                let is_eula = key.is_some_and(|key| key.eq_ignore_ascii_case("eula"));
                if index > 0 {
                    body.push_str(newline);
                }
                if is_eula {
                    body.push_str(EULA_LINE);
                    found = true;
                } else {
                    body.push_str(line);
                }
            }
            if !found {
                if !body.is_empty() {
                    body.push_str(newline);
                }
                body.push_str(EULA_LINE);
            }
            if trailing_newline || !found {
                body.push_str(newline);
            }
            if body == existing {
                return Ok(());
            }
            let mut staged = crate::path_safety::StagedFile::create(path, ".writing")
                .map_err(|e| format!("准备更新 eula.txt 失败：{e}"))?;
            staged
                .write_all(body.as_bytes())
                .map_err(|e| format!("更新 eula.txt 失败：{e}"))?;
            staged
                .publish(path, crate::path_safety::PublishMode::Replace)
                .map_err(|e| format!("更新 eula.txt 失败：{e}"))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            use std::io::Write;
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)
                .map_err(|e| format!("创建 eula.txt 失败：{e}"))?;
            file.write_all(FRESH_BODY.as_bytes())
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

pub(super) type InstallFuture<'a> = std::pin::Pin<
    Box<
        dyn std::future::Future<
                Output = Result<crate::installer::InstalledRuntime, crate::installer::InstallError>,
            > + Send
            + 'a,
    >,
>;
async fn verify_installed_runtime(
    installed: &crate::installer::InstalledRuntime,
    out_dir: &std::path::Path,
    cancel: &crate::scanner::CancelFn,
    emit: &impl Fn(BuildStage),
    stage: &str,
) -> Result<(), String> {
    let installed = installed.clone();
    let path = out_dir.to_owned();
    let cancel = cancel.clone();
    tokio::task::spawn_blocking(move || installed.verify(&path, cancel.as_ref()))
        .await
        .map_err(|error| stage_fail(emit, stage, format!("启动工件复核任务失败：{error}")))?
        .map_err(|error| stage_failure(emit, stage, error.to_string(), error.is_cancelled()))
}

pub(super) struct BuildServices<'callback> {
    pub install: for<'a> fn(crate::installer::InstallRequest<'a>) -> InstallFuture<'a>,
    pub launch_budget: Option<std::time::Duration>,
    pub record_launch_failure:
        Option<&'callback (dyn Fn(&crate::launch::LaunchOutcome) + Send + Sync)>,
}

fn launch_stage_failure(
    emit: &impl Fn(BuildStage),
    services: &BuildServices<'_>,
    run_id: u64,
    stage: &str,
    error: crate::launch::LaunchError,
) -> String {
    if let crate::launch::LaunchError::Observed { observation, .. } = &error {
        let observed = !observation.observation_path.is_empty();
        tracing::info!(run_id, attempt_id = %observation.attempt_id, reason = ?observation.termination_reason,
            observation_saved = observed, "本轮启动验证未通过");
        if let Some(record) = services.record_launch_failure {
            record(observation);
        }
    }
    stage_failure(emit, stage, error.to_string(), error.is_cancelled())
}

/// 检查无需启动 Java 或访问网络即可确定的生成输入。
async fn validate_local_build_inputs(req: &BuildRequest) -> Result<&str, String> {
    use std::path::Path;

    let client = Path::new(&req.client_root);
    if !tokio::fs::metadata(client)
        .await
        .is_ok_and(|meta| meta.is_dir())
    {
        return Err(format!("客户端目录不存在：{}", client.display()));
    }

    let java = Path::new(&req.java_path);
    if !tokio::fs::metadata(java)
        .await
        .is_ok_and(|meta| meta.is_file())
    {
        return Err(format!("Java 不存在：{}", java.display()));
    }

    let Some(version) = req.game_version.as_deref().filter(|v| !v.trim().is_empty()) else {
        let client = client.to_path_buf();
        let hints =
            tokio::task::spawn_blocking(move || crate::builder::manifest_search_hint(&client))
                .await
                .map_err(|e| format!("检查游戏版本清单失败：{e}"))?;
        return Err(format!(
            "没有识别出游戏版本，无法下载对应加载器。\
             已按顺序查过这些位置：{hints}\n\
             你的启动器一般不生成 minecraftinstance.json（那是 CurseForge 专用格式），\
             常见情况是选到了层级不对的目录——请选到实例本身，\
             也就是里面有 `mods` 和 `<实例名>.json` 的那一层（例如 \
             `.minecraft/versions/实例名`），而不是上层的 `.minecraft`。"
        ));
    };

    check_loader_supported(req.loader)?;
    crate::installer::validate_install_versions(
        req.loader,
        version,
        req.loader_version.as_deref(),
    )?;
    Ok(version)
}

/// 下载与进度是外部边界；编排和所有成功出口在生产与受控回归中共用。
pub(super) async fn build_server_inner_with_services(
    req: BuildRequest,
    emit: impl Fn(BuildStage) + Send + Sync,
    copy_emit: std::sync::Arc<dyn Fn(BuildStage) + Send + Sync>,
    run_id: u64,
    cancel: crate::scanner::CancelFn,
    zip_output: Option<&std::path::Path>,
    services: BuildServices<'_>,
) -> Result<BuildResult, String> {
    use crate::builder::server_paths;

    crate::path_probe::validate_empty_server_output(std::path::Path::new(&req.out_dir))
        .map_err(|e| stage_fail(&emit, "预检查", e))?;
    if let Some(output) = zip_output {
        crate::path_safety::reject_link_ancestors(output)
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
    let mut launch_attempts = Vec::new();

    // ── 预检查 ──
    emit(BuildStage::Precheck {
        message: "复核生成目录与本机输入".into(),
    });

    let game_version = validate_local_build_inputs(&req)
        .await
        .map_err(|e| stage_fail(&emit, "预检查", e))?
        .to_owned();
    let client = PathBuf::from(&req.client_root);
    let java = PathBuf::from(&req.java_path);

    let (java_cancel, observed) = observed_cancel(cancel.clone());
    let java_check = check_java_version(
        game_version.clone(),
        java.clone(),
        req.accept_java_risk,
        java_cancel,
    )
    .await
    .map_err(|e| stage_failure(&emit, "预检查", e, observed.load(Ordering::SeqCst)))?;
    match java_check {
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
    let specs = build_copy_specs(&req);
    validate_mods_copy_specs(&specs, &out_dir).map_err(|e| stage_fail(&emit, "预检查", e))?;
    validate_copy_sources(&specs, &client).map_err(|e| stage_fail(&emit, "预检查", e))?;
    let selected_world = if let Some(name) = req.world_name.clone() {
        let check_client = client.clone();
        let check_output = out_dir.clone();
        let check_specs = build_copy_specs(&req);
        let (check_cancel, observed) = observed_cancel(cancel.clone());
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
        .map_err(|e| stage_failure(&emit, "预检查", e, observed.load(Ordering::SeqCst)))?
    } else {
        None
    };

    crate::path_probe::validate_empty_server_output(&out_dir)
        .map_err(|e| stage_fail(&emit, "预检查", e))?;

    if let Some(hint) = crate::installer::mojang_resolution_warning(req.loader).await {
        emit(BuildStage::Advisory {
            message: hint.into(),
        });
        warnings.push(hint.into());
    }
    emit(BuildStage::ResolveLoader { loader: req.loader });

    // ── 建目录 ──
    let paths = server_paths(&out_dir);
    let mk = paths.out_dir.clone();
    let (prepare_cancel, observed) = observed_cancel(cancel.clone());
    tokio::task::spawn_blocking(move || prepare_build_directories(&mk, prepare_cancel.as_ref()))
        .await
        .map_err(|e| stage_fail(&emit, "准备目录", format!("准备目录时出错：{e}")))?
        .map_err(|e| stage_failure(&emit, "准备目录", e, observed.load(Ordering::SeqCst)))?;
    validate_build_real_paths(&out_dir, &client).map_err(|e| stage_fail(&emit, "准备目录", e))?;
    if let Some(world) = selected_world {
        let target = out_dir.join("World");
        let (copy_cancel, observed) = observed_cancel(cancel.clone());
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
            stage_failure(
                &emit,
                "复制存档",
                format!("{e}。若已生成部分 World，请重新选择输出目录或手动检查；原存档未修改。"),
                observed.load(Ordering::SeqCst),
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
        return Err(stage_cancelled(&emit, "安装加载器", msg));
    }

    let installed = {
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

        (services.install)(crate::installer::InstallRequest {
            installer_mirror: req.installer_mirror,
            loader: req.loader,
            game_version: &game_version,
            loader_version: req.loader_version.as_deref(),
            java: &java,
            out_dir: &out_dir,
            cancel: cancel.clone(),
            progress: &progress,
            on_bytes: &dl_emit_progress,
        })
        .await
    };
    let installed = match installed {
        Ok(runtime) => runtime,
        Err(error) => {
            crate::installer::record_install_failure(&out_dir, &error).await;
            return Err(stage_failure(
                &emit,
                "安装加载器",
                error.to_string(),
                error.is_cancelled(),
            ));
        }
    };

    // ── 复制模组 ──
    // 只复制「两端都需要」的那些。判定不在这里做，依据是分类结果——
    // 用户已经看过证据链、也可能手动改判过。只有未确认名单的旧调用
    // 才在空名单时复制全部并警告；已确认的空名单表示明确不复制模组。
    let client_mods = client.join("mods");
    let copied_mods;
    let owned_mods;
    let expected_launch_mods;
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
        let expected_digests = req.jar_digests.clone().ok_or_else(|| {
            stage_fail(&emit, "复制模组", "缺少模组身份，请重新完整分类。".into())
        })?;
        let copy_paths = paths.mods.clone();
        let wanted_for_copy = wanted.clone();
        let client_mods_for_copy = client_mods.clone();
        let cancel_copy = std::sync::Arc::new({
            let c = std::sync::Arc::clone(&cancel);
            move || c()
        });
        let (cancel_copy, observed) = observed_cancel(cancel_copy);
        // 进度事件需要一个自己拥有所有权的闭包：spawn_blocking 里的任务必须 'static
        let emit_copy = copy_emit.clone();

        // 复制结果带回来的额外信息：既有数量，也有需要让用户知道的情况
        let copied = tokio::task::spawn_blocking(
            move || {
                let staged_dir = tempfile::Builder::new()
                    .prefix(".modtriage-copy-")
                    .tempdir_in(&copy_paths)
                    .map_err(|e| format!("创建模组暂存目录失败：{e}"))?;
                let source = crate::scan_files::ScanDirectory::open(&client_mods_for_copy)
                    .map_err(|error| format!("无法检查客户端模组目录：{error}"))?;
                let jars = build_snapshot::snapshot_files(&client_mods_for_copy, &source, &expected_digests)?;
                let selected = select_build_mods(jars.clone(), &wanted_for_copy, mods_resolved);
                if mods_resolved && selected.len() != wanted_for_copy.len() {
                    return Err(format!("本轮已确认 {} 个模组，复制前只找到 {} 个匹配文件。生成已停止，请检查目录并重新分类。", wanted_for_copy.len(), selected.len()));
                }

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
                let mut owned = repair_fs::Hashes::new();
                let mut launch_mods = repair_fs::Hashes::new();
                let mut skipped = 0usize;
                let mut prepared = Vec::with_capacity(total);
                let mut verified_bytes = 0;
                let mut buffer = vec![0; 65_536];
                let verify_only = |src: &std::path::Path, expected: &str, buffer: &mut [u8]| {
                    crate::scan_files::with_verified_jar(&source, src, |file, size| {
                        stream_verified_mod(file, size, expected, cancel_copy.as_ref(), &mut std::io::sink(), buffer)
                    })
                };
                let selected_paths: std::collections::HashSet<_> = selected.iter().collect();
                for src in jars.iter().filter(|src| !selected_paths.contains(src)) {
                    let key = src.file_name().and_then(|name| name.to_str())
                        .ok_or("模组文件名不是有效 UTF-8。")?;
                    let expected = expected_digests.get(key).ok_or("模组身份缺失，请重新分类。")?;
                    verified_bytes += verify_only(src, expected, &mut buffer)?;
                }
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
                    launch_mods.insert(key.to_owned(), expected.clone());
                    if existing_mod_matches(&dst, expected, cancel_copy.as_ref())? {
                        verified_bytes += verify_only(src, expected, &mut buffer)?;
                        skipped += 1;
                        continue;
                    }
                    let (stage, bytes) = prepare_verified_mod(&source, src, &staged_dir.path().join(name), expected, cancel_copy.as_ref(), &mut buffer)?;
                    verified_bytes += bytes;
                    prepared.push((stage, dst));
                    owned.insert(key.to_owned(), expected.clone());
                }

                // 本窗口所有源字节已校验；只有整个快照通过后才发布新文件。
                build_snapshot::snapshot_files(&client_mods_for_copy, &source, &expected_digests)?;
                let copied_mods = prepared.len();
                for (stage, dst) in prepared {
                    publish_verified_mod(stage, &dst, cancel_copy.as_ref())?;
                }
                if cancel_copy() { return Err("操作已取消，未清理旧模组。".into()); }
                let final_verified_bytes = validate_snapshot(&client_mods_for_copy, &expected_digests, cancel_copy.as_ref())?;
                tracing::debug!(verified_bytes, final_verified_bytes, copied_mods, "复制与独立终检的源模组读取字节");
                Ok::<_, String>((copied_mods, skipped, mismatch, pruned, owned, launch_mods))
            },
        )
        .await
        .map_err(|e| stage_fail(&emit, "复制模组", format!("复制模组时出错：{e}")))?
        .map_err(|e| stage_failure(&emit, "复制模组", e, observed.load(Ordering::SeqCst)))?;

        copied_mods = copied.0;
        owned_mods = copied.4;
        expected_launch_mods = copied.5;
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
        return Err(stage_fail(
            &emit,
            "复制模组",
            "客户端 mods 目录已不存在，请重新分类；旧模组未清理。".into(),
        ));
    }

    // ── 复制配置目录（按规格装配）──
    //
    // 这里走「规格」而不是「目录名列表」，但**默认行为逐字不变**：
    // 前端只传目录名时，它们被转成 `source=名字, destination=名字, 无过滤`
    // 的等价规格，效果与旧代码完全一致。
    //
    // 规格带来的三件旧表达力做不到的事：换落点、按模式裁剪、全局过滤。
    let mut copied_configs = 0usize;
    let mut script_ids = script_inventory::Inventory::default();
    let explicit_specs = !req.copy_specs.is_empty();

    // 先整体校验：一条规格越界就整体拒绝，不要「复制了一半才报错」
    if let Err(e) = triage_config::copyspec::validate_all(&specs) {
        return Err(stage_fail(&emit, "复制配置", e));
    }

    let total_specs = specs.len();
    for (i, spec) in specs.into_iter().enumerate() {
        if cancel() {
            return Err(stage_cancelled(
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

        let (copy_cancel, observed) = observed_cancel(cancel.clone());
        let copy_client = client.clone();
        let copy_output = out_dir.clone();
        let source_name = spec.source.clone();
        let copied = tokio::task::spawn_blocking(move || -> Result<_, String> {
            let src = copy_client.join(copy_source_path(&spec));
            crate::path_safety::reject_link_ancestors(&src)
                .map_err(|error| format!("配置源不安全：{error}"))?;
            if !src.is_dir() {
                let failures = if explicit_specs {
                    vec![format!(
                        "复制规格的来源目录不存在或不是目录：{}",
                        spec.source
                    )]
                } else {
                    Vec::new()
                };
                return Ok(Ok((0, failures, script_inventory::Inventory::default())));
            }
            let dst = copy_output.join(spec.target().replace('\\', "/"));
            Ok(copy_spec_tracked(
                &src,
                &dst,
                &spec,
                copy_cancel.as_ref(),
                &copy_client,
                &copy_output,
            ))
        })
        .await
        .map_err(|e| stage_fail(&emit, "复制配置", format!("复制配置任务失败：{e}")))?
        .map_err(|e| stage_fail(&emit, "复制配置", e))?;
        match copied {
            Ok((n, failures, written_scripts)) => {
                script_ids.merge(written_scripts);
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
                    warnings.push(format!("复制 {source_name} 时有文件失败：{f}"));
                }
                if failures.len() > MAX_SHOWN {
                    warnings.push(format!(
                        "复制 {source_name} 时还有 {} 个文件失败（其余略）。请检查目标磁盘空间与文件占用。",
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
                return Err(stage_failure(
                    &emit,
                    "复制配置",
                    format!("复制配置已停止：{e}；已生成内容可能不完整，已原样保留。"),
                    observed.load(Ordering::SeqCst),
                ));
            }
            Err(e) => warnings.push(format!("复制 {source_name} 失败：{e}")),
        }
    }

    if cancel() {
        return Err(stage_cancelled(
            &emit,
            "复制配置",
            "构建已取消，未继续写入启动文件。".into(),
        ));
    }

    verify_installed_runtime(&installed, &out_dir, &cancel, &emit, "复核启动工件").await?;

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

    if let Err(e) = merge_properties(&paths.properties, &req.properties, req.world_name.is_some()) {
        let message = format!("写入 server.properties 失败：{e}");
        if req.world_name.is_some()
            || !paths.properties.is_file()
            || (req.accept_eula && (req.verify_launch || req.check_launch))
        {
            return Err(stage_fail(&emit, "写启动文件", message));
        }
        warnings.push(message);
    }

    // user_jvm_args.txt 是额外 JVM 参数的唯一来源，三平台脚本和原生验证均直接交给 Java 解析。
    //
    // 已存在时**不覆盖**：用户按自己机器的内存手改过 -Xmx，
    // 覆盖回默认的 8G 可能让 8G 内存的机器直接 OOM。
    if !paths.jvm_args.is_file() {
        let jvm_args = crate::scripts::render_jvm_argfile(&req.jvm.expand())
            .map_err(|e| stage_fail(&emit, "写启动文件", e))?;
        std::fs::write(&paths.jvm_args, jvm_args).map_err(|e| {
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
    let scripts = crate::scripts::build_all(installed.launch(), &java);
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
    let mut variables = crate::variables::LaunchVariables {
        default_java: java.display().to_string(),
        xms: req.jvm.xms.clone(),
        xmx: req.jvm.xmx.clone(),
        port: req.properties.port,
        auto_restart: false,
        motd: req.properties.motd.clone(),
    };
    if paths.variables.is_file() {
        // 已经存在就只做**校验**，不覆盖。校验的目的是尽早告诉用户
        // 「你写的 XMX 我读不懂」——脚本那边会静默退回默认值，
        // 用户会以为改生效了，实际还是旧内存。
        let existing = std::fs::read_to_string(&paths.variables).map_err(|e| {
            stage_fail(&emit, "写启动文件", format!("读取 variables.txt 失败：{e}"))
        })?;
        if crate::variables::read_key(&existing, "EXTRA_JVM_ARGS").is_some() {
            warnings.push(crate::variables::LEGACY_EXTRA_WARNING.into());
        }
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
        variables.xms = crate::variables::read_key(&existing, "XMS")
            .and_then(|text| crate::variables::normalize_memory(&text))
            .unwrap_or_default();
        variables.xmx = crate::variables::read_key(&existing, "XMX")
            .and_then(|text| crate::variables::normalize_memory(&text))
            .unwrap_or_default();
        variables.auto_restart =
            crate::variables::read_key(&existing, "AUTO_RESTART").as_deref() == Some("1");
    } else {
        std::fs::write(&paths.variables, crate::variables::render(&variables)).map_err(|e| {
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

    // 在首次启动前固定 Java 与配置的完整摘要，失败后不采信被改写的同名入口。
    let repair_inputs = if req.bind_repair
        && (req.verify_launch || req.check_launch)
        && req.accept_eula
        && !req.zip_only
    {
        let (java, root, client, cancel) = (
            java.clone(),
            out_dir.clone(),
            client.clone(),
            cancel.clone(),
        );
        match tokio::task::spawn_blocking(move || {
            repair::LaunchInputs::capture(&java, &root, &client, cancel.as_ref())
        })
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r)
        {
            Ok(inputs) => Some(inputs),
            Err(e) => {
                warnings.push(format!("无法绑定本轮启动输入；不提供修复：{e}"));
                None
            }
        }
    } else {
        None
    };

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

            let first = crate::launch::run_once_with_budget(
                &java,
                &out_dir,
                installed.launch(),
                cancel_ref,
                &progress_first,
                crate::launch::LaunchVerification {
                    wait_for_done: false,
                    budget: services.launch_budget,
                    expected_mods: &expected_launch_mods,
                },
            )
            .await
            .map_err(|error| launch_stage_failure(&emit, &services, run_id, "首次启动", error))?;

            launch_attempts.push(first.clone());
            // 首启失败也提供诊断，不能用第二次启动掩盖第一次失败。
            let outcome = if first.failure.is_some() {
                first
            } else {
                verify_installed_runtime(&installed, &out_dir, &cancel, &emit, "复核启动工件")
                    .await?;
                emit(BuildStage::VerifyLaunch {
                    message: "第二次启动：等待服务端就绪".into(),
                });
                let progress_verify = |msg: &str| {
                    emit(BuildStage::VerifyLaunch {
                        message: msg.to_string(),
                    });
                };
                crate::launch::run_once_with_budget(
                    &java,
                    &out_dir,
                    installed.launch(),
                    cancel_ref,
                    &progress_verify,
                    crate::launch::LaunchVerification {
                        wait_for_done: true,
                        budget: services.launch_budget,
                        expected_mods: &expected_launch_mods,
                    },
                )
                .await
                .map_err(|error| {
                    launch_stage_failure(&emit, &services, run_id, "验证启动", error)
                })?
            };

            if launch_attempts
                .last()
                .is_none_or(|previous| previous.attempt_id != outcome.attempt_id)
            {
                launch_attempts.push(outcome.clone());
            }
            launch_failed = outcome.failure.is_some() || !outcome.reached_done;
            launch_verified = outcome.reached_done && !launch_failed;
            tracing::info!(run_id, attempt_id = %outcome.attempt_id, reason = ?outcome.termination_reason,
                ready = launch_verified, "本轮启动验证已结束");
            launch_log = Some(outcome.log_path.clone());
            if launch_failed {
                let reason = outcome
                    .failure
                    .as_deref()
                    .unwrap_or("服务端未报告就绪。")
                    .to_string();
                let log_path = outcome.log_path.clone();
                let mods_dir = paths.mods.clone();
                let diagnosed = tokio::task::spawn_blocking(move || {
                    let log_text = read_log_for_report(&log_path);
                    let diagnostic =
                        crate::diagnose::diagnose_with_mods(&log_text, false, &mods_dir);
                    (diagnostic, log_text, log_path)
                })
                .await
                .map_err(|error| stage_fail(&emit, "失败诊断", format!("诊断任务失败：{error}")))?;
                if let (Some(mut d), log_text, log_path) = diagnosed {
                    d.summary = format!("{reason} {}", d.summary);
                    if outcome.log_truncated {
                        d.warnings.push(
                            "本轮日志已截断，诊断可能缺少上下文；请同时核对逐轮观察记录。".into(),
                        );
                    }
                    warnings.push(format!("开服检测失败：{}", d.summary));
                    diagnosis = Some(LaunchDiagnosis::build(d, log_text, log_path));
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
        return Err(stage_cancelled(
            &emit,
            "生成服务端",
            "构建已取消，未继续写入生成清单。".into(),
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
    let mut zip_replacements = if req.zip_after {
        portable_launch_files(installed.launch(), variables)
    } else {
        std::collections::BTreeMap::new()
    };
    {
        let previous = crate::manifest::Manifest::read_from(&out_dir);

        // 版本变更：不自动清空重装，只如实告诉用户，让他决定是否换个空目录
        let change = crate::manifest::compare_versions(
            previous.as_ref(),
            &game_version,
            req.loader.label(),
            Some(installed.loader_version()),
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

        let (all, mut unverified) = collect_files_for_manifest(&out_dir);
        let (fingerprints, failures) = crate::manifest::fingerprint_files(&out_dir, &all);
        unverified.extend(failures);
        unverified.sort_unstable();
        unverified.dedup();
        if !unverified.is_empty() {
            let sample = unverified
                .iter()
                .take(5)
                .map(|item| item.path.as_str())
                .collect::<Vec<_>>()
                .join("、");
            warnings.push(format!(
                "生成清单有 {} 项文件或目录未能核验（{}）。请查阅清单中的 unverified 项；启动必需工件另行复核。",
                unverified.len(), sample,
            ));
        }
        let mut manifest = crate::manifest::Manifest::new(
            &game_version,
            req.loader.label(),
            Some(installed.loader_version()),
            fingerprints,
        );
        manifest.included_unresolved = Some(req.included_unresolved);
        manifest.unverified = unverified;
        if let Err(e) = manifest.write_to(&out_dir) {
            warnings.push(format!("写入生成清单 manifest.json 失败：{e}"));
        }
        if req.zip_after {
            for (name, bytes) in &zip_replacements {
                if let Some(fingerprint) = manifest.files.get_mut(*name) {
                    *fingerprint = crate::manifest::fingerprint_bytes(bytes);
                }
            }
            let bytes = serde_json::to_vec_pretty(&manifest)
                .map_err(|e| stage_fail(&emit, "打包", format!("编码压缩包生成清单失败：{e}")))?;
            zip_replacements.insert(crate::manifest::MANIFEST_NAME, bytes);
        }
    }

    verify_installed_runtime(&installed, &out_dir, &cancel, &emit, "交付前复核启动工件").await?;
    crate::launch::ensure_properties_recovered(&out_dir)
        .map_err(|e| stage_fail(&emit, "交付前复核正式属性", e))?;

    // ── 打包 ──
    let zip_path = if req.zip_after {
        if cancel() {
            return Err(stage_cancelled(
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
        let (zip_cancel, observed) = observed_cancel(cancel.clone());
        match tokio::task::spawn_blocking(move || {
            if let Some(output) = zip_output {
                crate::path_safety::reject_link_ancestors(&output)?;
                crate::builder::pack_zip_named_cancellable(
                    &out_for_zip,
                    &output.join("服务端"),
                    zip_cancel.as_ref(),
                    &zip_replacements,
                )
            } else {
                crate::builder::pack_zip(&out_for_zip, zip_cancel.as_ref(), &zip_replacements)
            }
        })
        .await
        {
            Ok(Ok(p)) => Some(p.display().to_string()),
            Ok(Err(e)) => {
                return Err(stage_failure(
                    &emit,
                    "打包",
                    format!("打包失败：{e}；已生成的文件保留在：{}", out_dir.display()),
                    observed.load(Ordering::SeqCst),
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
        return Err(stage_cancelled(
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

    let install_log = crate::installer::install_log_path(&out_dir);
    Ok(BuildResult {
        install_log,
        repair_available: false,
        repair_seed: if launch_failed
            && launch_attempts
                .last()
                .is_some_and(|attempt| !attempt.observation_path.is_empty())
        {
            repair_inputs
                .zip(launch_attempts.last().cloned())
                .map(|(inputs, outcome)| repair::RepairSeed {
                    inputs,
                    root: out_dir,
                    client,
                    installed,
                    outcome,
                    active: owned_mods,
                    source: req.jar_digests.unwrap_or_default(),
                    scripts: script_ids,
                })
        } else {
            None
        },
        run_id: 0,
        out_dir: out_str,
        zip_path,
        copied_mods,
        included_unresolved: req.included_unresolved,
        copied_configs,
        warnings,
        launch_verified,
        launch_log,
        launch_failed,
        diagnosis,
        launch_attempts,
    })
}

fn portable_launch_files(
    runtime: &crate::installer::RuntimeLaunch,
    mut variables: crate::variables::LaunchVariables,
) -> std::collections::BTreeMap<&'static str, Vec<u8>> {
    use crate::scripts::{BAT_NAME, PS1_NAME, SH_NAME, build_all, to_file_bytes};
    let scripts = build_all(runtime, std::path::Path::new("java"));
    variables.default_java = "java".into();
    [
        (BAT_NAME, to_file_bytes(&scripts.bat, BAT_NAME)),
        (SH_NAME, to_file_bytes(&scripts.sh, SH_NAME)),
        (PS1_NAME, to_file_bytes(&scripts.ps1, PS1_NAME)),
        (
            crate::diagnostic_names::VARIABLES_NAME,
            crate::variables::render(&variables).into_bytes(),
        ),
    ]
    .into()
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
pub(super) fn collect_files_for_manifest(
    out_dir: &std::path::Path,
) -> (Vec<PathBuf>, Vec<crate::manifest::UnverifiedItem>) {
    use crate::manifest::{UnverifiedItem, UnverifiedReason};
    let mut out: Vec<PathBuf> = Vec::new();
    let mut failures = Vec::new();
    let mut stack = vec![out_dir.to_path_buf()];

    while let Some(cur) = stack.pop() {
        let mut record = |path: &std::path::Path, reason| {
            failures.push(UnverifiedItem::at(out_dir, path, reason));
        };
        if crate::path_safety::reject_link_ancestors(&cur).is_err() {
            record(&cur, UnverifiedReason::DirectoryRead);
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&cur) else {
            record(&cur, UnverifiedReason::DirectoryRead);
            continue;
        };
        for entry in entries {
            let Ok(e) = entry else {
                record(&cur, UnverifiedReason::DirectoryEntry);
                continue;
            };
            let p = e.path();
            if p.strip_prefix(out_dir)
                .is_ok_and(crate::diagnostic_names::is_local_diagnostic)
            {
                continue;
            }
            // 用 symlink_metadata：跟随链接可能在坏链接上报错，
            // 也可能读到目录之外
            let Ok(meta) = std::fs::symlink_metadata(&p) else {
                record(&p, UnverifiedReason::FileMetadata);
                continue;
            };
            if crate::path_safety::is_link_or_reparse(&meta) {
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

    (out, failures)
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

    use std::io::{Read, Seek, SeekFrom};
    let read_tail = || -> std::io::Result<_> {
        crate::path_safety::reject_link_ancestors(std::path::Path::new(path))
            .map_err(std::io::Error::other)?;
        if !std::fs::symlink_metadata(path)?.is_file() {
            return Err(std::io::Error::other("不是普通日志文件"));
        }
        let mut file = std::fs::File::open(path)?;
        let start = file
            .metadata()?
            .len()
            .saturating_sub(REPORT_LIMIT_BYTES as u64);
        file.seek(SeekFrom::Start(start))?;
        let mut data = Vec::new();
        file.take(REPORT_LIMIT_BYTES as u64)
            .read_to_end(&mut data)?;
        Ok((data, start != 0))
    };
    let (data, truncated) = match read_tail() {
        Ok(pair) => pair,
        Err(e) => return format!("（无法读取日志文件 {path}：{e}。下一步：手动打开该文件查看。）"),
    };
    let mut text = String::from_utf8_lossy(&data).into_owned();

    // 从中间截断可能切在一个多字节字符中间，lossy 会留下替换符；
    // 去掉开头的残字，避免第一行是乱码。
    if truncated {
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
         这违反「只复制、不动原文件」。请将程序及其数据放到实例之外后重试。",
        client.display(),
        out.display()
    ))
}

pub(super) fn validate_build_real_paths(
    out: &std::path::Path,
    client: &std::path::Path,
) -> Result<(), String> {
    use crate::diagnostic_names::{CHECKED_LAUNCH_CONFIGS, MANAGED_LAUNCH_FILES};
    let out_real = crate::path_probe::resolve_path(out)?;
    let client_real = crate::path_probe::resolve_path(client)?;
    let target_mods = crate::path_probe::resolve_path(&out.join("mods"))?;
    let client_mods = crate::path_probe::resolve_path(&client.join("mods"))?;
    let overlap = |a: &std::path::Path, b: &std::path::Path| {
        crate::path_probe::contains_path(a, b) || crate::path_probe::contains_path(b, a)
    };
    if overlap(&out_real, &client_real) || overlap(&target_mods, &client_mods) {
        return Err(
            "服务端输出路径与客户端实例或原始模组目录重叠，请将程序及其数据放到实例之外后重试。"
                .into(),
        );
    }
    for name in ["config", "defaultconfigs", "libraries"]
        .into_iter()
        .chain(CHECKED_LAUNCH_CONFIGS.iter().copied())
        .chain(MANAGED_LAUNCH_FILES.iter().copied())
    {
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
        Ok(meta) if !meta.is_file() || crate::path_safety::is_link_or_reparse(&meta) => {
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

fn config_copy_cancelled() -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::Interrupted, "构建已取消")
}

fn copy_config_bytes(
    mut input: std::fs::File,
    output: &mut std::fs::File,
    mut hash: Option<&mut sha2::Sha256>,
    buffer: &mut [u8],
    cancel: &dyn Fn() -> bool,
) -> std::io::Result<bool> {
    use std::io::{ErrorKind, Read, Write};
    loop {
        if cancel() {
            return Ok(false);
        }
        let size = match input.read(buffer) {
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            result => result?,
        };
        if size == 0 {
            return Ok(true);
        }
        output.write_all(&buffer[..size])?;
        if let Some(h) = hash.as_deref_mut() {
            sha2::Digest::update(h, &buffer[..size]);
        }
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
#[cfg(test)]
pub(super) fn copy_spec_tree(
    src: &std::path::Path,
    dst: &std::path::Path,
    spec: &triage_config::CopySpec,
    cancel: &(dyn Fn() -> bool + Send + Sync),
    client: &std::path::Path,
    output_root: &std::path::Path,
) -> std::io::Result<(usize, Vec<String>)> {
    copy_spec_tracked(src, dst, spec, cancel, client, output_root)
        .map(|(n, failures, _)| (n, failures))
}

fn copy_spec_tracked(
    src: &std::path::Path,
    dst: &std::path::Path,
    spec: &triage_config::CopySpec,
    cancel: &(dyn Fn() -> bool + Send + Sync),
    client: &std::path::Path,
    output_root: &std::path::Path,
) -> std::io::Result<(usize, Vec<String>, script_inventory::Inventory)> {
    let mut scripts = script_inventory::Inventory::default();
    let reject_links = |path: &std::path::Path| {
        crate::path_safety::reject_link_ancestors(path)
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::PermissionDenied, error))
    };
    reject_links(client)?;
    let client_real = crate::path_probe::resolve_path(client).map_err(std::io::Error::other)?;
    let check_source = |source: &std::path::Path| -> std::io::Result<()> {
        validate_copy_source(client, &client_real, source)
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::PermissionDenied, error))
    };
    check_source(src)?;
    let output_real =
        crate::path_probe::resolve_path(output_root).map_err(std::io::Error::other)?;
    let check_target = |target: &std::path::Path| -> std::io::Result<()> {
        let real = validate_copy_target(output_root, &output_real, target)
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::PermissionDenied, error))?;
        if crate::path_probe::contains_path(&client_real, &real) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "配置目标指向客户端实例",
            ));
        }
        Ok(())
    };
    if cancel() {
        return Err(config_copy_cancelled());
    }
    check_target(dst)?;
    std::fs::create_dir_all(dst)?;
    let mut count = 0;
    let mut failures: Vec<String> = Vec::new();
    let mut buffer = vec![0u8; 64 * 1024];

    // 用栈而不是递归：`config/` 可能很深（某些整合包上千个子目录）
    let mut stack = vec![src.to_path_buf()];
    while let Some(cur) = stack.pop() {
        if cancel() {
            return Err(config_copy_cancelled());
        }
        check_source(&cur)?;
        let entries = std::fs::read_dir(&cur)?;
        for entry in entries {
            let entry = entry?;
            if cancel() {
                return Err(config_copy_cancelled());
            }
            let from = entry.path();
            if from.strip_prefix(client).is_ok_and(is_managed_copy_source) {
                continue;
            }
            let meta = std::fs::symlink_metadata(&from)?;
            if crate::path_safety::is_link_or_reparse(&meta) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    format!("配置源包含符号链接或重解析点：{}", from.display()),
                ));
            }
            check_source(&from)?;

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
            check_source(&from)?;
            // 与分类复制共用同一实现：残留的临时文件不该让这个文件永远复制不成功。
            let (temporary, mut output) =
                match crate::path_safety::open_unique_temp(&to, ".copying") {
                    Ok(pair) => pair,
                    Err(e) => {
                        failures.push(format!("{rel_str}：{e}"));
                        continue;
                    }
                };
            let script = script_inventory::key(output_root, &to);
            let fresh = script.is_some()
                && matches!(std::fs::symlink_metadata(&to), Err(e) if e.kind() == std::io::ErrorKind::NotFound);
            let mut hash: Option<sha2::Sha256> = fresh.then(Default::default);
            let copied = std::fs::File::open(&from).and_then(|input| {
                copy_config_bytes(input, &mut output, hash.as_mut(), &mut buffer, cancel)
            });
            drop(output);
            let result = match copied {
                Ok(complete) => {
                    if !complete || cancel() {
                        let _ = std::fs::remove_file(&temporary);
                        return Err(config_copy_cancelled());
                    }
                    if let Err(error) = check_target(&to) {
                        let _ = std::fs::remove_file(&temporary);
                        return Err(error);
                    }
                    if hash.is_some() {
                        // 可旁置的脚本必须是独占发布的本轮新文件，不能凭先前的不存在检查覆盖后来者。
                        let result = std::fs::hard_link(&temporary, &to);
                        let cleanup = std::fs::remove_file(&temporary);
                        result.and(cleanup)
                    } else {
                        let result = std::fs::rename(&temporary, &to);
                        if result.is_err() {
                            let _ = std::fs::remove_file(&temporary);
                        }
                        result
                    }
                }
                Err(e) => {
                    let _ = std::fs::remove_file(&temporary);
                    Err(e)
                }
            };
            match result {
                Ok(()) => {
                    count += 1;
                    if let Some(key) = script {
                        scripts.track(
                            key,
                            hash.map(|h| crate::output::digest_hex(&sha2::Digest::finalize(h))),
                        );
                    }
                }
                Err(e) => failures.push(format!("{rel_str}：{e}")),
            }
        }
    }

    if cancel() {
        return Err(config_copy_cancelled());
    }
    Ok((count, failures, scripts))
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
    let existing = crate::launch::read_properties(path)?;
    let mut rendered = want.render();
    if use_world {
        rendered.push_str("level-name=World\n");
    }
    let merged = if let Some(text) = &existing {
        let desired: Vec<_> = rendered
            .lines()
            .filter_map(|line| line.split_once('='))
            .collect();
        crate::launch::merge_property_records(text, &desired)?
    } else {
        rendered
    };
    if existing.as_deref() == Some(merged.as_str()) {
        return Ok(());
    }
    crate::launch::write_properties(path, &merged, existing.is_some())
}

#[cfg(test)]
mod runtime_copy_tests {
    use super::*;

    #[test]
    fn 两种分发位置都排除本机诊断并保留可移植启动文件() {
        use std::io::Read as _;
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("服务端");
        std::fs::create_dir(&source).unwrap();
        for folder in ["mods", "config", "logs", "crash-reports"] {
            std::fs::create_dir(source.join(folder)).unwrap();
        }
        let runtime =
            crate::installer::RuntimeLaunch::FabricJar(crate::installer::FABRIC_LAUNCH_JAR.into());
        let java = "D:/本机专用目录/Java/bin/java.exe";
        let vars = crate::variables::LaunchVariables {
            default_java: java.into(),
            xms: "2G".into(),
            xmx: "5G".into(),
            port: 25566,
            auto_restart: true,
            motd: "共享测试".into(),
        };
        let local = crate::scripts::build_all(&runtime, std::path::Path::new(java));
        let replacements = portable_launch_files(&runtime, vars.clone());
        for (name, body) in [
            (crate::scripts::BAT_NAME, local.bat),
            (crate::scripts::PS1_NAME, local.ps1),
            (crate::scripts::SH_NAME, local.sh),
            ("variables.txt", crate::variables::render(&vars)),
        ] {
            std::fs::write(source.join(name), body.as_bytes()).unwrap();
        }
        for name in [
            "mods/普通.jar",
            "config/启用.toml",
            "server.properties",
            "user_jvm_args.txt",
            "fabric-server-launch.jar",
            "加载器安装日志.txt",
            "官方加载器安装日志.txt",
            "启动验证日志-1-2-3.txt",
            "启动验证记录-1-2-3.json",
            "logs/latest.log",
            "crash-reports/crash.txt",
        ] {
            std::fs::write(source.join(name), b"fixture").unwrap();
        }
        let external = crate::builder::pack_zip_named_cancellable(
            &source,
            &root.path().join("分发"),
            &|| false,
            &replacements,
        )
        .unwrap();
        let normal = crate::builder::pack_zip(&source, &|| false, &replacements).unwrap();
        for zip in [external, normal] {
            let mut archive = zip::ZipArchive::new(std::fs::File::open(zip).unwrap()).unwrap();
            for name in [
                "mods/普通.jar",
                "config/启用.toml",
                "server.properties",
                "user_jvm_args.txt",
                "fabric-server-launch.jar",
            ] {
                assert!(archive.by_name(name).is_ok(), "缺少 {name}");
            }
            for name in [
                "加载器安装日志.txt",
                "官方加载器安装日志.txt",
                "启动验证日志-1-2-3.txt",
                "启动验证记录-1-2-3.json",
                "logs/latest.log",
                "crash-reports/crash.txt",
            ] {
                assert!(archive.by_name(name).is_err(), "不应分发 {name}");
                assert!(source.join(name).is_file(), "本机原件必须保留");
            }
            for (name, marker) in [
                (crate::scripts::BAT_NAME, "启动服务器.ps1"),
                (crate::scripts::PS1_NAME, "'java'"),
                (crate::scripts::SH_NAME, "'java'"),
                ("variables.txt", "XMX=5G"),
            ] {
                let mut text = String::new();
                archive
                    .by_name(name)
                    .unwrap()
                    .read_to_string(&mut text)
                    .unwrap();
                assert!(text.contains(marker), "{name} 缺少 {marker}");
                assert!(!text.contains(java));
            }
        }
        assert!(
            std::fs::read_to_string(source.join("variables.txt"))
                .unwrap()
                .contains(java)
        );
    }

    #[test]
    fn 快照窗口复制流只读一次且等长源替换仍被后续全量复核发现() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("源");
        let target = root.path().join("目标");
        std::fs::create_dir(&source).unwrap();
        std::fs::create_dir(&target).unwrap();
        let copy = source.join("选中.jar");
        let excluded = source.join("排除.jar");
        std::fs::write(&copy, b"abc").unwrap();
        std::fs::write(&excluded, b"wxyz").unwrap();
        let expected = crate::scan_files::jar_snapshot(&source, &|| false).unwrap();
        let source_dir = crate::scan_files::ScanDirectory::open(&source).unwrap();
        let entries = build_snapshot::snapshot_files(&source, &source_dir, &expected).unwrap();
        assert_eq!(entries.len(), 2);
        let output = target.join("选中.jar");
        let mut buffer = vec![0; 65_536];
        let (stage, copied) = prepare_verified_mod(
            &source_dir,
            &copy,
            &output,
            &expected["选中.jar"],
            &|| false,
            &mut buffer,
        )
        .unwrap();
        let checked = crate::scan_files::with_verified_jar(&source_dir, &excluded, |file, size| {
            stream_verified_mod(
                file,
                size,
                &expected["排除.jar"],
                &|| false,
                &mut std::io::sink(),
                &mut buffer,
            )
        })
        .unwrap();
        assert_eq!((copied, checked), (3, 4));
        assert_eq!(
            validate_snapshot(&source, &expected, &|| false).unwrap(),
            copied + checked
        );
        assert!(!output.exists());
        assert_eq!(std::fs::read(stage.path()).unwrap(), b"abc");
        publish_verified_mod(stage, &output, &|| false).unwrap();
        std::fs::write(&copy, b"bad").unwrap();
        assert!(
            validate_snapshot(&source, &expected, &|| false)
                .unwrap_err()
                .contains("已变化")
        );
        assert_eq!(std::fs::read(&output).unwrap(), b"abc");
        assert_eq!(std::fs::read(&copy).unwrap(), b"bad");
    }

    #[test]
    fn 已确认候选只复制记录中逐字对应的文件() {
        let selected = select_build_mods(
            vec!["示例.jar".into(), "示例.JAR".into()],
            &["示例.jar".into()],
            true,
        );
        assert_eq!(selected, [PathBuf::from("示例.jar")]);
    }

    #[test]
    fn 启动工件按用途保留既有保护范围() {
        use crate::diagnostic_names::{
            CHECKED_LAUNCH_CONFIGS, LOADER_LAUNCH_FILES, MANAGED_LAUNCH_FILES, RECOVERY_NAME,
            REPAIR_FIXED_INPUTS, SERVER_ICON_NAME,
        };

        for name in MANAGED_LAUNCH_FILES
            .iter()
            .chain(LOADER_LAUNCH_FILES)
            .copied()
            .chain([RECOVERY_NAME])
        {
            assert!(
                protected_copy_target(std::path::Path::new(name)).is_some(),
                "根目录工件未保护：{name}"
            );
            assert!(
                protected_copy_target(&PathBuf::from("config").join(name)).is_none(),
                "普通配置子目录同名文件不能被扩大限制：{name}"
            );
        }
        for name in CHECKED_LAUNCH_CONFIGS
            .iter()
            .copied()
            .chain([SERVER_ICON_NAME])
        {
            assert!(
                protected_copy_target(std::path::Path::new(name)).is_none(),
                "保持既有复制权限：{name}"
            );
        }
        assert_eq!(
            REPAIR_FIXED_INPUTS,
            ["user_jvm_args.txt", "variables.txt", "eula.txt"]
        );
    }

    #[test]
    fn 配置复制拒绝托管源并从根规格剪去其子树() {
        let fixture = tempfile::tempdir().unwrap();
        let client = fixture.path().join("客户端");
        let output = fixture.path().join("服务端");
        for directory in ["MODS", "Libraries", "mods-extra", "config/mods"] {
            let dir = client.join(directory);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("测试.txt"), directory).unwrap();
        }
        for source in ["./MODS", "Libraries", ".fabric", "versions", "cache"] {
            let spec = triage_config::CopySpec {
                destination: "副本".into(),
                ..triage_config::CopySpec::from_dir_name(source)
            };
            let error = validate_copy_sources(&[spec], &client).unwrap_err();
            assert!(
                error.contains("不能读取客户端模组或加载器管理的目录"),
                "{source}: {error}"
            );
        }
        let root_spec = triage_config::CopySpec {
            destination: "副本".into(),
            include: vec![".txt".into()],
            ..triage_config::CopySpec::from_dir_name("")
        };
        validate_copy_sources(std::slice::from_ref(&root_spec), &client).unwrap();
        std::fs::create_dir(&output).unwrap();
        let result = copy_spec_tree(
            &client,
            &output.join("副本"),
            &root_spec,
            &|| false,
            &client,
            &output,
        )
        .unwrap();
        assert_eq!(result, (2, vec![]));
        for blocked in ["MODS", "Libraries"] {
            assert!(!output.join("副本").join(blocked).exists());
            assert_eq!(
                std::fs::read_to_string(client.join(blocked).join("测试.txt")).unwrap(),
                blocked
            );
        }
        for allowed in ["mods-extra", "config/mods"] {
            assert_eq!(
                std::fs::read_to_string(output.join("副本").join(allowed).join("测试.txt"))
                    .unwrap(),
                allowed
            );
        }
    }

    #[test]
    fn 加载器管理路径禁写但保留普通中文配置复制() {
        let root = create_zip_staging(&std::env::temp_dir(), 7621, None).unwrap();
        let client = root.join("客户端");
        let output = root.join("服务端");
        let source = client.join("config");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::create_dir_all(&output).unwrap();
        std::fs::write(source.join("测试.toml"), "合法普通配置").unwrap();

        for target in [
            "Libraries/子目录",
            "versions",
            ".fabric",
            "cache",
            "run.bat",
            "user_jvm_args.txt",
            "fabric-server-launcher.properties",
        ] {
            let mut spec = triage_config::CopySpec::from_dir_name("config");
            spec.destination = target.to_owned();
            let error = validate_mods_copy_specs(&[spec], &output).unwrap_err();
            assert!(error.contains("加载器管理"), "{target}: {error}");
        }
        assert!(std::fs::read_dir(&output).unwrap().next().is_none());

        let spec = triage_config::CopySpec::from_dir_name("config");
        validate_mods_copy_specs(std::slice::from_ref(&spec), &output).unwrap();
        let (copied, errors) = copy_spec_tree(
            &source,
            &output.join("config"),
            &spec,
            &|| false,
            &client,
            &output,
        )
        .unwrap();
        assert_eq!(errors, Vec::<String>::new());
        assert_eq!(copied, 1);
        assert_eq!(
            std::fs::read_to_string(output.join("config/测试.toml")).unwrap(),
            "合法普通配置"
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(test)]
#[path = "build_cancel_tests.rs"]
mod cancel_tests;

#[tauri::command]
pub fn cancel_build(state: State<'_, AppState>) -> bool {
    !state.build_cancel().swap(true, Ordering::SeqCst)
}
