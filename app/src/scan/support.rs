use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use super::disk;
use super::item::{ReclaimAction, StorageItem};
use super::shell;
use crate::model::{Category, Safety};

pub trait Probe: Send + Sync {
    fn probe(&self) -> Vec<StorageItem>;
}

pub const MEGABYTE: i64 = 1_048_576;

pub fn directory_item(
    id: impl Into<String>,
    category: Category,
    name: impl Into<String>,
    detail: impl Into<String>,
    path: &Path,
    safety: Safety,
    action: ReclaimAction,
    minimum_bytes: i64,
) -> Option<StorageItem> {
    if !disk::exists(path) {
        return None;
    }
    let measured = disk::measure(path, None);
    if measured.stalled {
        return Some(unanswered_item(id, category, name, path));
    }
    if measured.bytes < minimum_bytes {
        return None;
    }
    Some(
        StorageItem::new(id, category, name, detail, Some(measured.bytes), safety, action)
            .reveal(path)
            .last_modified(measured.last_modified),
    )
}

pub fn items<I, F>(inputs: Vec<I>, build: F) -> Vec<StorageItem>
where
    I: Send,
    F: Fn(I) -> Option<StorageItem> + Sync,
{
    std::thread::scope(|scope| {
        let handles: Vec<_> = inputs.into_iter().map(|input| scope.spawn(|| build(input))).collect();
        handles.into_iter().filter_map(|h| h.join().ok().flatten()).collect()
    })
}

pub fn unanswered_item(id: impl Into<String>, category: Category, name: impl Into<String>, path: &Path) -> StorageItem {
    StorageItem::new(
        id,
        category,
        name,
        "Could not be measured: reading this folder stopped getting answers. It may be on a network drive, a disconnected disk, or in a cloud-synced folder.",
        None,
        Safety::Manual,
        ReclaimAction::Manual(
            "Open it in Finder to see what it is. If it is on a network or cloud drive, check that the drive is connected or the files are downloaded, then scan again.".to_owned(),
        ),
    )
    .reveal(path)
}

pub fn json(executable: &str, arguments: &[&str]) -> Option<Map<String, Value>> {
    let result = shell::run(executable, arguments, false, Some(shell::PROBE_TIMEOUT)).ok()?;
    if !result.succeeded() {
        return None;
    }
    match serde_json::from_str(&result.output).ok()? {
        Value::Object(object) => Some(object),
        _ => None,
    }
}

pub fn active_developer_directory() -> Option<String> {
    let result = shell::run("/usr/bin/xcode-select", &["-p"], false, Some(shell::PROBE_TIMEOUT)).ok()?;
    if !result.succeeded() {
        return None;
    }
    let path = result.output.trim();
    (!path.is_empty()).then(|| path.to_owned())
}

pub fn has_full_disk_access() -> bool {
    if std::env::var_os("SYSDATA_NO_FULL_DISK_ACCESS").is_some() {
        return false;
    }
    std::fs::read_dir(disk::home_path("Library/Safari")).is_ok()
}

#[cfg(test)]
pub fn scratch_dir(label: &str) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    std::env::temp_dir().join(format!("sysdata-{label}-{}-{n}", std::process::id()))
}

pub fn protected_locations() -> Vec<PathBuf> {
    [
        "Library/Containers",
        "Library/Group Containers",
        "Desktop",
        "Documents",
        "Downloads",
        "Music",
        "Pictures",
        "Movies",
    ]
    .iter()
    .map(|p| disk::home_path(p))
    .collect()
}
