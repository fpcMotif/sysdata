use super::item::StorageItem;
use super::support::Probe;

#[derive(Default)]
pub struct JetBrainsProbe;

impl Probe for JetBrainsProbe {
    fn probe(&self) -> Vec<StorageItem> {
        Vec::new()
    }
}

#[derive(Default)]
pub struct UnityProbe;

impl Probe for UnityProbe {
    fn probe(&self) -> Vec<StorageItem> {
        Vec::new()
    }
}
