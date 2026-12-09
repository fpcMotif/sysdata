mod external_volumes;
mod project;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use super::disk;
use super::item::{ReclaimAction, StorageItem};
use super::shell;
use super::support::{self, MEGABYTE, Probe};
use crate::model::{Category, Safety};

pub use project::ProjectProbe;

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn is_directory(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

fn directories(path: &Path, include_hidden: bool) -> Vec<PathBuf> {
    disk::children(path, include_hidden).into_iter().filter(|p| is_directory(p)).collect()
}

fn largest_first(mut items: Vec<StorageItem>) -> Vec<StorageItem> {
    items.sort_by_key(|i| std::cmp::Reverse(i.size_bytes.unwrap_or(0)));
    items
}

struct Folder {
    id: String,
    category: Category,
    name: String,
    detail: String,
    path: PathBuf,
    safety: Safety,
    action: ReclaimAction,
    minimum_bytes: i64,
}

impl Folder {
    fn removable(
        id: String,
        category: Category,
        name: String,
        detail: &str,
        path: PathBuf,
        safety: Safety,
        minimum_bytes: i64,
    ) -> Folder {
        let action = ReclaimAction::RemovePaths(vec![path.clone()]);
        Folder { id, category, name, detail: detail.to_owned(), path, safety, action, minimum_bytes }
    }

    fn measured(self) -> Option<StorageItem> {
        support::directory_item(
            StorageItem::new(
                self.id,
                self.category,
                self.name,
                self.detail,
                None,
                self.safety,
                self.action,
            ),
            &self.path,
            self.minimum_bytes,
        )
    }
}

fn measured_all(folders: Vec<Folder>) -> Vec<StorageItem> {
    support::items(folders, Folder::measured)
}

#[derive(Default)]
pub struct BackupProbe;

impl Probe for BackupProbe {
    fn probe(&self) -> Vec<StorageItem> {
        let root = disk::home_path("Library/Application Support/MobileSync/Backup");
        support::items(directories(&root, false), |backup| {
            let info = backup.join("Info.plist");
            let folder = file_name(&backup);
            let device = plist_string(&info, "Device Name").unwrap_or_else(|| folder.clone());
            let version = plist_string(&info, "Product Version").unwrap_or_else(|| "unknown iOS".to_owned());
            let date = plist_string(&info, "Last Backup Date")
                .and_then(|raw| humantime::parse_rfc3339(&raw).ok())
                .and_then(abbreviated_date)
                .unwrap_or_else(|| "unknown date".to_owned());
            Folder::removable(
                format!("backup-{folder}"),
                Category::Backups,
                device,
                &format!(
                    "{version}, last backup {date}. Your only local copy of this device unless it is also in iCloud."
                ),
                backup,
                Safety::Review,
                1,
            )
            .measured()
        })
    }
}

fn plist_string(plist: &Path, key: &str) -> Option<String> {
    if !disk::exists(plist) {
        return None;
    }
    let path = plist.as_os_str();
    let arguments = [std::ffi::OsStr::new("-extract"), key.as_ref(), "raw".as_ref(), "-o".as_ref(), "-".as_ref(), path];
    let result = shell::run("/usr/bin/plutil", &arguments, false, Some(shell::PROBE_TIMEOUT)).ok()?;
    if !result.succeeded() {
        return None;
    }
    let value = result.output.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

fn abbreviated_date(at: SystemTime) -> Option<String> {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let seconds = match at.duration_since(UNIX_EPOCH) {
        Ok(after) => after.as_secs() as libc::time_t,
        Err(before) => -(before.duration().as_secs() as libc::time_t),
    };
    let mut parts: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&seconds, &mut parts) }.is_null() {
        return None;
    }
    let month = MONTHS.get(usize::try_from(parts.tm_mon).ok()?)?;
    Some(format!("{month} {}, {}", parts.tm_mday, parts.tm_year + 1900))
}

#[derive(Default)]
pub struct SharedProbe;

impl Probe for SharedProbe {
    fn probe(&self) -> Vec<StorageItem> {
        let mut candidates = Vec::new();
        for entry in directories(Path::new("/Users/Shared"), false) {
            let app_support = entry.join("Application Support");
            if file_name(&entry) == "Library" && disk::exists(&app_support) {
                candidates.extend(directories(&app_support, false));
            } else {
                candidates.push(entry);
            }
        }
        let folders = candidates
            .into_iter()
            .map(|candidate| {
                Folder::removable(
                    format!("shared-{}", candidate.display()),
                    Category::Shared,
                    file_name(&candidate),
                    "In /Users/Shared, counted as \"Other Users & Shared\". Owned by the app that created it.",
                    candidate,
                    Safety::Review,
                    20 * MEGABYTE,
                )
            })
            .collect();
        let mut items = measured_all(folders);

        let current_user = file_name(disk::home());
        let accounts: Vec<PathBuf> = directories(Path::new("/Users"), false)
            .into_iter()
            .filter(|account| {
                let name = file_name(account);
                name != current_user && name != "Shared"
            })
            .collect();
        items.extend(support::items(accounts, |account| {
            let size = disk::allocated(&account, None);
            let name = file_name(&account);
            let detail = if size > 0 {
                "Another user's home folder."
            } else {
                "Another user's home folder (not readable from this account)."
            };
            Some(
                StorageItem::new(
                    format!("shared-user-{name}"),
                    Category::Shared,
                    format!("Account: {name}"),
                    detail,
                    (size > 0).then_some(size),
                    Safety::Manual,
                    ReclaimAction::Manual("System Settings > Users & Groups > select the account > remove.".to_owned()),
                )
                .reveal(account),
            )
        }));
        largest_first(items)
    }
}

#[derive(Default)]
pub struct AndroidProbe;

impl Probe for AndroidProbe {
    fn probe(&self) -> Vec<StorageItem> {
        let mut folders = Vec::new();

        let avd_root = disk::home_path(".android/avd");
        for avd in disk::children(&avd_root, false) {
            if avd.extension().is_none_or(|e| e != "avd") {
                continue;
            }
            let stem = avd.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let ini = avd_root.join(format!("{stem}.ini"));
            folders.push(Folder {
                id: format!("android-avd-{}", file_name(&avd)),
                category: Category::Android,
                name: format!("Emulator: {stem}"),
                detail: "Android Virtual Device disk. Everything installed on this emulator is lost.".to_owned(),
                action: ReclaimAction::RemovePaths(vec![avd.clone(), ini]),
                path: avd,
                safety: Safety::Review,
                minimum_bytes: 1,
            });
        }

        let sdk_root =
            std::env::var_os("ANDROID_HOME").map(PathBuf::from).unwrap_or_else(|| disk::home_path("Library/Android/sdk"));
        for api in directories(&sdk_root.join("system-images"), false) {
            folders.push(Folder::removable(
                format!("android-image-{}", file_name(&api)),
                Category::Android,
                format!("System image {}", file_name(&api)),
                "Emulator OS image. Emulators using it stop booting; SDK Manager can reinstall it.",
                api,
                Safety::Review,
                1,
            ));
        }

        let component_detail = "Android SDK component. SDK Manager can reinstall it.";
        let components = [
            ("platforms", "Platform"),
            ("build-tools", "Build tools"),
            ("ndk", "NDK"),
            ("cmake", "CMake"),
            ("sources", "Sources"),
        ];
        for (folder, label) in components {
            for version in directories(&sdk_root.join(folder), false) {
                folders.push(Folder::removable(
                    format!("android-{folder}-{}", file_name(&version)),
                    Category::Android,
                    format!("{label} {}", file_name(&version)),
                    component_detail,
                    version,
                    Safety::Review,
                    20 * MEGABYTE,
                ));
            }
        }
        for folder in ["emulator", "cmdline-tools", "platform-tools", "extras", "skins", "licenses"] {
            folders.push(Folder::removable(
                format!("android-{folder}"),
                Category::Android,
                format!("SDK {folder}"),
                component_detail,
                sdk_root.join(folder),
                Safety::Review,
                20 * MEGABYTE,
            ));
        }

        for cache in disk::children(&disk::home_path("Library/Caches/Google"), false) {
            let name = file_name(&cache);
            if !name.starts_with("AndroidStudio") {
                continue;
            }
            folders.push(Folder {
                id: format!("android-studio-cache-{name}"),
                category: Category::Android,
                name: format!("{name} caches"),
                detail: "IDE indexes. Rebuilt on next launch.".to_owned(),
                action: ReclaimAction::EmptyDirectories(vec![cache.clone()]),
                path: cache,
                safety: Safety::Safe,
                minimum_bytes: 10 * MEGABYTE,
            });
        }

        largest_first(measured_all(folders))
    }
}

const APP_DATA_THRESHOLD: i64 = 200 * MEGABYTE;
const APP_CACHE_THRESHOLD: i64 = 100 * MEGABYTE;
const COVERED_CACHES: [&str; 13] = [
    "Homebrew",
    "Yarn",
    "pip",
    "CocoaPods",
    "org.swift.swiftpm",
    "go-build",
    "Cypress",
    "ms-playwright",
    "com.apple.dt.Xcode",
    "Google",
    "Adobe",
    "com.apple.QuickLook.thumbnailcache",
    "JetBrains",
];
const COVERED_APP_SUPPORT: [&str; 11] =
    ["MobileSync", "Claude", "Google", "Slack", "discord", "zoom.us", "Spotify", "Adobe", "Steam", "Epic", "JetBrains"];
const COVERED_CONTAINERS: [&str; 6] = [
    "com.microsoft.teams2",
    "com.apple.Safari",
    "com.apple.photolibraryd",
    "com.utmapp.UTM",
    "com.apple.mail",
    "com.docker.docker",
];
const CHAT_APP_GROUP_CONTAINERS: [&str; 1] = ["group.net.whatsapp.WhatsApp.shared"];
const APPLE_DATA_INSTRUCTIONS: &str = "This is Apple's own app data. Part of it is the local copy of what syncs with iCloud, so this app will not delete it. Clear it from the app that owns it, or see System Settings > General > Storage.";

struct LibraryScan<'a> {
    root: PathBuf,
    prefix: &'a str,
    label: &'a str,
    detail: &'a str,
    safety: Safety,
    threshold: i64,
    skipping: HashSet<String>,
    protects_apple_data: bool,
}

impl LibraryScan<'_> {
    fn folders(self) -> Vec<Folder> {
        directories(&self.root, false)
            .into_iter()
            .filter(|entry| !self.skipping.contains(&file_name(entry)))
            .map(|entry| {
                let name = file_name(&entry);
                let protected = self.protects_apple_data && AppDataProbe::is_apple_owned(&name);
                let (detail, safety, action) = if protected {
                    (
                        "Apple app data, some of it synced with iCloud. Not deleted by this app.",
                        Safety::Manual,
                        ReclaimAction::Manual(APPLE_DATA_INSTRUCTIONS.to_owned()),
                    )
                } else {
                    (self.detail, self.safety, ReclaimAction::RemovePaths(vec![entry.clone()]))
                };
                Folder {
                    id: format!("{}-{name}", self.prefix),
                    category: Category::Apps,
                    name: format!("{}: {name}", self.label),
                    detail: detail.to_owned(),
                    path: entry,
                    safety,
                    action,
                    minimum_bytes: self.threshold,
                }
            })
            .collect()
    }
}

fn names(list: &[&str]) -> HashSet<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

#[derive(Default)]
pub struct AppDataProbe;

impl AppDataProbe {
    pub fn is_apple_owned(name: &str) -> bool {
        name.starts_with("com.apple.") || name.starts_with("group.com.apple.")
    }
}

impl Probe for AppDataProbe {
    fn probe(&self) -> Vec<StorageItem> {
        let claude_vm = disk::home_path("Library/Application Support/Claude/vm_bundles");
        let chrome_model = disk::home_path("Library/Application Support/Google/Chrome/OptGuideOnDeviceModel");
        let mut folders = vec![
            Folder::removable(
                "app-claude-vm".to_owned(),
                Category::Ai,
                "Claude local VM bundles".to_owned(),
                "Virtual machine images used by Claude's local sandbox. Downloaded again when the feature is used.",
                claude_vm,
                Safety::Review,
                APP_DATA_THRESHOLD,
            ),
            Folder::removable(
                "app-chrome-model".to_owned(),
                Category::Ai,
                "Chrome on-device AI model".to_owned(),
                "Gemini Nano. Set chrome://flags/#optimization-guide-on-device-model to Disabled first, or Chrome downloads it again.",
                chrome_model,
                Safety::Review,
                APP_DATA_THRESHOLD,
            ),
        ];

        let mut scans = vec![LibraryScan {
            root: disk::home_path("Library/Application Support"),
            prefix: "app-support",
            label: "App data",
            detail: "Deleting resets that app.",
            safety: Safety::Review,
            threshold: APP_DATA_THRESHOLD,
            skipping: names(&COVERED_APP_SUPPORT),
            protects_apple_data: false,
        }];
        if support::has_full_disk_access() {
            scans.push(LibraryScan {
                root: disk::home_path("Library/Containers"),
                prefix: "app-container",
                label: "Sandboxed app data",
                detail: "Deleting resets that app.",
                safety: Safety::Review,
                threshold: APP_DATA_THRESHOLD,
                skipping: names(&COVERED_CONTAINERS),
                protects_apple_data: true,
            });
            scans.push(LibraryScan {
                root: disk::home_path("Library/Group Containers"),
                prefix: "app-group",
                label: "App group data",
                detail: "Shared between an app and its extensions. Deleting resets them.",
                safety: Safety::Review,
                threshold: APP_DATA_THRESHOLD,
                skipping: names(&CHAT_APP_GROUP_CONTAINERS),
                protects_apple_data: true,
            });
        }
        scans.push(LibraryScan {
            root: disk::home_path("Library/Caches"),
            prefix: "app-cache",
            label: "Cache",
            detail: "Regenerated by the app.",
            safety: Safety::Safe,
            threshold: APP_CACHE_THRESHOLD,
            skipping: names(&COVERED_CACHES),
            protects_apple_data: false,
        });
        let google_caches = disk::home_path("Library/Caches/Google");
        let android_studio =
            disk::children(&google_caches, true).iter().map(|p| file_name(p)).filter(|n| n.starts_with("AndroidStudio")).collect();
        scans.push(LibraryScan {
            root: google_caches,
            prefix: "app-cache-google",
            label: "Cache",
            detail: "Regenerated by the app.",
            safety: Safety::Safe,
            threshold: APP_CACHE_THRESHOLD,
            skipping: android_studio,
            protects_apple_data: false,
        });

        folders.extend(scans.into_iter().flat_map(LibraryScan::folders));
        largest_first(measured_all(folders))
    }
}

#[cfg(test)]
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sysdata-user-data-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch folder");
    dir
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apple_containers_are_protected() {
        for name in [
            "com.apple.Notes",
            "com.apple.mediaanalysisd",
            "com.apple.CoreDevice.CoreDeviceService",
            "group.com.apple.notes",
            "group.com.apple.reminders",
            "group.com.apple.replicatord",
        ] {
            assert!(AppDataProbe::is_apple_owned(name), "{name} must not be deletable");
        }
    }

    #[test]
    fn third_party_containers_stay_deletable() {
        for name in [
            "group.net.whatsapp.WhatsApp.shared",
            "com.microsoft.teams2",
            "com.tinyspeck.slackmacgap",
            "UBF8T346G9.Office",
            "com.applesauce.example",
        ] {
            assert!(!AppDataProbe::is_apple_owned(name), "{name} is not Apple's");
        }
    }
}
