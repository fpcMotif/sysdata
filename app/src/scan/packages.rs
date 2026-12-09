use std::cmp::Reverse;
use std::path::PathBuf;

use super::disk;
use super::item::{ReclaimAction, StorageItem};
use super::shell;
use super::support::{self, MEGABYTE, Probe};
use crate::model::{Category, Safety};

#[derive(Default)]
pub struct PackageProbe;

struct Cache {
    id: &'static str,
    name: &'static str,
    path: PathBuf,
    tool: Option<&'static str>,
    arguments: &'static [&'static str],
    detail: String,
    safety: Safety,
}

impl Cache {
    fn new(
        id: &'static str,
        name: &'static str,
        path: PathBuf,
        tool: Option<&'static str>,
        arguments: &'static [&'static str],
        detail: &str,
    ) -> Self {
        Cache { id, name, path, tool, arguments, detail: detail.to_owned(), safety: Safety::Safe }
    }
}

fn known_caches() -> Vec<Cache> {
    let home = disk::home_path;
    vec![
        Cache::new(
            "brew",
            "Homebrew downloads",
            home("Library/Caches/Homebrew"),
            None,
            &[],
            "Bottles and source tarballs. Homebrew downloads them again when needed.",
        ),
        Cache::new(
            "npm",
            "npm cache",
            home(".npm/_cacache"),
            Some("npm"),
            &["cache", "clean", "--force"],
            "Package tarballs and metadata.",
        ),
        Cache::new("yarn", "Yarn cache", home("Library/Caches/Yarn"), Some("yarn"), &["cache", "clean"], "Package tarballs."),
        Cache::new("pip", "pip cache", home("Library/Caches/pip"), Some("pip3"), &["cache", "purge"], "Wheels and HTTP cache."),
        Cache::new("uv", "uv cache", home(".cache/uv"), Some("uv"), &["cache", "clean"], "Python wheels and interpreters."),
        Cache::new(
            "pods",
            "CocoaPods cache",
            home("Library/Caches/CocoaPods"),
            Some("pod"),
            &["cache", "clean", "--all"],
            "Pod specs and sources.",
        ),
        Cache::new(
            "gradle",
            "Gradle caches",
            home(".gradle/caches"),
            None,
            &[],
            "Dependency jars and build cache. Re-downloaded on the next build.",
        ),
        Cache::new("cargo", "Cargo registry", home(".cargo/registry"), None, &[], "Crate sources and downloads."),
        Cache::new("swiftpm", "SwiftPM cache", home("Library/Caches/org.swift.swiftpm"), None, &[], "Package repository clones."),
        Cache::new("go", "Go build cache", home("Library/Caches/go-build"), None, &[], "Compiled Go packages."),
        Cache::new("cypress", "Cypress binaries", home("Library/Caches/Cypress"), None, &[], "Downloaded Cypress versions."),
        Cache::new(
            "playwright",
            "Playwright browsers",
            home("Library/Caches/ms-playwright"),
            None,
            &[],
            "Downloaded browser builds. Reinstalled by `npx playwright install`.",
        ),
    ]
}

fn pnpm_cache(pnpm: Option<String>) -> Option<Cache> {
    match pnpm {
        Some(pnpm) => {
            let result = shell::run(&pnpm, &["store", "path"], false, Some(shell::PROBE_TIMEOUT)).ok()?;
            if !result.succeeded() {
                return None;
            }
            Some(Cache::new(
                "pnpm",
                "pnpm store",
                PathBuf::from(result.output.trim()),
                Some("pnpm"),
                &["store", "prune"],
                "Unreferenced packages in the content-addressable store.",
            ))
        }
        None => {
            let mut cache = Cache::new(
                "pnpm",
                "pnpm store",
                default_pnpm_store()?,
                None,
                &[],
                "pnpm was not found on this Mac, so nothing appears to be using this store. If you run pnpm through a version manager, it is still in use.",
            );
            cache.safety = Safety::Review;
            Some(cache)
        }
    }
}

fn default_pnpm_store() -> Option<PathBuf> {
    ["Library/pnpm/store", ".local/share/pnpm/store", ".pnpm-store"]
        .into_iter()
        .map(disk::home_path)
        .find(|store| disk::exists(store))
}

fn running_uv_processes() -> usize {
    match shell::run("/usr/bin/pgrep", &["-x", "uv"], false, Some(shell::PROBE_TIMEOUT)) {
        Ok(result) if result.succeeded() => result.output.lines().filter(|line| !line.is_empty()).count(),
        _ => 0,
    }
}

fn cache_item(cache: Cache, running_uv: usize) -> Option<StorageItem> {
    let action = if cache.id == "uv" && running_uv > 0 {
        ReclaimAction::Manual("# Quit the programs started with uvx first, then:\nuv cache clean".to_owned())
    } else if let Some(executable) = cache.tool.and_then(shell::which) {
        ReclaimAction::Command {
            executable,
            arguments: cache.arguments.iter().map(|a| (*a).to_owned()).collect(),
        }
    } else {
        ReclaimAction::EmptyDirectories(vec![cache.path.clone()])
    };
    support::directory_item(
        StorageItem::new(
            format!("pkg-{}", cache.id),
            Category::Packages,
            cache.name,
            cache.detail,
            None,
            cache.safety,
            action,
        ),
        &cache.path,
        MEGABYTE,
    )
}

fn homebrew_item(prefix: PathBuf) -> Option<StorageItem> {
    let shown = prefix.display().to_string();
    support::directory_item(
        StorageItem::new(
            format!("pkg-homebrew-{shown}"),
            Category::Packages,
            "Homebrew installation",
            format!("{shown}: every formula and cask installed with brew. Remove what you no longer use."),
            None,
            Safety::Manual,
            ReclaimAction::Manual(
                "brew leaves            # formulae you asked for\nbrew list --cask\nbrew uninstall <formula>\nbrew uninstall --cask <name>\nbrew autoremove"
                    .to_owned(),
            ),
        ),
        &prefix,
        100 * MEGABYTE,
    )
}

impl Probe for PackageProbe {
    fn probe(&self) -> Vec<StorageItem> {
        let mut caches = known_caches();
        caches.extend(pnpm_cache(shell::which("pnpm")));

        let running_uv = running_uv_processes();
        if running_uv > 0
            && let Some(uv) = caches.iter_mut().find(|c| c.id == "uv")
        {
            uv.safety = Safety::Manual;
            let running =
                if running_uv == 1 { "1 uv process is".to_owned() } else { format!("{running_uv} uv processes are") };
            uv.detail = format!(
                "{running} running, such as tools started with uvx. They hold this cache: cleaning it would wait for them and remove the environments they run from. Quit them first."
            );
        }

        let prefixes: Vec<PathBuf> = ["/opt/homebrew", "/usr/local"]
            .into_iter()
            .map(PathBuf::from)
            .filter(|prefix| disk::exists(&prefix.join("bin/brew")))
            .collect();

        let mut items = std::thread::scope(|scope| {
            let homebrew = scope.spawn(|| support::items(prefixes, homebrew_item));
            let mut items = support::items(caches, |cache| cache_item(cache, running_uv));
            items.extend(homebrew.join().unwrap_or_default());
            items
        });
        items.sort_by_key(|item| Reverse(item.size_bytes.unwrap_or(0)));
        items
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_store_is_only_reported_when_it_exists() {
        if let Some(store) = default_pnpm_store() {
            assert!(disk::exists(&store));
            assert!(store.to_string_lossy().ends_with("store"));
        }
    }

    #[test]
    fn a_store_found_without_its_tool_goes_to_the_trash() {
        let pnpm = shell::which("pnpm");
        let installed = pnpm.is_some();
        let Some(store) = pnpm_cache(pnpm) else { return };
        if installed {
            assert_eq!(store.safety, Safety::Safe);
        } else {
            assert_eq!(store.safety, Safety::Review);
            assert!(!store.detail.contains("is not installed"));
        }
    }
}
