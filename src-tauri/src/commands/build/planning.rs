//! 从一次完整的启动失败和本次生成的分类快照，推导至多一个待确认动作；不接触文件系统。

use std::collections::BTreeSet;
use triage_core::dependency::{DependencyRelation, archive_providers, is_platform_id};
use triage_core::preflight::{VersionMatch, check_version};
use triage_core::{Confidence, ModProfile, SideRequirement};

#[cfg(test)]
mod tests;

#[derive(Debug)]
pub(super) struct Proposal {
    pub(super) restore: bool,
    pub(super) file_name: String,
    pub(super) reason: String,
}

pub(super) fn decide(
    log: &str,
    profiles: &[ModProfile],
    active: &BTreeSet<String>,
) -> Result<Proposal, String> {
    use crate::diagnose::{FailureKind, diagnose};
    if log.len() > 512 * 1024 || log.starts_with("（日志过长") {
        return Err("日志超出计划分析范围，不按局部日志修复。".into());
    }
    let kind = diagnose(log, false).ok_or("本轮没有失败诊断。")?.kind;
    if log.lines().any(|line| {
        let lower = line.to_ascii_lowercase();
        lower.contains("duplicate mod")
            || lower.contains("two mods provide")
            || lower.contains("is incompatible with")
            || ((lower.contains("kubejs") || lower.contains("_scripts"))
                && (lower.contains("error")
                    || lower.contains("exception")
                    || lower.contains("failed")))
    }) {
        return Err("本轮还有其他模组冲突或脚本报错，不能唯一归因。".into());
    }
    let listed: Vec<_> = profiles
        .iter()
        .filter(|p| active.contains(&p.file_name))
        .collect();
    if listed.len() != active.len()
        || listed
            .iter()
            .map(|p| &p.file_name)
            .collect::<BTreeSet<_>>()
            .len()
            != active.len()
        || listed.iter().any(|p| {
            !p.readable || !p.descriptor_read || p.nested_jars != 0 || !p.warnings.is_empty()
        })
    {
        return Err("输出档案不完整、存在内嵌归档或读取警告，无法核对全部依赖。".into());
    }
    match kind {
        FailureKind::MissingDependency => restore(log, profiles, &listed),
        FailureKind::ClientClassOnServer if !log.lines().any(missing_line) => isolate(log, &listed),
        _ => Err("本轮故障没有可证明的单一模组修复动作。".into()),
    }
}

fn valid_id(id: &str) -> bool {
    (2..=64).contains(&id.len())
        && id.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
        && !is_platform_id(id)
}

fn unique_provider<'a>(
    id: &str,
    profiles: impl Iterator<Item = &'a ModProfile>,
) -> Option<&'a ModProfile> {
    let mut found = profiles.filter(|p| {
        archive_providers(p)
            .iter()
            .any(|(key, _)| key.eq_ignore_ascii_case(id))
    });
    let p = found.next()?;
    (found.next().is_none() && p.mod_id == id).then_some(p)
}

fn standalone(p: &ModProfile) -> bool {
    p.readable
        && p.descriptor_read
        && p.warnings.is_empty()
        && p.bundled_mods.is_empty()
        && !p
            .verdict
            .inconclusive
            .iter()
            .any(|e| e.provider == "multi-mod-archive")
        && p.nested_jars == 0
}

fn missing_line(line: &str) -> bool {
    line.contains("which is missing") || line.contains("but it is not installed")
}

/// Fabric 只接受缺少「任意版本」的完整消息；版本不对、展示名称和普通建议不作为身份。
fn missing_pair(line: &str) -> Option<(&str, &str)> {
    let line = line.trim();
    let row = line.strip_prefix("- ").unwrap_or(line);
    let (issuer, tail) = row
        .strip_prefix("Mod '")?
        .split_once(" requires any version of ")?;
    let issuer = if let Some((_, rest)) = issuer.split_once("' (") {
        rest.split_once(')')?.0
    } else {
        issuer.strip_suffix('\'')?
    };
    let (dependency, reason) = tail.split_once(", ")?;
    if !matches!(
        reason.trim().trim_end_matches(['!', '.']),
        "which is missing" | "but it is not installed"
    ) {
        return None;
    }
    (valid_id(issuer) && valid_id(dependency)).then_some((issuer, dependency))
}

fn restore(log: &str, profiles: &[ModProfile], listed: &[&ModProfile]) -> Result<Proposal, String> {
    let mut pair = None;
    for line in log.lines().filter(|line| missing_line(line)) {
        let next = missing_pair(line).ok_or("日志缺少可核对的依赖者、目标 ID 或版本要求。")?;
        if pair.is_some_and(|old| old != next) {
            return Err("本轮点名多个缺失关系，请人工核对。".into());
        }
        pair = Some(next);
    }
    let (issuer, id) = pair.ok_or("日志中没有明确的单一缺失关系。")?;
    let host = unique_provider(issuer, listed.iter().copied())
        .ok_or("无法把依赖者唯一对应到当前输出。")?;
    let target =
        unique_provider(id, profiles.iter()).ok_or("没有唯一的、已分类的独立前置模组。")?;
    if !standalone(target)
        || listed.iter().any(|p| p.file_name == target.file_name)
        || host.loader != target.loader
        || target.loader != triage_core::Loader::Fabric
    {
        return Err("目标已在输出中、不是独立文件或与报告的加载器不匹配。".into());
    }
    let explicitly_client = target
        .declared_environment
        .as_deref()
        .is_some_and(|v| v.eq_ignore_ascii_case("client"))
        || target
            .verdict
            .supporting
            .iter()
            .chain(&target.verdict.dissenting)
            .any(|e| {
                e.provider == "local-metadata"
                    && e.confidence == Confidence::Certain
                    && e.supports == Some(SideRequirement::DisplayOnly)
            });
    if explicitly_client
        || target.overridden
        || target.verdict.requirement == SideRequirement::Unresolved
    {
        return Err("前置有明确客户端声明、人工改判或尚待确认，不能自动纳入。".into());
    }
    let mut confirmed = false;
    for owner in listed {
        for d in owner
            .dependency_details
            .iter()
            .filter(|d| d.mod_id.eq_ignore_ascii_case(id) && d.applies_to_server())
        {
            match d.relation {
                DependencyRelation::Required
                    if check_version(&d.requirement, d.dialect, &target.version)
                        == VersionMatch::Satisfied =>
                {
                    let known_side = d.side.as_deref().is_none_or(|s| {
                        matches!(s.to_ascii_lowercase().as_str(), "both" | "server" | "*")
                    });
                    confirmed |= owner.file_name == host.file_name
                        && d.owner_mod_id.as_deref().unwrap_or(&owner.mod_id) == issuer
                        && known_side;
                }
                DependencyRelation::Suggested | DependencyRelation::Recommended => {}
                _ => return Err("输出模组对该前置的约束不一致或不明确，请人工核对。".into()),
            }
        }
    }
    if !confirmed {
        return Err("缺失声明未与已复制依赖者的服务端硬依赖相互印证。".into());
    }
    check_restored_dependencies(target, listed)?;
    Ok(Proposal {
        restore: true,
        file_name: target.file_name.clone(),
        reason: format!(
            "加载器报告 {issuer} 缺少 {id}；当前输出的硬依赖声明与源归档身份、版本相符。"
        ),
    })
}

/// 新增归档不能引入已知冲突、重复身份或新的缺失硬依赖。平台版本不在档案里。
fn check_restored_dependencies(target: &ModProfile, listed: &[&ModProfile]) -> Result<(), String> {
    let providers: Vec<_> = listed.iter().flat_map(|p| archive_providers(p)).collect();
    let added = archive_providers(target);
    if added.iter().any(|(id, _)| {
        providers
            .iter()
            .any(|(existing, _)| id.eq_ignore_ascii_case(existing))
    }) {
        return Err("前置归档的其他身份与现有输出重叠。".into());
    }
    for d in &target.dependency_details {
        if !d.applies_to_server() || is_platform_id(&d.mod_id) {
            continue;
        }
        let mut options = providers
            .iter()
            .chain(&added)
            .filter(|(id, _)| id.eq_ignore_ascii_case(&d.mod_id));
        match d.relation {
            DependencyRelation::Suggested | DependencyRelation::Recommended => {}
            DependencyRelation::Required
                if options.any(|(_, v)| {
                    (v.is_some()
                        || d.requirement == triage_core::dependency::VersionRequirement::Any)
                        && check_version(&d.requirement, d.dialect, v.unwrap_or_default())
                            == VersionMatch::Satisfied
                }) => {}
            DependencyRelation::Breaks | DependencyRelation::Conflicts
                if options.next().is_none() => {}
            _ => {
                return Err(format!(
                    "加入前置后无法确认其依赖或冲突「{}」是否满足。",
                    d.mod_id
                ));
            }
        }
    }
    if target.depends_on.iter().any(|id| {
        !target
            .dependency_details
            .iter()
            .any(|d| d.mod_id.eq_ignore_ascii_case(id))
    }) || listed.iter().any(|p| {
        p.dependency_details.iter().any(|d| {
            d.applies_to_server()
                && matches!(
                    d.relation,
                    DependencyRelation::Unknown
                        | DependencyRelation::Breaks
                        | DependencyRelation::Conflicts
                )
                && added
                    .iter()
                    .any(|(id, _)| id.eq_ignore_ascii_case(&d.mod_id))
        })
    }) {
        return Err("前置的依赖档案不完整或其身份与现有约束冲突。".into());
    }
    Ok(())
}

/// 只接受同一个入口点异常的原因链；不能把独立线程或之前的 Mixin 提及拼接为因果证据。
fn failing_entrypoint(log: &str) -> Option<&str> {
    let mut current = None;
    let mut owner = None;
    let mut confirmed = false;
    for raw in log.lines() {
        let line = raw.trim();
        if line.contains("Could not execute entrypoint stage") {
            let error = line.strip_prefix("Caused by: ").unwrap_or(line);
            let rest = error.strip_prefix("java.lang.RuntimeException: Could not execute entrypoint stage 'main' due to errors, provided by '")?;
            let (id, class) = rest.split_once("' at '")?;
            if !valid_id(id) || !class.ends_with("'!") || owner.is_some_and(|old| old != id) {
                return None;
            }
            owner = Some(id);
            current = Some(id);
        } else if let Some(cause) = line.strip_prefix("Caused by: ") {
            if let Some(class) = cause
                .strip_prefix("java.lang.NoClassDefFoundError: ")
                .or_else(|| cause.strip_prefix("java.lang.ClassNotFoundException: "))
                && (class.starts_with("net/minecraft/client/")
                    || class.starts_with("net.minecraft.client."))
            {
                current?;
                confirmed = true;
            }
        } else if line.starts_with("Suppressed:") {
            return None;
        } else if !(line.starts_with("at ") || line.starts_with("... ")) {
            current = None;
        }
    }
    owner.filter(|_| confirmed)
}

fn isolate(log: &str, listed: &[&ModProfile]) -> Result<Proposal, String> {
    let id = failing_entrypoint(log).ok_or("客户端类错误不能唯一归因到同一失败入口的模组。")?;
    let target = unique_provider(id, listed.iter().copied())
        .ok_or("失败入口不能唯一对应到输出中的独立模组。")?;
    if !standalone(target) || target.overridden || target.loader != triage_core::Loader::Fabric {
        return Err("目标并非独立的 Fabric 模组或已有人工决定，未提出旁置。".into());
    }
    let ids = archive_providers(target);
    let supplied = |id: &str| {
        ids.iter()
            .any(|(provided, _)| provided.eq_ignore_ascii_case(id))
    };
    for &other in listed.iter().filter(|p| p.file_name != target.file_name) {
        let legacy = other.depends_on.iter().any(|id| {
            supplied(id)
                && !other
                    .dependency_details
                    .iter()
                    .any(|d| d.mod_id.eq_ignore_ascii_case(id))
        });
        if legacy
            || other.dependency_details.iter().any(|d| {
                d.applies_to_server()
                    && matches!(
                        d.relation,
                        DependencyRelation::Required | DependencyRelation::Unknown
                    )
                    && (supplied(&d.mod_id) || d.relation == DependencyRelation::Unknown)
            })
        {
            return Err(format!(
                "不能旁置 {}：{} 对它有服务端硬依赖，或其依赖声明不完整。",
                target.file_name, other.file_name
            ));
        }
    }
    Ok(Proposal {
        restore: false,
        file_name: target.file_name.clone(),
        reason: format!(
            "入口点归属于 {id}，同一异常链明确缺少客户端类；未发现其他已复制模组强制依赖其身份或别名。"
        ),
    })
}
