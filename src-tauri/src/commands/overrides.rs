//! 改判记录与客户端名单。

#[cfg(test)]
#[path = "overrides_scope_tests.rs"]
mod scope_tests;

use crate::{AppState, store::EffectiveSavedResult};
use serde::Serialize;
use tauri::State;
use triage_config::{OverrideEntry, OverrideScope};
use triage_core::{Loader, ModProfile, SideRequirement};

/// 所有上下文来自当前扫描档案；客户端只能选择，不得构造另一文件的摘要。
fn scoped_entry(
    mut entry: OverrideEntry,
    profiles: &[ModProfile],
    profile_id: Option<&str>,
) -> Result<OverrideEntry, String> {
    if entry.scope == OverrideScope::All {
        entry.mod_version = None;
        entry.loader = None;
        entry.file_sha256 = None;
        entry.validate_scope().map_err(|error| error.to_string())?;
        return Ok(entry);
    }
    let candidates: Vec<_> = profiles
        .iter()
        .filter(|profile| {
            profile.mod_id == entry.mod_id
                && profile_id.is_none_or(|id| id == profile.id)
                && entry
                    .mod_version
                    .as_deref()
                    .is_none_or(|version| version == profile.version)
                && entry.loader.is_none_or(|loader| loader == profile.loader)
        })
        .collect();
    let [profile] = candidates.as_slice() else {
        return Err("无法唯一确认当前扫描中的模组，请重新扫描并从具体文件发起改判。".into());
    };
    entry.mod_version = Some(profile.version.clone());
    entry.loader = Some(profile.loader);
    if entry.scope == OverrideScope::VersionLoader {
        entry.file_sha256 = None;
    }
    entry.validate_scope().map_err(|error| error.to_string())?;
    Ok(entry)
}

/* ───────────────────────── 手动改判 ───────────────────────── */

pub(super) fn lock_override_change(
    flag: &std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> Result<crate::ScanRunningGuard, String> {
    crate::ScanRunningGuard::try_acquire(flag)
        .ok_or_else(|| "正在分类或生成，请等待结束后再修改分类。".into())
}

#[derive(Serialize)]
pub struct SetOverrideResult {
    pub entry: OverrideEntry,
    pub result: Option<EffectiveSavedResult>,
}

/// 保存手动改判及权威分类视图。空备注保留原记录备注。
#[tauri::command(async)]
#[expect(
    clippy::too_many_arguments,
    reason = "Tauri 命令保留既有独立参数契约，新增可选作用域上下文以兼容旧调用"
)]
pub fn set_override(
    state: State<'_, AppState>,
    mod_id: String,
    requirement: SideRequirement,
    note: String,
    scope: Option<OverrideScope>,
    mod_version: Option<String>,
    loader: Option<Loader>,
    file_sha256: Option<String>,
    profile_id: Option<String>,
) -> Result<SetOverrideResult, String> {
    let _scan_guard = lock_override_change(state.scan_running())?;
    let scope = scope.unwrap_or_default();
    let entry = OverrideEntry {
        mod_id: mod_id.clone(),
        requirement,
        scope,
        mod_version,
        loader,
        file_sha256,
        note,
        created_at: String::new(),
        last_used_at: None,
    };
    let (saved, result) = state.store().change_overrides(
        |snapshot| {
            let mut entry = entry;
            let profiles = snapshot.map_or(&[][..], |saved| saved.profiles.as_slice());
            if scope == OverrideScope::File {
                let profile = profiles
                    .iter()
                    .find(|profile| {
                        profile.mod_id == mod_id
                            && profile_id.as_deref() == Some(profile.id.as_str())
                    })
                    .ok_or("文件作用域需要选择当前扫描中的确切文件，请重新扫描后再改判。")?;
                let expected = snapshot
                    .and_then(|saved| saved.jar_digests.as_ref())
                    .and_then(|digests| digests.get(&profile.file_name))
                    .filter(|digest| Some(digest.as_str()) == profile.file_sha256.as_deref())
                    .ok_or("当前扫描缺少可信文件摘要，请重新扫描后再使用文件作用域。")?;
                let actual = crate::scan_files::checked_file_digest(
                    std::path::Path::new(&profile.file_path),
                    profile.file_size,
                    &|| false,
                )?;
                if actual != *expected
                    || entry
                        .file_sha256
                        .as_deref()
                        .is_some_and(|hash| !hash.eq_ignore_ascii_case(&actual))
                {
                    return Err("文件内容已变化或摘要不符，请重新扫描后再改判。".into());
                }
                entry.file_sha256 = Some(actual);
            }
            let entry = scoped_entry(entry, profiles, profile_id.as_deref())?;
            let mut next = state.config().overrides;
            let saved = next.upsert_keeping_note(entry);
            Ok((saved, next))
        },
        |next| {
            state
                .try_mutate_config(|config| config.overrides = next)
                .map(|_| ())
        },
    )?;

    tracing::info!(mod_id = %mod_id, ?requirement, "已记录手动改判");

    // 本地学习：用户把这个模组改判成「仅客户端」，说明它确实是客户端模组。
    // 记进名单，下次扫描时直接给一条 Hint 提示。
    //
    // 只在**改判成仅客户端**时学：改判成「两端都需要」说明名单可能误伤了它，
    // 那正是反向例外的场景，由用户显式标（`except_client_mod`），不自动做——
    // 自动标例外会把一个真的客户端模组从名单里永久踢出去。
    if requirement == SideRequirement::DisplayOnly && scope == OverrideScope::All {
        let learned = crate::clientlist::ClientModList::load_for_update(state.data_dir()).and_then(
            |mut list| {
                list.learn(&mod_id, "");
                list.save(state.data_dir())
            },
        );
        match learned {
            Ok(path) => tracing::info!(path = %path.display(), "已把这个模组学进客户端名单"),
            // 写不进去只记日志：学习是锦上添花，不该让改判本身失败
            Err(e) => tracing::warn!(error = %e, "客户端名单落盘失败"),
        }
    }

    Ok(SetOverrideResult {
        entry: saved,
        result,
    })
}

#[tauri::command(async)]
pub fn clear_override(
    state: State<'_, AppState>,
    mod_id: String,
    record_key: Option<String>,
) -> Result<Option<EffectiveSavedResult>, String> {
    revoke_overrides(&state, |next| {
        if let Some(key) = record_key {
            let entry = next
                .get_record(&key)
                .ok_or("这条改判记录已不存在，请刷新后重试。")?;
            if entry.mod_id != mod_id {
                return Err("改判记录与模组标识不一致，未撤销任何记录。".into());
            }
            next.remove_record(&key);
        } else {
            next.remove(&mod_id);
        }
        Ok(())
    })
}

#[tauri::command(async)]
pub fn clear_all_overrides(
    state: State<'_, AppState>,
) -> Result<Option<EffectiveSavedResult>, String> {
    revoke_overrides(&state, |next| {
        next.clear();
        Ok(())
    })
}

fn revoke_overrides(
    state: &AppState,
    remove: impl FnOnce(&mut triage_config::OverrideTable) -> Result<(), String>,
) -> Result<Option<EffectiveSavedResult>, String> {
    let _scan_guard = lock_override_change(state.scan_running())?;
    state
        .store()
        .change_overrides(
            |_| {
                let mut next = state.config().overrides;
                remove(&mut next)?;
                Ok(((), next))
            },
            |next| {
                state
                    .try_mutate_config(|config| config.overrides = next)
                    .map(|_| ())
            },
        )
        .map(|((), result)| result)
        .map_err(|error| format!("未撤销改判：{error}"))
}

#[cfg(test)]
mod transaction_tests {
    use super::*;
    use triage_config::OverrideTable;

    #[test]
    fn 单条和批量撤销配置保存失败时保留两份持久状态() {
        let root = std::env::temp_dir().join(format!(
            "modtriage-override-transaction-{}",
            std::process::id()
        ));
        std::fs::create_dir(&root).unwrap();
        let state = crate::config_test_state(&root);
        state
            .try_mutate_config(|config| {
                config.overrides.insert(OverrideEntry {
                    mod_id: "样本".into(),
                    requirement: SideRequirement::BothSides,
                    scope: OverrideScope::All,
                    mod_version: None,
                    loader: None,
                    file_sha256: None,
                    note: String::new(),
                    created_at: String::new(),
                    last_used_at: None,
                });
            })
            .unwrap();
        let result = crate::store::SavedResult {
            run_id: 1,
            profiles: Vec::new(),
            summary: triage_core::ScanSummary::default(),
            cancelled: false,
            finished_at: String::new(),
            directory: String::new(),
            jar_digests: Some(std::collections::BTreeMap::new()),
        };
        state.store().save_scan(result, Vec::new()).unwrap();
        let history = std::fs::read(state.store().result_path()).unwrap();
        let config_path = root.join("config.json");
        let config = std::fs::read(&config_path).unwrap();
        let occupied = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(root.join("config.json.write-lock"))
            .unwrap();
        occupied.try_lock().unwrap();
        assert!(
            revoke_overrides(&state, |next| {
                next.remove("样本");
                Ok(())
            })
            .is_err()
        );
        assert!(
            revoke_overrides(&state, |next| {
                next.clear();
                Ok(())
            })
            .is_err()
        );
        assert_eq!(std::fs::read(&config_path).unwrap(), config);
        assert_eq!(std::fs::read(state.store().result_path()).unwrap(), history);
        assert!(state.config().overrides.get("样本").is_some());
        assert!(
            state
                .store()
                .load_effective_result(&OverrideTable::default())
                .unwrap()
                .is_some()
        );
        drop(occupied);
        std::fs::remove_dir_all(root).unwrap();
    }
}

/* ───────────────────────── 内置客户端名单 ───────────────────────── */

/// 名单的展示状态。
#[derive(Serialize)]
pub struct ClientListStatus {
    /// 用户是否在设置里启用了它
    pub enabled: bool,
    /// 有效条目数
    pub active: usize,
    /// 被标为反向例外的条目数
    pub excepted: usize,
    /// 名单文件路径（可能还没生成）
    pub path: String,
    pub source: &'static str,
    pub warning: Option<String>,
}

/// 读名单状态。只读，不改任何东西。
#[tauri::command]
pub fn client_list_status(state: State<'_, AppState>) -> ClientListStatus {
    let enabled = state.config().client_list_enabled();
    let effective = crate::clientlist::ClientModList::load_effective(state.data_dir());
    let (active, excepted) = effective.list.stats();
    ClientListStatus {
        enabled,
        active,
        excepted,
        source: effective.source,
        warning: effective.warning,
        path: state
            .data_dir()
            .join(crate::clientlist::LIST_FILE_NAME)
            .display()
            .to_string(),
    }
}

/// 把一个模组标为「名单误伤了它」，从此不再命中。
///
/// 这是误伤的唯一出口。没有它，一次误判会让用户永久不信这份名单。
/// 保留条目而不是删除，是为了让它下次更新名单时不会被重新加回来。
#[tauri::command]
pub fn except_client_mod(state: State<'_, AppState>, mod_id: String) -> Result<(), String> {
    if mod_id.trim().len() < 2 {
        return Err("模组 ID 太短，标例外没有意义。".into());
    }
    let _scan_guard = lock_override_change(state.scan_running())?;
    let mut list = crate::clientlist::ClientModList::load_for_update(state.data_dir())
        .map_err(|error| format!("客户端名单不可用，原文件未修改：{error}"))?;
    list.except(&mod_id);
    list.save(state.data_dir())
        .map(|_| ())
        .map_err(|e| format!("写入客户端名单失败：{e}"))
}

/// 恢复内置名单：把用户的学习记录与例外全部清掉，回到出厂状态。
#[tauri::command]
pub fn reset_client_list(state: State<'_, AppState>) -> Result<(), String> {
    let _scan_guard = lock_override_change(state.scan_running())?;
    crate::clientlist::ClientModList::reset_to_builtin(state.data_dir())
        .map_err(|e| format!("恢复客户端名单失败：{e}"))
}
