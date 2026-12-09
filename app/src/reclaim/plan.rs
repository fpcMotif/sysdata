use std::path::PathBuf;

use crate::scan::disk;
use crate::scan::item::ReclaimAction;

impl ReclaimAction {
    pub fn plan(&self) -> Vec<String> {
        match self {
            ReclaimAction::RemovePaths(paths) => paths.iter().map(|p| format!("Delete {}", p.display())).collect(),
            ReclaimAction::EmptyDirectories(paths) => {
                paths.iter().map(|p| format!("Delete everything inside {}", p.display())).collect()
            }
            ReclaimAction::PruneOlderThan { path, days } => {
                vec![format!("Delete files older than {days} days in {}", path.display())]
            }
            ReclaimAction::Command { executable, arguments } => {
                vec![std::iter::once(executable.clone()).chain(arguments.iter().cloned()).collect::<Vec<_>>().join(" ")]
            }
            ReclaimAction::PrivilegedScript(script) => vec![format!("As administrator: {script}")],
            ReclaimAction::ShutdownSimulators => vec!["Shut every simulator down first".to_owned()],
            ReclaimAction::EraseSimulator { udid } => {
                vec![format!("/usr/bin/xcrun simctl shutdown {udid}"), format!("/usr/bin/xcrun simctl erase {udid}")]
            }
            ReclaimAction::Steps(actions) => actions.iter().flat_map(ReclaimAction::plan).collect(),
            ReclaimAction::Manual(_) => Vec::new(),
        }
    }

    pub fn shuts_down_simulators(&self) -> bool {
        match self {
            ReclaimAction::ShutdownSimulators | ReclaimAction::EraseSimulator { .. } => true,
            ReclaimAction::Steps(actions) => actions.iter().any(ReclaimAction::shuts_down_simulators),
            _ => false,
        }
    }

    pub fn manual_instructions(&self) -> Option<&str> {
        match self {
            ReclaimAction::Manual(text) => Some(text),
            _ => None,
        }
    }

    pub fn paths_needing_root(&self) -> Vec<PathBuf> {
        self.paths().into_iter().filter(|p| disk::exists(p) && !super::is_deletable(p)).collect()
    }

    pub fn needs_administrator(&self) -> bool {
        match self {
            ReclaimAction::PrivilegedScript(_) => true,
            ReclaimAction::Steps(actions) => actions.iter().any(ReclaimAction::needs_administrator),
            _ => !self.paths_needing_root().is_empty(),
        }
    }

    pub fn asks_for_the_password_separately(&self) -> bool {
        match self {
            ReclaimAction::PrivilegedScript(_) => false,
            ReclaimAction::Steps(actions) => actions.iter().any(ReclaimAction::asks_for_the_password_separately),
            _ => !self.paths_needing_root().is_empty(),
        }
    }
}
