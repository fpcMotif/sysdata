use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

use serde_json::{Map, Value};

use super::disk;
use super::item::{ReclaimAction, StorageItem};
use super::shell;
use super::support::{self, MEGABYTE, Probe};
use crate::model::{Category, Safety};

const XCRUN: &str = "/usr/bin/xcrun";

#[derive(Default)]
pub struct SnapshotProbe;

impl Probe for SnapshotProbe {
    fn probe(&self) -> Vec<StorageItem> {
        let Ok(listing) = shell::run("/usr/bin/tmutil", &["listlocalsnapshots", "/"], true, Some(shell::PROBE_TIMEOUT))
        else {
            return Vec::new();
        };
        let count = listing.output.lines().filter(|line| line.contains("com.apple.TimeMachine")).count();
        if count == 0 {
            return Vec::new();
        }
        vec![StorageItem::new(
            "snapshots",
            Category::Snapshots,
            format!("{count} local snapshot{}", if count == 1 { "" } else { "s" }),
            "Hidden APFS snapshots kept between Time Machine runs. Size is not reported by APFS; the next backup recreates one.",
            None,
            Safety::Safe,
            ReclaimAction::PrivilegedScript(
                "tmutil deletelocalsnapshots / ; tmutil thinlocalsnapshots / 9999999999999 4".to_owned(),
            ),
        )]
    }
}

struct SimulatorDevice {
    runtime_name: String,
    name: String,
    udid: String,
    data_path: PathBuf,
    data_size: Option<i64>,
    available: bool,
}

fn number(value: Option<&Value>) -> Option<i64> {
    let value = value?;
    value.as_i64().or_else(|| value.as_f64().map(|float| float as i64))
}

fn simulator_devices() -> Vec<SimulatorDevice> {
    let Some(listing) = support::json(XCRUN, &["simctl", "list", "devices", "-j"]) else { return Vec::new() };
    let Some(by_runtime) = listing.get("devices").and_then(Value::as_object) else { return Vec::new() };
    let mut devices = Vec::new();
    for (runtime, entries) in by_runtime {
        let runtime_name = runtime.replace("com.apple.CoreSimulator.SimRuntime.", "");
        for device in entries.as_array().into_iter().flatten().filter_map(Value::as_object) {
            let text = |key: &str| device.get(key).and_then(Value::as_str).map(str::to_owned);
            let (Some(name), Some(udid), Some(data_path)) = (text("name"), text("udid"), text("dataPath")) else {
                continue;
            };
            devices.push(SimulatorDevice {
                runtime_name: runtime_name.clone(),
                name,
                udid,
                data_path: PathBuf::from(data_path),
                data_size: number(device.get("dataPathSize")),
                available: device.get("isAvailable").and_then(Value::as_bool).unwrap_or(false),
            });
        }
    }
    devices
}

fn device_caches(device: &SimulatorDevice) -> (Vec<PathBuf>, i64) {
    if !device.available {
        return (Vec::new(), 0);
    }
    let caches: Vec<PathBuf> = [device.data_path.join("Library/Caches"), device.data_path.join("tmp")]
        .into_iter()
        .filter(|path| disk::exists(path))
        .collect();
    let bytes = caches.iter().map(|path| disk::allocated(path, None)).sum();
    (caches, bytes)
}

#[derive(Default)]
pub struct SimulatorProbe;

impl Probe for SimulatorProbe {
    fn probe(&self) -> Vec<StorageItem> {
        let root = disk::home_path("Library/Developer/CoreSimulator");
        let shared_dyld = root.join("Caches/dyld");
        let system_dyld = PathBuf::from("/Library/Developer/CoreSimulator/Caches/dyld");

        let (devices, measured, shared_dyld_bytes, system_dyld_item) = std::thread::scope(|scope| {
            let shared = scope.spawn(|| disk::exists(&shared_dyld).then(|| disk::allocated(&shared_dyld, None)));
            let system = scope.spawn(|| {
                support::directory_item(
                    StorageItem::new(
                        "sim-system-dyld",
                        Category::Simulators,
                        "System dyld cache",
                        "One shared cache per installed runtime, built by CoreSimulator. Protected by macOS: it goes away with its runtime, not on its own.",
                        None,
                        Safety::Manual,
                        ReclaimAction::Manual(
                            "Delete the runtime it belongs to (Simulator runtimes above), or:\nxcrun simctl runtime delete <UUID>\nThe cache is rebuilt when the runtime is installed again.".to_owned(),
                        ),
                    ),
                    &system_dyld,
                    50 * MEGABYTE,
                )
            });
            let devices = simulator_devices();
            let measured: Vec<(Vec<PathBuf>, i64)> = std::thread::scope(|inner| {
                let handles: Vec<_> = devices.iter().map(|device| inner.spawn(move || device_caches(device))).collect();
                handles.into_iter().map(|handle| handle.join().unwrap_or_default()).collect()
            });
            let shared_bytes = shared.join().ok().flatten();
            let system_item = system.join().ok().flatten();
            (devices, measured, shared_bytes, system_item)
        });

        let mut items = Vec::new();
        let mut cache_directories: Vec<PathBuf> = Vec::new();
        let mut cache_bytes: i64 = 0;
        let mut device_count = 0;

        for (device, (caches, device_cache_bytes)) in devices.into_iter().zip(measured) {
            if !device.available {
                items.push(
                    StorageItem::new(
                        format!("sim-unavailable-{}", device.udid),
                        Category::Simulators,
                        format!("Unavailable: {}", device.name),
                        format!(
                            "Its runtime ({}) is no longer installed, so this device can never boot.",
                            device.runtime_name
                        ),
                        device.data_size,
                        Safety::Safe,
                        ReclaimAction::Command {
                            executable: XCRUN.to_owned(),
                            arguments: vec!["simctl".to_owned(), "delete".to_owned(), device.udid.clone()],
                        },
                    )
                    .reveal(&device.data_path),
                );
                continue;
            }

            device_count += 1;
            cache_directories.extend(caches);
            cache_bytes += device_cache_bytes;
            let erase_bytes = device.data_size.map(|size| (size - device_cache_bytes).max(0));
            if erase_bytes.is_some_and(|bytes| bytes < 100 * MEGABYTE) {
                continue;
            }
            items.push(
                StorageItem::new(
                    format!("sim-erase-{}", device.udid),
                    Category::Simulators,
                    format!("Erase {}", device.name),
                    format!(
                        "Resets this {} simulator to factory state. Installed apps and their data are lost.",
                        device.runtime_name
                    ),
                    erase_bytes,
                    Safety::Review,
                    ReclaimAction::EraseSimulator { udid: device.udid.clone() },
                )
                .reveal(&device.data_path),
            );
        }

        if let Some(bytes) = shared_dyld_bytes {
            cache_directories.push(shared_dyld);
            cache_bytes += bytes;
        }

        if !cache_directories.is_empty() && cache_bytes > 0 {
            items.insert(
                0,
                StorageItem::new(
                    "sim-caches",
                    Category::Simulators,
                    format!("Device caches ({device_count} devices)"),
                    "Per-device Caches and tmp plus the shared dyld cache. Rebuilt on the next boot.",
                    Some(cache_bytes),
                    Safety::Safe,
                    ReclaimAction::Steps(vec![
                        ReclaimAction::ShutdownSimulators,
                        ReclaimAction::EmptyDirectories(cache_directories),
                    ]),
                )
                .reveal(root.join("Devices")),
            );
        }

        items.extend(system_dyld_item);
        items
    }
}

#[derive(Default)]
pub struct RuntimeProbe;

impl RuntimeProbe {
    fn chosen_builds(matches: &Map<String, Value>) -> HashSet<String> {
        matches
            .values()
            .filter_map(|sdk| sdk.get("chosenRuntimeBuild").and_then(Value::as_str).map(str::to_owned))
            .collect()
    }

    fn is_unused(
        build: &str,
        runtime_identifier: Option<&str>,
        chosen_builds: &HashSet<String>,
        devices: Option<&Map<String, Value>>,
    ) -> bool {
        let (Some(devices), Some(runtime_identifier)) = (devices, runtime_identifier) else { return false };
        if chosen_builds.contains(build) {
            return false;
        }
        devices.get(runtime_identifier).and_then(Value::as_array).is_none_or(Vec::is_empty)
    }

    fn parse_timestamp(text: &str) -> Option<SystemTime> {
        humantime::parse_rfc3339(text).ok()
    }

    fn platform_name(identifier: &str) -> String {
        match identifier {
            "com.apple.platform.iphonesimulator" => "iOS".to_owned(),
            "com.apple.platform.watchsimulator" => "watchOS".to_owned(),
            "com.apple.platform.appletvsimulator" => "tvOS".to_owned(),
            "com.apple.platform.xrsimulator" => "visionOS".to_owned(),
            _ => identifier.rsplit('.').next().unwrap_or(identifier).to_owned(),
        }
    }

    fn runtime_item(
        identifier: &str,
        runtime: &Map<String, Value>,
        chosen_builds: Option<&HashSet<String>>,
        devices: Option<&Map<String, Value>>,
    ) -> Option<StorageItem> {
        if !runtime.get("deletable").and_then(Value::as_bool).unwrap_or(false) {
            return None;
        }
        let version = runtime.get("version").and_then(Value::as_str)?;
        let build = runtime.get("build").and_then(Value::as_str)?;
        let platform =
            Self::platform_name(runtime.get("platformIdentifier").and_then(Value::as_str).unwrap_or_default());
        let last_used_text = runtime.get("lastUsedAt").and_then(Value::as_str);
        let last_used_at = last_used_text.and_then(Self::parse_timestamp);
        let last_used = last_used_text
            .map(|text| format!("Last used {}. ", text.chars().take(10).collect::<String>()))
            .unwrap_or_default();
        let unused = chosen_builds.is_some_and(|chosen| {
            Self::is_unused(build, runtime.get("runtimeIdentifier").and_then(Value::as_str), chosen, devices)
        });
        let detail = if unused {
            format!(
                "{last_used}No installed Xcode builds against this runtime, and no simulator is on it. Xcode > Settings > Components downloads it again if you ever need it."
            )
        } else {
            format!("{last_used}Simulators on this runtime stop working. Xcode > Settings > Components downloads it again.")
        };
        let name = if unused {
            format!("{platform} {version} ({build}) · unused")
        } else {
            format!("{platform} {version} ({build})")
        };
        let mut runtime_row = StorageItem::new(
            format!("runtime-{identifier}"),
            Category::Runtimes,
            name,
            detail,
            number(runtime.get("sizeBytes")),
            Safety::Review,
            ReclaimAction::Command {
                executable: XCRUN.to_owned(),
                arguments: vec!["simctl".to_owned(), "runtime".to_owned(), "delete".to_owned(), identifier.to_owned()],
            },
        )
        .last_modified(last_used_at);
        runtime_row.reveal = runtime.get("path").and_then(Value::as_str).map(PathBuf::from);
        Some(runtime_row)
    }
}

impl Probe for RuntimeProbe {
    fn probe(&self) -> Vec<StorageItem> {
        let (runtimes, matches, devices) = std::thread::scope(|scope| {
            let matches = scope.spawn(|| support::json(XCRUN, &["simctl", "runtime", "match", "list", "-j"]));
            let devices = scope.spawn(|| support::json(XCRUN, &["simctl", "list", "devices", "-j"]));
            let runtimes = support::json(XCRUN, &["simctl", "runtime", "list", "-j"]);
            (runtimes, matches.join().ok().flatten(), devices.join().ok().flatten())
        });
        let Some(runtimes) = runtimes else { return Vec::new() };
        let chosen_builds = matches.as_ref().map(Self::chosen_builds);
        let devices = devices
            .as_ref()
            .and_then(|listing| listing.get("devices"))
            .and_then(Value::as_object)
            .filter(|by_runtime| by_runtime.values().all(Value::is_array));

        let mut items: Vec<StorageItem> = runtimes
            .iter()
            .filter_map(|(identifier, value)| {
                Self::runtime_item(identifier, value.as_object()?, chosen_builds.as_ref(), devices)
            })
            .collect();
        items.sort_by_key(|runtime_row| std::cmp::Reverse(runtime_row.size_bytes.unwrap_or(0)));
        items
    }
}

const PROJECT_TARGETS: [&str; 12] = [
    "node_modules",
    ".build",
    "Pods",
    "DerivedData",
    ".next",
    ".nuxt",
    ".svelte-kit",
    ".astro",
    ".angular",
    ".turbo",
    ".parcel-cache",
    ".expo",
];

const PACKAGE_EXTENSIONS: [&str; 14] = [
    "app",
    "appex",
    "bundle",
    "framework",
    "plugin",
    "kext",
    "xcodeproj",
    "xcworkspace",
    "xcarchive",
    "playground",
    "pkg",
    "rtfd",
    "photoslibrary",
    "musiclibrary",
];

fn standardized(path: &Path) -> PathBuf {
    let mut normal = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normal.pop();
            }
            other => normal.push(other),
        }
    }
    normal
}

fn project_root(folder: &Path) -> PathBuf {
    let start = standardized(folder);
    let stops: HashSet<PathBuf> = ["Desktop", "Documents", "Developer", "Projects", "Projeler"]
        .iter()
        .map(|name| standardized(&disk::home_path(name)))
        .chain([standardized(disk::home())])
        .collect();
    let mut current = start.clone();
    while !stops.contains(&current) && current.as_os_str().len() > 1 {
        if disk::exists(&current.join(".git")) {
            return current;
        }
        match current.parent() {
            Some(parent) => current = standardized(parent),
            None => break,
        }
    }
    start
}

fn is_package(path: &Path) -> bool {
    path.extension().and_then(|extension| extension.to_str()).is_some_and(|extension| {
        PACKAGE_EXTENSIONS.iter().any(|package| package.eq_ignore_ascii_case(extension))
    })
}

fn last_activity(project: &Path, limit: usize) -> Option<SystemTime> {
    let mut newest = std::fs::metadata(project.join(".git/index")).and_then(|meta| meta.modified()).ok();
    let mut pending: Vec<PathBuf> = disk::children(project, true).into_iter().rev().collect();
    let mut seen = 0;
    while let Some(path) = pending.pop() {
        seen += 1;
        if seen > limit {
            break;
        }
        let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        if name == ".git" || PROJECT_TARGETS.contains(&name.as_str()) {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(&path) else { continue };
        if meta.is_dir() {
            if !is_package(&path) {
                pending.extend(disk::children(&path, true).into_iter().rev());
            }
            continue;
        }
        let modified = meta.modified().ok();
        if modified > newest {
            newest = modified;
        }
    }
    newest
}

fn workspace_path(info: &Path) -> Option<String> {
    if !disk::exists(info) {
        return None;
    }
    let info = info.to_string_lossy();
    let extracted = shell::run(
        "/usr/bin/plutil",
        &["-extract", "WorkspacePath", "raw", "-o", "-", info.as_ref()],
        false,
        Some(shell::PROBE_TIMEOUT),
    )
    .ok()?;
    if !extracted.succeeded() {
        return None;
    }
    let path = extracted.output.strip_suffix('\n').unwrap_or(&extracted.output);
    (!path.is_empty()).then(|| path.to_owned())
}

#[derive(Default)]
pub struct XcodeProbe;

impl XcodeProbe {
    fn project_of_derived_data(folder: &Path) -> Option<PathBuf> {
        let path = workspace_path(&folder.join("info.plist"))?;
        let mut workspace = standardized(Path::new(&path));
        while workspace
            .extension()
            .is_some_and(|extension| extension == "xcodeproj" || extension == "xcworkspace")
        {
            workspace = standardized(workspace.parent()?);
        }
        Some(if disk::exists(&workspace) { project_root(&workspace) } else { workspace })
    }

    fn derived_data(root: &Path) -> Vec<StorageItem> {
        let folder = root.join("DerivedData");
        let detail = "Build products and indexes. Rebuilt on the next build.";
        let mut shared = Vec::new();
        let mut projects = Vec::new();
        for entry in disk::children(&folder, false).into_iter().filter(|entry| disk::is_dir(entry)) {
            match Self::project_of_derived_data(&entry) {
                Some(project) => projects.push((entry, project)),
                None => shared.push(entry),
            }
        }

        let mut items = support::items(projects, |(entry, project)| {
            let exists = disk::exists(&project);
            let entry_name = entry.file_name()?.to_string_lossy().into_owned();
            let project_name = project.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
            let place = disk::abbreviated(&project);
            let mut measured = support::directory_item(
                StorageItem::new(
                    format!("xcode-deriveddata-{entry_name}"),
                    Category::Xcode,
                    format!("DerivedData: {project_name}"),
                    if exists {
                        format!("{place}. {detail}")
                    } else {
                        format!("{place}, which no longer exists. Nothing will rebuild this.")
                    },
                    None,
                    Safety::Safe,
                    ReclaimAction::RemovePaths(vec![entry.clone()]),
                ),
                &entry,
                MEGABYTE,
            )?;
            let activity = if exists { last_activity(&project, 20_000) } else { None };
            let built_at = measured.last_modified;
            measured.last_modified = activity.or(built_at);
            measured.built_at = built_at;
            measured.project = Some(project);
            Some(measured)
        });

        let mut shared_bytes: i64 = 0;
        let mut shared_modified: Option<SystemTime> = None;
        for entry in &shared {
            let measured = disk::measure(entry, None);
            shared_bytes += measured.bytes;
            if measured.last_modified > shared_modified {
                shared_modified = measured.last_modified;
            }
        }
        if shared_bytes > 0 {
            items.push(
                StorageItem::new(
                    "xcode-DerivedData",
                    Category::Xcode,
                    "DerivedData",
                    format!("Module and symbol caches shared by every project. {detail}"),
                    Some(shared_bytes),
                    Safety::Safe,
                    ReclaimAction::RemovePaths(shared),
                )
                .reveal(&folder)
                .last_modified(shared_modified),
            );
        }
        items
    }

    fn folders(root: &Path) -> Vec<StorageItem> {
        let mut folders: Vec<(String, String, String, PathBuf, Safety, i64)> = [
            ("iOS DeviceSupport", "iOS DeviceSupport", "Symbols copied from connected iPhones and iPads. Copied again on the next connection.", Safety::Safe),
            ("watchOS DeviceSupport", "watchOS DeviceSupport", "Symbols copied from connected watches.", Safety::Safe),
            ("tvOS DeviceSupport", "tvOS DeviceSupport", "Symbols copied from connected Apple TVs.", Safety::Safe),
            ("visionOS DeviceSupport", "visionOS DeviceSupport", "Symbols copied from connected Vision Pro devices.", Safety::Safe),
            ("Preview simulators", "UserData/Previews/Simulator Devices", "Devices SwiftUI previews spin up. Recreated on demand.", Safety::Safe),
            ("Archives", "Archives", "Release archives with dSYMs. Keep any build you still need to symbolicate crashes for.", Safety::Review),
        ]
        .into_iter()
        .map(|(name, relative, detail, safety)| {
            (format!("xcode-{relative}"), name.to_owned(), detail.to_owned(), root.join(relative), safety, 1)
        })
        .collect();
        folders.push((
            "xcode-caches".to_owned(),
            "Xcode caches".to_owned(),
            "Documentation and download caches.".to_owned(),
            disk::home_path("Library/Caches/com.apple.dt.Xcode"),
            Safety::Safe,
            MEGABYTE,
        ));
        support::items(folders, |(id, name, detail, path, safety, minimum)| {
            let action = ReclaimAction::EmptyDirectories(vec![path.clone()]);
            support::directory_item(
                StorageItem::new(
                    id,
                    Category::Xcode,
                    name,
                    detail,
                    None,
                    safety,
                    action,
                ),
                &path,
                minimum,
            )
        })
    }

    fn inactive_xcodes() -> Vec<StorageItem> {
        let Some(active) = support::active_developer_directory() else { return Vec::new() };
        if active.starts_with("/Library/Developer/CommandLineTools") {
            return Vec::new();
        }
        let active_real = format!("{}/", disk::real_path(Path::new(&active)).display());
        let apps: Vec<PathBuf> = disk::children(Path::new("/Applications"), false)
            .into_iter()
            .filter(|app| {
                let name = app.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
                name.starts_with("Xcode")
                    && app.extension().is_some_and(|extension| extension == "app")
                    && !active_real.starts_with(&format!("{}/", disk::real_path(app).display()))
                    && !std::fs::symlink_metadata(app).is_ok_and(|meta| meta.file_type().is_symlink())
            })
            .collect();
        support::items(apps, |app| {
            let name = app.file_name()?.to_string_lossy().into_owned();
            support::directory_item(
                StorageItem::new(
                    format!("xcode-app-{name}"),
                    Category::Xcode,
                    format!("Inactive {name}"),
                    format!("Not the selected developer directory ({active})."),
                    None,
                    Safety::Review,
                    ReclaimAction::RemovePaths(vec![app.clone()]),
                ),
                &app,
                1,
            )
        })
    }
}

impl Probe for XcodeProbe {
    fn probe(&self) -> Vec<StorageItem> {
        let root = disk::home_path("Library/Developer/Xcode");
        std::thread::scope(|scope| {
            let derived = scope.spawn(|| Self::derived_data(&root));
            let apps = scope.spawn(Self::inactive_xcodes);
            let folders = Self::folders(&root);
            let mut items = derived.join().unwrap_or_default();
            items.extend(folders);
            items.extend(apps.join().unwrap_or_default());
            items
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn sdk_matches() -> Map<String, Value> {
        serde_json::json!({
            "iphoneos27.0": {"chosenRuntimeBuild": "24A434", "sdkVersion": "27.0"},
            "watchos27.0": {"chosenRuntimeBuild": "24R362", "sdkVersion": "27.0"},
        })
        .as_object()
        .expect("literal is an object")
        .clone()
    }

    fn devices(listing: Value) -> Map<String, Value> {
        listing.as_object().expect("literal is an object").clone()
    }

    #[test]
    fn the_builds_the_sdks_use_are_read() {
        let expected: HashSet<String> = ["24A434".to_owned(), "24R362".to_owned()].into();
        assert_eq!(RuntimeProbe::chosen_builds(&sdk_matches()), expected);
    }

    #[test]
    fn a_runtime_no_sdk_chooses_and_no_simulator_uses_is_unused() {
        let devices = devices(serde_json::json!({"com.apple.CoreSimulator.SimRuntime.iOS-26-4": []}));
        assert!(RuntimeProbe::is_unused(
            "23E244",
            Some("com.apple.CoreSimulator.SimRuntime.iOS-26-4"),
            &RuntimeProbe::chosen_builds(&sdk_matches()),
            Some(&devices),
        ));
    }

    #[test]
    fn the_runtime_an_sdk_builds_against_is_in_use() {
        let devices = Map::new();
        assert!(!RuntimeProbe::is_unused(
            "24A434",
            Some("com.apple.CoreSimulator.SimRuntime.iOS-27-0"),
            &RuntimeProbe::chosen_builds(&sdk_matches()),
            Some(&devices),
        ));
    }

    #[test]
    fn a_runtime_with_a_simulator_on_it_is_in_use() {
        let devices =
            devices(serde_json::json!({"com.apple.CoreSimulator.SimRuntime.iOS-27-1": [{"name": "iPhone 18"}]}));
        assert!(!RuntimeProbe::is_unused(
            "24A94401",
            Some("com.apple.CoreSimulator.SimRuntime.iOS-27-1"),
            &RuntimeProbe::chosen_builds(&sdk_matches()),
            Some(&devices),
        ));
    }

    #[test]
    fn without_the_device_list_nothing_is_claimed() {
        assert!(!RuntimeProbe::is_unused(
            "23E244",
            Some("com.apple.CoreSimulator.SimRuntime.iOS-26-4"),
            &RuntimeProbe::chosen_builds(&sdk_matches()),
            None,
        ));
    }

    #[test]
    fn simctl_timestamps_are_understood() {
        let expected = SystemTime::UNIX_EPOCH + Duration::from_secs(1_788_721_030);
        assert_eq!(RuntimeProbe::parse_timestamp("2026-09-06T18:57:10Z"), Some(expected));
        assert!(RuntimeProbe::parse_timestamp("2026-09-06T18:57:10.500Z").is_some());
        assert!(RuntimeProbe::parse_timestamp("not a date").is_none());
    }

    fn write_workspace_plist(folder: &Path, workspace: &Path) {
        let plist = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n\t<key>WorkspacePath</key>\n\t<string>{}</string>\n</dict>\n</plist>\n",
            workspace.display()
        );
        std::fs::write(folder.join("info.plist"), plist).expect("plist is written");
    }

    #[test]
    fn derived_data_is_traced_to_the_folder_holding_the_project() {
        let root = std::env::temp_dir().join(format!("sysdata-developer-derived-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let project = root.join("Weather");
        std::fs::create_dir_all(project.join("Weather.xcodeproj/project.xcworkspace")).expect("tree is made");

        for (name, workspace) in
            [("a", "Weather/Weather.xcodeproj"), ("b", "Weather/Weather.xcodeproj/project.xcworkspace")]
        {
            let derived = root.join("DerivedData").join(name);
            std::fs::create_dir_all(&derived).expect("derived folder is made");
            write_workspace_plist(&derived, &root.join(workspace));
            assert_eq!(XcodeProbe::project_of_derived_data(&derived), Some(standardized(&project)));
        }

        let shared = root.join("DerivedData/ModuleCache.noindex");
        std::fs::create_dir_all(&shared).expect("shared folder is made");
        assert_eq!(XcodeProbe::project_of_derived_data(&shared), None);
        let _ = std::fs::remove_dir_all(&root);
    }
}
