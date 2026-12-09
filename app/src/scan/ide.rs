use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::disk;
use super::item::{ReclaimAction, StorageItem};
use super::support::{self, MEGABYTE, Probe};
use crate::model::{Category, Safety};

type Row = Box<dyn FnOnce() -> Option<StorageItem> + Send>;

fn measure_rows(rows: Vec<Row>) -> Vec<StorageItem> {
    let mut items = support::items(rows, |row| row());
    items.sort_by_key(|item| Reverse(item.size_bytes.unwrap_or(0)));
    items
}

#[derive(Default)]
pub struct JetBrainsProbe {
    caches_root: Option<PathBuf>,
    settings_root: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Version {
    product: String,
    year: u32,
    minor: u32,
}

impl Version {
    fn label(&self) -> String {
        format!("{} {}.{}", self.product, self.year, self.minor)
    }

    fn folder_name(&self) -> String {
        format!("{}{}.{}", self.product, self.year, self.minor)
    }

    fn number(&self) -> (u32, u32) {
        (self.year, self.minor)
    }
}

fn version_of_folder(name: &str) -> Option<Version> {
    let split = name.find(|c: char| !c.is_ascii_alphabetic())?;
    let (product, number) = name.split_at(split);
    let (year, minor) = number.split_once('.')?;
    let digits = |text: &str| text.bytes().all(|b| b.is_ascii_digit());
    if product.is_empty() || year.len() != 4 || !(1..=2).contains(&minor.len()) || !digits(year) || !digits(minor) {
        return None;
    }
    Some(Version { product: product.to_owned(), year: year.parse().ok()?, minor: minor.parse().ok()? })
}

impl JetBrainsProbe {
    fn caches_root(&self) -> PathBuf {
        self.caches_root.clone().unwrap_or_else(|| disk::home_path("Library/Caches/JetBrains"))
    }

    fn settings_root(&self) -> PathBuf {
        self.settings_root.clone().unwrap_or_else(|| disk::home_path("Library/Application Support/JetBrains"))
    }
}

fn old_version_item(version: &Version, caches: PathBuf, settings: PathBuf) -> Option<StorageItem> {
    let paths: Vec<PathBuf> = [caches, settings].into_iter().filter(|p| disk::exists(p)).collect();
    let mut bytes = 0;
    let mut last_modified: Option<SystemTime> = None;
    for path in &paths {
        let measured = disk::measure(path, None);
        bytes += measured.bytes;
        if let Some(date) = measured.last_modified
            && last_modified.is_none_or(|latest| date > latest)
        {
            last_modified = Some(date);
        }
    }
    if bytes < 20 * MEGABYTE {
        return None;
    }
    let reveal = paths.first().cloned();
    let mut item = StorageItem::new(
        format!("jetbrains-old-{}", version.folder_name()),
        Category::Tools,
        format!("{} (older version)", version.label()),
        format!(
            "Caches, settings and plugins of a version a newer {} has replaced. Keep it if you still launch this version.",
            version.product
        ),
        Some(bytes),
        Safety::Review,
        ReclaimAction::RemovePaths(paths),
    )
    .last_modified(last_modified);
    item.reveal = reveal;
    Some(item)
}

impl Probe for JetBrainsProbe {
    fn probe(&self) -> Vec<StorageItem> {
        let caches_root = self.caches_root();
        let settings_root = self.settings_root();
        let mut versions: HashSet<Version> = HashSet::new();
        for root in [&caches_root, &settings_root] {
            for folder in disk::children(root, false) {
                if !disk::is_dir(&folder) {
                    continue;
                }
                if let Some(version) = folder.file_name().and_then(|n| n.to_str()).and_then(version_of_folder) {
                    versions.insert(version);
                }
            }
        }
        let mut newest: HashMap<String, Version> = HashMap::new();
        for version in &versions {
            let entry = newest.entry(version.product.clone()).or_insert_with(|| version.clone());
            if version.number() > entry.number() {
                *entry = version.clone();
            }
        }
        let mut ordered: Vec<Version> = versions.into_iter().collect();
        ordered.sort_by(|a, b| (&a.product, a.number()).cmp(&(&b.product, b.number())));

        let rows: Vec<Row> = ordered
            .into_iter()
            .map(|version| {
                let caches = caches_root.join(version.folder_name());
                let settings = settings_root.join(version.folder_name());
                let current = newest.get(&version.product) == Some(&version);
                Box::new(move || {
                    if !current {
                        return old_version_item(&version, caches, settings);
                    }
                    support::directory_item(
                        StorageItem::new(
                            format!("jetbrains-caches-{}", version.folder_name()),
                            Category::Tools,
                            format!("{} caches", version.label()),
                            "Indexes and local history of the current version. Rebuilt on the next launch, which takes a while on a large project.",
                            None,
                            Safety::Safe,
                            ReclaimAction::EmptyDirectories(vec![caches.clone()]),
                        ),
                        &caches,
                        20 * MEGABYTE,
                    )
                }) as Row
            })
            .collect();
        measure_rows(rows)
    }
}

#[derive(Default)]
pub struct UnityProbe {
    unity_root: Option<PathBuf>,
    editors_root: Option<PathBuf>,
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

impl Probe for UnityProbe {
    fn probe(&self) -> Vec<StorageItem> {
        let unity_root = self.unity_root.clone().unwrap_or_else(|| disk::home_path("Library/Unity"));
        let editors_root = self.editors_root.clone().unwrap_or_else(|| PathBuf::from("/Applications/Unity/Hub/Editor"));
        let mut rows: Vec<Row> = Vec::new();

        let packages = unity_root.join("cache");
        rows.push(Box::new(move || {
            support::directory_item(
                StorageItem::new(
                    "unity-cache",
                    Category::Tools,
                    "Unity package cache",
                    "Packages the Package Manager downloaded. Fetched again when a project needs them.",
                    None,
                    Safety::Safe,
                    ReclaimAction::EmptyDirectories(vec![packages.clone()]),
                ),
                &packages,
                20 * MEGABYTE,
            )
        }));

        for store in disk::children(&unity_root, false) {
            let name = file_name(&store);
            if !disk::is_dir(&store) || !name.starts_with("Asset Store") {
                continue;
            }
            rows.push(Box::new(move || {
                support::directory_item(
                    StorageItem::new(
                        format!("unity-{name}"),
                        Category::Tools,
                        "Unity Asset Store downloads",
                        "Asset packages downloaded from the Asset Store. Imported assets stay in their projects; these download again from My Assets.",
                        None,
                        Safety::Review,
                        ReclaimAction::RemovePaths(vec![store.clone()]),
                    ),
                    &store,
                    20 * MEGABYTE,
                )
            }));
        }

        for editor in disk::children(&editors_root, false) {
            if !disk::is_dir(&editor) {
                continue;
            }
            let name = file_name(&editor);
            rows.push(Box::new(move || {
                support::directory_item(
                    StorageItem::new(
                        format!("unity-editor-{name}"),
                        Category::Tools,
                        format!("Unity {name}"),
                        "An editor installed by Unity Hub. Projects made with this version ask for it again.",
                        None,
                        Safety::Manual,
                        ReclaimAction::Manual(format!("Unity Hub > Installs > the ⋯ button next to {name} > Uninstall.")),
                    ),
                    &editor,
                    100 * MEGABYTE,
                )
            }));
        }
        measure_rows(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TemporaryRoot(PathBuf);

    impl TemporaryRoot {
        fn new(label: &str) -> Self {
            TemporaryRoot(support::scratch_dir(label))
        }

        fn folder(&self, relative: &str, megabytes: usize) -> PathBuf {
            let path = self.0.join(relative);
            std::fs::create_dir_all(&path).expect("create test folder");
            std::fs::write(path.join("blob"), vec![1u8; megabytes * MEGABYTE as usize]).expect("write blob");
            path
        }
    }

    impl Drop for TemporaryRoot {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn versioned_folders_are_read_and_everything_else_is_not() {
        let version = version_of_folder("PyCharmCE2024.3").expect("versioned folder");
        assert_eq!(version.product, "PyCharmCE");
        assert_eq!(version.year, 2024);
        assert_eq!(version.minor, 3);
        assert_eq!(version_of_folder("Toolbox"), None);
        assert_eq!(version_of_folder("consentOptions"), None);
        assert_eq!(version_of_folder("IntelliJIdea2024.3-backup"), None);
    }

    #[test]
    fn versions_compare_as_numbers() {
        let nine = version_of_folder("WebStorm2024.9").expect("nine");
        let ten = version_of_folder("WebStorm2024.10").expect("ten");
        assert!(nine.number() < ten.number());
    }

    #[test]
    fn only_older_versions_are_offered_whole() {
        let root = TemporaryRoot::new("jetbrains");
        let caches = root.0.join("Caches");
        let settings = root.0.join("Support");
        root.folder("Caches/PyCharm2024.3", 30);
        root.folder("Support/PyCharm2024.3", 1);
        root.folder("Caches/PyCharm2023.2", 25);
        root.folder("Support/PyCharm2023.2", 5);
        root.folder("Caches/Toolbox", 40);

        let items = JetBrainsProbe { caches_root: Some(caches.clone()), settings_root: Some(settings) }.probe();
        assert_eq!(items.len(), 2);

        let current = items.iter().find(|i| i.id == "jetbrains-caches-PyCharm2024.3").expect("current caches row");
        assert_eq!(current.safety, Safety::Safe);
        assert_eq!(current.action.paths(), vec![caches.join("PyCharm2024.3")]);

        let old = items.iter().find(|i| i.id == "jetbrains-old-PyCharm2023.2").expect("old version row");
        assert_eq!(old.safety, Safety::Review);
        let paths = old.action.paths();
        assert_eq!(paths.len(), 2);
        assert!(paths.iter().all(|p| p.file_name().is_some_and(|n| n == "PyCharm2023.2")));
        assert!(old.size_bytes.unwrap_or(0) >= 30 * MEGABYTE);
    }

    #[test]
    fn editions_are_separate_products() {
        let root = TemporaryRoot::new("jetbrains-editions");
        root.folder("Caches/PyCharm2024.3", 25);
        root.folder("Caches/PyCharmCE2023.1", 25);

        let items =
            JetBrainsProbe { caches_root: Some(root.0.join("Caches")), settings_root: Some(root.0.join("none")) }.probe();
        let ids: HashSet<&str> = items.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, HashSet::from(["jetbrains-caches-PyCharm2024.3", "jetbrains-caches-PyCharmCE2023.1"]));
    }

    #[test]
    fn unity_editors_are_left_to_unity_hub() {
        let root = TemporaryRoot::new("unity");
        root.folder("Library/Unity/cache/packages", 25);
        root.folder("Editor/2022.3.20f1", 110);

        let items = UnityProbe {
            unity_root: Some(root.0.join("Library/Unity")),
            editors_root: Some(root.0.join("Editor")),
        }
        .probe();
        let editor = items.iter().find(|i| i.id == "unity-editor-2022.3.20f1").expect("editor row");
        assert!(editor.action.is_manual());
        assert_eq!(items.iter().find(|i| i.id == "unity-cache").map(|i| i.safety), Some(Safety::Safe));
    }
}
