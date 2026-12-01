use super::item::StorageItem;
use super::support::Probe;

#[derive(Default)]
pub struct LogProbe;

impl Probe for LogProbe {
    fn probe(&self) -> Vec<StorageItem> {
        Vec::new()
    }
}

#[derive(Default)]
pub struct TempProbe;

impl Probe for TempProbe {
    fn probe(&self) -> Vec<StorageItem> {
        Vec::new()
    }
}

#[derive(Default)]
pub struct DockerProbe;

impl Probe for DockerProbe {
    fn probe(&self) -> Vec<StorageItem> {
        Vec::new()
    }
}

#[derive(Default)]
pub struct TrashProbe;

impl Probe for TrashProbe {
    fn probe(&self) -> Vec<StorageItem> {
        Vec::new()
    }
}

#[derive(Default)]
pub struct SystemProbe;

impl Probe for SystemProbe {
    fn probe(&self) -> Vec<StorageItem> {
        Vec::new()
    }
}
