use super::item::StorageItem;
use super::support::Probe;

#[derive(Default)]
pub struct BackupProbe;

impl Probe for BackupProbe {
    fn probe(&self) -> Vec<StorageItem> {
        Vec::new()
    }
}

#[derive(Default)]
pub struct SharedProbe;

impl Probe for SharedProbe {
    fn probe(&self) -> Vec<StorageItem> {
        Vec::new()
    }
}

#[derive(Default)]
pub struct AndroidProbe;

impl Probe for AndroidProbe {
    fn probe(&self) -> Vec<StorageItem> {
        Vec::new()
    }
}

#[derive(Default)]
pub struct AppDataProbe;

impl Probe for AppDataProbe {
    fn probe(&self) -> Vec<StorageItem> {
        Vec::new()
    }
}

#[derive(Default)]
pub struct ProjectProbe;

impl Probe for ProjectProbe {
    fn probe(&self) -> Vec<StorageItem> {
        Vec::new()
    }
}
