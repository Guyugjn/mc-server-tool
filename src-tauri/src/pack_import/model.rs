//! 导入请求、进度及持久化契约；凭据不进入可序列化结构。

use std::path::PathBuf;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use triage_core::Loader;

#[derive(Debug, Clone, Deserialize)]
pub struct ImportRequest {
    pub archive_path: String,
}

/// 仅从调用方的本机配置取得；不得记录或持久化此结构。
#[derive(Default)]
pub struct ImportCredentials {
    pub curseforge_api_key: Option<String>,
}

#[derive(Clone)]
pub struct ImportCallbacks {
    pub cancel: Arc<dyn Fn() -> bool + Send + Sync>,
    pub progress: Arc<dyn Fn(ImportProgress) + Send + Sync>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum ImportFormat {
    Mrpack,
    Curseforge,
}

impl ImportFormat {
    pub(super) fn source_id(self) -> &'static str {
        match self {
            Self::Mrpack => "modrinth",
            Self::Curseforge => "curseforge",
        }
    }
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Mrpack => "Modrinth",
            Self::Curseforge => "CurseForge",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum ImportPhase {
    Preparing,
    Extracting,
    Resolving,
    Downloading,
    Verifying,
    Finished,
}

#[derive(Debug, Clone, Serialize)]
pub struct ImportProgress {
    pub phase: ImportPhase,
    pub current: Option<String>,
    pub completed: usize,
    pub total: usize,
    pub reused: usize,
    pub workspace: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ImportResult {
    pub workspace: String,
    pub instance_root: String,
    pub format: ImportFormat,
    pub name: String,
    pub game_version: String,
    pub loader: Loader,
    pub loader_version: String,
    pub files: usize,
    pub reused: usize,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ImportFailure {
    pub message: String,
    pub retryable: bool,
    pub cancelled: bool,
    pub workspace: Option<String>,
    pub completed: usize,
    pub total: usize,
    pub reused: usize,
}

#[derive(Debug)]
pub(super) enum ImportError {
    Cancelled,
    Retry(String),
    ReplaceArchive(String),
    ActionRequired(String),
}

impl ImportError {
    pub(super) fn retryable(&self) -> bool {
        matches!(self, Self::Cancelled | Self::Retry(_))
    }

    pub(super) fn replace_archive(message: String) -> Self {
        if message == super::pipeline::CANCELLED {
            Self::Cancelled
        } else {
            Self::ReplaceArchive(message)
        }
    }

    pub(super) fn action_required(message: impl Into<String>) -> Self {
        Self::ActionRequired(message.into())
    }

    pub(super) fn with_context(self, context: impl FnOnce(&str) -> String) -> Self {
        match self {
            Self::Cancelled => Self::Cancelled,
            Self::Retry(message) => Self::Retry(context(&message)),
            Self::ReplaceArchive(message) => Self::ReplaceArchive(context(&message)),
            Self::ActionRequired(message) => Self::ActionRequired(context(&message)),
        }
    }
}

impl From<String> for ImportError {
    fn from(message: String) -> Self {
        if message == super::pipeline::CANCELLED {
            Self::Cancelled
        } else {
            Self::Retry(message)
        }
    }
}

impl From<&str> for ImportError {
    fn from(message: &str) -> Self {
        Self::from(message.to_owned())
    }
}

impl std::fmt::Display for ImportError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cancelled => formatter.write_str(super::pipeline::CANCELLED),
            Self::Retry(message) | Self::ActionRequired(message) => formatter.write_str(message),
            Self::ReplaceArchive(message) => {
                write!(formatter, "{message}。请选择另一份有效的整合包。")
            }
        }
    }
}

/// builder 仅应在 schema_version=1 且完整导入后读取此文件。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstanceDescriptor {
    pub schema_version: u32,
    pub complete: bool,
    pub name: String,
    pub game_version: String,
    pub loader: Loader,
    pub loader_version: String,
    pub source_archive_sha256: String,
}

impl InstanceDescriptor {
    pub(super) fn from_plan(plan: &super::archive::ImportPlan, hash: &str) -> Self {
        Self {
            schema_version: 1,
            complete: true,
            name: plan.name.clone(),
            game_version: plan.game_version.clone(),
            loader: plan.loader,
            loader_version: plan.loader_version.clone(),
            source_archive_sha256: hash.into(),
        }
    }
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum ImportStatus {
    Running,
    Failed,
    Cancelled,
    Success,
}

#[derive(Clone, Serialize)]
pub(super) struct ImportState {
    pub schema_version: u32,
    pub archive_sha256: String,
    pub format: ImportFormat,
    pub completed: usize,
    pub total: usize,
    pub reused: usize,
    pub status: ImportStatus,
}

impl ImportState {
    pub fn new(hash: &str, plan: &super::archive::ImportPlan) -> Self {
        Self {
            schema_version: 1,
            archive_sha256: hash.into(),
            format: plan.format,
            completed: 0,
            total: plan.files.len() + plan.overrides.len(),
            reused: 0,
            status: ImportStatus::Running,
        }
    }
}

#[derive(Clone)]
pub(super) struct ProgressState {
    pub callbacks: ImportCallbacks,
    pub workspace: Option<PathBuf>,
    pub completed: usize,
    pub total: usize,
    pub reused: usize,
}

impl ProgressState {
    pub fn new(callbacks: ImportCallbacks) -> Self {
        Self {
            callbacks,
            workspace: None,
            completed: 0,
            total: 0,
            reused: 0,
        }
    }
    pub fn emit(&self, phase: ImportPhase, current: Option<String>) {
        (self.callbacks.progress)(ImportProgress {
            phase,
            current,
            completed: self.completed,
            total: self.total,
            reused: self.reused,
            workspace: self.workspace.as_ref().map(|p| p.display().to_string()),
        });
    }
    pub fn check_cancel(&self) -> Result<(), String> {
        if (self.callbacks.cancel)() {
            Err(super::pipeline::CANCELLED.into())
        } else {
            Ok(())
        }
    }
    pub fn failure(&self, error: impl Into<ImportError>) -> ImportFailure {
        let error = error.into();
        ImportFailure {
            cancelled: matches!(&error, ImportError::Cancelled),
            message: error.to_string(),
            retryable: error.retryable(),
            workspace: self.workspace.as_ref().map(|p| p.display().to_string()),
            completed: self.completed,
            total: self.total,
            reused: self.reused,
        }
    }
}
