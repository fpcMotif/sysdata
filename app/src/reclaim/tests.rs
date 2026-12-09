use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use super::batch::{self, Settings};
use super::*;
use crate::model::{Category, Safety};
use crate::scan::item::StorageItem;
use crate::scan::support::scratch_dir;

const GIGABYTE: i64 = 1_073_741_824;

struct Scratch(PathBuf);

impl Scratch {
    fn new(label: &str) -> Self {
        let root = scratch_dir(label);
        std::fs::create_dir_all(&root).expect("create scratch");
        Scratch(root)
    }

    fn file(&self, name: &str, age: Option<Duration>) -> PathBuf {
        let path = self.0.join(name);
        std::fs::create_dir_all(path.parent().expect("file has a parent")).expect("create parent");
        std::fs::write(&path, [0u8; 32]).expect("write file");
        if let Some(age) = age {
            let file = std::fs::File::options().write(true).open(&path).expect("open file");
            file.set_modified(SystemTime::now() - age).expect("set mtime");
        }
        path
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn lock(&self, name: &str) -> PathBuf {
        let path = self.path(name);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o555)).expect("lock");
        path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let mut pending = vec![self.0.clone()];
        while let Some(dir) = pending.pop() {
            let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755));
            if let Ok(entries) = std::fs::read_dir(&dir) {
                pending.extend(entries.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path()));
            }
        }
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn days(n: u64) -> Option<Duration> {
    Some(Duration::from_secs(n * 86_400))
}

fn exists(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

fn unattended() -> Options {
    Options { allows_administrator: false, ..Options::default() }
}

#[test]
fn remove_paths_deletes_files_and_directories() {
    let s = Scratch::new("reclaim-remove");
    let file = s.file("loose.bin", None);
    s.file("tree/nested/deep.bin", None);
    let tree = s.path("tree");
    perform(&ReclaimAction::RemovePaths(vec![file.clone(), tree.clone()]), Options::default()).unwrap();
    assert!(!exists(&file));
    assert!(!exists(&tree));
}

#[test]
fn remove_paths_ignores_paths_that_are_already_gone() {
    let s = Scratch::new("reclaim-gone");
    perform(&ReclaimAction::RemovePaths(vec![s.path("never-existed")]), Options::default()).unwrap();
}

#[test]
fn a_symlink_is_removed_without_touching_its_target() {
    let s = Scratch::new("reclaim-link");
    let target = s.file("target/keep.bin", None);
    let link = s.path("link");
    std::os::unix::fs::symlink(s.path("target"), &link).unwrap();
    perform(&ReclaimAction::RemovePaths(vec![link.clone()]), Options::default()).unwrap();
    assert!(!exists(&link));
    assert!(exists(&target));
}

#[test]
fn empty_directories_clears_contents_but_keeps_the_directory() {
    let s = Scratch::new("reclaim-empty");
    s.file("cache/a.bin", None);
    s.file("cache/.hidden", None);
    s.file("cache/sub/b.bin", None);
    let cache = s.path("cache");
    perform(&ReclaimAction::EmptyDirectories(vec![cache.clone()]), Options::default()).unwrap();
    assert!(exists(&cache));
    assert_eq!(std::fs::read_dir(&cache).unwrap().count(), 0);
}

#[test]
fn prune_removes_old_files_and_keeps_recent_ones() {
    let s = Scratch::new("reclaim-prune");
    let old = s.file("logs/old.log", days(40));
    let recent = s.file("logs/recent.log", days(2));
    perform(&ReclaimAction::PruneOlderThan { path: s.path("logs"), days: 30 }, Options::default()).unwrap();
    assert!(!exists(&old));
    assert!(exists(&recent));
}

#[test]
fn prune_removes_directories_left_empty_but_keeps_populated_ones() {
    let s = Scratch::new("reclaim-prune-dirs");
    s.file("logs/stale/only.log", days(40));
    s.file("logs/live/kept.log", None);
    perform(&ReclaimAction::PruneOlderThan { path: s.path("logs"), days: 30 }, Options::default()).unwrap();
    assert!(!exists(&s.path("logs/stale")));
    assert!(exists(&s.path("logs/live")));
    assert!(exists(&s.path("logs")));
}

#[test]
fn prune_only_removes_old_regular_files() {
    let s = Scratch::new("reclaim-prune-special");
    let dir = s.path("tmp");
    s.file("tmp/old.log", days(10));
    s.file("tmp/new.log", None);
    std::fs::create_dir_all(dir.join("lock.d")).unwrap();
    std::os::unix::fs::symlink("/tmp", dir.join("current")).unwrap();
    let fifo = std::ffi::CString::new(dir.join("live.fifo").as_os_str().as_encoded_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    let _socket = std::os::unix::net::UnixListener::bind(dir.join("live.sock")).unwrap();

    perform(&ReclaimAction::PruneOlderThan { path: dir.clone(), days: 3 }, Options::default()).unwrap();

    assert!(!exists(&dir.join("old.log")));
    for kept in ["new.log", "lock.d", "current", "live.fifo", "live.sock"] {
        assert!(exists(&dir.join(kept)), "{kept} must survive");
    }
}

#[test]
fn steps_stop_at_the_first_failure() {
    let s = Scratch::new("reclaim-steps-fail");
    let second = s.file("second.bin", None);
    let steps = ReclaimAction::Steps(vec![
        ReclaimAction::Command { executable: "/usr/bin/false".into(), arguments: vec![] },
        ReclaimAction::RemovePaths(vec![second.clone()]),
    ]);
    assert!(matches!(perform(&steps, Options::default()), Err(ReclaimError::Command { .. })));
    assert!(exists(&second));
}

#[test]
fn steps_run_in_order_when_nothing_fails() {
    let s = Scratch::new("reclaim-steps-ok");
    let file = s.file("box/thing.bin", None);
    let steps = ReclaimAction::Steps(vec![
        ReclaimAction::Command { executable: "/usr/bin/true".into(), arguments: vec![] },
        ReclaimAction::RemovePaths(vec![file.clone()]),
    ]);
    perform(&steps, Options::default()).unwrap();
    assert!(!exists(&file));
    assert!(exists(&s.path("box")));
}

#[test]
fn a_failing_command_reports_the_command_it_ran() {
    let action = ReclaimAction::Command { executable: "/bin/sh".into(), arguments: vec!["-c".into(), "exit 3".into()] };
    let Err(ReclaimError::Command { command, result }) = perform(&action, Options::default()) else {
        panic!("expected a command error")
    };
    assert_eq!(result.status, 3);
    assert!(command.contains("/bin/sh"));
}

#[test]
fn a_manual_action_does_nothing() {
    let s = Scratch::new("reclaim-manual");
    let file = s.file("kept.bin", None);
    perform(&ReclaimAction::Manual("Open System Settings".into()), Options::default()).unwrap();
    assert!(exists(&file));
}

#[test]
fn a_script_is_refused_instead_of_prompting() {
    let result = perform(&ReclaimAction::PrivilegedScript("true".into()), unattended());
    assert!(matches!(result, Err(ReclaimError::NeedsAdministrator)));
}

#[test]
fn a_path_only_root_could_delete_is_refused_instead_of_prompting() {
    let s = Scratch::new("reclaim-locked");
    let file = s.file("locked/file.bin", None);
    let locked = s.lock("locked");
    let result = perform(&ReclaimAction::EmptyDirectories(vec![locked]), unattended());
    assert!(matches!(result, Err(ReclaimError::NeedsAdministrator)));
    assert!(exists(&file));
}

#[test]
fn a_folder_with_a_locked_directory_inside_is_left_whole() {
    let s = Scratch::new("reclaim-locked-inside");
    let loose = s.file("cache/aa-loose.bin", None);
    let file = s.file("cache/zz-locked/file.bin", None);
    s.lock("cache/zz-locked");
    let result = perform(&ReclaimAction::RemovePaths(vec![s.path("cache")]), unattended());
    assert!(matches!(result, Err(ReclaimError::NeedsAdministrator)));
    assert!(exists(&loose));
    assert!(exists(&file));
}

#[test]
fn a_clean_that_never_finishes_is_stopped_and_says_why() {
    let options = Options { command_timeout: Duration::from_millis(300), ..Options::default() };
    let action = ReclaimAction::Command { executable: "/bin/sleep".into(), arguments: vec!["30".into()] };
    let err = perform(&action, options).unwrap_err();
    let ReclaimError::Command { result, .. } = &err else { panic!("expected a command error") };
    assert_eq!(result.status, libc::SIGTERM);
    assert!(err.to_string().contains("stopped"));
}

#[test]
fn osascript_errors_lose_their_position_prefix() {
    let err = ReclaimError::Command {
        command: "rm".into(),
        result: shell::CommandResult { status: 1, output: "12:345: execution error: Not allowed".into(), timed_out: false },
    };
    assert_eq!(err.to_string(), "Not allowed");
    let silent = ReclaimError::Command {
        command: "rm -rf x".into(),
        result: shell::CommandResult { status: 2, output: String::new(), timed_out: false },
    };
    assert_eq!(silent.to_string(), "rm -rf x failed (exit 2)");
}

#[test]
fn a_dismissed_password_dialog_reads_as_cancelled() {
    let err = ReclaimError::Command {
        command: "x".into(),
        result: shell::CommandResult { status: 1, output: "User canceled. (-128)".into(), timed_out: false },
    };
    assert!(err.was_cancelled());
}

fn item(id: &str, category: Category, safety: Safety, action: ReclaimAction) -> StorageItem {
    StorageItem::new(id, category, id, "detail", Some(1), safety, action)
}

#[test]
fn the_safe_set_leaves_the_trash_and_running_simulators_alone() {
    let scratch = PathBuf::from("/tmp/sysdata-not-real");
    let items = vec![
        item("npm", Category::Packages, Safety::Safe, ReclaimAction::RemovePaths(vec![scratch.clone()])),
        item("trash", Category::Trash, Safety::Safe, ReclaimAction::EmptyDirectories(vec![scratch.clone()])),
        item(
            "sim-caches",
            Category::Simulators,
            Safety::Safe,
            ReclaimAction::Steps(vec![ReclaimAction::ShutdownSimulators, ReclaimAction::EmptyDirectories(vec![scratch])]),
        ),
    ];
    let ids: Vec<String> = batch::safe_auto_items(&items).into_iter().map(|i| i.id).collect();
    assert_eq!(ids, ["npm"]);
}

#[test]
fn review_items_go_to_the_trash_unless_asked_otherwise() {
    let review = item("r", Category::Apps, Safety::Review, ReclaimAction::Manual(String::new()));
    let safe = item("s", Category::Apps, Safety::Safe, ReclaimAction::Manual(String::new()));
    let trash = item("t", Category::Trash, Safety::Review, ReclaimAction::Manual(String::new()));
    let default = Settings::default();
    assert!(batch::goes_to_trash(&[&review], default));
    assert!(!batch::goes_to_trash(&[&safe], default));
    assert!(!batch::goes_to_trash(&[&trash], default));
    let immediate = Settings { deletes_review_items_immediately: true, ..default };
    assert!(!batch::goes_to_trash(&[&review], immediate));
    let safe_to_trash = Settings { moves_safe_to_trash: true, ..default };
    assert!(batch::goes_to_trash(&[&safe], safe_to_trash));
}

#[test]
fn delete_now_removes_a_review_item_without_touching_the_trash() {
    let s = Scratch::new("reclaim-review-now");
    s.file("folder/file", None);
    let folder = s.path("folder");
    let review = item("review", Category::Apps, Safety::Review, ReclaimAction::RemovePaths(vec![folder.clone()]));
    let settings = Settings { deletes_review_items_immediately: true, ..Settings::default() };
    let outcome = batch::run_with(&[review], false, settings, &|| 0, &|| false);
    assert!(!exists(&folder));
    assert_eq!(outcome.removed, ["review"]);
    assert!(!outcome.offers_emptying_trash);
    assert!(outcome.notice.is_none());
}

#[test]
fn an_item_already_gone_leaves_the_list_without_credit() {
    let s = Scratch::new("reclaim-vanished");
    let gone = item("gone", Category::Packages, Safety::Safe, ReclaimAction::RemovePaths(vec![s.path("nothing")]));
    let outcome = batch::run_with(&[gone], false, Settings::default(), &|| 0, &|| false);
    assert_eq!(outcome.removed, ["gone"]);
    assert_eq!(outcome.reclaimed_bytes, 0);
}

#[test]
fn failures_are_collected_and_the_batch_goes_on() {
    let s = Scratch::new("reclaim-batch-failure");
    let file = s.file("later.bin", None);
    let failing = item("fails", Category::Packages, Safety::Safe, ReclaimAction::Command { executable: "/usr/bin/false".into(), arguments: vec![] });
    let later = item("later", Category::Packages, Safety::Safe, ReclaimAction::RemovePaths(vec![file.clone()]));
    let outcome = batch::run_with(&[failing, later], false, Settings::default(), &|| 0, &|| false);
    assert_eq!(outcome.removed, ["later"]);
    assert_eq!(outcome.failures.len(), 1);
    assert!(outcome.failures[0].starts_with("fails: "));
    assert!(!exists(&file));
}

fn run_combined(scripts: &[&str]) -> shell::CommandResult {
    let scripts: Vec<String> = scripts.iter().map(|s| (*s).to_owned()).collect();
    let script = batch::combined_privileged_script(&scripts);
    shell::run("/bin/sh", &["-c", script.as_str()], true, None).unwrap()
}

#[test]
fn a_batch_that_succeeds_reports_nothing() {
    let result = run_combined(&["true", "true", "true"]);
    assert!(result.succeeded());
    assert_eq!(batch::failed_indices(&result.output), None);
}

#[test]
fn a_failure_in_the_middle_is_no_longer_hidden() {
    let result = run_combined(&["true", "false", "true"]);
    assert!(!result.succeeded());
    assert_eq!(batch::failed_indices(&result.output), Some([1].into()));
}

#[test]
fn only_the_steps_that_failed_are_blamed() {
    let result = run_combined(&["true", "false", "true", "exit 3"]);
    assert_eq!(batch::failed_indices(&result.output), Some([1, 3].into()));
}

#[test]
fn a_step_with_its_own_semicolon_stays_one_step() {
    assert!(run_combined(&["false ; true", "true"]).succeeded());
}

#[test]
fn the_marker_is_read_from_osascript_output() {
    let output = "rm: /Library/Caches/com.apple.aned: Operation not permitted\rSYSDATA_FAILED: 3 (1)";
    assert_eq!(batch::failed_indices(output), Some([3].into()));
    assert_eq!(batch::without_failure_marker(output), "rm: /Library/Caches/com.apple.aned: Operation not permitted");
}

#[test]
fn no_marker_means_the_batch_never_finished() {
    assert_eq!(batch::failed_indices("User canceled. (-128)"), None);
}

#[test]
fn nothing_is_said_when_the_disk_gives_back_what_was_deleted() {
    assert_eq!(batch::shortfall_notice(4 * GIGABYTE, 4 * GIGABYTE, true), None);
}

#[test]
fn a_little_background_writing_is_not_worth_a_notice() {
    assert_eq!(batch::shortfall_notice(4 * GIGABYTE, 3 * GIGABYTE, false), None);
    assert_eq!(batch::shortfall_notice(600 * 1_048_576, 200 * 1_048_576, false), None);
}

#[test]
fn a_disk_that_gives_back_nothing_is_reported() {
    assert!(batch::shortfall_notice(4 * GIGABYTE, 0, false).is_some_and(|n| n.contains("purgeable")));
}

#[test]
fn a_disk_that_shrank_is_reported_as_no_space_gained() {
    let notice = batch::shortfall_notice((1.4 * GIGABYTE as f64) as i64, -4 * GIGABYTE, true).unwrap();
    assert!(!notice.contains('-') && !notice.contains('−'));
    assert!(notice.contains("snapshots"));
}

#[test]
fn the_plan_spells_out_each_operation() {
    let action = ReclaimAction::Steps(vec![
        ReclaimAction::ShutdownSimulators,
        ReclaimAction::EraseSimulator { udid: "ABC".into() },
        ReclaimAction::PruneOlderThan { path: "/tmp/x".into(), days: 3 },
    ]);
    assert_eq!(
        action.plan(),
        [
            "Shut every simulator down first",
            "/usr/bin/xcrun simctl shutdown ABC",
            "/usr/bin/xcrun simctl erase ABC",
            "Delete files older than 3 days in /tmp/x",
        ]
    );
    assert!(action.shuts_down_simulators());
}
