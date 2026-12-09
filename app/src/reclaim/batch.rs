use std::collections::BTreeSet;

use super::{Options, ReclaimError};
use crate::inventory::byte_string;
use crate::model::{Category, Safety};
use crate::scan::disk;
use crate::scan::item::{ReclaimAction, StorageItem};
use crate::scan::shell;
use crate::scan::support::MEGABYTE;

#[derive(Clone, Copy, Debug, Default)]
pub struct Settings {
    pub deletes_review_items_immediately: bool,
    pub moves_safe_to_trash: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    pub removed: Vec<String>,
    pub reclaimed_bytes: i64,
    pub failures: Vec<String>,
    pub notice: Option<String>,
    pub offers_emptying_trash: bool,
    pub stopped_with: Option<Vec<String>>,
}

impl Outcome {
    pub fn error_message(&self) -> Option<String> {
        (!self.failures.is_empty()).then(|| self.failures.join("\n"))
    }
}

pub fn safe_auto_items(items: &[StorageItem]) -> Vec<StorageItem> {
    items
        .iter()
        .filter(|i| {
            i.safety == Safety::Safe
                && i.category != Category::Trash
                && !i.action.is_manual()
                && !i.action.needs_administrator()
                && !i.action.shuts_down_simulators()
        })
        .cloned()
        .collect()
}

pub fn goes_to_trash(affected: &[&StorageItem], settings: Settings) -> bool {
    if affected.iter().any(|i| i.category == Category::Trash) {
        return false;
    }
    (!settings.deletes_review_items_immediately && affected.iter().all(|i| i.safety == Safety::Review))
        || (settings.moves_safe_to_trash && affected.iter().all(|i| i.safety == Safety::Safe))
}

const FAILURE_MARKER: &str = "SYSDATA_FAILED:";

pub fn combined_privileged_script(scripts: &[String]) -> String {
    let mut parts = vec!["failed=''".to_owned()];
    parts.extend(scripts.iter().enumerate().map(|(index, script)| format!("( {script} ) || failed=\"$failed {index}\"")));
    parts.push(format!("[ -z \"$failed\" ] || {{ echo \"{FAILURE_MARKER}$failed\" >&2; exit 1; }}"));
    parts.join(" ; ")
}

pub fn failed_indices(output: &str) -> Option<BTreeSet<usize>> {
    let start = output.find(FAILURE_MARKER)? + FAILURE_MARKER.len();
    let line: String = output[start..].chars().take_while(|c| !matches!(c, '\n' | '\r' | '"')).collect();
    Some(line.split(' ').filter_map(|part| part.parse().ok()).collect())
}

pub fn without_failure_marker(text: &str) -> String {
    text.split(['\n', '\r']).filter(|line| !line.contains(FAILURE_MARKER)).collect::<Vec<_>>().join("\n").trim().to_owned()
}

pub fn shortfall_notice(asked_to_free: i64, gained: i64, has_local_snapshots: bool) -> Option<String> {
    if asked_to_free <= 0 || gained >= asked_to_free / 2 || asked_to_free - gained <= 512 * MEGABYTE {
        return None;
    }
    let deleted = byte_string(asked_to_free);
    let free = byte_string(gained.max(0));
    Some(if has_local_snapshots {
        format!(
            "Deleted {deleted}, but the disk has only {free} more free: local snapshots still hold the rest. Delete the Time Machine local snapshots to get it back now."
        )
    } else {
        format!(
            "Deleted {deleted}, but the disk has only {free} more free. macOS is holding the rest as purgeable space and gives it back when something needs the room."
        )
    })
}

fn has_local_snapshots() -> bool {
    shell::run("/usr/bin/tmutil", &["listlocalsnapshots", "/"], true, Some(shell::PROBE_TIMEOUT))
        .is_ok_and(|r| r.output.contains("com.apple.TimeMachine"))
}

struct Run<'a> {
    settings: Settings,
    outcome: Outcome,
    trashed_any: bool,
    free: &'a dyn Fn() -> i64,
}

enum Step {
    Done,
    Cancelled,
}

impl Run<'_> {
    fn record(&mut self, affected: &[&StorageItem], free_before: i64, moved_to_trash: bool) {
        if affected.is_empty() {
            return;
        }
        self.outcome.removed.extend(affected.iter().map(|i| i.id.clone()));
        let after = (self.free)();
        let expected: i64 = affected.iter().filter_map(|i| i.size_bytes).sum();
        self.outcome.reclaimed_bytes +=
            if moved_to_trash { (after - free_before).max(0) } else { (after - free_before).max(expected) };
        if moved_to_trash {
            self.trashed_any = true;
            self.outcome.offers_emptying_trash = true;
            self.outcome.notice = Some("Moved to the Trash. Empty the Trash to free the space.".to_owned());
        }
    }

    fn perform(&mut self, item: &StorageItem, allows_administrator: bool) -> Step {
        let paths = item.action.paths();
        if !paths.is_empty() && !paths.iter().any(|p| disk::exists(p)) {
            self.outcome.removed.push(item.id.clone());
            return Step::Done;
        }
        let prefer_trash = goes_to_trash(&[item], self.settings);
        let before = (self.free)();
        let options = Options { prefer_trash, allows_administrator, ..Options::default() };
        match super::perform(&item.action, options) {
            Ok(moved) => self.record(&[item], before, moved),
            Err(err) if err.was_cancelled() => return Step::Cancelled,
            Err(ReclaimError::Command { command, result })
                if command.contains("simctl erase") && result.output.contains("Booted") =>
            {
                self.outcome
                    .failures
                    .push(format!("{}: the simulator is still running. Quit Simulator and Xcode, then try again.", item.name));
            }
            Err(err) => self.outcome.failures.push(format!("{}: {err}", item.name)),
        }
        Step::Done
    }

    fn perform_privileged(&mut self, privileged: &[(&StorageItem, &str)]) -> Step {
        let before = (self.free)();
        let scripts: Vec<String> = privileged.iter().map(|(_, s)| (*s).to_owned()).collect();
        let affected: Vec<&StorageItem> = privileged.iter().map(|(i, _)| *i).collect();
        let action = ReclaimAction::PrivilegedScript(combined_privileged_script(&scripts));
        match super::perform(&action, Options::default()) {
            Ok(_) => self.record(&affected, before, false),
            Err(err) if err.was_cancelled() => return Step::Cancelled,
            Err(err) => {
                let output = match &err {
                    ReclaimError::Command { result, .. } => result.output.clone(),
                    _ => String::new(),
                };
                let failed = failed_indices(&output).unwrap_or_else(|| (0..affected.len()).collect());
                let succeeded: Vec<&StorageItem> =
                    affected.iter().enumerate().filter(|(n, _)| !failed.contains(n)).map(|(_, i)| *i).collect();
                self.record(&succeeded, before, false);
                let names: Vec<&str> =
                    affected.iter().enumerate().filter(|(n, _)| failed.contains(n)).map(|(_, i)| i.name.as_str()).collect();
                let reason = without_failure_marker(&err.to_string());
                let shown = if reason.is_empty() {
                    privileged.iter().enumerate().filter(|(n, _)| failed.contains(n)).map(|(_, (_, s))| *s).collect::<Vec<_>>().join("; ")
                } else {
                    reason
                };
                self.outcome.failures.push(format!("{}: {shown}", names.join(", ")));
            }
        }
        Step::Done
    }

    fn stop(&mut self, deleted: usize, remaining: &[&StorageItem]) {
        self.outcome.stopped_with = Some(remaining.iter().map(|i| i.id.clone()).collect());
        self.outcome.notice = Some(if deleted == 0 {
            "Cancelled. Nothing was deleted.".to_owned()
        } else {
            format!("Cancelled. {deleted} already deleted, the rest left alone.")
        });
    }
}

pub fn run(batch: &[StorageItem], unattended: bool, settings: Settings) -> Outcome {
    run_with(batch, unattended, settings, &disk::free_space, &has_local_snapshots)
}

pub fn run_with(
    batch: &[StorageItem],
    unattended: bool,
    settings: Settings,
    free: &dyn Fn() -> i64,
    snapshots: &dyn Fn() -> bool,
) -> Outcome {
    let runnable: Vec<&StorageItem> = batch.iter().filter(|i| !i.action.is_manual()).collect();
    let free_before = free();
    let asked_to_free: i64 = runnable
        .iter()
        .map(|item| {
            let paths = item.action.paths();
            let vanished = !paths.is_empty() && paths.iter().all(|p| !disk::exists(p));
            if vanished { 0 } else { item.size_bytes.unwrap_or(0) }
        })
        .sum();

    let mut privileged: Vec<(&StorageItem, &str)> = Vec::new();
    let mut direct: Vec<&StorageItem> = Vec::new();
    for item in &runnable {
        match &item.action {
            ReclaimAction::PrivilegedScript(script) => privileged.push((item, script.as_str())),
            _ => direct.push(item),
        }
    }

    let mut run = Run { settings, outcome: Outcome::default(), trashed_any: false, free };
    if unattended {
        let mut all: Vec<&StorageItem> = privileged.iter().map(|(i, _)| *i).collect();
        all.extend(direct);
        direct = all;
    } else if privileged.len() == 1 {
        direct.insert(0, privileged[0].0);
    } else if privileged.len() > 1 && let Step::Cancelled = run.perform_privileged(&privileged) {
        let mut remaining: Vec<&StorageItem> = privileged.iter().map(|(i, _)| *i).collect();
        remaining.extend(direct.iter().copied());
        run.stop(0, &remaining);
        return run.outcome;
    }

    let already = run.outcome.removed.len();
    for (index, item) in direct.iter().enumerate() {
        if let Step::Cancelled = run.perform(item, !unattended) {
            run.stop(already + index, &direct[index..]);
            return run.outcome;
        }
    }

    if asked_to_free > 0 && run.outcome.failures.is_empty() && !run.trashed_any {
        let gained = free() - free_before;
        if gained < asked_to_free / 2 && asked_to_free - gained > 512 * MEGABYTE {
            run.outcome.notice = shortfall_notice(asked_to_free, gained, snapshots());
        }
    }
    run.outcome
}
