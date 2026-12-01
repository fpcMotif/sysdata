use super::item::StorageItem;
use super::support::Probe;

#[derive(Default)]
pub struct VirtualMachineProbe;

impl Probe for VirtualMachineProbe {
    fn probe(&self) -> Vec<StorageItem> {
        Vec::new()
    }
}

#[derive(Default)]
pub struct AppCacheProbe;

impl Probe for AppCacheProbe {
    fn probe(&self) -> Vec<StorageItem> {
        Vec::new()
    }
}

#[derive(Default)]
pub struct SoundLibraryProbe;

impl Probe for SoundLibraryProbe {
    fn probe(&self) -> Vec<StorageItem> {
        Vec::new()
    }
}

#[derive(Default)]
pub struct ChatAppProbe;

impl Probe for ChatAppProbe {
    fn probe(&self) -> Vec<StorageItem> {
        Vec::new()
    }
}
