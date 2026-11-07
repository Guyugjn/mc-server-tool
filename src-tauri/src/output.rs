//! 分类结果的落地：把 jar 复制到三个目录。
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

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use triage_core::{ModProfile, SideRequirement};

/// 落地计划。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OutputPlan {
    /// 扫描的 mods 目录
    pub mods_dir: String,
    /// 子目录模式或同级模式
    pub mode: triage_config::OutputMode,
    pub server_dir: String,
    pub client_dir: String,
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
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OutputPreview {
    pub items: Vec<CopyItem>,
    pub total_bytes: u64,
    /// 目标已存在同名文件的数量
    pub conflicts: usize,
    pub targets: OutputTargets,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OutputTargets {
    pub server: String,
    pub client: String,
    pub pending: String,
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

/// 按分类决定目标目录。
fn target_for(plan: &OutputPlan, req: SideRequirement) -> &Path {
    match req {
        SideRequirement::BothSides => Path::new(&plan.server_dir),
        SideRequirement::DisplayOnly => Path::new(&plan.client_dir),
        SideRequirement::Unresolved => Path::new(&plan.pending_dir),
    }
}

/// 独占创建一个临时文件名，绝不覆盖已存在的文件。
///
/// 为什么要**换名重试**而不是固定叫 `<目标>.copying`：
///
/// 固定名 + 独占创建的组合有个致命后果——上一次复制中途崩溃（断电、
/// 关机、强杀）留下的半截 `.copying` 会让这个模组**之后每一次都失败**。
/// 用户看到的是一份永远复制不全的目录，而他手上没有任何提示告诉他
/// 「去删掉那个隐藏的临时文件」。实测确认过这条路径：连续两次运行都是
/// `无法安全创建临时文件：文件存在`。
///
/// 也不能回头用「存在就覆盖」——那会把别人正在写的临时文件截断，
/// 正是这次要防的问题。所以：**换一个没被占用的名字**。
/// 残留文件原样留着不动（谁是它的主人都轮不到我们删），
/// 本次复制照常完成，下次运行也照常完成。
pub(crate) fn open_unique_temp(dest: &Path) -> std::io::Result<(PathBuf, std::fs::File)> {
    for attempt in 0..100u32 {
        let mut p = dest.as_os_str().to_os_string();
        if attempt == 0 {
            p.push(".copying");
        } else {
            p.push(format!(".copying{attempt}"));
        }
        let candidate = PathBuf::from(p);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => return Ok((candidate, file)),
            Err(e) => {
                // 被占用就换下一个名字：不覆盖、也不放弃这次复制。
                if e.kind() != std::io::ErrorKind::AlreadyExists {
                    return Err(e);
                }
            }
        }
    }
    Err(std::io::Error::other(
        "目标目录里同名临时文件过多，请清理残留的 .copying 文件后重试",
    ))
}

/// 生成落地计划。
///
/// 只处理确实存在于源目录的 jar。已不存在的（用户删了）跳过，
/// 不报错——扫描结果可能是几分钟前的，文件变动是正常的。
pub fn plan_copies(plan: &OutputPlan, profiles: &[ModProfile]) -> Vec<CopyItem> {
    profiles
        .iter()
        .filter(|p| Path::new(&p.file_path).is_file())
        .map(|p| {
            let target_dir = target_for(plan, p.verdict.requirement);
            CopyItem {
                file_name: p.file_name.clone(),
                file_size: p.file_size,
                from: p.file_path.clone(),
                to: target_dir.join(&p.file_name).display().to_string(),
                requirement: p.verdict.requirement,
            }
        })
        .collect()
}

/// 预览落地：算出要复制什么、总共多大、有多少冲突。
pub fn preview(plan: &OutputPlan, profiles: &[ModProfile]) -> OutputPreview {
    let items = plan_copies(plan, profiles);

    let total_bytes = items.iter().map(|i| i.file_size).sum();
    let conflicts = items.iter().filter(|i| Path::new(&i.to).exists()).count();

    OutputPreview {
        items,
        total_bytes,
        conflicts,
        targets: OutputTargets {
            server: plan.server_dir.clone(),
            client: plan.client_dir.clone(),
            pending: plan.pending_dir.clone(),
        },
    }
}

/// 取消检查回调。
pub type CancelFn = Box<dyn Fn() -> bool>;

/// 执行复制。
pub fn apply(
    plan: &OutputPlan,
    profiles: &[ModProfile],
    cancel: CancelFn,
    mut on_progress: impl FnMut(usize, usize, &str),
) -> OutputReport {
    let items = plan_copies(plan, profiles);
    let total = items.len();
    let mut report = OutputReport::default();

    for (i, item) in items.iter().enumerate() {
        if cancel() {
            report.cancelled = true;
            break;
        }

        on_progress(i, total, &item.file_name);

        let from = Path::new(&item.from);
        let to = Path::new(&item.to);

        // 目标已存在
        if to.exists() && !plan.overwrite {
            report.skipped.push(item.clone());
            continue;
        }

        // 源文件可能在扫描后被删掉了
        if !from.is_file() {
            report.failed.push(CopyFailure {
                file_name: item.file_name.clone(),
                reason: "源文件不存在了".into(),
            });
            continue;
        }

        if plan.dry_run {
            report.copied.push(item.clone());
            report.total_bytes += item.file_size;
            continue;
        }

        if let Err(reason) = validate(plan) {
            report.failed.push(CopyFailure {
                file_name: item.file_name.clone(),
                reason,
            });
            break;
        }
        // 建目标目录。三个目录可能嵌套在 mods 里，也可能在别处
        if let Some(parent) = to.parent()
            && let Err(e) = std::fs::create_dir_all(parent)
        {
            report.failed.push(CopyFailure {
                file_name: item.file_name.clone(),
                reason: format!("创建目录失败：{e}"),
            });
            continue;
        }

        // 先写临时文件再改名。
        //
        // `std::fs::copy` 在 Windows 上是「先截断目标、再流式写」：
        // 磁盘满、源文件读错、被杀毒软件锁住、用户中途取消，都会把
        // **已有的目标文件**留成 0 字节或半截。用户手工调过的 jar
        // 被一个损坏文件替换掉，而界面上只显示「复制失败 1 个」，
        // 他不会知道目标文件已经坏了。
        if let Err(reason) = validate(plan) {
            report.failed.push(CopyFailure {
                file_name: item.file_name.clone(),
                reason,
            });
            break;
        }
        let (tmp, mut tmp_file) = match open_unique_temp(to) {
            Ok(pair) => pair,
            Err(e) => {
                report.failed.push(CopyFailure {
                    file_name: item.file_name.clone(),
                    reason: format!("无法安全创建临时文件：{e}"),
                });
                continue;
            }
        };
        let copy_result = std::fs::File::open(from)
            .and_then(|mut src| std::io::copy(&mut src, &mut tmp_file))
            .and_then(|bytes| {
                drop(tmp_file);
                if item.file_size > 0 && bytes != item.file_size {
                    return Err(std::io::Error::other("复制字节数与扫描结果不一致"));
                }
                std::fs::rename(&tmp, to).map(|()| bytes)
            });

        match copy_result {
            Ok(bytes) => {
                if item.file_size > 0 && bytes != item.file_size {
                    let _ = std::fs::remove_file(to);
                    report.failed.push(CopyFailure {
                        file_name: item.file_name.clone(),
                        reason: format!(
                            "复制不完整：写入 {bytes} 字节，源文件应为 {} 字节",
                            item.file_size
                        ),
                    });
                    continue;
                }
                report.copied.push(item.clone());
                report.total_bytes += bytes;
            }
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                report.failed.push(CopyFailure {
                    file_name: item.file_name.clone(),
                    reason: format!("复制失败：{e}"),
                });
            }
        }
    }

    on_progress(total, total, "");
    report
}

/// 检查落地计划是否安全。
///
/// 使用真实路径检查目标，禁止目标等于或包含源目录，并禁止目标互相重叠。
/// 源目录下互不重叠的独立子目录仍可作为分类目标。
pub fn validate(plan: &OutputPlan) -> Result<(), String> {
    let mods = PathBuf::from(&plan.mods_dir);
    let targets = [
        ("服务端", PathBuf::from(&plan.server_dir)),
        ("客户端", PathBuf::from(&plan.client_dir)),
        ("待确认", PathBuf::from(&plan.pending_dir)),
    ];

    let real_mods = crate::path_probe::resolve_path(&mods)?;
    let mut resolved = Vec::new();
    for (label, dir) in &targets {
        let actual = crate::path_probe::resolve_path(dir)?;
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
        }
    }

    fn plan_for(root: &Path) -> OutputPlan {
        let mods = root.join("mods");
        std::fs::create_dir_all(&mods).unwrap();
        OutputPlan {
            mods_dir: mods.display().to_string(),
            mode: triage_config::OutputMode::Subdir,
            server_dir: mods.join("服务端").display().to_string(),
            client_dir: mods.join("客户端").display().to_string(),
            pending_dir: mods.join("待确认").display().to_string(),
            overwrite: false,
            dry_run: false,
        }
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

        let p = preview(&plan, &profiles);
        assert_eq!(p.items.len(), 2);
        assert_eq!(p.total_bytes, 300);
        assert_eq!(p.conflicts, 0);

        // 目标目录不该被创建
        assert!(!mods.join("服务端").exists());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn 三类分别进三个目录() {
        let root = temp_dir("threedirs");
        let plan = plan_for(&root);
        let mods = root.join("mods");

        let profiles = vec![
            make_profile(&mods, "s.jar", SideRequirement::BothSides, 10),
            make_profile(&mods, "c.jar", SideRequirement::DisplayOnly, 10),
            make_profile(&mods, "u.jar", SideRequirement::Unresolved, 10),
        ];

        let report = apply(&plan, &profiles, Box::new(|| false), |_, _, _| {});
        assert_eq!(report.copied.len(), 3);

        assert!(mods.join("服务端").join("s.jar").is_file());
        assert!(mods.join("客户端").join("c.jar").is_file());
        assert!(mods.join("待确认").join("u.jar").is_file());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn 原文件保持不变() {
        let root = temp_dir("keep_origin");
        let plan = plan_for(&root);
        let mods = root.join("mods");

        let profiles = vec![make_profile(&mods, "a.jar", SideRequirement::BothSides, 42)];
        apply(&plan, &profiles, Box::new(|| false), |_, _, _| {});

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
        apply(&plan, &profiles, Box::new(|| false), |_, _, _| {});

        // 改一下目标文件内容，第二次应跳过而不是覆盖
        let target = mods.join("服务端").join("a.jar");
        std::fs::write(&target, "原有内容".as_bytes()).unwrap();

        let report = apply(&plan, &profiles, Box::new(|| false), |_, _, _| {});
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
    fn 允许覆盖时真的覆盖() {
        let root = temp_dir("overwrite");
        let mut plan = plan_for(&root);
        plan.overwrite = true;
        let mods = root.join("mods");

        let profiles = vec![make_profile(&mods, "a.jar", SideRequirement::BothSides, 10)];

        let target = mods.join("服务端").join("a.jar");
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(&target, "旧".as_bytes()).unwrap();

        let report = apply(&plan, &profiles, Box::new(|| false), |_, _, _| {});
        assert_eq!(report.copied.len(), 1);
        assert_ne!(std::fs::read(&target).unwrap(), "旧".as_bytes());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn 源文件消失时记失败而不是崩溃() {
        let root = temp_dir("missing");
        let plan = plan_for(&root);
        let mods = root.join("mods");

        let profiles = vec![make_profile(&mods, "a.jar", SideRequirement::BothSides, 10)];
        // 扫描后用户把文件删了
        std::fs::remove_file(mods.join("a.jar")).unwrap();

        // plan_copies 会过滤掉不存在的文件，所以这里是 0 个待复制项
        let p = preview(&plan, &profiles);
        assert_eq!(p.items.len(), 0);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn 取消后停止复制() {
        let root = temp_dir("cancel");
        let plan = plan_for(&root);
        let mods = root.join("mods");

        let profiles: Vec<ModProfile> = (0..5)
            .map(|i| make_profile(&mods, &format!("m{i}.jar"), SideRequirement::BothSides, 10))
            .collect();

        // 用原子计数 + Arc：取消闭包要求 'static，
        // 借用局部变量活不到那么久
        let count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));

        let count_cancel = std::sync::Arc::clone(&count);
        let count_progress = std::sync::Arc::clone(&count);

        let report = apply(
            &plan,
            &profiles,
            Box::new(move || count_cancel.load(std::sync::atomic::Ordering::SeqCst) >= 2),
            move |_, _, _| {
                count_progress.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            },
        );

        assert!(report.cancelled);
        assert!(report.copied.len() < 5);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn 拒绝目标就是扫描目录() {
        let root = temp_dir("same");
        let mods = root.join("mods");
        std::fs::create_dir_all(&mods).unwrap();

        let plan = OutputPlan {
            mods_dir: mods.display().to_string(),
            mode: triage_config::OutputMode::Subdir,
            server_dir: mods.display().to_string(),
            client_dir: mods.join("客户端").display().to_string(),
            pending_dir: mods.join("待确认").display().to_string(),
            overwrite: false,
            dry_run: false,
        };

        assert!(validate(&plan).is_err());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn 拒绝两个目标指向同一目录() {
        let root = temp_dir("dup");
        let mods = root.join("mods");
        std::fs::create_dir_all(&mods).unwrap();
        let same = mods.join("同一个").display().to_string();

        let plan = OutputPlan {
            mods_dir: mods.display().to_string(),
            mode: triage_config::OutputMode::Subdir,
            server_dir: same.clone(),
            client_dir: same.clone(),
            pending_dir: mods.join("待确认").display().to_string(),
            overwrite: false,
            dry_run: false,
        };

        assert!(validate(&plan).is_err());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn 正常的子目录模式通过校验() {
        let root = temp_dir("ok");
        let plan = plan_for(&root);
        assert!(validate(&plan).is_ok());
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

        let report = apply(&plan, &profiles, Box::new(|| false), |_, _, _| {});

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
        let report = apply(&plan, &profiles, Box::new(|| false), |_, _, _| {});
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
        assert!(validate(&plan).is_err());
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
        assert!(validate(&plan).is_err());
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

        let p = preview(&plan, &profiles);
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
        let report = apply(&plan, &profiles, Box::new(|| false), |_, _, _| {});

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
