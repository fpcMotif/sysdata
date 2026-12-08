use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::inventory::{Inventory, Item};

const KEEP_FOR_SECS: u64 = 180 * 86_400;
const MAXIMUM_SCANS: usize = 400;
const MAXIMUM_DELETIONS: usize = 1000;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanRecord {
    pub at: u64,
    pub total_bytes: i64,
    pub free_bytes: i64,
    pub sizes: BTreeMap<String, i64>,
    pub names: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Deletion {
    pub at: u64,
    pub item_id: String,
    pub name: String,
    pub bytes: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Log {
    pub scans: Vec<ScanRecord>,
    pub deletions: Vec<Deletion>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Growth {
    pub name: String,
    pub bytes: i64,
    pub since: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Returned {
    pub name: String,
    pub bytes: i64,
    pub deleted: u64,
    pub seen: u64,
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

pub fn day(at: u64) -> String {
    let stamp = humantime::format_rfc3339_seconds(UNIX_EPOCH + Duration::from_secs(at)).to_string();
    stamp[..10].to_owned()
}

impl Log {
    pub fn load(path: &Path) -> Log {
        std::fs::read_to_string(path).ok().and_then(|json| serde_json::from_str(&json).ok()).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        crate::settings::write_json(path, self)
    }

    pub fn is_empty(&self) -> bool {
        self.scans.len() < 2 && self.deletions.is_empty()
    }

    pub fn record_scan(&mut self, inventory: &Inventory, at: u64) {
        let measured = inventory.items.iter().filter_map(|i| i.size_bytes.map(|bytes| (i, bytes)));
        let (sizes, names) = measured.map(|(i, bytes)| ((i.id.clone(), bytes), (i.id.clone(), i.name.clone()))).unzip();
        self.scans.push(ScanRecord {
            at,
            total_bytes: inventory.total_bytes,
            free_bytes: inventory.free_bytes,
            sizes,
            names,
        });
        self.prune(at);
    }

    pub fn record_deletions(&mut self, items: &[&Item], at: u64) {
        self.deletions.extend(items.iter().map(|i| Deletion {
            at,
            item_id: i.id.clone(),
            name: i.name.clone(),
            bytes: i.size_bytes.unwrap_or(0),
        }));
        self.prune(at);
    }

    fn prune(&mut self, now: u64) {
        let cutoff = now.saturating_sub(KEEP_FOR_SECS);
        self.scans.retain(|s| s.at >= cutoff);
        self.deletions.retain(|d| d.at >= cutoff);
        let extra_scans = self.scans.len().saturating_sub(MAXIMUM_SCANS);
        self.scans.drain(..extra_scans);
        let extra_deletions = self.deletions.len().saturating_sub(MAXIMUM_DELETIONS);
        self.deletions.drain(..extra_deletions);
    }

    pub fn trend(&self, limit: usize) -> Vec<i64> {
        let start = self.scans.len().saturating_sub(limit);
        self.scans[start..].iter().map(|s| s.total_bytes).collect()
    }

    pub fn series(&self, id: &str, limit: usize) -> Vec<i64> {
        let known: Vec<i64> = self.scans.iter().filter_map(|s| s.sizes.get(id).copied()).collect();
        known[known.len().saturating_sub(limit)..].to_vec()
    }

    pub fn fastest_growing(&self, limit: usize) -> Vec<Growth> {
        let Some(current) = self.scans.last() else { return Vec::new() };
        let mut growth: Vec<Growth> = current
            .sizes
            .iter()
            .filter_map(|(id, &now)| {
                let first = self.scans.iter().find(|s| s.sizes.contains_key(id))?;
                let before = first.sizes[id];
                (first.at < current.at && now > before).then(|| Growth {
                    name: current.names.get(id).cloned().unwrap_or_else(|| id.clone()),
                    bytes: now - before,
                    since: first.at,
                })
            })
            .collect();
        growth.sort_by_key(|g| std::cmp::Reverse(g.bytes));
        growth.truncate(limit);
        growth
    }

    pub fn returned(&self) -> Vec<Returned> {
        let mut latest: HashMap<&str, &Deletion> = HashMap::new();
        for deletion in &self.deletions {
            let newer = latest.get(deletion.item_id.as_str()).is_none_or(|known| known.at <= deletion.at);
            if newer {
                latest.insert(&deletion.item_id, deletion);
            }
        }
        let mut found: Vec<Returned> = latest
            .into_iter()
            .filter_map(|(id, deletion)| {
                let scan = self.scans.iter().rev().find(|s| s.at > deletion.at)?;
                let bytes = *scan.sizes.get(id).filter(|&&b| b > 0)?;
                Some(Returned { name: deletion.name.clone(), bytes, deleted: deletion.at, seen: scan.at })
            })
            .collect();
        found.sort_by_key(|r| std::cmp::Reverse(r.bytes));
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Category, Safety};

    const DAY: u64 = 86_400;
    const START: u64 = 1_764_547_200;

    fn item(id: &str, bytes: i64) -> Item {
        Item {
            id: id.into(),
            category: Category::Packages,
            name: format!("{id} cache"),
            detail: String::new(),
            size_bytes: Some(bytes),
            safety: Safety::Safe,
            manual: false,
            path: None,
            last_modified: None,
            idle_days: None,
            plan: Vec::new(),
            needs_administrator: false,
            project: None,
            built_at: None,
        }
    }

    fn inventory(items: Vec<Item>) -> Inventory {
        let total_bytes = items.iter().filter_map(|i| i.size_bytes).sum();
        Inventory { generated_at: String::new(), free_bytes: 0, purgeable_bytes: 0, total_bytes, items }
    }

    fn three_scans() -> Log {
        let mut log = Log::default();
        log.record_scan(&inventory(vec![item("bun", 100), item("brew", 500)]), START);
        log.record_scan(&inventory(vec![item("bun", 300), item("brew", 400)]), START + DAY);
        log.record_scan(&inventory(vec![item("bun", 900), item("brew", 400), item("npm", 50)]), START + 2 * DAY);
        log
    }

    #[test]
    fn three_stored_scans_make_a_trend_oldest_first() {
        let log = three_scans();
        assert_eq!(log.trend(12), [600, 700, 1350]);
        assert_eq!(log.trend(2), [700, 1350]);
        assert_eq!(log.series("bun", 12), [100, 300, 900]);
    }

    #[test]
    fn the_log_survives_a_restart() {
        let dir = std::env::temp_dir().join(format!("sysdata-history-{}", std::process::id()));
        let path = dir.join("history.json");
        let log = three_scans();
        log.save(&path).unwrap();
        assert_eq!(Log::load(&path), log);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn growth_is_measured_from_the_first_scan_that_knew_the_item() {
        let growth = three_scans().fastest_growing(5);
        assert_eq!(growth, [Growth { name: "bun cache".into(), bytes: 800, since: START }]);
    }

    #[test]
    fn a_deleted_item_found_by_a_later_scan_came_back() {
        let mut log = three_scans();
        let bun = item("bun", 900);
        log.record_deletions(&[&bun], START + 2 * DAY + 60);
        assert!(log.returned().is_empty());
        log.record_scan(&inventory(vec![item("bun", 200), item("brew", 400)]), START + 3 * DAY);
        assert_eq!(
            log.returned(),
            [Returned { name: "bun cache".into(), bytes: 200, deleted: START + 2 * DAY + 60, seen: START + 3 * DAY }]
        );
    }

    #[test]
    fn old_entries_fall_off_the_log() {
        let mut log = Log::default();
        log.record_scan(&inventory(vec![item("bun", 1)]), START);
        log.record_scan(&inventory(vec![item("bun", 2)]), START + 200 * DAY);
        assert_eq!(log.trend(12), [2]);
        for n in 0..(MAXIMUM_SCANS as u64 + 5) {
            log.record_scan(&inventory(vec![item("bun", 3)]), START + 200 * DAY + n);
        }
        assert_eq!(log.scans.len(), MAXIMUM_SCANS);
    }

    #[test]
    fn the_screenshot_fixture_reads_as_a_log() {
        let log = Log::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/support/history.json"));
        assert_eq!(log.trend(12).len(), 3);
        assert_eq!(log.returned().len(), 1);
    }

    #[test]
    fn days_print_as_iso_dates() {
        assert_eq!(day(START), "2025-12-01");
    }

    #[test]
    fn under_two_scans_and_no_deletions_there_is_nothing_to_compare() {
        let mut log = Log::default();
        assert!(log.is_empty());
        log.record_scan(&inventory(vec![item("bun", 1)]), START);
        assert!(log.is_empty());
        log.record_scan(&inventory(vec![item("bun", 1)]), START + DAY);
        assert!(!log.is_empty());
    }
}
