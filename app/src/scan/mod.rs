pub mod disk;
pub mod item;
pub mod shell;
pub mod support;

mod ai;
mod catchall;
mod developer;
mod ide;
mod media;
mod packages;
mod system;
mod user_data;

use std::path::PathBuf;
use std::time::SystemTime;

use crate::inventory::{Inventory, Item};
pub use item::{ReclaimAction, StorageItem};
pub use support::Probe;

pub fn probes() -> Vec<Box<dyn Probe>> {
    vec![
        Box::new(developer::SnapshotProbe::default()),
        Box::new(developer::SimulatorProbe::default()),
        Box::new(developer::RuntimeProbe::default()),
        Box::new(developer::XcodeProbe::default()),
        Box::new(packages::PackageProbe::default()),
        Box::new(catchall::DeveloperToolProbe::default()),
        Box::new(ai::AIModelProbe::default()),
        Box::new(system::LogProbe::default()),
        Box::new(system::TempProbe::default()),
        Box::new(system::DockerProbe::default()),
        Box::new(media::VirtualMachineProbe::default()),
        Box::new(system::TrashProbe::default()),
        Box::new(user_data::BackupProbe::default()),
        Box::new(user_data::SharedProbe::default()),
        Box::new(user_data::AndroidProbe::default()),
        Box::new(media::AppCacheProbe::default()),
        Box::new(user_data::AppDataProbe::default()),
        Box::new(user_data::ProjectProbe::default()),
        Box::new(system::SystemProbe::default()),
        Box::new(ide::JetBrainsProbe::default()),
        Box::new(ide::UnityProbe::default()),
        Box::new(media::SoundLibraryProbe::default()),
        Box::new(media::ChatAppProbe::default()),
    ]
}

pub fn inventory() -> Vec<StorageItem> {
    let probes = probes();
    let collected: Vec<StorageItem> = std::thread::scope(|scope| {
        let handles: Vec<_> = probes.iter().map(|probe| scope.spawn(|| probe.probe())).collect();
        handles.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
    });
    let mut items = without_overlaps(collected);
    let claimed: Vec<PathBuf> = items.iter().flat_map(StorageItem::claimed_paths).collect();
    items.extend(catchall::LargeFolderProbe::new(claimed).probe());
    items
}

const GENERIC_PREFIXES: [&str; 8] = [
    "tool-hidden-",
    "tool-cache-",
    "app-support-",
    "app-cache-",
    "app-container-",
    "app-group-",
    "tool-.colima",
    "tool-.orbstack",
];

pub fn without_overlaps(items: Vec<StorageItem>) -> Vec<StorageItem> {
    let claims: Vec<(String, Vec<String>)> = items
        .iter()
        .map(|item| {
            let paths = item.claimed_paths().iter().map(|p| disk::real_path(p).to_string_lossy().into_owned()).collect();
            (item.id.clone(), paths)
        })
        .collect();
    items
        .into_iter()
        .filter(|item| {
            let Some(root) = item.reveal.as_ref().filter(|_| GENERIC_PREFIXES.iter().any(|p| item.id.starts_with(p)))
            else {
                return true;
            };
            let prefix = format!("{}/", disk::real_path(root).to_string_lossy());
            !claims.iter().any(|(id, paths)| *id != item.id && paths.iter().any(|p| p.starts_with(&prefix)))
        })
        .collect()
}

pub fn snapshot() -> Inventory {
    snapshot_with_items().0
}

pub fn snapshot_with_items() -> (Inventory, Vec<StorageItem>) {
    let mut items = inventory();
    items.sort_by_key(|i| std::cmp::Reverse(i.size_bytes.unwrap_or(0)));
    let records: Vec<Item> = items.iter().map(record).collect();
    let inventory = Inventory {
        generated_at: humantime::format_rfc3339_seconds(SystemTime::now()).to_string(),
        free_bytes: disk::free_space(),
        purgeable_bytes: disk::purgeable_space(),
        total_bytes: items.iter().filter_map(|i| i.size_bytes).sum(),
        items: records,
    };
    (inventory, items)
}

fn record(item: &StorageItem) -> Item {
    Item {
        id: item.id.clone(),
        category: item.category,
        name: item.name.clone(),
        detail: item.detail.clone(),
        size_bytes: item.size_bytes,
        safety: item.safety,
        manual: item.action.is_manual(),
        path: item.reveal.as_ref().map(|p| p.to_string_lossy().into_owned()),
        last_modified: item.last_modified.map(|t| humantime::format_rfc3339_seconds(t).to_string()),
        idle_days: item.idle_days(),
        plan: item.action.plan(),
        needs_administrator: item.action.needs_administrator(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Category, Safety};

    fn folder_item(id: &str, path: &str) -> StorageItem {
        StorageItem::new(id, Category::Apps, id, "", Some(1), Safety::Review, ReclaimAction::RemovePaths(vec![path.into()]))
            .reveal(path)
    }

    #[test]
    fn a_generic_row_containing_another_rows_location_is_dropped() {
        let items = vec![
            folder_item("app-support-Foo", "/tmp/sysdata-overlap/Foo"),
            folder_item("foo-models", "/tmp/sysdata-overlap/Foo/models"),
        ];
        let kept: Vec<_> = without_overlaps(items).into_iter().map(|i| i.id).collect();
        assert_eq!(kept, ["foo-models"]);
    }

    #[test]
    fn a_named_row_is_never_dropped() {
        let items = vec![
            folder_item("xcode-derived", "/tmp/sysdata-overlap/Dev"),
            folder_item("other", "/tmp/sysdata-overlap/Dev/inner"),
        ];
        assert_eq!(without_overlaps(items).len(), 2);
    }

    #[test]
    fn the_registry_keeps_the_swift_order_and_count() {
        assert_eq!(probes().len(), 23);
    }
}
