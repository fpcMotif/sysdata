use std::collections::BTreeMap;
use std::path::Path;
use std::time::SystemTime;

use anyhow::Context;
use serde::{Deserialize, Serialize};

pub use crate::model::{Category, Safety};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Inventory {
    pub generated_at: String,
    pub free_bytes: i64,
    pub purgeable_bytes: i64,
    pub total_bytes: i64,
    pub items: Vec<Item>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub id: String,
    pub category: Category,
    pub name: String,
    pub detail: String,
    pub size_bytes: Option<i64>,
    pub safety: Safety,
    pub manual: bool,
    pub path: Option<String>,
    pub last_modified: Option<String>,
    pub idle_days: Option<i64>,
    #[serde(default)]
    pub plan: Vec<String>,
    #[serde(default)]
    pub needs_administrator: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub built_at: Option<String>,
}

pub struct Section<'a> {
    pub title: &'static str,
    pub bytes: i64,
    pub split: Split,
    pub items: Vec<&'a Item>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Split {
    pub safe: i64,
    pub review: i64,
    pub manual: i64,
}

impl Split {
    fn of<'a>(items: impl IntoIterator<Item = &'a Item>) -> Split {
        let mut split = Split::default();
        for item in items {
            let bytes = item.size_bytes.unwrap_or(0);
            match item.safety {
                Safety::Safe => split.safe += bytes,
                Safety::Review => split.review += bytes,
                Safety::Manual => split.manual += bytes,
            }
        }
        split
    }

    pub fn total(&self) -> i64 {
        self.safe + self.review + self.manual
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Overview {
    pub split: Split,
    pub other: i64,
    pub free: i64,
    pub purgeable: i64,
}

pub struct Project<'a> {
    pub folder: String,
    pub name: String,
    pub exists: bool,
    pub idle_days: Option<i64>,
    pub built_recently: bool,
    pub items: Vec<&'a Item>,
}

impl Project<'_> {
    pub fn total_bytes(&self) -> i64 {
        self.items.iter().filter_map(|i| i.size_bytes).sum()
    }

    pub fn breakdown(&self) -> String {
        let parts: Vec<String> =
            self.items.iter().map(|i| format!("{} {}", part_name(i), byte_string(i.size_bytes.unwrap_or(0)))).collect();
        parts.join(" · ")
    }

    pub fn archivable_ids(&self) -> Vec<String> {
        self.items.iter().filter(|i| !i.manual).map(|i| i.id.clone()).collect()
    }
}

fn part_name(item: &Item) -> String {
    match item.category {
        Category::Xcode => "DerivedData".to_owned(),
        Category::Docker => item.name.split(':').next().unwrap_or(&item.name).to_owned(),
        _ => item
            .path
            .as_deref()
            .and_then(|p| Path::new(p).file_name())
            .map_or_else(|| item.name.clone(), |n| n.to_string_lossy().into_owned()),
    }
}

pub fn idle_phrase(days: i64) -> Option<String> {
    if days < 14 {
        return None;
    }
    let (months, years) = (days / 30, days / 365);
    Some(match (years, months) {
        (1, _) => "1 year idle".to_owned(),
        (y, _) if y > 1 => format!("{y} years idle"),
        (_, 1) => "1 month idle".to_owned(),
        (_, m) if m > 1 => format!("{m} months idle"),
        _ => format!("{days} days idle"),
    })
}

impl Inventory {
    pub fn parse(json: &str) -> anyhow::Result<Self> {
        serde_json::from_str(json).context("inventory JSON does not match SysDataMenu --json")
    }

    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let json = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        Self::parse(&json)
    }

    pub fn safe_bytes(&self) -> i64 {
        self.items.iter().filter(|i| i.safety == Safety::Safe).filter_map(|i| i.size_bytes).sum()
    }

    pub fn sections(&self) -> Vec<Section<'_>> {
        Category::ALL
            .iter()
            .filter_map(|&category| {
                let mut items: Vec<&Item> = self.items.iter().filter(|i| i.category == category).collect();
                if items.is_empty() {
                    return None;
                }
                items.sort_by_key(|i| std::cmp::Reverse(i.size_bytes.unwrap_or(0)));
                let bytes = items.iter().filter_map(|i| i.size_bytes).sum();
                let split = Split::of(items.iter().copied());
                Some(Section { title: category.title(), bytes, split, items })
            })
            .collect()
    }

    pub fn overview(&self, capacity: i64) -> Overview {
        let split = Split::of(&self.items);
        Overview {
            split,
            other: (capacity - self.free_bytes - split.total()).max(0),
            free: self.free_bytes,
            purgeable: self.purgeable_bytes,
        }
    }

    pub fn safe_ids(&self) -> Vec<String> {
        self.items.iter().filter(|i| i.safety == Safety::Safe && !i.manual).map(|i| i.id.clone()).collect()
    }

    pub fn projects(&self, built_since: SystemTime, exists: impl Fn(&Path) -> bool) -> Vec<Project<'_>> {
        let mut grouped: BTreeMap<&str, Vec<&Item>> = BTreeMap::new();
        for item in &self.items {
            if let Some(folder) = item.project.as_deref() {
                grouped.entry(folder).or_default().push(item);
            }
        }
        let mut projects: Vec<Project<'_>> = grouped
            .into_iter()
            .map(|(folder, mut items)| {
                items.sort_by_key(|i| std::cmp::Reverse(i.size_bytes.unwrap_or(0)));
                let path = Path::new(folder);
                Project {
                    folder: folder.to_owned(),
                    name: path.file_name().map_or_else(|| folder.to_owned(), |n| n.to_string_lossy().into_owned()),
                    exists: exists(path),
                    idle_days: items.iter().filter_map(|i| i.idle_days).min(),
                    built_recently: items
                        .iter()
                        .filter_map(|i| i.built_at.as_deref())
                        .any(|at| humantime::parse_rfc3339(at).is_ok_and(|built| built > built_since)),
                    items,
                }
            })
            .collect();
        projects.sort_by_key(|p| std::cmp::Reverse(p.total_bytes()));
        projects
    }
}

pub fn byte_string(bytes: i64) -> String {
    const UNITS: [&str; 5] = ["bytes", "KB", "MB", "GB", "TB"];
    let mut value = bytes.max(0) as f64;
    let mut unit = 0;
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    match unit {
        0 => format!("{} bytes", bytes.max(0)),
        1 => format!("{value:.0} {}", UNITS[unit]),
        _ if value >= 100.0 => format!("{value:.0} {}", UNITS[unit]),
        _ => format!("{value:.1} {}", UNITS[unit]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RECORD: &str = r#"{
        "freeBytes": 50000000000, "generatedAt": "2026-12-01T00:00:00Z", "purgeableBytes": 2000000000,
        "totalBytes": 3500000000,
        "items": [
            {"category": "xcode", "detail": "Build products", "id": "xcode-derived", "idleDays": 3,
             "lastModified": "2026-11-28T00:00:00Z", "manual": false, "name": "DerivedData",
             "path": "/Users/x/Library/Developer/Xcode/DerivedData", "safety": "safe", "sizeBytes": 3000000000},
            {"category": "trash", "detail": "", "id": "trash", "manual": false, "name": "Trash",
             "safety": "review", "sizeBytes": 500000000},
            {"category": "snapshots", "detail": "", "id": "tm", "manual": true, "name": "Local snapshots",
             "safety": "manual"}
        ]
    }"#;

    #[test]
    fn reads_the_swift_scanner_record() {
        let inventory = Inventory::parse(RECORD).unwrap();
        assert_eq!(inventory.items.len(), 3);
        assert_eq!(inventory.items[2].safety, Safety::Manual);
        assert_eq!(inventory.items[2].size_bytes, None);
        assert_eq!(inventory.safe_bytes(), 3_000_000_000);
    }

    #[test]
    fn sections_follow_the_swift_category_order() {
        let inventory = Inventory::parse(RECORD).unwrap();
        let titles: Vec<_> = inventory.sections().iter().map(|s| s.title).collect();
        assert_eq!(titles, ["Time Machine snapshots", "Xcode", "Trash"]);
    }

    #[test]
    fn the_overview_splits_the_disk_by_safety_and_leaves_the_rest_as_other() {
        let inventory = Inventory::parse(RECORD).unwrap();
        let overview = inventory.overview(100_000_000_000);
        assert_eq!(overview.split, Split { safe: 3_000_000_000, review: 500_000_000, manual: 0 });
        assert_eq!(overview.free, 50_000_000_000);
        assert_eq!(overview.purgeable, 2_000_000_000);
        assert_eq!(overview.other, 46_500_000_000);
        assert_eq!(inventory.overview(0).other, 0);
        assert_eq!(inventory.safe_ids(), ["xcode-derived"]);
    }

    #[test]
    fn each_section_carries_its_atlas_split() {
        let inventory = Inventory::parse(RECORD).unwrap();
        let splits: Vec<Split> = inventory.sections().iter().map(|s| s.split).collect();
        assert_eq!(
            splits,
            [
                Split::default(),
                Split { safe: 3_000_000_000, review: 0, manual: 0 },
                Split { safe: 0, review: 500_000_000, manual: 0 },
            ]
        );
    }

    const PROJECTS: &str = r#"{
        "freeBytes": 0, "generatedAt": "2026-12-01T00:00:00Z", "purgeableBytes": 0, "totalBytes": 0,
        "items": [
            {"category": "projects", "detail": "", "id": "web-nm", "manual": false, "name": "node_modules",
             "path": "/code/web/node_modules", "project": "/code/web", "safety": "safe", "sizeBytes": 4100000000,
             "idleDays": 70, "builtAt": "2026-11-30T00:00:00Z"},
            {"category": "xcode", "detail": "", "id": "web-dd", "manual": false, "name": "DerivedData: web",
             "project": "/code/web", "safety": "safe", "sizeBytes": 2300000000, "idleDays": 90},
            {"category": "projects", "detail": "", "id": "old-target", "manual": false, "name": "target",
             "path": "/code/old/target", "project": "/code/old", "safety": "safe", "sizeBytes": 900000000,
             "idleDays": 400, "builtAt": "2025-01-01T00:00:00Z"},
            {"category": "trash", "detail": "", "id": "trash", "manual": false, "name": "Trash",
             "safety": "review", "sizeBytes": 500000000}
        ]
    }"#;

    #[test]
    fn projects_group_their_build_folders_largest_first() {
        let inventory = Inventory::parse(PROJECTS).unwrap();
        let week_ago = humantime::parse_rfc3339("2026-11-24T00:00:00Z").unwrap();
        let projects = inventory.projects(week_ago, |p| p == Path::new("/code/web"));
        let names: Vec<&str> = projects.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["web", "old"]);
        let web = &projects[0];
        assert_eq!(web.total_bytes(), 6_400_000_000);
        assert_eq!(web.breakdown(), "node_modules 4.1 GB · DerivedData 2.3 GB");
        assert_eq!(web.idle_days, Some(70));
        assert!(web.exists && web.built_recently);
        assert_eq!(web.archivable_ids(), ["web-nm", "web-dd"]);
        assert!(!projects[1].exists && !projects[1].built_recently);
    }

    #[test]
    fn idle_phrases_match_the_swift_wording() {
        assert_eq!(idle_phrase(13), None);
        assert_eq!(idle_phrase(20).as_deref(), Some("20 days idle"));
        assert_eq!(idle_phrase(45).as_deref(), Some("1 month idle"));
        assert_eq!(idle_phrase(70).as_deref(), Some("2 months idle"));
        assert_eq!(idle_phrase(400).as_deref(), Some("1 year idle"));
        assert_eq!(idle_phrase(800).as_deref(), Some("2 years idle"));
    }

    #[test]
    fn byte_strings_match_finder_decimal_units() {
        assert_eq!(byte_string(0), "0 bytes");
        assert_eq!(byte_string(999), "999 bytes");
        assert_eq!(byte_string(1_500), "2 KB");
        assert_eq!(byte_string(3_000_000_000), "3.0 GB");
        assert_eq!(byte_string(123_400_000_000), "123 GB");
    }
}
