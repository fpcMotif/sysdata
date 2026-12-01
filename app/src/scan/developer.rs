use super::item::StorageItem;
use super::support::Probe;

#[derive(Default)]
pub struct SnapshotProbe;

impl Probe for SnapshotProbe {
    fn probe(&self) -> Vec<StorageItem> {
        Vec::new()
    }
}

#[derive(Default)]
pub struct SimulatorProbe;

impl Probe for SimulatorProbe {
    fn probe(&self) -> Vec<StorageItem> {
        Vec::new()
    }
}

#[derive(Default)]
pub struct RuntimeProbe;

impl Probe for RuntimeProbe {
    fn probe(&self) -> Vec<StorageItem> {
        Vec::new()
    }
}

#[derive(Default)]
pub struct XcodeProbe;

impl Probe for XcodeProbe {
    fn probe(&self) -> Vec<StorageItem> {
        Vec::new()
    }
}
