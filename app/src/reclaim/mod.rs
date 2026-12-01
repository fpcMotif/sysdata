pub mod auth;
pub mod batch;
pub mod clean;
pub mod plan;

use std::collections::HashSet;
use std::ffi::CString;
use std::fmt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::scan::disk;
use crate::scan::item::ReclaimAction;
use crate::scan::shell::{self, CommandResult};

pub const SIMULATOR_TIMEOUT: Duration = Duration::from_secs(180);
pub const COMMAND_TIMEOUT: Duration = Duration::from_secs(600);

#[derive(Debug)]
pub enum ReclaimError {
    Command { command: String, result: CommandResult },
    NeedsAdministrator,
    Io(std::io::Error),
}

impl ReclaimError {
    pub fn was_cancelled(&self) -> bool {
        matches!(self, ReclaimError::Command { result, .. } if result.output.contains("(-128)"))
    }
}

impl fmt::Display for ReclaimError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReclaimError::Command { command, result } => {
                let trimmed = strip_osascript_prefix(result.output.trim());
                if trimmed.is_empty() {
                    write!(f, "{command} failed (exit {})", result.status)
                } else {
                    f.write_str(trimmed)
                }
            }
            ReclaimError::NeedsAdministrator => {
                f.write_str("It needs an administrator password, so it was left for you to delete from the list.")
            }
            ReclaimError::Io(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for ReclaimError {}

impl From<std::io::Error> for ReclaimError {
    fn from(err: std::io::Error) -> Self {
        ReclaimError::Io(err)
    }
}

fn strip_osascript_prefix(text: &str) -> &str {
    let digits = |s: &str| s.len() - s.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let first = digits(text);
    if first == 0 || !text[first..].starts_with(':') {
        return text;
    }
    let rest = &text[first + 1..];
    let second = digits(rest);
    if second == 0 {
        return text;
    }
    rest[second..].strip_prefix(": execution error: ").unwrap_or(text)
}

#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub prefer_trash: bool,
    pub allows_administrator: bool,
    pub command_timeout: Duration,
}

impl Default for Options {
    fn default() -> Self {
        Options { prefer_trash: false, allows_administrator: true, command_timeout: COMMAND_TIMEOUT }
    }
}

pub fn perform(action: &ReclaimAction, options: Options) -> Result<bool, ReclaimError> {
    match action {
        ReclaimAction::RemovePaths(paths) => remove(paths, options),
        ReclaimAction::EmptyDirectories(directories) => {
            let mut trashed = false;
            for directory in directories.iter().filter(|d| disk::exists(d)) {
                trashed = remove(&disk::children(directory, true), options)? || trashed;
            }
            Ok(trashed)
        }
        ReclaimAction::PruneOlderThan { path, days } => {
            prune(path, *days);
            Ok(false)
        }
        ReclaimAction::Command { executable, arguments } => {
            let command = std::iter::once(executable.as_str())
                .chain(arguments.iter().map(String::as_str))
                .collect::<Vec<_>>()
                .join(" ");
            let result = shell::run(executable, arguments, true, Some(options.command_timeout))?;
            if result.timed_out {
                let minutes = options.command_timeout.as_secs() / 60;
                return Err(ReclaimError::Command {
                    command,
                    result: CommandResult {
                        status: libc::SIGTERM,
                        output: format!(
                            "It was still running after {minutes} minutes, so it was stopped. Another program may be holding it; try again once that one has finished."
                        ),
                        timed_out: true,
                    },
                });
            }
            if !result.succeeded() {
                return Err(ReclaimError::Command { command, result });
            }
            Ok(false)
        }
        ReclaimAction::PrivilegedScript(script) => {
            if !options.allows_administrator {
                return Err(ReclaimError::NeedsAdministrator);
            }
            let result = run_privileged(script)?;
            if !result.succeeded() {
                return Err(ReclaimError::Command { command: script.clone(), result });
            }
            Ok(false)
        }
        ReclaimAction::ShutdownSimulators => {
            let _ = shell::run("/usr/bin/xcrun", &["simctl", "shutdown", "all"], true, Some(SIMULATOR_TIMEOUT));
            Ok(false)
        }
        ReclaimAction::EraseSimulator { udid } => {
            let xcrun = "/usr/bin/xcrun";
            let _ = shell::run(xcrun, &["simctl", "shutdown", udid], true, Some(SIMULATOR_TIMEOUT));
            let mut result = shell::run(xcrun, &["simctl", "erase", udid], true, Some(SIMULATOR_TIMEOUT))?;
            if !result.succeeded() && !result.timed_out {
                let _ = shell::run(xcrun, &["simctl", "shutdown", "all"], true, Some(SIMULATOR_TIMEOUT));
                result = shell::run(xcrun, &["simctl", "erase", udid], true, Some(SIMULATOR_TIMEOUT))?;
            }
            if !result.succeeded() {
                return Err(ReclaimError::Command { command: format!("{xcrun} simctl erase {udid}"), result });
            }
            Ok(false)
        }
        ReclaimAction::Steps(actions) => {
            let mut trashed = false;
            for action in actions {
                trashed = perform(action, options)? || trashed;
            }
            Ok(trashed)
        }
        ReclaimAction::Manual(_) => Ok(false),
    }
}

pub fn run_privileged(script: &str) -> Result<CommandResult, ReclaimError> {
    let escaped = script.replace('\\', "\\\\").replace('"', "\\\"");
    let source = format!("do shell script \"{escaped}\" with administrator privileges");
    Ok(shell::run("/usr/bin/osascript", &["-e", source.as_str()], true, None)?)
}

fn accessible(path: &Path, mode: libc::c_int) -> bool {
    let Ok(c_path) = CString::new(path.as_os_str().as_encoded_bytes()) else { return false };
    unsafe { libc::access(c_path.as_ptr(), mode) == 0 }
}

pub fn is_writable(path: &Path) -> bool {
    accessible(path, libc::W_OK)
}

pub fn is_deletable(path: &Path) -> bool {
    let Some(parent) = path.parent() else { return false };
    if !accessible(parent, libc::W_OK | libc::X_OK) {
        return false;
    }
    let Ok(parent_meta) = std::fs::metadata(parent) else { return false };
    if parent_meta.permissions().mode() & libc::S_ISVTX as u32 == 0 {
        return true;
    }
    let uid = unsafe { libc::getuid() };
    let owner = std::fs::symlink_metadata(path).map(|m| m.uid()).unwrap_or(u32::MAX);
    uid == 0 || uid == owner || uid == parent_meta.uid()
}

pub fn contains_entry_needing_root(root: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(root) else { return false };
    if !meta.is_dir() {
        return false;
    }
    if !is_writable(root) {
        return true;
    }
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { return true };
        for entry in entries.flatten() {
            let Ok(file_type) = entry.file_type() else { continue };
            if file_type.is_dir() {
                let path = entry.path();
                if !is_writable(&path) {
                    return true;
                }
                pending.push(path);
            }
        }
    }
    false
}

fn delete(path: &Path) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(path)?;
    if meta.is_dir() { std::fs::remove_dir_all(path) } else { std::fs::remove_file(path) }
}

fn remove(paths: &[PathBuf], options: Options) -> Result<bool, ReclaimError> {
    let mut needs_root: Vec<&PathBuf> = Vec::new();
    let mut trashed = false;
    for path in paths.iter().filter(|p| disk::exists(p)) {
        if !is_deletable(path) || (!options.allows_administrator && contains_entry_needing_root(path)) {
            needs_root.push(path);
            continue;
        }
        if options.prefer_trash && trash::move_to_trash(path) {
            trashed = true;
            continue;
        }
        if delete(path).is_err() {
            needs_root.push(path);
        }
    }
    if needs_root.is_empty() {
        return Ok(trashed);
    }
    if !options.allows_administrator {
        return Err(ReclaimError::NeedsAdministrator);
    }
    let quoted: Vec<String> = needs_root.iter().map(|p| shell::shell_quote(&p.to_string_lossy())).collect();
    let script = format!("rm -rf {}", quoted.join(" "));
    let result = run_privileged(&script)?;
    if !result.succeeded() {
        return Err(ReclaimError::Command { command: script, result });
    }
    Ok(trashed)
}

pub fn prune(directory: &Path, days: u32) {
    let cutoff = SystemTime::now() - Duration::from_secs(u64::from(days) * 86_400);
    let Ok(root_meta) = std::fs::metadata(directory) else { return };
    let device = root_meta.dev();
    let mut emptied: HashSet<PathBuf> = HashSet::new();
    let mut pending = vec![directory.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else { continue };
            let path = entry.path();
            if meta.is_dir() {
                if meta.dev() == device {
                    pending.push(path);
                }
                continue;
            }
            if !meta.is_file() || meta.modified().map_or(true, |m| m >= cutoff) {
                continue;
            }
            if std::fs::remove_file(&path).is_ok() {
                emptied.insert(dir.clone());
            }
        }
    }
    let mut candidates = emptied;
    while let Some(deepest) = candidates.iter().max_by_key(|p| p.as_os_str().len()).cloned() {
        candidates.remove(&deepest);
        if deepest == directory || !deepest.starts_with(directory) {
            continue;
        }
        let is_empty = std::fs::read_dir(&deepest).is_ok_and(|mut entries| entries.next().is_none());
        if is_empty
            && std::fs::remove_dir(&deepest).is_ok()
            && let Some(parent) = deepest.parent()
        {
            candidates.insert(parent.to_path_buf());
        }
    }
}

mod trash {
    use std::path::Path;

    use objc2_foundation::{NSFileManager, NSString, NSURL};

    pub fn move_to_trash(path: &Path) -> bool {
        let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
        NSFileManager::defaultManager().trashItemAtURL_resultingItemURL_error(&url, None).is_ok()
    }
}

#[cfg(test)]
mod tests;
