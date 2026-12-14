//! 分类结果的落地：按四种结论复制 jar 到独立目录。
//!
//! **只复制，绝不移动或删除原文件。**
//!
//! 这条约束不是保守，是必须的。用户的 mods 目录是整合包的本体，
//! 一旦程序有 bug 误删或误移，整个整合包就毁了——而用户可能花了
//! 几个月配置它。复制多占一份磁盘空间，代价完全可接受。
//!
//! 冲突处理：目标已有同名文件时，默认跳过而不是覆盖。
//! 覆盖会悄悄改变用户已有的布置，跳过则是安全的失败方式——
//! 用户看到「跳过 N 个」会自己去看，而没看到覆盖可能永远不知道。

use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{self, Write},
    path::{Component, Path, PathBuf},
    time::SystemTime,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use triage_core::{ModProfile, SideRequirement};

/// 复制只借用本轮可信身份，不依赖历史文件的序列化结构。
#[derive(Clone, Copy)]
pub(crate) struct CopySnapshot<'a> {
    pub(crate) directory: &'a str,
    pub(crate) run_id: u64,
    pub(crate) cancelled: bool,
    pub(crate) profiles: &'a [ModProfile],
    pub(crate) jar_digests: Option<&'a std::collections::BTreeMap<String, String>>,
}

/// 落地计划。
#[derive(Debug, Clone)]
pub(crate) struct OutputPlan {
    pub mods_dir: String,
    #[cfg(test)]
    pub root_dir: PathBuf,
    pub server_dir: String,
    pub client_dir: String,
    pub optional_dir: String,
    pub pending_dir: String,
    /// 目标已存在同名文件时是否覆盖
    pub overwrite: bool,
    /// 只预览不实际复制
    pub dry_run: bool,
}

/// 一个待复制项。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CopyItem {
    pub file_name: String,
    pub file_size: u64,
    pub from: String,
    pub to: String,
    pub requirement: SideRequirement,
}

/// 落地预览。
#[cfg(test)]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OutputPreview {
    pub items: Vec<CopyItem>,
    pub total_bytes: u64,
    /// 目标已存在同名文件的数量
    pub conflicts: usize,
    pub targets: OutputTargets,
}

#[cfg(test)]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OutputTargets {
    pub root: String,
    pub server: String,
    pub client: String,
    pub pending: String,
    pub optional: String,
}

/// 落地结果。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OutputReport {
    pub copied: Vec<CopyItem>,
    pub skipped: Vec<CopyItem>,
    pub failed: Vec<CopyFailure>,
    pub total_bytes: u64,
    pub cancelled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CopyFailure {
    pub file_name: String,
    pub reason: String,
}

#[derive(Debug)]
pub(super) struct AutomaticOutput {
    pub report: OutputReport,
    pub directory: Result<String, String>,
}

/// 自动复制直接使用本轮内存快照，不重读历史，也不进入手动复制的输出树。
/// 每个分类子目录从空目录创建，文件仍沿用逐字节校验及无覆盖发布。
pub(super) fn copy_automatically(
    data: &Path,
    snapshot: CopySnapshot<'_>,
    latest_scan: u64,
    finished_at: SystemTime,
) -> Result<AutomaticOutput, String> {
    let instant = jiff::Timestamp::try_from(finished_at)
        .map_err(|error| format!("无法读取扫描完成时刻：{error}"))?;
    let zone =
        jiff::tz::TimeZone::try_system().map_err(|error| format!("无法确认本机时区：{error}"))?;
    copy_snapshot_to_date(data, snapshot, latest_scan, &instant.to_zoned(zone))
}

fn copy_snapshot_to_date(
    data: &Path,
    snapshot: CopySnapshot<'_>,
    latest_scan: u64,
    local_time: &jiff::Zoned,
) -> Result<AutomaticOutput, String> {
    let source = fs::canonicalize(snapshot.directory)
        .map_err(|error| format!("无法访问本轮分类目录：{error}"))?;
    crate::path_safety::reject_link_ancestors(data)?;
    let real_data = fs::canonicalize(data)
        .map_err(|error| format!("无法访问程序的数据目录 {}：{error}", data.display()))?;
    if crate::path_probe::contains_path(&source, &real_data) {
        return Err("扫描目录包含分类输出位置，请选择原始模组目录。".into());
    }

    let minute = local_time.strftime("%Y年%m月%d日%H时%M分").to_string();
    for sequence in 1..=10_000 {
        let name = if sequence == 1 {
            minute.clone()
        } else {
            format!("{minute}（{sequence}）")
        };
        let root = data.join(name);
        // 遇到原有文件、目录或重解析点，一律改用下一个批次号。
        match fs::symlink_metadata(&root) {
            Ok(_) => continue,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("无法检查分类副本目录 {}：{error}", root.display())),
        }
        let plan = OutputPlan::at(root.clone(), snapshot.directory.to_owned(), false, false);
        let batch = prepare_batch(&plan, snapshot, None, latest_scan)?;
        // 用独占创建决定目录归属；并发出现同名路径时仍不会进入既有目录。
        match fs::create_dir(&root) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(format!("无法创建分类副本目录 {}：{error}", root.display())),
        }
        validate_for_source(&plan, &source)?;
        for target in [
            &plan.server_dir,
            &plan.client_dir,
            &plan.optional_dir,
            &plan.pending_dir,
        ] {
            fs::create_dir(target)
                .map_err(|error| format!("无法创建分类子目录 {target}：{error}"))?;
        }
        let report = apply(&plan, batch, &|| false, |_, _, _| {});
        let directory = (|| {
            validate_for_source(&plan, &source)?;
            let metadata = fs::symlink_metadata(&root)
                .map_err(|error| format!("无法访问 {}：{error}", root.display()))?;
            if !metadata.is_dir() || crate::path_safety::is_link_or_reparse(&metadata) {
                return Err("副本位置不再是安全的普通目录。".into());
            }
            crate::validate::openable_path(&root.display().to_string())
                .map_err(|error| error.message())
        })();
        return Ok(AutomaticOutput { report, directory });
    }
    Err(format!(
        "分类副本目录重名过多：{}。",
        data.join(minute).display()
    ))
}

impl OutputPlan {
    /// 同一分类快照复用目标；改判或源文件变化后，不混入旧分类产物。
    #[cfg(test)]
    pub(crate) fn managed(
        data: &Path,
        saved: CopySnapshot<'_>,
        mods_dir: String,
        overwrite: bool,
        dry_run: bool,
    ) -> Result<Self, String> {
        let root = crate::data_dir::OutputCategory::Classification.path(data);
        crate::path_safety::reject_link_ancestors(&root)?;
        let actual_root = crate::path_probe::resolve_path(&root)?;
        let source_path = crate::path_probe::resolve_path(Path::new(saved.directory))?;
        if crate::path_probe::contains_path(&source_path, &actual_root)
            || crate::path_probe::contains_path(&actual_root, &source_path)
        {
            return Err("扫描目录与程序的分类输出目录重叠，请选择原始模组目录。".into());
        }
        let mut source = source_path.display().to_string();
        if cfg!(windows) {
            source = source.to_lowercase();
        }
        let mut entries: Vec<_> = saved
            .profiles
            .iter()
            .map(|profile| {
                (
                    &profile.file_name,
                    &profile.file_sha256,
                    profile.verdict.requirement,
                )
            })
            .collect();
        entries.sort_unstable_by(|left, right| left.0.cmp(right.0));
        let identity = serde_json::to_vec(&(source, entries))
            .map_err(|error| format!("无法计算分类输出标识：{error}"))?;
        let fingerprint = digest_hex(&Sha256::digest(identity));
        Ok(Self::at(
            root.join(fingerprint),
            mods_dir,
            overwrite,
            dry_run,
        ))
    }

    fn at(root_dir: PathBuf, mods_dir: String, overwrite: bool, dry_run: bool) -> Self {
        let folder = |name| root_dir.join(name).display().to_string();
        Self {
            mods_dir,
            server_dir: folder("服务端"),
            client_dir: folder("客户端"),
            optional_dir: folder("服务端可选"),
            pending_dir: folder("待确认"),
            #[cfg(test)]
            root_dir,
            overwrite,
            dry_run,
        }
    }
}

/// 按分类决定目标目录。
fn target_for(plan: &OutputPlan, req: SideRequirement) -> PathBuf {
    match req {
        SideRequirement::BothSides => PathBuf::from(&plan.server_dir),
        SideRequirement::DisplayOnly => PathBuf::from(&plan.client_dir),
        SideRequirement::ServerOptional => PathBuf::from(&plan.optional_dir),
        SideRequirement::Unresolved => PathBuf::from(&plan.pending_dir),
    }
}

#[derive(Debug)]
pub(super) struct PreparedCopy {
    item: CopyItem,
    from: PathBuf,
    to: PathBuf,
    sha256: String,
}

fn valid_jar_name(name: &str) -> bool {
    let path = Path::new(name);
    if name
        .chars()
        .any(|ch| ch.is_control() || "/\\:<>\"|?*".contains(ch))
        || !matches!(path.components().next(), Some(Component::Normal(_)))
        || !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("jar"))
    {
        return false;
    }
    if !cfg!(windows) {
        return true;
    }
    !is_reserved_device_name(name)
}

/// Windows 保留设备名判定。导入解包与输出复制共用，避免两处名单分叉。
pub(crate) fn is_reserved_device_name(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|suffix| {
            matches!(
                suffix,
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

/// 前端档案只用于核对当前展示的分类；不用于决定源文件、目标或预期摘要。
#[derive(Debug, Clone, Deserialize)]
pub struct RequestedProfile {
    pub id: String,
    pub file_name: String,
    pub file_size: u64,
    pub file_sha256: Option<String>,
    pub verdict: RequestedVerdict,
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub struct RequestedVerdict {
    pub requirement: SideRequirement,
}

impl From<&ModProfile> for RequestedProfile {
    fn from(profile: &ModProfile) -> Self {
        Self {
            id: profile.id.clone(),
            file_name: profile.file_name.clone(),
            file_size: profile.file_size,
            file_sha256: profile.file_sha256.clone(),
            verdict: RequestedVerdict {
                requirement: profile.verdict.requirement,
            },
        }
    }
}

#[cfg(test)]
fn prepare(
    plan: &OutputPlan,
    saved: &crate::store::SavedResult,
    requested: &[ModProfile],
    latest_scan: u64,
) -> Result<Vec<PreparedCopy>, String> {
    let requested: Vec<RequestedProfile> = requested.iter().map(RequestedProfile::from).collect();
    prepare_requested(plan, test_snapshot(saved), &requested, latest_scan)
}

#[cfg(test)]
fn test_snapshot(saved: &crate::store::SavedResult) -> CopySnapshot<'_> {
    CopySnapshot {
        directory: &saved.directory,
        run_id: saved.run_id,
        cancelled: saved.cancelled,
        profiles: &saved.profiles,
        jar_digests: saved.jar_digests.as_ref(),
    }
}

/// 预览与落地只需要身份、大小、摘要和分类结论，不接收整份 ModProfile。
#[cfg(test)]
pub(crate) fn prepare_requested(
    plan: &OutputPlan,
    saved: CopySnapshot<'_>,
    requested: &[RequestedProfile],
    latest_scan: u64,
) -> Result<Vec<PreparedCopy>, String> {
    prepare_batch(plan, saved, Some(requested), latest_scan)
}

fn prepare_batch(
    plan: &OutputPlan,
    saved: CopySnapshot<'_>,
    requested: Option<&[RequestedProfile]>,
    latest_scan: u64,
) -> Result<Vec<PreparedCopy>, String> {
    if saved.cancelled
        || saved.profiles.is_empty()
        || (latest_scan != 0 && latest_scan != saved.run_id)
    {
        return Err("没有可用的完整分类结果，请重新完整分类后再复制。".into());
    }
    let saved_dir = fs::canonicalize(saved.directory)
        .map_err(|err| format!("无法访问上次扫描目录，请重新分类：{err}"))?;
    if crate::path_probe::resolve_path(Path::new(&plan.mods_dir))? != saved_dir {
        return Err("当前目录与分类目录不一致，请重新完整分类后再复制。".into());
    }
    validate_for_source(plan, &saved_dir)?;
    let missing_identity = "分类结果缺少可信的完整 SHA-256，请重新完整分类后再复制。";
    let digests = saved.jar_digests.ok_or(missing_identity)?;
    if digests.len() != saved.profiles.len() {
        return Err(missing_identity.into());
    }
    let stale = "分类结果已变化，请刷新分类结果并重新预览后再复制。";
    if requested.is_some_and(|rows| rows.len() != saved.profiles.len()) {
        return Err(stale.into());
    }
    let mut requested_by_id = requested.map(|rows| {
        rows.iter()
            .map(|p| (p.id.as_str(), p))
            .collect::<HashMap<_, _>>()
    });
    let mut names = HashSet::with_capacity(saved.profiles.len());
    let mut ids = HashSet::with_capacity(saved.profiles.len());
    saved
        .profiles
        .iter()
        .map(|p| {
            if !valid_jar_name(&p.file_name) {
                return Err(
                    "分类结果含有无法复制的模组文件名，请检查文件名并重新完整分类。".into(),
                );
            }
            let name_key = if cfg!(windows) {
                p.file_name.to_lowercase()
            } else {
                p.file_name.clone()
            };
            if !names.insert(name_key) {
                return Err("分类结果含有重复的模组文件名，请重新完整分类后再复制。".into());
            }
            let sha256 = digests
                .get(&p.file_name)
                .filter(|digest| {
                    digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit())
                })
                .filter(|digest| {
                    p.file_sha256
                        .as_ref()
                        .is_some_and(|profile_hash| profile_hash.eq_ignore_ascii_case(digest))
                })
                .ok_or(missing_identity)?;
            if !ids.insert(p.id.as_str()) {
                return Err(stale.into());
            }
            if let Some(requested) = &mut requested_by_id {
                let shown = requested.remove(p.id.as_str()).ok_or(stale)?;
                if shown.file_name != p.file_name
                    || shown.file_size != p.file_size
                    || shown.file_sha256 != p.file_sha256
                    || shown.verdict.requirement != p.verdict.requirement
                {
                    return Err(stale.into());
                }
            }
            let requirement = p.verdict.requirement;
            let from = saved_dir.join(&p.file_name);
            let to = target_for(plan, requirement).join(&p.file_name);
            Ok(PreparedCopy {
                item: CopyItem {
                    file_name: p.file_name.clone(),
                    file_size: p.file_size,
                    from: Path::new(&plan.mods_dir)
                        .join(&p.file_name)
                        .display()
                        .to_string(),
                    to: to.display().to_string(),
                    requirement,
                },
                from,
                to,
                sha256: sha256.clone(),
            })
        })
        .collect()
}

/// 预览只检查目标冲突，不读取模组正文或创建目录。
#[cfg(test)]
pub(super) fn preview(plan: &OutputPlan, batch: Vec<PreparedCopy>) -> OutputPreview {
    let total_bytes = batch.iter().fold(0u64, |total, copy| {
        total.saturating_add(copy.item.file_size)
    });
    let conflicts = batch
        .iter()
        .filter(|copy| fs::symlink_metadata(&copy.to).is_ok())
        .count();

    OutputPreview {
        items: batch.into_iter().map(|copy| copy.item).collect(),
        total_bytes,
        conflicts,
        targets: OutputTargets {
            root: plan.root_dir.display().to_string(),
            server: plan.server_dir.clone(),
            client: plan.client_dir.clone(),
            pending: plan.pending_dir.clone(),
            optional: plan.optional_dir.clone(),
        },
    }
}

fn check_cancel(cancel: &dyn Fn() -> bool) -> io::Result<()> {
    if cancel() {
        return Err(io::Error::new(io::ErrorKind::Interrupted, "复制已取消"));
    }
    Ok(())
}

fn stream_verified(
    source: &mut File,
    output: &mut impl Write,
    copy: &PreparedCopy,
    cancel: &dyn Fn() -> bool,
) -> io::Result<u64> {
    let changed = || io::Error::other("源模组内容与分类时不一致，请重新完整分类");
    let mut sha256 = Sha256::new();
    let count = match triage_sources::stream_hash::read_limited(
        source,
        64 * 1024,
        copy.item.file_size,
        cancel,
        |bytes| {
            output.write_all(bytes).map_err(|error| error.to_string())?;
            sha256.update(bytes);
            Ok(())
        },
    ) {
        Ok(count) => count,
        Err(triage_sources::stream_hash::StreamError::Cancelled) => {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "复制已取消"));
        }
        Err(triage_sources::stream_hash::StreamError::LimitExceeded) => {
            return Err(changed());
        }
        Err(triage_sources::stream_hash::StreamError::Io(error)) => return Err(error),
        Err(triage_sources::stream_hash::StreamError::Visit(error)) => {
            return Err(io::Error::other(error));
        }
    };
    if count != copy.item.file_size
        || !digest_hex(&sha256.finalize()).eq_ignore_ascii_case(&copy.sha256)
    {
        return Err(changed());
    }
    check_cancel(cancel)?;
    Ok(count)
}

pub(crate) use triage_core::digest_hex;

fn destination_exists(path: &Path, overwrite: bool) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(meta)
            if overwrite && (!meta.is_file() || crate::path_safety::is_link_or_reparse(&meta)) =>
        {
            Err(io::Error::other("同名目标不是普通文件，已保留原目标"))
        }
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn apply_one(
    plan: &OutputPlan,
    copy: &PreparedCopy,
    cancel: &dyn Fn() -> bool,
) -> io::Result<Option<u64>> {
    check_cancel(cancel)?;
    let from = &copy.from;
    let to = &copy.to;
    let source_dir = from
        .parent()
        .ok_or_else(|| io::Error::other("无法识别扫描目录"))?;
    let mut source = (|| {
        let meta = fs::symlink_metadata(from)?;
        if !meta.is_file() || crate::path_safety::is_link_or_reparse(&meta) {
            return Err(io::Error::other("源路径不是普通文件"));
        }
        File::open(from)
    })()
    .map_err(|error| io::Error::other(format!("无法访问源文件：{error}")))?;
    let skip = destination_exists(to, plan.overwrite)? && !plan.overwrite;
    if skip || plan.dry_run {
        let count = stream_verified(&mut source, &mut io::sink(), copy, cancel)?;
        return Ok((!skip).then_some(count));
    }

    validate_for_source(plan, source_dir).map_err(io::Error::other)?;
    let parent = to
        .parent()
        .ok_or_else(|| io::Error::other("无法识别目标目录"))?;
    fs::create_dir_all(parent)
        .map_err(|error| io::Error::other(format!("创建目录失败：{error}")))?;
    validate_for_source(plan, source_dir).map_err(io::Error::other)?;
    let mut staged = crate::path_safety::StagedFile::create(to, ".copying")
        .map_err(|error| io::Error::other(format!("无法安全创建临时文件：{error}")))?;
    let written = stream_verified(&mut source, staged.file(), copy, cancel)
        .and_then(|count| staged.sync().map(|()| count));
    written.and_then(move |count| {
        validate_for_source(plan, source_dir).map_err(io::Error::other)?;
        let exists = destination_exists(to, plan.overwrite)?;
        check_cancel(cancel)?;
        if plan.overwrite {
            staged.publish(to, crate::path_safety::PublishMode::Replace)?;
            Ok(Some(count))
        } else if exists {
            // 目标已存在：放弃发布，暂存文件随 `StagedFile` 一起清理。
            Ok(None)
        } else {
            match staged.publish(to, crate::path_safety::PublishMode::NoClobber) {
                Ok(()) => Ok(Some(count)),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(None),
                Err(error) => Err(io::Error::other(format!(
                    "无法在不覆盖的前提下发布目标文件，请确认目标磁盘支持硬链接且目录可写：{error}"
                ))),
            }
        }
    })
}

/// 执行复制；发布前的失败仅清理本次创建的暂存文件。
pub(super) fn apply(
    plan: &OutputPlan,
    batch: Vec<PreparedCopy>,
    cancel: &dyn Fn() -> bool,
    mut on_progress: impl FnMut(usize, usize, &str),
) -> OutputReport {
    let total = batch.len();
    let mut report = OutputReport::default();
    for (index, copy) in batch.into_iter().enumerate() {
        if cancel() {
            report.cancelled = true;
            break;
        }
        on_progress(index, total, &copy.item.file_name);
        match apply_one(plan, &copy, cancel) {
            Ok(Some(bytes)) => {
                report.copied.push(copy.item);
                report.total_bytes = report.total_bytes.saturating_add(bytes);
            }
            Ok(None) => report.skipped.push(copy.item),
            Err(error) if error.kind() == io::ErrorKind::Interrupted && cancel() => {
                report.cancelled = true;
                break;
            }
            Err(error) => report.failed.push(CopyFailure {
                file_name: copy.item.file_name,
                reason: format!("复制失败：{error}"),
            }),
        }
    }
    on_progress(total, total, "");
    report
}

/// 检查落地计划是否安全。
///
/// 使用真实路径检查目标，禁止目标等于或包含源目录，并禁止目标互相重叠。
/// 源目录下互不重叠的独立子目录仍可作为分类目标。
fn validate_for_source(plan: &OutputPlan, mods: &Path) -> Result<(), String> {
    let targets = [
        ("服务端", PathBuf::from(&plan.server_dir)),
        ("客户端", PathBuf::from(&plan.client_dir)),
        ("待确认", PathBuf::from(&plan.pending_dir)),
        ("服务端可选", PathBuf::from(&plan.optional_dir)),
    ];

    let real_mods = crate::path_probe::resolve_path(mods)?;
    let mut resolved = Vec::new();
    for (label, dir) in &targets {
        crate::path_safety::reject_link_ancestors(dir)?;
        let actual = crate::path_probe::resolve_path(dir)?;
        match fs::metadata(&actual) {
            Ok(meta) if !meta.is_dir() => return Err(format!("{label}的目标路径不是目录")),
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("无法检查{label}的目标目录：{error}")),
        }
        if crate::path_probe::contains_path(&actual, &real_mods) {
            return Err(format!("{label}的目标目录与扫描目录重叠，可能覆盖原始模组"));
        }
        resolved.push((*label, actual));
    }

    for i in 0..resolved.len() {
        for j in (i + 1)..resolved.len() {
            let (la, da) = &resolved[i];
            let (lb, db) = &resolved[j];
            if crate::path_probe::contains_path(da, db) || crate::path_probe::contains_path(db, da)
            {
                return Err(format!("{la}和{lb}的目录互相重叠"));
            }
        }
    }

    Ok(())
}

/// 路径比较。Windows 上大小写不敏感，且末尾分隔符不该影响判断。
#[cfg(test)]
fn same_path(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| {
        let s = p.display().to_string();
        let s = s.trim_end_matches(['\\', '/']).to_string();
        if cfg!(windows) { s.to_lowercase() } else { s }
    };
    norm(a) == norm(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::SavedResult;
    use triage_core::{Confidence, Evidence, Loader, Verdict};

    fn temp_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("modtriage_output_{}_{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn make_profile(dir: &Path, name: &str, req: SideRequirement, size: usize) -> ModProfile {
        let path = dir.join(name);
        std::fs::write(&path, vec![b'x'; size]).unwrap();

        ModProfile {
            id: name.into(),
            file_name: name.into(),
            file_path: path.display().to_string(),
            file_size: size as u64,
            loader: Loader::Fabric,
            descriptor_read: false,
            warnings: vec![],
            metadata_origin: None,
            mod_id: name.replace(".jar", ""),
            display_name: name.into(),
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
                supporting: vec![],
                dissenting: vec![],
                inconclusive: vec![],
            },
            overridden: false,
            file_sha256: Some(digest_hex(&Sha256::digest(vec![b'x'; size]))),
            dependency_details: vec![],
            bundled_mods: vec![],
        }
    }

    fn snapshot(plan: &OutputPlan, profiles: &[ModProfile]) -> SavedResult {
        SavedResult {
            run_id: 7,
            cancelled: false,
            finished_at: "2026-01-01T00:00:00Z".into(),
            directory: plan.mods_dir.clone(),
            summary: triage_core::ScanSummary::tally(profiles, 1),
            profiles: profiles.to_vec(),
            jar_digests: Some(
                profiles
                    .iter()
                    .map(|profile| {
                        (
                            profile.file_name.clone(),
                            profile.file_sha256.clone().unwrap(),
                        )
                    })
                    .collect(),
            ),
        }
    }

    fn fixture_preview(plan: &OutputPlan, profiles: &[ModProfile]) -> OutputPreview {
        let batch = prepare(plan, &snapshot(plan, profiles), profiles, 7).unwrap();
        super::preview(plan, batch)
    }

    fn fixture_apply(
        plan: &OutputPlan,
        profiles: &[ModProfile],
        cancel: &dyn Fn() -> bool,
        on_progress: impl FnMut(usize, usize, &str),
    ) -> OutputReport {
        let batch = prepare(plan, &snapshot(plan, profiles), profiles, 7).unwrap();
        super::apply(plan, batch, cancel, on_progress)
    }

    fn plan_for(root: &Path) -> OutputPlan {
        let mods = root.join("mods");
        std::fs::create_dir_all(&mods).unwrap();
        OutputPlan::at(mods.clone(), mods.display().to_string(), false, false)
    }

    #[test]
    fn 自动副本按本地时间分批且同一分钟不覆盖文件或旧目录() {
        let root = tempfile::tempdir().unwrap();
        let source = plan_for(root.path());
        let mods = Path::new(&source.mods_dir);
        let data = root.path().join("data");
        fs::create_dir(&data).unwrap();
        let old = data.join("输出/分类模组/minute");
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join("留存.jar"), b"old").unwrap();
        let local_time: jiff::Zoned = "2026-11-22T07:27:59Z"
            .parse::<jiff::Timestamp>()
            .unwrap()
            .in_tz("Asia/Shanghai")
            .unwrap();
        let base = "2026年11月22日15时27分";
        let profiles = [
            make_profile(mods, "共有.jar", SideRequirement::BothSides, 3),
            make_profile(mods, "客户端.jar", SideRequirement::DisplayOnly, 4),
            make_profile(mods, "可选.jar", SideRequirement::ServerOptional, 5),
            make_profile(mods, "待确认.jar", SideRequirement::Unresolved, 6),
        ];
        let saved = snapshot(&source, &profiles);
        let first = copy_snapshot_to_date(&data, test_snapshot(&saved), 7, &local_time).unwrap();
        assert_eq!(Path::new(&first.directory.unwrap()), data.join(base));
        assert_eq!(first.report.copied.len(), 4);
        assert_eq!(first.report.total_bytes, 18);
        assert!(first.report.failed.is_empty());
        let existing = data.join(format!("{base}（2）"));
        fs::write(&existing, "用户文件").unwrap();
        let next = copy_snapshot_to_date(&data, test_snapshot(&saved), 7, &local_time).unwrap();
        let next_root = data.join(format!("{base}（3）"));
        assert_eq!(Path::new(&next.directory.unwrap()), next_root);
        assert_eq!(next.report.copied.len(), 4);
        assert!(next.report.skipped.is_empty());
        for (group, profile) in ["服务端", "客户端", "服务端可选", "待确认"]
            .into_iter()
            .zip(&profiles)
        {
            let expected = vec![b'x'; usize::try_from(profile.file_size).unwrap()];
            for location in [data.join(base).join(group), next_root.join(group)] {
                assert_eq!(
                    fs::read(location.join(&profile.file_name)).unwrap(),
                    expected
                );
            }
            assert_eq!(fs::read(&profile.file_path).unwrap(), expected);
        }
        assert_eq!(fs::read_to_string(existing).unwrap(), "用户文件");
        assert_eq!(fs::read(old.join("留存.jar")).unwrap(), b"old");
    }

    #[test]
    fn 自动副本拒绝未核验的扫描且在失败前不创建批次() {
        let root = tempfile::tempdir().unwrap();
        let source = plan_for(root.path());
        let data = root.path().join("data");
        fs::create_dir(&data).unwrap();
        let local_time = jiff::Zoned::UNIX_EPOCH;
        let profile = make_profile(
            Path::new(&source.mods_dir),
            "本轮.jar",
            SideRequirement::BothSides,
            5,
        );
        let mut saved = snapshot(&source, std::slice::from_ref(&profile));
        for (latest, missing_identity, cancelled) in
            [(8, false, false), (7, true, false), (7, false, true)]
        {
            saved.cancelled = cancelled;
            let mut candidate = saved.clone();
            if missing_identity {
                candidate.jar_digests = None;
            }
            assert!(
                copy_snapshot_to_date(&data, test_snapshot(&candidate), latest, &local_time)
                    .unwrap_err()
                    .contains("重新完整分类")
            );
            assert!(fs::read_dir(&data).unwrap().next().is_none());
        }
        let empty = snapshot(&source, &[]);
        assert!(
            copy_snapshot_to_date(&data, test_snapshot(&empty), 7, &local_time)
                .unwrap_err()
                .contains("重新完整分类")
        );
        assert!(fs::read_dir(&data).unwrap().next().is_none());
    }

    #[test]
    fn 自动副本对变更源文件拒绝发布但保留其他已验证副本() {
        let root = tempfile::tempdir().unwrap();
        let source = plan_for(root.path());
        let mods = Path::new(&source.mods_dir);
        let data = root.path().join("data");
        fs::create_dir(&data).unwrap();
        let profiles = [
            make_profile(mods, "保持.jar", SideRequirement::BothSides, 3),
            make_profile(mods, "变更.jar", SideRequirement::BothSides, 3),
        ];
        let saved = snapshot(&source, &profiles);
        fs::write(mods.join("变更.jar"), b"123").unwrap();
        let output =
            copy_snapshot_to_date(&data, test_snapshot(&saved), 7, &jiff::Zoned::UNIX_EPOCH)
                .unwrap();
        let batch = PathBuf::from(output.directory.unwrap());
        assert_eq!(output.report.copied.len(), 1);
        assert_eq!(output.report.failed.len(), 1);
        assert_eq!(output.report.failed[0].file_name, "变更.jar");
        assert!(
            output.report.failed[0]
                .reason
                .contains("源模组内容与分类时不一致")
        );
        assert_eq!(fs::read(batch.join("服务端/保持.jar")).unwrap(), b"xxx");
        assert_eq!(fs::read_dir(batch.join("服务端")).unwrap().count(), 1);
        for group in ["客户端", "服务端可选", "待确认"] {
            assert!(fs::read_dir(batch.join(group)).unwrap().next().is_none());
        }
        assert_eq!(fs::read(mods.join("变更.jar")).unwrap(), b"123");
    }

    #[test]
    fn 预览不实际复制() {
        let root = temp_dir("preview");
        let plan = plan_for(&root);
        let mods = root.join("mods");

        let profiles = vec![
            make_profile(&mods, "a.jar", SideRequirement::BothSides, 100),
            make_profile(&mods, "b.jar", SideRequirement::DisplayOnly, 200),
        ];

        let p = fixture_preview(&plan, &profiles);
        assert_eq!(p.items.len(), 2);
        assert_eq!(p.total_bytes, 300);
        assert_eq!(p.conflicts, 0);

        // 目标目录不该被创建
        assert!(!mods.join("服务端").exists());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn 四类分别进独立目录且保留源文件() {
        let root = temp_dir("fourdirs");
        let plan = plan_for(&root);
        let mods = root.join("mods");

        let profiles = vec![
            make_profile(&mods, "s.jar", SideRequirement::BothSides, 10),
            make_profile(&mods, "c.jar", SideRequirement::DisplayOnly, 10),
            make_profile(&mods, "u.jar", SideRequirement::Unresolved, 10),
            make_profile(&mods, "o.jar", SideRequirement::ServerOptional, 11),
        ];

        let report = fixture_apply(&plan, &profiles, &|| false, |_, _, _| {});
        assert_eq!(report.copied.len(), 4);

        assert!(mods.join("服务端").join("s.jar").is_file());
        assert!(mods.join("客户端").join("c.jar").is_file());
        assert!(mods.join("待确认").join("u.jar").is_file());
        assert_eq!(
            fs::read(mods.join("服务端可选/o.jar")).unwrap(),
            fs::read(mods.join("o.jar")).unwrap()
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn 可选目录随快照输出且拒绝目标重叠() {
        let root = temp_dir("optional_managed");
        let source = plan_for(&root);
        let mods = PathBuf::from(&source.mods_dir);
        let profiles = [make_profile(
            &mods,
            "可选.jar",
            SideRequirement::ServerOptional,
            4,
        )];
        let saved = snapshot(&source, &profiles);
        let data = root.join("data");
        let mut plan =
            OutputPlan::managed(&data, test_snapshot(&saved), source.mods_dir, false, true)
                .unwrap();
        let folder = plan.root_dir.join("服务端可选");
        let preview = fixture_preview(&plan, &profiles);
        assert!(Path::new(&preview.targets.root).starts_with(data.join("输出").join("分类模组")));
        assert_eq!(Path::new(&preview.targets.optional), folder);
        assert_eq!(Path::new(&preview.items[0].to), folder.join("可选.jar"));
        assert!(!folder.exists());
        let mut changed = saved;
        changed.profiles[0].verdict.requirement = SideRequirement::Unresolved;
        let next = OutputPlan::managed(
            &data,
            test_snapshot(&changed),
            plan.mods_dir.clone(),
            false,
            true,
        )
        .unwrap();
        assert_ne!(plan.root_dir, next.root_dir);
        assert!(!data.exists());
        plan.server_dir = folder.join("嵌套目录").display().to_string();
        let error = prepare(&plan, &snapshot(&plan, &profiles), &profiles, 7).unwrap_err();
        assert!(error.contains("目录互相重叠"));
        assert!(!folder.exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn 原文件保持不变() {
        let root = temp_dir("keep_origin");
        let plan = plan_for(&root);
        let mods = root.join("mods");

        let profiles = vec![make_profile(&mods, "a.jar", SideRequirement::BothSides, 42)];
        fixture_apply(&plan, &profiles, &|| false, |_, _, _| {});

        // 这是整个模块最重要的不变量
        assert!(
            mods.join("a.jar").is_file(),
            "原文件必须还在，绝不能移动或删除"
        );
        assert!(mods.join("服务端").join("a.jar").is_file());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn 已存在同名文件时跳过() {
        let root = temp_dir("skip");
        let plan = plan_for(&root);
        let mods = root.join("mods");

        let profiles = vec![make_profile(&mods, "a.jar", SideRequirement::BothSides, 10)];

        // 先复制一次
        fixture_apply(&plan, &profiles, &|| false, |_, _, _| {});

        // 改一下目标文件内容，第二次应跳过而不是覆盖
        let target = mods.join("服务端").join("a.jar");
        std::fs::write(&target, "原有内容".as_bytes()).unwrap();

        let report = fixture_apply(&plan, &profiles, &|| false, |_, _, _| {});
        assert_eq!(report.skipped.len(), 1);
        assert_eq!(report.copied.len(), 0);
        assert_eq!(
            std::fs::read(&target).unwrap(),
            "原有内容".as_bytes(),
            "不该覆盖"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn 预览后新增的同名目标保留原样() {
        let root = temp_dir("new_conflict");
        let plan = plan_for(&root);
        let mods = root.join("mods");
        let profiles = [make_profile(
            &mods,
            "甲.jar",
            SideRequirement::BothSides,
            10,
        )];
        assert_eq!(fixture_preview(&plan, &profiles).conflicts, 0);
        let target_dir = Path::new(&plan.server_dir);
        fs::create_dir_all(target_dir).unwrap();
        let target = target_dir.join("甲.jar");
        fs::write(&target, "新建副本").unwrap();
        let report = fixture_apply(&plan, &profiles, &|| false, |_, _, _| {});
        assert_eq!(report.skipped.len(), 1);
        assert_eq!(report.copied.len(), 0);
        assert_eq!(fs::read(&target).unwrap(), "新建副本".as_bytes());
        assert_eq!(fs::read_dir(target_dir).unwrap().count(), 1);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn 覆盖模式仍保留同名目录() {
        let root = temp_dir("target_directory");
        let mut plan = plan_for(&root);
        plan.overwrite = true;
        let profiles = [make_profile(
            Path::new(&plan.mods_dir),
            "数据.jar",
            SideRequirement::BothSides,
            1,
        )];
        let conflicts = Path::new(&plan.server_dir).join("数据.jar");
        fs::create_dir_all(&conflicts).unwrap();
        let note = conflicts.join("存档.txt");
        fs::write(&note, "存档内容").unwrap();
        assert_eq!(fixture_preview(&plan, &profiles).conflicts, 1);
        let report = fixture_apply(&plan, &profiles, &|| false, |_, _, _| {});
        assert_eq!(report.failed.len(), 1);
        assert_eq!(fs::read(note).unwrap(), "存档内容".as_bytes());
        assert_eq!(fs::read_dir(&plan.server_dir).unwrap().count(), 1);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn 允许覆盖时真的覆盖() {
        let root = temp_dir("overwrite");
        let mut plan = plan_for(&root);
        plan.overwrite = true;
        let mods = root.join("mods");

        let profiles = vec![make_profile(&mods, "a.jar", SideRequirement::BothSides, 10)];

        let target = mods.join("服务端").join("a.jar");
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(&target, "旧".as_bytes()).unwrap();

        let report = fixture_apply(&plan, &profiles, &|| false, |_, _, _| {});
        assert_eq!(report.copied.len(), 1);
        assert_ne!(std::fs::read(&target).unwrap(), "旧".as_bytes());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn 同长内容变化保留原有目标并清理暂存() {
        let root = temp_dir("changed_content");
        let mut plan = plan_for(&root);
        plan.overwrite = true;
        let source = make_profile(
            Path::new(&plan.mods_dir),
            "模组.jar",
            SideRequirement::BothSides,
            10,
        );
        let profiles = [source];
        assert_eq!(fixture_preview(&plan, &profiles).conflicts, 0);
        let directory = Path::new(&plan.server_dir);
        fs::create_dir_all(directory).unwrap();
        let target = directory.join("模组.jar");
        fs::write(&target, "原有副本").unwrap();
        fs::write(&profiles[0].file_path, b"0123456789").unwrap();

        let report = fixture_apply(&plan, &profiles, &|| false, |_, _, _| {});
        assert_eq!(report.copied.len(), 0);
        assert_eq!(report.failed.len(), 1);
        assert!(report.failed[0].reason.contains("源模组内容与分类时不一致"));
        assert_eq!(fs::read(&target).unwrap(), "原有副本".as_bytes());
        assert_eq!(fs::read_dir(directory).unwrap().count(), 1);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn 缺少目录完整摘要或档案摘要明确要求重扫() {
        let root = temp_dir("legacy_identity");
        let plan = plan_for(&root);
        let profiles = [make_profile(
            Path::new(&plan.mods_dir),
            "旧档案.jar",
            SideRequirement::BothSides,
            10,
        )];
        let mut legacy = snapshot(&plan, &profiles);
        legacy.jar_digests = None;
        assert!(
            prepare(&plan, &legacy, &profiles, 0)
                .unwrap_err()
                .contains("重新完整分类")
        );
        let mut missing_profile_digest = snapshot(&plan, &profiles);
        missing_profile_digest.profiles[0].file_sha256 = None;
        assert!(
            prepare(&plan, &missing_profile_digest, &profiles, 0)
                .unwrap_err()
                .contains("重新完整分类")
        );
        assert!(!Path::new(&plan.server_dir).exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn 达成快照一致才允许执行且使用当前权威目录() {
        let root = temp_dir("snapshot_agreement");
        let mut plan = plan_for(&root);
        let profiles = [make_profile(
            Path::new(&plan.mods_dir),
            "模组.JAR",
            SideRequirement::BothSides,
            10,
        )];
        let saved = snapshot(&plan, &profiles);
        let mut shown = profiles.clone();
        shown[0].verdict.requirement = SideRequirement::DisplayOnly;
        assert!(
            prepare(&plan, &saved, &shown, 7)
                .unwrap_err()
                .contains("重新预览")
        );
        assert!(
            prepare(&plan, &saved, &profiles, 8)
                .unwrap_err()
                .contains("重新完整分类")
        );
        let batch = prepare(&plan, &saved, &profiles, 0).unwrap();
        assert_eq!(
            batch[0].from,
            fs::canonicalize(&saved.directory).unwrap().join("模组.JAR")
        );
        assert_eq!(batch[0].item.requirement, SideRequirement::BothSides);
        let another = root.join("另一实例");
        fs::create_dir(&another).unwrap();
        plan.mods_dir = another.display().to_string();
        assert!(
            prepare(&plan, &saved, &profiles, 7)
                .unwrap_err()
                .contains("分类目录不一致")
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn 零长度档案仍核验完整摘要() {
        let root = temp_dir("empty_identity");
        let plan = plan_for(&root);
        let profiles = [make_profile(
            Path::new(&plan.mods_dir),
            "空档案.jar",
            SideRequirement::BothSides,
            0,
        )];
        let report = fixture_apply(&plan, &profiles, &|| false, |_, _, _| {});
        assert_eq!(report.copied.len(), 1);
        assert_eq!(report.total_bytes, 0);
        assert_eq!(
            fs::read(Path::new(&plan.server_dir).join("空档案.jar"))
                .unwrap()
                .len(),
            0
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn 源文件消失时记失败而不是崩溃() {
        let root = temp_dir("missing");
        let plan = plan_for(&root);
        let mods = root.join("mods");

        let profiles = vec![make_profile(&mods, "a.jar", SideRequirement::BothSides, 10)];
        // 扫描后用户把文件删了
        std::fs::remove_file(mods.join("a.jar")).unwrap();

        let p = fixture_preview(&plan, &profiles);
        assert_eq!(p.items.len(), 1);
        let report = fixture_apply(&plan, &profiles, &|| false, |_, _, _| {});
        assert_eq!(report.copied.len(), 0);
        assert_eq!(report.failed.len(), 1);
        assert_eq!(report.failed[0].file_name, "a.jar");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn 预览后缺失源文件的混合批次不可漏报() {
        let root = temp_dir("mixed_missing");
        let plan = plan_for(&root);
        let mods = root.join("mods");
        let profiles = vec![
            make_profile(&mods, "a.jar", SideRequirement::BothSides, 10),
            make_profile(&mods, "b.jar", SideRequirement::BothSides, 20),
            make_profile(&mods, "c.jar", SideRequirement::BothSides, 30),
        ];
        assert_eq!(fixture_preview(&plan, &profiles).items.len(), 3);
        std::fs::remove_file(mods.join("b.jar")).unwrap();
        std::fs::remove_file(mods.join("c.jar")).unwrap();
        std::fs::create_dir(mods.join("c.jar")).unwrap();
        let mut total = 0;
        let report = fixture_apply(&plan, &profiles, &|| false, |_, count, _| {
            total = count;
        });
        assert_eq!(total, 3);
        assert_eq!(report.copied.len(), 1);
        assert_eq!(report.copied[0].file_name, "a.jar");
        assert_eq!(report.failed.len(), 2);
        assert_eq!(report.failed[0].file_name, "b.jar");
        assert!(report.failed[0].reason.contains("无法访问源文件"));
        assert_eq!(report.failed[1].file_name, "c.jar");
        assert!(report.failed[1].reason.contains("不是普通文件"));
        assert_eq!(
            report.copied.len() + report.skipped.len() + report.failed.len(),
            profiles.len()
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn 无法读取的源文件即使目标已存在也必须报告失败() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = temp_dir("locked_source");
        let plan = plan_for(&root);
        let mods = root.join("mods");
        let profiles = vec![make_profile(&mods, "a.jar", SideRequirement::BothSides, 10)];
        std::fs::create_dir_all(&plan.server_dir).unwrap();
        std::fs::write(
            Path::new(&plan.server_dir).join("a.jar"),
            "原有目标".as_bytes(),
        )
        .unwrap();
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(mods.join("a.jar"))
            .unwrap();
        let report = fixture_apply(&plan, &profiles, &|| false, |_, _, _| {});
        assert_eq!(report.failed.len(), 1);
        assert_eq!(report.skipped.len(), 0);
        assert!(report.failed[0].reason.contains("无法访问源文件"));
        drop(lock);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn 取消后停止复制() {
        let root = temp_dir("cancel");
        let plan = plan_for(&root);
        let mods = root.join("mods");

        let profiles: Vec<ModProfile> = (0..5)
            .map(|i| make_profile(&mods, &format!("m{i}.jar"), SideRequirement::BothSides, 10))
            .collect();

        let count = std::cell::Cell::new(0);
        let report = fixture_apply(&plan, &profiles, &|| count.get() >= 2, |_, _, _| {
            count.set(count.get() + 1);
        });

        assert!(report.cancelled);
        assert!(report.copied.len() < 5);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn 拒绝目标就是扫描目录() {
        let root = temp_dir("same");
        let mods = root.join("mods");
        std::fs::create_dir_all(&mods).unwrap();

        let mut plan = OutputPlan::at(mods.clone(), mods.display().to_string(), false, false);
        plan.server_dir = mods.display().to_string();

        assert!(validate_for_source(&plan, Path::new(&plan.mods_dir)).is_err());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn 拒绝两个目标指向同一目录() {
        let root = temp_dir("dup");
        let mods = root.join("mods");
        std::fs::create_dir_all(&mods).unwrap();
        let same = mods.join("同一个").display().to_string();

        let mut plan = OutputPlan::at(mods.clone(), mods.display().to_string(), false, false);
        plan.server_dir.clone_from(&same);
        plan.client_dir = same;

        assert!(validate_for_source(&plan, Path::new(&plan.mods_dir)).is_err());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn 正常的子目录模式通过校验() {
        let root = temp_dir("ok");
        let plan = plan_for(&root);
        assert!(validate_for_source(&plan, Path::new(&plan.mods_dir)).is_ok());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn 路径比较忽略末尾分隔符() {
        assert!(same_path(Path::new("C:/a/b"), Path::new("C:/a/b/")));
        assert!(same_path(Path::new("C:/a/b"), Path::new("C:/a/b\\")));
    }

    #[test]
    fn 残留临时文件不能让复制永久失败() {
        let root = temp_dir("leftover_recover");
        let plan = plan_for(&root);
        let mods = root.join("mods");
        let profiles = vec![make_profile(&mods, "a.jar", SideRequirement::BothSides, 10)];
        let target = mods.join("服务端");
        std::fs::create_dir_all(&target).unwrap();

        // 模拟上次复制中途崩溃留下的半截临时文件
        let leftover = target.join("a.jar.copying");
        std::fs::write(&leftover, "半截内容").unwrap();

        let report = fixture_apply(&plan, &profiles, &|| false, |_, _, _| {});

        assert_eq!(report.copied.len(), 1, "残留临时文件不该挡住这一次复制");
        assert_eq!(std::fs::read(target.join("a.jar")).unwrap(), vec![b'x'; 10]);
        // 残留是别人的东西，原样保留
        assert_eq!(std::fs::read(&leftover).unwrap(), "半截内容".as_bytes());
        // 本次用的临时文件必须已被清掉
        assert!(!target.join("a.jar.copying1").exists());

        let _ = std::fs::remove_dir_all(root);
    }

    /// 真的规则是「**绝不动别人留下的临时文件**」，不是「遇到残留就失败」。
    ///
    /// 早先这里断言 `failed.len() == 1`，等于把「残片让这个模组永远复制
    /// 不成功」写成了期望行为。残片来自上一次崩溃，用户既看不到也不会清，
    /// 那条断言守的其实是个 bug。
    #[test]
    fn 已有临时文件不得覆盖() {
        let root = temp_dir("existing_copying");
        let plan = plan_for(&root);
        let mods = root.join("mods");
        let profiles = vec![make_profile(&mods, "a.jar", SideRequirement::BothSides, 10)];
        let target = Path::new(&plan.server_dir);
        std::fs::create_dir_all(target).unwrap();
        let temporary = target.join("a.jar.copying");
        std::fs::write(&temporary, "保留内容".as_bytes()).unwrap();
        let report = fixture_apply(&plan, &profiles, &|| false, |_, _, _| {});
        assert_eq!(std::fs::read(&temporary).unwrap(), "保留内容".as_bytes());
        assert_eq!(report.copied.len(), 1, "换一个临时名继续，不该整条失败");
        assert_eq!(std::fs::read(mods.join("a.jar")).unwrap(), vec![b'x'; 10]);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn 含上级目录的目标路径不得指向源目录() {
        let root = temp_dir("alias_parent");
        let mut plan = plan_for(&root);
        std::fs::create_dir(root.join("other")).unwrap();
        plan.server_dir = root
            .join("other")
            .join("..")
            .join("mods")
            .display()
            .to_string();
        assert!(validate_for_source(&plan, Path::new(&plan.mods_dir)).is_err());
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(windows)]
    #[test]
    fn 目录联接不得指向源目录() {
        let root = temp_dir("alias_junction");
        let mut plan = plan_for(&root);
        let alias = root.join("alias");
        let status = crate::proc::hidden("cmd.exe")
            .args(["/C", "mklink", "/J"])
            .arg(&alias)
            .arg(root.join("mods"))
            .status()
            .unwrap();
        assert!(status.success());
        plan.server_dir = alias.display().to_string();
        assert!(validate_for_source(&plan, Path::new(&plan.mods_dir)).is_err());
        std::fs::remove_dir(&alias).unwrap();
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn 预览统计冲突数() {
        let root = temp_dir("conflicts");
        let plan = plan_for(&root);
        let mods = root.join("mods");

        let profiles = vec![make_profile(&mods, "a.jar", SideRequirement::BothSides, 10)];

        // 目标预先存在
        std::fs::create_dir_all(mods.join("服务端")).unwrap();
        std::fs::write(mods.join("服务端").join("a.jar"), b"x").unwrap();

        let p = fixture_preview(&plan, &profiles);
        assert_eq!(p.conflicts, 1);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn 统计文案不误用未用变量() {
        // apply 的 dry_run 分支只累加报告，不写文件
        let root = temp_dir("dryrun");
        let mut plan = plan_for(&root);
        plan.dry_run = true;
        let mods = root.join("mods");

        let profiles = vec![make_profile(&mods, "a.jar", SideRequirement::BothSides, 77)];
        let report = fixture_apply(&plan, &profiles, &|| false, |_, _, _| {});

        assert_eq!(report.copied.len(), 1);
        assert_eq!(report.total_bytes, 77);
        assert!(
            !mods.join("服务端").join("a.jar").exists(),
            "dry_run 不该真的写文件"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn 证据类型可构造() {
        // 保证测试辅助与实际类型未脱节
        let e = Evidence::new(
            "p",
            "P",
            Some(SideRequirement::BothSides),
            Confidence::Certain,
            "r",
        );
        assert_eq!(e.confidence, Confidence::Certain);
    }
}
