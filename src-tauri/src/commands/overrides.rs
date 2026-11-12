//! 改判记录与客户端名单。

use crate::AppState;
use serde::Serialize;
use tauri::State;
use triage_core::SideRequirement;

/* ───────────────────────── 手动改判 ───────────────────────── */

pub(super) fn lock_override_change(
    flag: &std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> Result<crate::ScanRunningGuard, String> {
    crate::ScanRunningGuard::try_acquire(flag)
        .ok_or_else(|| "正在分类或生成，请等待结束后再修改分类。".into())
}

/// 记录一次手动改判。
///
/// **备注是「不传就保留」，不是「不传就清空」。** 前端在只想改分类、
/// 不重填备注时会传空字符串；而配置是整份覆盖写的，一次空串就会把
/// 用户之前写下的判据永久抹掉。清空备注的意图由 `clear_override` 表达
/// （整条删除），不靠把 note 写空。
///
/// 返回落盘后的整条记录（含后端补上的时间戳），前端据此同步 `config.overrides`——
/// 不同步的话，之后任意一次 `patchConfig` 都会把旧数组整份存回去，
/// 把刚做的改判抹掉。
#[tauri::command]
pub fn set_override(
    state: State<'_, AppState>,
    mod_id: String,
    requirement: SideRequirement,
    note: String,
) -> Result<triage_config::OverrideEntry, String> {
    let _scan_guard = lock_override_change(state.scan_running())?;
    let entry = triage_config::OverrideEntry {
        mod_id: mod_id.clone(),
        requirement,
        note,
        created_at: String::new(),
        last_used_at: None,
    };

    let mut saved = entry.clone();
    state.mutate_config(|c| {
        saved = c.overrides.upsert_keeping_note(entry.clone());
    });

    tracing::info!(mod_id = %mod_id, ?requirement, "已记录手动改判");

    // 本地学习：用户把这个模组改判成「仅客户端」，说明它确实是客户端模组。
    // 记进名单，下次扫描时直接给一条 Hint 提示。
    //
    // 只在**改判成仅客户端**时学：改判成「两端都需要」说明名单可能误伤了它，
    // 那正是反向例外的场景，由用户显式标（`except_client_mod`），不自动做——
    // 自动标例外会把一个真的客户端模组从名单里永久踢出去。
    if requirement == SideRequirement::DisplayOnly {
        let mut list = crate::clientlist::ClientModList::load(state.data_dir());
        if list.entries.is_empty() {
            list = crate::clientlist::ClientModList::builtin();
        }
        list.learn(&mod_id, "");
        match list.save(state.data_dir()) {
            Ok(path) => tracing::info!(path = %path.display(), "已把这个模组学进客户端名单"),
            // 写不进去只记日志：学习是锦上添花，不该让改判本身失败
            Err(e) => tracing::warn!(error = %e, "客户端名单落盘失败"),
        }
    }

    Ok(saved)
}

#[tauri::command]
pub fn clear_override(state: State<'_, AppState>, mod_id: String) -> Result<(), String> {
    let Some(_scan_guard) = crate::ScanRunningGuard::try_acquire(state.scan_running()) else {
        return Err("正在分类或生成，请等待结束后再撤销改判。".into());
    };
    state
        .store()
        .restore_automatic_verdicts(Some(std::slice::from_ref(&mod_id)))
        .map_err(|error| format!("恢复自动分类失败，改判尚未撤销：{error}"))?;
    state.mutate_config(|c| {
        c.overrides.remove(&mod_id);
    });
    Ok(())
}

#[tauri::command]
pub fn clear_all_overrides(state: State<'_, AppState>) -> Result<(), String> {
    let Some(_scan_guard) = crate::ScanRunningGuard::try_acquire(state.scan_running()) else {
        return Err("正在分类或生成，请等待结束后再撤销改判。".into());
    };
    state
        .store()
        .restore_automatic_verdicts(None)
        .map_err(|error| format!("恢复自动分类失败，改判尚未撤销：{error}"))?;
    state.mutate_config(|c| {
        c.overrides.clear();
    });
    Ok(())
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
}

/// 读名单状态。只读，不改任何东西。
#[tauri::command]
pub fn client_list_status(state: State<'_, AppState>) -> ClientListStatus {
    let enabled = state.config().client_list.enabled;
    let mut list = crate::clientlist::ClientModList::load(state.data_dir());
    if list.entries.is_empty() {
        list = crate::clientlist::ClientModList::builtin();
    }
    let (active, excepted) = list.stats();
    ClientListStatus {
        enabled,
        active,
        excepted,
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
    let mut list = crate::clientlist::ClientModList::load(state.data_dir());
    if list.entries.is_empty() {
        list = crate::clientlist::ClientModList::builtin();
    }
    list.except(&mod_id);
    list.save(state.data_dir())
        .map(|_| ())
        .map_err(|e| format!("写入客户端名单失败：{e}"))
}

/// 恢复内置名单：把用户的学习记录与例外全部清掉，回到出厂状态。
#[tauri::command]
pub fn reset_client_list(state: State<'_, AppState>) -> Result<(), String> {
    let list = crate::clientlist::ClientModList::builtin();
    list.save(state.data_dir())
        .map(|_| ())
        .map_err(|e| format!("写入客户端名单失败：{e}"))
}
