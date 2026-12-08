use std::cmp::Reverse;
use std::path::{Path, PathBuf};

use crate::model::{Category, Safety};

use super::disk;
use super::item::{ReclaimAction, StorageItem};
use super::support::{self, Probe, MEGABYTE};

fn sorted_by_size(mut found: Vec<StorageItem>) -> Vec<StorageItem> {
    found.sort_by_key(|found| Reverse(found.size_bytes.unwrap_or(0)));
    found
}

fn file_stem(path: &Path) -> String {
    path.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default()
}

fn has_extension(path: &Path, suffix: &str) -> bool {
    path.extension().is_some_and(|extension| extension == suffix)
}

struct VirtualMachineSource {
    directory: &'static str,
    suffix: Option<&'static str>,
    product: &'static str,
}

const VIRTUAL_MACHINE_SOURCES: [VirtualMachineSource; 7] = [
    VirtualMachineSource { directory: "Parallels", suffix: Some("pvm"), product: "Parallels" },
    VirtualMachineSource { directory: "Documents/Parallels", suffix: Some("pvm"), product: "Parallels" },
    VirtualMachineSource {
        directory: "Library/Containers/com.utmapp.UTM/Data/Documents",
        suffix: Some("utm"),
        product: "UTM",
    },
    VirtualMachineSource { directory: "Virtual Machines.localized", suffix: Some("vmwarevm"), product: "VMware Fusion" },
    VirtualMachineSource {
        directory: "Documents/Virtual Machines.localized",
        suffix: Some("vmwarevm"),
        product: "VMware Fusion",
    },
    VirtualMachineSource { directory: "VirtualBox VMs", suffix: None, product: "VirtualBox" },
    VirtualMachineSource { directory: ".tart/vms", suffix: None, product: "Tart" },
];

#[derive(Default)]
pub struct VirtualMachineProbe;

impl Probe for VirtualMachineProbe {
    fn probe(&self) -> Vec<StorageItem> {
        let full_disk_access = support::has_full_disk_access();
        let protected = support::protected_locations();
        let machines: Vec<(PathBuf, &'static str)> = VIRTUAL_MACHINE_SOURCES
            .iter()
            .map(|source| (disk::home_path(source.directory), source))
            .filter(|(directory, _)| {
                full_disk_access
                    || !protected.iter().any(|location| {
                        directory.to_string_lossy().starts_with(&format!("{}/", location.to_string_lossy()))
                    })
            })
            .flat_map(|(directory, source)| {
                disk::children(&directory, false)
                    .into_iter()
                    .filter(|machine| {
                        disk::is_dir(machine) && source.suffix.is_none_or(|suffix| has_extension(machine, suffix))
                    })
                    .map(|machine| (machine, source.product))
                    .collect::<Vec<_>>()
            })
            .collect();
        sorted_by_size(support::items(machines, |(machine, product)| {
            support::directory_item(
                StorageItem::new(
                    format!("vm-{}", machine.display()),
                    Category::Vms,
                    format!("{product}: {}", file_stem(&machine)),
                    "A whole virtual machine, including everything installed inside it.",
                    None,
                    Safety::Review,
                    ReclaimAction::RemovePaths(vec![machine.clone()]),
                ),
                &machine,
                50 * MEGABYTE,
            )
        }))
    }
}

pub struct AppCacheEntry {
    pub id: &'static str,
    pub name: &'static str,
    pub path: &'static str,
    pub detail: &'static str,
    pub safety: Safety,
}

#[derive(Default)]
pub struct AppCacheProbe;

impl AppCacheProbe {
    pub const ENTRIES: [AppCacheEntry; 15] = [
        AppCacheEntry {
            id: "slack",
            name: "Slack cache",
            path: "Library/Application Support/Slack/Cache",
            detail: "Message and file previews. Rebuilt as you use Slack.",
            safety: Safety::Safe,
        },
        AppCacheEntry {
            id: "slack-sw",
            name: "Slack service worker cache",
            path: "Library/Application Support/Slack/Service Worker/CacheStorage",
            detail: "Web app assets. Re-downloaded on next launch.",
            safety: Safety::Safe,
        },
        AppCacheEntry {
            id: "discord",
            name: "Discord cache",
            path: "Library/Application Support/discord/Cache",
            detail: "Media previews. Rebuilt as you use Discord.",
            safety: Safety::Safe,
        },
        AppCacheEntry {
            id: "teams",
            name: "Microsoft Teams cache",
            path: "Library/Containers/com.microsoft.teams2/Data/Library/Caches",
            detail: "Rebuilt as you use Teams.",
            safety: Safety::Safe,
        },
        AppCacheEntry {
            id: "zoom",
            name: "Zoom data",
            path: "Library/Application Support/zoom.us",
            detail: "Update packages and logs. Zoom re-downloads what it needs.",
            safety: Safety::Review,
        },
        AppCacheEntry {
            id: "spotify",
            name: "Spotify cache and downloads",
            path: "Library/Application Support/Spotify/PersistentCache",
            detail: "Streamed audio and downloaded songs. Downloads have to be downloaded again.",
            safety: Safety::Review,
        },
        AppCacheEntry {
            id: "safari",
            name: "Safari cache",
            path: "Library/Containers/com.apple.Safari/Data/Library/Caches",
            detail: "Page cache. History and logins stay.",
            safety: Safety::Safe,
        },
        AppCacheEntry {
            id: "adobe-media",
            name: "Adobe media cache",
            path: "Library/Application Support/Adobe/Common/Media Cache Files",
            detail: "Premiere and After Effects render caches. Rebuilt when a project opens.",
            safety: Safety::Safe,
        },
        AppCacheEntry {
            id: "adobe-caches",
            name: "Adobe caches",
            path: "Library/Caches/Adobe",
            detail: "Creative Cloud app caches.",
            safety: Safety::Safe,
        },
        AppCacheEntry {
            id: "adobe-cc",
            name: "Creative Cloud installers",
            path: "Library/Application Support/Adobe/Adobe Desktop Common",
            detail: "Downloaded installers and update payloads.",
            safety: Safety::Review,
        },
        AppCacheEntry {
            id: "steam",
            name: "Steam games",
            path: "Library/Application Support/Steam/steamapps",
            detail: "Installed games. Uninstall from Steam to keep your saves in sync.",
            safety: Safety::Review,
        },
        AppCacheEntry {
            id: "epic",
            name: "Epic Games launcher data",
            path: "Library/Application Support/Epic",
            detail: "Launcher caches and downloads.",
            safety: Safety::Review,
        },
        AppCacheEntry {
            id: "xcode-device-logs",
            name: "iOS device logs",
            path: "Library/Developer/Xcode/iOS Device Logs",
            detail: "Crash logs copied from connected devices.",
            safety: Safety::Safe,
        },
        AppCacheEntry {
            id: "photos-cache",
            name: "Photos caches",
            path: "Library/Containers/com.apple.photolibraryd/Data/Library/Caches",
            detail: "Thumbnails and derivatives. Your library is untouched.",
            safety: Safety::Safe,
        },
        AppCacheEntry {
            id: "quicklook",
            name: "Quick Look thumbnails",
            path: "Library/Caches/com.apple.QuickLook.thumbnailcache",
            detail: "Preview thumbnails. Rebuilt on demand.",
            safety: Safety::Safe,
        },
    ];

    fn final_cut_renders(library: PathBuf) -> Option<StorageItem> {
        let renders: Vec<PathBuf> = disk::children(&library, false)
            .into_iter()
            .filter(|child| disk::is_dir(child))
            .map(|child| child.join("Render Files"))
            .filter(|folder| disk::exists(folder))
            .collect();
        if renders.is_empty() {
            return None;
        }
        let total: i64 = renders.iter().map(|folder| disk::allocated(folder, None)).sum();
        if total < 20 * MEGABYTE {
            return None;
        }
        Some(
            StorageItem::new(
                format!("fcp-renders-{}", library.display()),
                Category::Apps,
                format!("Final Cut render files: {}", file_stem(&library)),
                "Regenerated when the project is opened. Prefer File > Delete Generated Library Files in Final Cut.",
                Some(total),
                Safety::Safe,
                ReclaimAction::EmptyDirectories(renders),
            )
            .reveal(library),
        )
    }
}

impl Probe for AppCacheProbe {
    fn probe(&self) -> Vec<StorageItem> {
        let mut found = support::items(Self::ENTRIES.iter().collect(), |entry| {
            let path = disk::home_path(entry.path);
            support::directory_item(
                StorageItem::new(
                    format!("cache-{}", entry.id),
                    Category::Apps,
                    entry.name,
                    entry.detail,
                    None,
                    entry.safety,
                    ReclaimAction::EmptyDirectories(vec![path.clone()]),
                ),
                &path,
                20 * MEGABYTE,
            )
        });
        let roots = if support::has_full_disk_access() {
            vec![disk::home_path("Movies"), disk::home_path("Documents")]
        } else {
            Vec::new()
        };
        let libraries: Vec<PathBuf> = roots
            .iter()
            .flat_map(|root| disk::children(root, false))
            .filter(|library| has_extension(library, "fcpbundle"))
            .collect();
        found.extend(support::items(libraries, Self::final_cut_renders));
        sorted_by_size(found)
    }
}

#[derive(Default)]
pub struct SoundLibraryProbe {
    pub root: Option<PathBuf>,
}

impl SoundLibraryProbe {
    const INSTRUCTIONS: &'static str = "Logic Pro > Sound Library > Open Sound Library Manager removes packs you do not use. GarageBand has no remove option and downloads what a project needs again.";

    const ENTRIES: [(&'static str, &'static str, &'static str); 3] = [
        ("logic", "Logic Pro sound library", "Application Support/Logic"),
        ("garageband", "GarageBand sound library", "Application Support/GarageBand"),
        ("apple-loops", "Apple Loops", "Audio/Apple Loops/Apple"),
    ];
}

impl Probe for SoundLibraryProbe {
    fn probe(&self) -> Vec<StorageItem> {
        let root = self.root.clone().unwrap_or_else(|| PathBuf::from("/Library"));
        sorted_by_size(support::items(Self::ENTRIES.to_vec(), |(id, name, relative)| {
            support::directory_item(
                StorageItem::new(
                    format!("sound-{id}"),
                    Category::Apps,
                    name,
                    "Instruments and loops downloaded by Logic Pro and GarageBand, shared by both.",
                    None,
                    Safety::Manual,
                    ReclaimAction::Manual(Self::INSTRUCTIONS.to_string()),
                ),
                &root.join(relative),
                100 * MEGABYTE,
            )
        }))
    }
}

#[derive(Default)]
pub struct ChatAppProbe {
    pub group_containers: Option<PathBuf>,
}

impl ChatAppProbe {
    pub const CONTAINERS: [(&'static str, &'static str); 1] = [("group.net.whatsapp.WhatsApp.shared", "WhatsApp")];
}

impl Probe for ChatAppProbe {
    fn probe(&self) -> Vec<StorageItem> {
        if !support::has_full_disk_access() {
            return Vec::new();
        }
        let group_containers =
            self.group_containers.clone().unwrap_or_else(|| disk::home_path("Library/Group Containers"));
        support::items(Self::CONTAINERS.to_vec(), |(folder, app)| {
            support::directory_item(
                StorageItem::new(
                    format!("chat-{folder}"),
                    Category::Apps,
                    format!("{app} chats and media"),
                    format!("Messages and every photo, video and document received in {app}."),
                    None,
                    Safety::Manual,
                    ReclaimAction::Manual(format!(
                        "Remove large chats or media from inside {app}. Deleting this folder signs you out and loses any chat that is not backed up."
                    )),
                ),
                &group_containers.join(folder),
                100 * MEGABYTE,
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn folder(root: &Path, relative: &str, megabytes: i64) {
        let path = root.join(relative);
        std::fs::create_dir_all(&path).expect("create test folder");
        let size = usize::try_from(megabytes * MEGABYTE).expect("test size fits usize");
        std::fs::write(path.join("blob"), vec![1u8; size]).expect("write test blob");
    }

    fn temporary_root(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!("sysdata-{label}-{}", std::process::id()))
    }

    #[test]
    fn spotify_downloads_are_not_offered_as_safe() {
        let spotify = AppCacheProbe::ENTRIES
            .iter()
            .find(|entry| entry.id == "spotify")
            .expect("spotify entry exists");
        assert_eq!(spotify.safety, Safety::Review);
    }

    #[test]
    fn sound_library_reports_downloaded_packs_as_manual() {
        let root = temporary_root("sound");
        let _ = std::fs::remove_dir_all(&root);
        folder(&root, "Application Support/Logic", 110);
        folder(&root, "Audio/Apple Loops/Apple", 110);

        let found = SoundLibraryProbe { root: Some(root.clone()) }.probe();
        let _ = std::fs::remove_dir_all(&root);

        let ids: HashSet<&str> = found.iter().map(|found| found.id.as_str()).collect();
        assert_eq!(ids, HashSet::from(["sound-logic", "sound-apple-loops"]));
        assert!(found.iter().all(|found| found.action.is_manual() && found.reveal.is_some()));
    }
}
