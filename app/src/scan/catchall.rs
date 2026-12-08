use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use super::disk;
use super::item::{ReclaimAction, StorageItem};
use super::shell;
use super::support::{self, MEGABYTE, Probe};
use crate::model::{Category, Safety};

struct Known {
    path: &'static str,
    name: &'static str,
    detail: &'static str,
    safety: Safety,
    tool: Option<(&'static str, &'static [&'static str])>,
    category: Category,
    reports: bool,
}

impl Known {
    const fn new(path: &'static str, name: &'static str, detail: &'static str, safety: Safety) -> Known {
        Known { path, name, detail, safety, tool: None, category: Category::Tools, reports: true }
    }

    const fn ai(self) -> Known {
        Known { category: Category::Ai, ..self }
    }

    const fn unreported(self) -> Known {
        Known { reports: false, ..self }
    }

    const fn tool(self, name: &'static str, arguments: &'static [&'static str]) -> Known {
        Known { tool: Some((name, arguments)), ..self }
    }

    fn top_level(&self) -> &'static str {
        self.path.split('/').find(|part| !part.is_empty()).unwrap_or(self.path)
    }

    fn cache_entry(&self) -> Option<&'static str> {
        let mut parts = self.path.split('/').filter(|part| !part.is_empty());
        (parts.next() == Some(".cache")).then(|| parts.next()).flatten()
    }
}

static KNOWN: &[Known] = &[
    Known::new(".ollama/models", "Ollama models", "Downloaded LLM weights. `ollama pull` fetches them again.", Safety::Review).ai().unreported(),
    Known::new(".cache/huggingface", "Hugging Face cache", "Downloaded models and datasets.", Safety::Review).ai().unreported(),
    Known::new(".cache/torch", "PyTorch cache", "Downloaded model weights.", Safety::Review).ai(),
    Known::new(".lmstudio", "LM Studio models", "Downloaded LLM weights.", Safety::Review).ai(),
    Known::new(".nvm/versions", "nvm Node versions", "Every Node.js installed with nvm. `nvm install` again.", Safety::Review),
    Known::new(".rustup/toolchains", "Rust toolchains", "`rustup toolchain install` again.", Safety::Review),
    Known::new(".pyenv/versions", "pyenv Python versions", "`pyenv install` again.", Safety::Review),
    Known::new(".rbenv/versions", "rbenv Ruby versions", "`rbenv install` again.", Safety::Review),
    Known::new(".sdkman/candidates", "SDKMAN toolchains", "`sdk install` again.", Safety::Review),
    Known::new("miniconda3", "Miniconda", "Conda environments and packages.", Safety::Review),
    Known::new("anaconda3", "Anaconda", "Conda environments and packages.", Safety::Review),
    Known::new(".conda/pkgs", "Conda package cache", "Downloaded packages.", Safety::Safe).tool("conda", &["clean", "--all", "-y"]),
    Known::new(".m2/repository", "Maven repository", "Downloaded jars. Re-fetched on the next build.", Safety::Safe),
    Known::new(".ivy2/cache", "Ivy cache", "Downloaded jars for sbt.", Safety::Safe),
    Known::new(".cocoapods/repos", "CocoaPods specs repos", "`pod setup` rebuilds them.", Safety::Safe),
    Known::new(".gradle/wrapper/dists", "Gradle distributions", "Downloaded Gradle versions.", Safety::Safe),
    Known::new(".android/cache", "Android SDK download cache", "Re-downloaded on demand.", Safety::Safe),
    Known::new("go/pkg/mod", "Go module cache", "Downloaded modules.", Safety::Safe).tool("go", &["clean", "-modcache"]),
    Known::new(".bun/install/cache", "Bun cache", "Package tarballs.", Safety::Safe),
    Known::new(".npm/_npx", "npx cache", "Packages npx downloaded to run once. npx fetches them again the next time.", Safety::Safe),
    Known::new(".deno", "Deno installation", "The deno binary and globally installed Deno tools. Run the installer again to get them back.", Safety::Review),
    Known::new(".vscode/extensions", "VS Code extensions", "Installed extensions. Reinstall from the marketplace.", Safety::Review),
    Known::new(".cursor/extensions", "Cursor extensions", "Installed extensions.", Safety::Review),
    Known::new(".docker", "Docker CLI data", "Contexts and build history, not images.", Safety::Review),
    Known::new(".orbstack", "OrbStack data", "Virtual machines and containers.", Safety::Review),
    Known::new(".lima", "Lima virtual machines", "VM disks.", Safety::Review),
    Known::new(".colima", "Colima virtual machine", "VM disk.", Safety::Review),
    Known::new(".claude", "Claude Code data", "Session transcripts, memory, plugins and caches. Deleting loses history.", Safety::Review).ai(),
    Known::new(".codex", "Codex CLI data", "Sessions and caches.", Safety::Review).ai(),
    Known::new(".grok", "Grok CLI data", "Sessions, settings and caches. Deleting loses history.", Safety::Review).ai(),
    Known::new(".copilot", "GitHub Copilot CLI data", "Sessions, settings and caches. Deleting signs you out.", Safety::Review).ai(),
    Known::new(".kilo", "Kilo Code data", "Sessions, settings and caches. Deleting loses history.", Safety::Review).ai(),
    Known::new(".gemini", "Gemini CLI data", "Settings and IDE support files.", Safety::Review).ai(),
    Known::new(".antigravity-ide/extensions", "Antigravity extensions", "Installed extensions. Reinstall from the marketplace.", Safety::Review),
];

const COVERED_TOP_LEVEL: [&str; 6] = [".npm", ".cargo", ".Trash", ".android", ".gradle", ".cache"];
const COVERED_CACHE: [&str; 3] = ["uv", "huggingface", "torch"];
const TOOL_THRESHOLD: i64 = 100 * MEGABYTE;
const KNOWN_MINIMUM: i64 = 10 * MEGABYTE;

fn claimed_names() -> (HashSet<&'static str>, HashSet<&'static str>) {
    let mut top_level: HashSet<&'static str> = COVERED_TOP_LEVEL.into_iter().collect();
    let mut cache: HashSet<&'static str> = COVERED_CACHE.into_iter().collect();
    for entry in KNOWN {
        top_level.insert(entry.top_level());
        if let Some(sub) = entry.cache_entry() {
            cache.insert(sub);
        }
    }
    (top_level, cache)
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn is_real_directory(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

fn by_size_descending(items: &mut [StorageItem]) {
    items.sort_by_key(|item| std::cmp::Reverse(item.size_bytes.unwrap_or(0)));
}

#[derive(Default)]
pub struct DeveloperToolProbe;

impl Probe for DeveloperToolProbe {
    fn probe(&self) -> Vec<StorageItem> {
        let (top_level, cache) = claimed_names();
        let reported: Vec<&Known> = KNOWN.iter().filter(|entry| entry.reports).collect();
        let mut found = support::items(reported, |entry| {
            let path = disk::home_path(entry.path);
            let action = match entry.tool.and_then(|(name, arguments)| Some((shell::which(name)?, arguments))) {
                Some((executable, arguments)) => ReclaimAction::Command {
                    executable,
                    arguments: arguments.iter().map(|a| (*a).to_owned()).collect(),
                },
                None => ReclaimAction::RemovePaths(vec![path.clone()]),
            };
            support::directory_item(
                StorageItem::new(
                    format!("tool-{}", entry.path),
                    entry.category,
                    entry.name,
                    entry.detail,
                    None,
                    entry.safety,
                    action,
                ),
                &path,
                KNOWN_MINIMUM,
            )
        });

        let hidden: Vec<PathBuf> = disk::children(disk::home(), true)
            .into_iter()
            .filter(|folder| {
                let name = file_name(folder);
                is_real_directory(folder) && name.starts_with('.') && !top_level.contains(name.as_str())
            })
            .collect();
        found.extend(support::items(hidden, |folder| {
            let name = file_name(&folder);
            support::directory_item(
                StorageItem::new(
                    format!("tool-hidden-{name}"),
                    Category::Tools,
                    format!("Hidden folder {name}"),
                    "Not recognised by this app. Usually a tool's data or cache; check what created it.",
                    None,
                    Safety::Review,
                    ReclaimAction::RemovePaths(vec![folder.clone()]),
                ),
                &folder,
                TOOL_THRESHOLD,
            )
        }));

        let caches: Vec<PathBuf> = disk::children(&disk::home_path(".cache"), true)
            .into_iter()
            .filter(|folder| is_real_directory(folder) && !cache.contains(file_name(folder).as_str()))
            .collect();
        found.extend(support::items(caches, |folder| {
            let name = file_name(&folder);
            support::directory_item(
                StorageItem::new(
                    format!("tool-cache-{name}"),
                    Category::Tools,
                    format!("Cache: {name}"),
                    "~/.cache entry. Usually a cache, but some tools keep downloaded models or their own data here.",
                    None,
                    Safety::Review,
                    ReclaimAction::RemovePaths(vec![folder.clone()]),
                ),
                &folder,
                TOOL_THRESHOLD,
            )
        }));

        by_size_descending(&mut found);
        found
    }
}

struct InstalledApps {
    names_by_identifier: HashMap<String, String>,
    names: Vec<String>,
}

impl InstalledApps {
    fn locations() -> [PathBuf; 5] {
        [
            PathBuf::from("/Applications"),
            PathBuf::from("/Applications/Utilities"),
            PathBuf::from("/System/Applications"),
            PathBuf::from("/System/Applications/Utilities"),
            disk::home_path("Applications"),
        ]
    }

    fn current() -> InstalledApps {
        let bundles: Vec<PathBuf> = Self::locations()
            .iter()
            .flat_map(|location| disk::children(location, false))
            .filter(|app| app.extension() == Some(OsStr::new("app")))
            .collect();
        let names: Vec<String> =
            bundles.iter().map(|app| app.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()).collect();
        let identifiers: Vec<Option<String>> = std::thread::scope(|scope| {
            let handles: Vec<_> = bundles.iter().map(|app| scope.spawn(|| bundle_identifier(app))).collect();
            handles.into_iter().map(|h| h.join().ok().flatten()).collect()
        });
        let names_by_identifier = identifiers
            .into_iter()
            .zip(&names)
            .filter_map(|(identifier, name)| Some((identifier?.to_lowercase(), name.clone())))
            .collect();
        InstalledApps { names_by_identifier, names }
    }
}

fn bundle_identifier(app: &Path) -> Option<String> {
    let plist = app.join("Contents/Info.plist");
    let arguments = [
        OsStr::new("-extract"),
        OsStr::new("CFBundleIdentifier"),
        OsStr::new("raw"),
        OsStr::new("-o"),
        OsStr::new("-"),
        plist.as_os_str(),
    ];
    let result = shell::run("/usr/bin/plutil", &arguments, false, Some(shell::PROBE_TIMEOUT)).ok()?;
    let identifier = result.output.trim();
    (result.succeeded() && !identifier.is_empty()).then(|| identifier.to_owned())
}

const OWNER_PARENTS: [&str; 8] = [
    "Application Support",
    "Containers",
    "Group Containers",
    "Caches",
    "Logs",
    "HTTPStorages",
    "WebKit",
    "Saved Application State",
];

fn describe_owner(path: &Path, apps: &InstalledApps) -> Option<String> {
    let standard = standardized(path);
    let components: Vec<String> =
        Path::new(&standard).components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    let library = components.iter().rposition(|c| c == "Library")?;
    if components.get(library + 1).is_some_and(|c| c == "Metadata") {
        return Some(
            "Spotlight's index of this Mac's files and app content. macOS maintains it; excluding folders in System Settings > Spotlight makes it smaller."
                .to_owned(),
        );
    }
    let parent = components.get(library + 1)?;
    let owner = components.get(library + 2)?;
    if !OWNER_PARENTS.contains(&parent.as_str()) {
        return None;
    }
    if looks_like_bundle_identifier(owner) {
        let identifier = stripped_team_prefix(owner).to_lowercase();
        return Some(match apps.names_by_identifier.get(&identifier) {
            Some(name) => format!("Belongs to {name}."),
            None => format!("Left by {owner}, which is no longer installed on this Mac."),
        });
    }
    let spaced = format!("{owner} ");
    apps.names
        .iter()
        .find(|name| *name == owner)
        .or_else(|| apps.names.iter().find(|name| name.starts_with(&spaced)))
        .map(|name| format!("Belongs to {name}."))
}

fn identifier_parts(name: &str) -> Vec<&str> {
    name.split('.').filter(|part| !part.is_empty()).collect()
}

fn looks_like_bundle_identifier(name: &str) -> bool {
    identifier_parts(name).len() >= 3 && !name.contains(' ')
}

fn stripped_team_prefix(name: &str) -> String {
    let parts = identifier_parts(name);
    let Some(first) = parts.first() else { return name.to_owned() };
    let team = first.chars().count() == 10 && first.chars().all(|c| c.is_uppercase() || c.is_numeric());
    if team || *first == "group" { parts[1..].join(".") } else { name.to_owned() }
}

fn standardized(path: &Path) -> String {
    let mut parts: Vec<String> = Vec::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => parts.push(part.to_string_lossy().into_owned()),
            Component::ParentDir => {
                parts.pop();
            }
            Component::RootDir | Component::CurDir | Component::Prefix(_) => {}
        }
    }
    let private_alias = parts.len() >= 2 && parts[0] == "private" && ["var", "tmp", "etc"].contains(&parts[1].as_str());
    if private_alias {
        parts.remove(0);
    }
    format!("/{}", parts.join("/"))
}

const LARGE_THRESHOLD: i64 = 500 * MEGABYTE;
const MAX_DEPTH: usize = 4;

const EXCLUDED: [&str; 11] = [
    "Pictures",
    "Music",
    "Movies",
    "Desktop",
    "Documents",
    "Downloads",
    "Library/Messages",
    "Library/Mail",
    "Library/Containers/com.apple.mail",
    "Library/Mobile Documents",
    "Applications",
];

const CLOUD_STORAGE: &str = "Library/CloudStorage";
const CONTAINERS: [&str; 2] = ["Library/Containers", "Library/Group Containers"];

pub struct LargeFolderProbe {
    claimed: Vec<PathBuf>,
}

impl LargeFolderProbe {
    pub fn new(claimed: Vec<PathBuf>) -> Self {
        LargeFolderProbe { claimed }
    }

    fn roots() -> [PathBuf; 6] {
        [
            disk::home().to_path_buf(),
            PathBuf::from("/Library"),
            PathBuf::from("/private/var"),
            PathBuf::from("/opt"),
            PathBuf::from("/usr/local"),
            PathBuf::from("/Users/Shared"),
        ]
    }
}

impl Probe for LargeFolderProbe {
    fn probe(&self) -> Vec<StorageItem> {
        let mut excluded: Vec<PathBuf> =
            EXCLUDED.iter().chain([CLOUD_STORAGE].iter()).map(|p| disk::home_path(p)).collect();
        if !support::has_full_disk_access() {
            excluded.extend(CONTAINERS.iter().map(|p| disk::home_path(p)));
        }
        let survey = Survey {
            claimed: self.claimed.iter().map(|p| standardized(p)).collect(),
            excluded: excluded.iter().map(|p| p.to_string_lossy().into_owned()).collect(),
            apps: InstalledApps::current(),
        };
        let skipping: Arc<HashSet<PathBuf>> = Arc::new(
            survey.claimed.iter().chain(&survey.excluded).map(|p| disk::real_path(Path::new(p))).collect(),
        );
        let walks: Vec<PathBuf> = Self::roots()
            .iter()
            .filter(|root| std::fs::metadata(root).is_ok() && disk::is_on_boot_volume(root))
            .flat_map(|root| disk::children(root, true))
            .filter(|child| {
                is_real_directory(child) && disk::is_on_boot_volume(child) && !skipping.contains(&disk::real_path(child))
            })
            .collect();

        let mut found: Vec<StorageItem> = std::thread::scope(|scope| {
            let handles: Vec<_> = walks
                .into_iter()
                .map(|child| {
                    let skipping = Arc::clone(&skipping);
                    let survey = &survey;
                    scope.spawn(move || survey.walk(child, skipping))
                })
                .collect();
            handles.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
        });
        by_size_descending(&mut found);
        found
    }
}

struct Survey {
    claimed: Vec<String>,
    excluded: Vec<String>,
    apps: InstalledApps,
}

impl Survey {
    fn walk(&self, child: PathBuf, skipping: Arc<HashSet<PathBuf>>) -> Vec<StorageItem> {
        let root = child.clone();
        let walked =
            disk::watched(move |progress| disk::directory_sizes(&root, MAX_DEPTH - 1, &skipping, Some(progress)));
        let Some(sizes) = walked else {
            return vec![support::unanswered_item(
                format!("other-{}", child.display()),
                Category::Other,
                disk::abbreviated(&child),
                &child,
            )];
        };
        let mut found = Vec::new();
        self.visit(&child, 1, &sizes, &mut found);
        found
    }

    fn visit(&self, path: &Path, depth: usize, sizes: &HashMap<PathBuf, i64>, found: &mut Vec<StorageItem>) {
        let standard = standardized(path);
        let prefix = format!("{standard}/");
        let covers = |location: &String| *location == standard || prefix.starts_with(&format!("{location}/"));
        if self.excluded.iter().any(covers) || self.claimed.iter().any(covers) {
            return;
        }
        let Some(&size) =
            sizes.get(Path::new(&standard)).or_else(|| sizes.get(&disk::real_path(Path::new(&standard))))
        else {
            return;
        };
        if size < LARGE_THRESHOLD {
            return;
        }

        let name = file_name(path);
        let contains_claimed = self.claimed.iter().any(|location| location.starts_with(&prefix));
        if contains_claimed || name == "Library" || name == "Application Support" {
            if depth >= MAX_DEPTH {
                return;
            }
            for child in disk::children(path, true).into_iter().filter(|c| is_real_directory(c)) {
                self.visit(&child, depth + 1, sizes, found);
            }
            return;
        }

        let detail = match describe_owner(path, &self.apps) {
            Some(owner) => format!("{owner} Open it in Finder and decide."),
            None => "Not recognised by this app. Open it in Finder and decide.".to_owned(),
        };
        found.push(
            StorageItem::new(
                format!("other-{standard}"),
                Category::Other,
                disk::abbreviated(path),
                detail,
                Some(size),
                Safety::Review,
                ReclaimAction::RemovePaths(vec![path.to_path_buf()]),
            )
            .reveal(path)
            .last_modified(disk::shallow_last_modified(path)),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apps() -> InstalledApps {
        InstalledApps {
            names_by_identifier: [
                ("com.anthropic.claudefordesktop".to_owned(), "Claude".to_owned()),
                ("com.google.chrome".to_owned(), "Google Chrome".to_owned()),
            ]
            .into(),
            names: vec!["Claude".to_owned(), "Google Chrome".to_owned(), "Safari".to_owned()],
        }
    }

    fn describe(path: &str) -> Option<String> {
        describe_owner(Path::new(path), &apps())
    }

    #[test]
    fn the_rows_from_the_mac_this_was_built_on() {
        assert!(describe("/Users/me/Library/Metadata").unwrap_or_default().contains("Spotlight"));
        assert_eq!(
            describe("/Users/me/Library/Application Support/Claude/Partitions").as_deref(),
            Some("Belongs to Claude.")
        );
        assert_eq!(describe("/Users/me/Library/Application Support/Google").as_deref(), Some("Belongs to Google Chrome."));
    }

    #[test]
    fn a_bundle_identifier_is_resolved_to_its_app() {
        assert_eq!(
            describe("/Users/me/Library/Containers/com.google.Chrome/Data").as_deref(),
            Some("Belongs to Google Chrome.")
        );
        assert_eq!(
            describe("/Users/me/Library/Caches/com.anthropic.claudefordesktop").as_deref(),
            Some("Belongs to Claude.")
        );
    }

    #[test]
    fn an_uninstalled_owner_is_said_to_be_gone() {
        assert_eq!(
            describe("/Users/me/Library/Application Support/com.example.retired").as_deref(),
            Some("Left by com.example.retired, which is no longer installed on this Mac.")
        );
    }

    #[test]
    fn a_team_prefixed_group_container_is_read_past_its_prefix() {
        assert_eq!(
            describe("/Users/me/Library/Group Containers/ABCDE12345.com.google.chrome").as_deref(),
            Some("Belongs to Google Chrome.")
        );
    }

    #[test]
    fn a_path_that_does_not_say_stays_unexplained() {
        assert_eq!(describe("/Users/me/Library/Application Support/SomethingElse"), None);
        assert_eq!(describe("/opt/homebrew/Cellar"), None);
    }

    #[test]
    fn known_entries_claim_their_top_level_folder_and_cache_entry() {
        let (top_level, cache) = claimed_names();
        for name in [".ollama", ".ivy2", ".antigravity-ide", "go", ".cache", ".npm"] {
            assert!(top_level.contains(name), "{name} should be claimed");
        }
        assert!(cache.contains("huggingface") && cache.contains("torch") && cache.contains("uv"));
        assert!(!KNOWN.iter().any(|k| k.path == ".ivy2"), "only the Ivy cache is listed, not ~/.ivy2");
    }

    #[test]
    fn standardizing_drops_the_private_prefix_like_foundation() {
        assert_eq!(standardized(Path::new("/private/var/db")), "/var/db");
        assert_eq!(standardized(Path::new("/private/other")), "/private/other");
        assert_eq!(standardized(Path::new("/Users/me/./x/")), "/Users/me/x");
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sysdata-catchall-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch folder");
        disk::real_path(&dir)
    }

    #[test]
    fn a_folder_holding_a_claimed_location_is_split_and_sizes_are_found_under_private() {
        let root = scratch("visit");
        for sub in ["a/claimed", "a/other", "a/small"] {
            std::fs::create_dir_all(root.join(sub)).expect("folder");
        }
        assert!(root.starts_with("/private/var"), "the temporary folder resolves under /private/var");
        let big = LARGE_THRESHOLD;
        let sizes: HashMap<PathBuf, i64> = [
            (root.join("a"), 3 * big),
            (root.join("a/claimed"), big),
            (root.join("a/other"), big),
            (root.join("a/small"), big - 1),
        ]
        .into();
        let survey = Survey {
            claimed: vec![standardized(&root.join("a/claimed"))],
            excluded: Vec::new(),
            apps: apps(),
        };
        let mut found = Vec::new();
        survey.visit(&root.join("a"), 1, &sizes, &mut found);
        let ids: Vec<&str> = found.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, [format!("other-{}", standardized(&root.join("a/other")))]);
        let item = &found[0];
        assert_eq!(item.category, Category::Other);
        assert_eq!(item.safety, Safety::Review);
        assert_eq!(item.size_bytes, Some(big));
        assert_eq!(item.detail, "Not recognised by this app. Open it in Finder and decide.");
        assert_eq!(item.reveal.as_deref(), Some(root.join("a/other").as_path()));
    }

    #[test]
    fn an_excluded_folder_is_never_listed() {
        let root = scratch("excluded");
        std::fs::create_dir_all(root.join("Desktop")).expect("folder");
        let sizes: HashMap<PathBuf, i64> = [(root.join("Desktop"), 100 * LARGE_THRESHOLD)].into();
        let survey = Survey {
            claimed: Vec::new(),
            excluded: vec![standardized(&root.join("Desktop"))],
            apps: apps(),
        };
        let mut found = Vec::new();
        survey.visit(&root.join("Desktop"), 1, &sizes, &mut found);
        assert!(found.is_empty());
    }

    #[test]
    fn the_catch_all_knows_to_leave_containers_alone() {
        if std::env::var_os("SYSDATA_SCAN_TESTS").is_none() {
            return;
        }
        let found = LargeFolderProbe::new(Vec::new()).probe();
        if !support::has_full_disk_access() {
            assert!(
                !found.iter().any(|i| i.reveal.as_ref().is_some_and(|p| p.to_string_lossy().contains("/Library/Containers/"))),
                "a container was reported without the access needed to read it"
            );
        }
        let mut seen = HashSet::new();
        for item in DeveloperToolProbe.probe().iter().chain(&found) {
            assert!(!item.id.is_empty() && !item.name.is_empty() && !item.detail.is_empty());
            assert!(seen.insert(item.id.clone()), "duplicate id {}", item.id);
            assert!(item.size_bytes.is_none_or(|size| size > 0));
            assert_eq!(item.action.is_manual(), item.safety == Safety::Manual);
        }
    }
}
