use std::path::PathBuf;
use std::time::SystemTime;

use crate::model::{Category, Safety};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReclaimAction {
    RemovePaths(Vec<PathBuf>),
    EmptyDirectories(Vec<PathBuf>),
    PruneOlderThan { path: PathBuf, days: u32 },
    Command { executable: String, arguments: Vec<String> },
    PrivilegedScript(String),
    ShutdownSimulators,
    EraseSimulator { udid: String },
    Steps(Vec<ReclaimAction>),
    Manual(String),
}

impl ReclaimAction {
    pub fn is_manual(&self) -> bool {
        matches!(self, ReclaimAction::Manual(_))
    }

    pub fn paths(&self) -> Vec<PathBuf> {
        match self {
            ReclaimAction::RemovePaths(paths) | ReclaimAction::EmptyDirectories(paths) => paths.clone(),
            ReclaimAction::PruneOlderThan { path, .. } => vec![path.clone()],
            ReclaimAction::Steps(actions) => actions.iter().flat_map(ReclaimAction::paths).collect(),
            ReclaimAction::Command { .. }
            | ReclaimAction::PrivilegedScript(_)
            | ReclaimAction::ShutdownSimulators
            | ReclaimAction::EraseSimulator { .. }
            | ReclaimAction::Manual(_) => Vec::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct StorageItem {
    pub id: String,
    pub category: Category,
    pub name: String,
    pub detail: String,
    pub size_bytes: Option<i64>,
    pub safety: Safety,
    pub action: ReclaimAction,
    pub reveal: Option<PathBuf>,
    pub last_modified: Option<SystemTime>,
    pub also_claims: Vec<PathBuf>,
    pub project: Option<PathBuf>,
    pub built_at: Option<SystemTime>,
    pub hidden_with: Option<String>,
}

impl StorageItem {
    pub fn new(
        id: impl Into<String>,
        category: Category,
        name: impl Into<String>,
        detail: impl Into<String>,
        size_bytes: Option<i64>,
        safety: Safety,
        action: ReclaimAction,
    ) -> Self {
        StorageItem {
            id: id.into(),
            category,
            name: name.into(),
            detail: detail.into(),
            size_bytes,
            safety,
            action,
            reveal: None,
            last_modified: None,
            also_claims: Vec::new(),
            project: None,
            built_at: None,
            hidden_with: None,
        }
    }

    pub fn reveal(mut self, path: impl Into<PathBuf>) -> Self {
        self.reveal = Some(path.into());
        self
    }

    pub fn last_modified(mut self, at: Option<SystemTime>) -> Self {
        self.last_modified = at;
        self
    }

    pub fn also_claims(mut self, paths: Vec<PathBuf>) -> Self {
        self.also_claims = paths;
        self
    }

    pub fn project(mut self, path: impl Into<PathBuf>) -> Self {
        self.project = Some(path.into());
        self
    }

    pub fn built_at(mut self, at: Option<SystemTime>) -> Self {
        self.built_at = at;
        self
    }

    pub fn hidden_with(mut self, id: impl Into<String>) -> Self {
        self.hidden_with = Some(id.into());
        self
    }

    pub fn idle_days(&self) -> Option<i64> {
        let modified = self.last_modified?;
        let elapsed = SystemTime::now().duration_since(modified).unwrap_or_default();
        Some((elapsed.as_secs() / 86_400) as i64)
    }

    pub fn claimed_paths(&self) -> Vec<PathBuf> {
        let mut paths = self.action.paths();
        let compose_project = self.category == Category::Docker && self.project.is_some();
        if !compose_project && let Some(reveal) = &self.reveal {
            paths.push(reveal.clone());
        }
        paths.extend(self.also_claims.iter().cloned());
        paths
    }
}
