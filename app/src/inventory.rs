use std::path::Path;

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
}

pub struct Section<'a> {
    pub title: &'static str,
    pub bytes: i64,
    pub items: Vec<&'a Item>,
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
                Some(Section { title: category.title(), bytes, items })
            })
            .collect()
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
    fn byte_strings_match_finder_decimal_units() {
        assert_eq!(byte_string(0), "0 bytes");
        assert_eq!(byte_string(999), "999 bytes");
        assert_eq!(byte_string(1_500), "2 KB");
        assert_eq!(byte_string(3_000_000_000), "3.0 GB");
        assert_eq!(byte_string(123_400_000_000), "123 GB");
    }
}
