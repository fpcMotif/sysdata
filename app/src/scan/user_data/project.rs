use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use super::{Folder, directories, disk, external_volumes, file_name, largest_first, support};
use crate::model::{Category, Safety};
use crate::scan::item::StorageItem;
use crate::scan::support::{MEGABYTE, Probe};

const PROJECT_ROOTS: [&str; 5] = ["Desktop", "Documents", "Developer", "Projects", "Projeler"];
const BUILD_FOLDERS: [&str; 12] = [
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
const PACKAGE_EXTENSIONS: [&str; 12] = [
    "app",
    "bundle",
    "framework",
    "plugin",
    "kext",
    "xcodeproj",
    "xcworkspace",
    "playground",
    "pkg",
    "rtfd",
    "photoslibrary",
    "xcarchive",
];
const PROJECT_MAX_DEPTH: usize = 4;
const PROJECT_THRESHOLD: i64 = 30 * MEGABYTE;
const ACTIVITY_WALK_LIMIT: usize = 20_000;
const EXTERNAL_DRIVES_SETTING: &str = "SYSDATA_SCAN_EXTERNAL_DRIVES";

#[derive(Default)]
pub struct ProjectProbe {
    pub external_roots: Option<Vec<PathBuf>>,
}

impl ProjectProbe {
    pub fn search_roots() -> Vec<PathBuf> {
        PROJECT_ROOTS.iter().map(|r| disk::home_path(r)).collect()
    }

    pub fn project_root(folder: &Path, stops: &[PathBuf]) -> PathBuf {
        let start = standardized(folder);
        let stop_paths: HashSet<PathBuf> =
            stops.iter().map(|s| standardized(s)).chain([standardized(disk::home())]).collect();
        let mut current = start.clone();
        while !stop_paths.contains(&current) {
            let Some(parent) = current.parent().map(Path::to_path_buf) else { break };
            if current.join(".git").exists() {
                return current;
            }
            current = parent;
        }
        start
    }

    pub fn last_activity(project: &Path) -> Option<SystemTime> {
        last_activity_within(project, ACTIVITY_WALK_LIMIT)
    }

    fn external(&self) -> Vec<PathBuf> {
        match &self.external_roots {
            Some(roots) => roots.clone(),
            None if std::env::var_os(EXTERNAL_DRIVES_SETTING).is_some_and(|v| v == "1") => {
                external_volumes::project_roots()
            }
            None => Vec::new(),
        }
    }
}

impl Probe for ProjectProbe {
    fn probe(&self) -> Vec<StorageItem> {
        let external = self.external();
        let roots = Self::search_roots();
        let readable: Vec<PathBuf> = if support::has_full_disk_access() {
            roots.clone()
        } else {
            let protected = support::protected_locations();
            roots.iter().filter(|r| !protected.contains(r)).cloned().collect()
        };
        let mut found = Vec::new();
        for root in readable.iter().chain(&external).filter(|r| disk::exists(r)) {
            collect_build_folders(root, 0, &mut found);
        }

        let stops: Vec<PathBuf> = roots.into_iter().chain(external).collect();
        let activity = ActivityCache::default();
        let items = support::items(found, |folder| {
            let project = folder.parent().map(Path::to_path_buf).unwrap_or_else(|| folder.clone());
            let part = file_name(&folder);
            let tool = match part.as_str() {
                "node_modules" => "npm install",
                ".build" => "swift build",
                "Pods" => "pod install",
                ".next" => "next build",
                ".nuxt" => "nuxt build",
                ".svelte-kit" => "vite build",
                ".astro" => "astro build",
                _ => "the next build",
            };
            let measured = Folder::removable(
                format!("project-{}", folder.display()),
                Category::Projects,
                format!("{}/{part}", file_name(&project)),
                &format!("{}. Recreated by {tool}.", disk::abbreviated(&project)),
                folder,
                Safety::Review,
                PROJECT_THRESHOLD,
            )
            .measured()?;
            let root = Self::project_root(&project, &stops);
            let built = measured.last_modified;
            let last = activity.last_activity(&root).or(built);
            Some(measured.last_modified(last).project(root).built_at(built))
        });
        largest_first(items)
    }
}

#[derive(Default)]
struct ActivityCache(Mutex<HashMap<PathBuf, Option<SystemTime>>>);

impl ActivityCache {
    fn last_activity(&self, root: &Path) -> Option<SystemTime> {
        if let Some(known) = self.0.lock().unwrap_or_else(|e| e.into_inner()).get(root) {
            return *known;
        }
        let date = ProjectProbe::last_activity(root);
        self.0.lock().unwrap_or_else(|e| e.into_inner()).insert(root.to_path_buf(), date);
        date
    }
}

fn standardized(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

fn is_package(path: &Path) -> bool {
    path.extension().is_some_and(|e| PACKAGE_EXTENSIONS.iter().any(|p| e.eq_ignore_ascii_case(p)))
}

fn last_activity_within(project: &Path, limit: usize) -> Option<SystemTime> {
    let mut newest = std::fs::metadata(project.join(".git/index")).and_then(|m| m.modified()).ok();
    let mut pending: Vec<PathBuf> = disk::children(project, true).into_iter().rev().collect();
    let mut seen = 0;
    while let Some(path) = pending.pop() {
        seen += 1;
        if seen > limit {
            break;
        }
        let name = file_name(&path);
        if name == ".git" || BUILD_FOLDERS.contains(&name.as_str()) {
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

fn collect_build_folders(directory: &Path, depth: usize, found: &mut Vec<PathBuf>) {
    if depth > PROJECT_MAX_DEPTH {
        return;
    }
    for child in directories(directory, true) {
        let name = file_name(&child);
        if BUILD_FOLDERS.contains(&name.as_str()) {
            found.push(child);
        } else if !name.starts_with('.') && name != "Library" {
            collect_build_folders(&child, depth + 1, found);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::user_data::scratch;
    use std::time::Duration;

    #[test]
    fn a_build_folder_on_a_drive_is_found_and_belongs_to_its_project() {
        let drive = scratch("drive-project");
        let code = drive.join("Developer");
        let modules = code.join("site/node_modules");
        std::fs::create_dir_all(&modules).expect("node_modules");
        std::fs::write(modules.join("big.bin"), vec![1u8; 40 * 1_048_576]).expect("big file");

        let items = ProjectProbe { external_roots: Some(vec![code]) }.probe();
        let _ = std::fs::remove_dir_all(&drive);
        let item = items.iter().find(|i| i.reveal.as_deref() == Some(modules.as_path())).expect("node_modules row");
        assert_eq!(item.project.as_deref().map(file_name).as_deref(), Some("site"));
        assert_eq!(item.category, Category::Projects);
    }

    #[test]
    fn without_drives_the_probe_searches_only_home() {
        let items = ProjectProbe { external_roots: Some(Vec::new()) }.probe();
        assert!(items.iter().all(|i| !i.reveal.as_ref().is_some_and(|p| p.starts_with("/Volumes/"))));
    }

    fn write(project: &Path, relative: &str, days_ago: u64) {
        let path = project.join(relative);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("folders");
        std::fs::write(&path, b"x").expect("file");
        let file = std::fs::File::options().write(true).open(&path).expect("open");
        file.set_modified(SystemTime::now() - Duration::from_secs(days_ago * 86_400)).expect("set date");
    }

    fn days_since(date: Option<SystemTime>) -> Option<u64> {
        date.map(|d| SystemTime::now().duration_since(d).unwrap_or_default().as_secs() / 86_400)
    }

    #[test]
    fn a_deep_edit_keeps_the_project_active() {
        let project = scratch("activity-deep");
        write(&project, "package.json", 200);
        write(&project, "src/components/ui/Button.tsx", 1);
        let days = days_since(ProjectProbe::last_activity(&project));
        let _ = std::fs::remove_dir_all(&project);
        assert_eq!(days, Some(1));
    }

    #[test]
    fn a_fresh_install_does_not_count_as_work() {
        let project = scratch("activity-install");
        write(&project, "src/index.ts", 120);
        write(&project, "node_modules/react/index.js", 0);
        write(&project, ".next/cache/build.json", 0);
        let days = days_since(ProjectProbe::last_activity(&project));
        let _ = std::fs::remove_dir_all(&project);
        assert_eq!(days, Some(120));
    }

    #[test]
    fn a_commit_counts_as_work() {
        let project = scratch("activity-commit");
        write(&project, "src/index.ts", 120);
        write(&project, ".git/index", 3);
        write(&project, ".git/objects/ab/cdef", 0);
        let days = days_since(ProjectProbe::last_activity(&project));
        let _ = std::fs::remove_dir_all(&project);
        assert_eq!(days, Some(3));
    }

    #[test]
    fn a_monorepo_is_one_project() {
        let root = scratch("monorepo");
        let repo = root.join("platform");
        let web = repo.join("apps/web");
        std::fs::create_dir_all(repo.join(".git")).expect(".git");
        std::fs::create_dir_all(&web).expect("web");
        let loose = root.join("loose");
        std::fs::create_dir_all(&loose).expect("loose");

        let monorepo = ProjectProbe::project_root(&web, std::slice::from_ref(&root));
        let alone = ProjectProbe::project_root(&loose, std::slice::from_ref(&root));
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(monorepo, repo);
        assert_eq!(alone, loose);
    }
}
