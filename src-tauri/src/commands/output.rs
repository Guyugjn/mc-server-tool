//! 分类结果复制的共享快照。

use crate::output::CopySnapshot;

pub(super) fn copy_snapshot(saved: &crate::store::SavedResult) -> CopySnapshot<'_> {
    CopySnapshot {
        directory: &saved.directory,
        run_id: saved.run_id,
        cancelled: saved.cancelled,
        profiles: &saved.profiles,
        jar_digests: saved.jar_digests.as_ref(),
    }
}
