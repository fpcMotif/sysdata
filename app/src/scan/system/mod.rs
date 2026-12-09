mod docker;

use std::os::macos::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::model::{Category, Safety};
use crate::scan::disk;
use crate::scan::item::{ReclaimAction, StorageItem};
use crate::scan::shell;
use crate::scan::support::{self, MEGABYTE, Probe};

pub use docker::DockerProbe;

const SOUND_LIBRARY_APP_SUPPORT_FOLDERS: [&str; 2] = ["Logic", "GarageBand"];
const SF_RESTRICTED: u32 = 0x0008_0000;
const UF_DATAVAULT: u32 = 0x0000_0080;
const TEMP_KEEP_DAYS: u32 = 3;

fn in_parallel(sections: &[fn() -> Vec<StorageItem>]) -> Vec<StorageItem> {
    std::thread::scope(|scope| {
        let handles: Vec<_> = sections.iter().map(|section| scope.spawn(section)).collect();
        handles.into_iter().flat_map(|handle| handle.join().unwrap_or_default()).collect()
    })
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()
}

fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension().is_some_and(|e| e == extension)
}

#[derive(Default)]
pub struct LogProbe;

impl Probe for LogProbe {
    fn probe(&self) -> Vec<StorageItem> {
        in_parallel(&[unified_log_store, system_crash_reports, legacy_asl_logs, user_app_logs])
    }
}

fn unified_log_store() -> Vec<StorageItem> {
    let diagnostics = PathBuf::from("/private/var/db/diagnostics");
    let uuidtext = PathBuf::from("/private/var/db/uuidtext");
    let bytes = disk::allocated(&diagnostics, None) + disk::allocated(&uuidtext, None);
    if bytes <= 0 {
        return Vec::new();
    }
    vec![
        StorageItem::new(
            "log-unified",
            Category::Logs,
            "Unified log store",
            "Persisted system log (/private/var/db/diagnostics). Cleared with `log erase --all`.",
            Some(bytes),
            Safety::Safe,
            ReclaimAction::PrivilegedScript("log erase --all".to_owned()),
        )
        .reveal(diagnostics)
        .also_claims(vec![uuidtext]),
    ]
}

fn system_crash_reports() -> Vec<StorageItem> {
    support::directory_item(
        StorageItem::new(
            "log-system-reports",
            Category::Logs,
            "System crash reports",
            "Crash and hang reports for system processes.",
            None,
            Safety::Safe,
            ReclaimAction::PrivilegedScript("rm -rf /Library/Logs/DiagnosticReports/*".to_owned()),
        ),
        Path::new("/Library/Logs/DiagnosticReports"),
        1,
    )
    .into_iter()
    .collect()
}

fn legacy_asl_logs() -> Vec<StorageItem> {
    support::directory_item(
        StorageItem::new(
            "log-asl",
            Category::Logs,
            "Legacy ASL logs",
            "Old-style system logs in /private/var/log/asl.",
            None,
            Safety::Safe,
            ReclaimAction::PrivilegedScript("rm -f /private/var/log/asl/*.asl".to_owned()),
        ),
        Path::new("/private/var/log/asl"),
        1,
    )
    .into_iter()
    .collect()
}

fn user_app_logs() -> Vec<StorageItem> {
    let logs = disk::home_path("Library/Logs");
    support::directory_item(
        StorageItem::new(
            "log-user",
            Category::Logs,
            "User app logs",
            "~/Library/Logs, including your own crash reports and CoreSimulator logs.",
            None,
            Safety::Safe,
            ReclaimAction::EmptyDirectories(vec![logs.clone()]),
        ),
        &logs,
        1,
    )
    .into_iter()
    .collect()
}

#[derive(Default)]
pub struct TempProbe;

impl Probe for TempProbe {
    fn probe(&self) -> Vec<StorageItem> {
        let cutoff = SystemTime::now().checked_sub(Duration::from_secs(u64::from(TEMP_KEEP_DAYS) * 86_400));
        let folders = vec![
            ("temp-cache", "User cache folder", libc::_CS_DARWIN_USER_CACHE_DIR),
            ("temp-tmp", "User temp folder", libc::_CS_DARWIN_USER_TEMP_DIR),
        ];
        support::items(folders, |(id, name, key)| {
            let path = confstr_directory(key)?;
            let bytes = disk::allocated(&path, cutoff);
            if bytes < MEGABYTE {
                return None;
            }
            Some(
                StorageItem::new(
                    id,
                    Category::Temp,
                    name,
                    format!("{}. Only files older than {TEMP_KEEP_DAYS} days are removed.", path.display()),
                    Some(bytes),
                    Safety::Safe,
                    ReclaimAction::PruneOlderThan { path: path.clone(), days: TEMP_KEEP_DAYS },
                )
                .reveal(path),
            )
        })
    }
}

fn confstr_directory(name: libc::c_int) -> Option<PathBuf> {
    let mut buffer = vec![0u8; libc::PATH_MAX as usize];
    let written = unsafe { libc::confstr(name, buffer.as_mut_ptr().cast(), buffer.len()) };
    if written == 0 {
        return None;
    }
    let end = buffer.iter().position(|byte| *byte == 0).unwrap_or(buffer.len());
    let text = String::from_utf8_lossy(&buffer[..end]);
    let trimmed = text.trim_end_matches('/');
    Some(PathBuf::from(if trimmed.is_empty() { "/" } else { trimmed }))
}

#[derive(Default)]
pub struct TrashProbe;

impl Probe for TrashProbe {
    fn probe(&self) -> Vec<StorageItem> {
        let trash = disk::home_path(".Trash");
        support::directory_item(
            StorageItem::new(
                "trash",
                Category::Trash,
                "Trash",
                "Items waiting in the Trash.",
                None,
                Safety::Safe,
                ReclaimAction::EmptyDirectories(vec![trash.clone()]),
            ),
            &trash,
            1,
        )
        .into_iter()
        .collect()
    }
}

#[derive(Default)]
pub struct SystemProbe;

impl Probe for SystemProbe {
    fn probe(&self) -> Vec<StorageItem> {
        in_parallel(&[
            macos_installers,
            device_firmware,
            mail_downloads,
            library_caches,
            system_app_support,
            command_line_tools,
            cryptexes,
            spotlight_index,
            swap_and_sleep_image,
            icloud_drive,
            daemon_containers,
        ])
    }
}

fn macos_installers() -> Vec<StorageItem> {
    let installers: Vec<PathBuf> = disk::children(Path::new("/Applications"), false)
        .into_iter()
        .filter(|path| file_name(path).starts_with("Install macOS") && has_extension(path, "app"))
        .collect();
    support::items(installers, |installer| {
        let name = installer.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
        support::directory_item(
            StorageItem::new(
                format!("sys-installer-{}", file_name(&installer)),
                Category::System,
                name,
                "A downloaded macOS installer. Re-downloadable from Software Update.",
                None,
                Safety::Review,
                ReclaimAction::RemovePaths(vec![installer.clone()]),
            ),
            &installer,
            1,
        )
    })
}

fn device_firmware() -> Vec<StorageItem> {
    let folders: Vec<PathBuf> = disk::children(&disk::home_path("Library/iTunes"), false)
        .into_iter()
        .filter(|folder| file_name(folder).ends_with("Software Updates"))
        .collect();
    support::items(folders, |folder| {
        let name = file_name(&folder);
        support::directory_item(
            StorageItem::new(
                format!("sys-ipsw-{name}"),
                Category::System,
                name,
                "Downloaded device firmware (.ipsw).",
                None,
                Safety::Safe,
                ReclaimAction::EmptyDirectories(vec![folder.clone()]),
            ),
            &folder,
            1,
        )
    })
}

fn mail_downloads() -> Vec<StorageItem> {
    let downloads = disk::home_path("Library/Containers/com.apple.mail/Data/Library/Mail Downloads");
    support::directory_item(
        StorageItem::new(
            "sys-mail-downloads",
            Category::System,
            "Mail attachment downloads",
            "Attachments opened from Mail. The originals stay in the messages.",
            None,
            Safety::Safe,
            ReclaimAction::EmptyDirectories(vec![downloads.clone()]),
        ),
        &downloads,
        MEGABYTE,
    )
    .into_iter()
    .collect()
}

fn library_caches() -> Vec<StorageItem> {
    let caches = Path::new("/Library/Caches");
    let removable: Vec<PathBuf> = disk::children(caches, true).into_iter().filter(|entry| is_removable(entry)).collect();
    if removable.is_empty() {
        return Vec::new();
    }
    let measurements: Vec<disk::Measurement> = std::thread::scope(|scope| {
        let handles: Vec<_> = removable.iter().map(|entry| scope.spawn(move || disk::measure(entry, None))).collect();
        handles.into_iter().filter_map(|handle| handle.join().ok()).collect()
    });
    let bytes: i64 = measurements.iter().map(|m| m.bytes).sum();
    let newest = measurements.iter().filter_map(|m| m.last_modified).max();
    if bytes < 10 * MEGABYTE {
        return Vec::new();
    }
    vec![
        StorageItem::new(
            "sys-library-caches",
            Category::System,
            "System-wide caches",
            "/Library/Caches. Regenerated by the daemons that own them.",
            Some(bytes),
            Safety::Safe,
            ReclaimAction::PrivilegedScript(remove_script(&removable)),
        )
        .reveal(caches)
        .last_modified(newest),
    ]
}

fn system_app_support() -> Vec<StorageItem> {
    let entries: Vec<PathBuf> = disk::children(Path::new("/Library/Application Support"), false)
        .into_iter()
        .filter(|entry| disk::is_dir(entry) && !SOUND_LIBRARY_APP_SUPPORT_FOLDERS.contains(&file_name(entry).as_str()))
        .collect();
    support::items(entries, |entry| {
        let name = file_name(&entry);
        support::directory_item(
            StorageItem::new(
                format!("sys-app-support-{name}"),
                Category::System,
                format!("System app data: {name}"),
                "/Library/Application Support. Installed for all users; uninstall the app instead when it has an uninstaller.",
                None,
                Safety::Review,
                ReclaimAction::RemovePaths(vec![entry.clone()]),
            ),
            &entry,
            200 * MEGABYTE,
        )
    })
}

fn command_line_tools() -> Vec<StorageItem> {
    let tools = Path::new("/Library/Developer/CommandLineTools");
    if !disk::exists(tools) {
        return Vec::new();
    }
    let active = support::active_developer_directory();
    let has_xcode = disk::children(Path::new("/Applications"), false)
        .iter()
        .any(|app| file_name(app).starts_with("Xcode") && has_extension(app, "app"))
        && active.is_some_and(|path| !path.starts_with(&*tools.to_string_lossy()));
    let (detail, safety, action) = if has_xcode {
        (
            "Xcode is installed and already provides these tools. Reinstall with `xcode-select --install`.",
            Safety::Review,
            ReclaimAction::PrivilegedScript("rm -rf /Library/Developer/CommandLineTools".to_owned()),
        )
    } else {
        (
            "Compilers and SDK for the terminal. Needed when Xcode is not installed.",
            Safety::Manual,
            ReclaimAction::Manual("Keep it, or remove with:\nsudo rm -rf /Library/Developer/CommandLineTools".to_owned()),
        )
    };
    support::directory_item(
        StorageItem::new(
            "sys-clt",
            Category::System,
            "Command Line Tools",
            detail,
            None,
            safety,
            action,
        ),
        tools,
        1,
    )
        .into_iter()
        .collect()
}

fn cryptexes() -> Vec<StorageItem> {
    support::directory_item(
        StorageItem::new(
            "sys-cryptex",
            Category::System,
            "macOS cryptexes",
            "Sealed system components (Safari, dyld caches) under /private/var/run. Part of macOS.",
            None,
            Safety::Manual,
            ReclaimAction::Manual("Managed by macOS. Cannot be removed.".to_owned()),
        ),
        Path::new("/private/var/run/com.apple.security.cryptexd"),
        100 * MEGABYTE,
    )
    .into_iter()
    .collect()
}

fn spotlight_index() -> Vec<StorageItem> {
    vec![StorageItem::new(
        "sys-spotlight",
        Category::System,
        "Spotlight index",
        "/.Spotlight-V100 is readable only by root, so its size is unknown. Rebuilding it drops stale entries.",
        None,
        Safety::Manual,
        ReclaimAction::Manual("sudo mdutil -E /".to_owned()),
    )]
}

fn swap_and_sleep_image() -> Vec<StorageItem> {
    support::directory_item(
        StorageItem::new(
            "sys-vm",
            Category::System,
            "Swap and sleep image",
            "Managed by the kernel. Shrinks after a restart.",
            None,
            Safety::Manual,
            ReclaimAction::Manual(
                "Restart the Mac. To drop the sleep image permanently:\nsudo pmset -a hibernatemode 0\nsudo rm /private/var/vm/sleepimage"
                    .to_owned(),
            ),
        ),
        Path::new("/private/var/vm"),
        100 * MEGABYTE,
    )
    .into_iter()
    .collect()
}

fn icloud_drive() -> Vec<StorageItem> {
    support::directory_item(
        StorageItem::new(
            "sys-icloud",
            Category::System,
            "iCloud Drive local copies",
            "Files kept on disk for offline access.",
            None,
            Safety::Manual,
            ReclaimAction::Manual(
                "System Settings > Apple Account > iCloud > Drive > turn on Optimize Mac Storage,\nor right-click a folder in Finder > Remove Download."
                    .to_owned(),
            ),
        ),
        &disk::home_path("Library/Mobile Documents"),
        500 * MEGABYTE,
    )
    .into_iter()
    .collect()
}

fn daemon_containers() -> Vec<StorageItem> {
    support::directory_item(
        StorageItem::new(
            "sys-daemon-containers",
            Category::System,
            "macOS service data",
            "Containers for macOS's own background services. Not deleted by this app.",
            None,
            Safety::Manual,
            ReclaimAction::Manual(
                "macOS manages these itself. If one grows without stopping, restarting the Mac or updating macOS is the safe fix; deleting them can break the service that owns them."
                    .to_owned(),
            ),
        ),
        &disk::home_path("Library/Daemon Containers"),
        500 * MEGABYTE,
    )
    .into_iter()
    .collect()
}

fn is_removable(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.st_flags() & (SF_RESTRICTED | UF_DATAVAULT) == 0)
}

fn remove_script(paths: &[PathBuf]) -> String {
    let quoted: Vec<String> = paths.iter().map(|path| shell::shell_quote(&path.to_string_lossy())).collect();
    format!("rm -rf {}", quoted.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_script_names_each_path_instead_of_globbing() {
        let script = remove_script(&[
            PathBuf::from("/Library/Caches/com.example.one"),
            PathBuf::from("/Library/Caches/com.example.two"),
        ]);
        assert_eq!(script, "rm -rf '/Library/Caches/com.example.one' '/Library/Caches/com.example.two'");
        assert!(!script.contains('*'));
    }

    #[test]
    fn a_restricted_path_is_not_offered_for_removal() {
        assert!(!is_removable(Path::new("/usr/bin")));
        assert!(!is_removable(Path::new("/System")));
    }

    #[test]
    fn an_ordinary_directory_is_removable() {
        let nanos = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let directory = std::env::temp_dir().join(format!("sysdata-removable-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&directory).expect("temp directory is writable");
        let removable = is_removable(&directory);
        std::fs::remove_dir_all(&directory).expect("temp directory is removable");
        assert!(removable);
    }

    #[test]
    fn what_cannot_be_inspected_is_not_offered() {
        let nanos = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        assert!(!is_removable(&PathBuf::from(format!("/Library/Caches/sysdata-missing-{nanos}"))));
    }

    #[test]
    fn a_path_with_a_quote_or_a_space_stays_one_path() {
        let script = remove_script(&[PathBuf::from("/Library/Caches/it's here")]);
        assert_eq!(script, r"rm -rf '/Library/Caches/it'\''s here'");
    }
}
