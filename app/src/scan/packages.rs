use super::item::StorageItem;
use super::support::Probe;

#[derive(Default)]
pub struct PackageProbe;

impl Probe for PackageProbe {
    fn probe(&self) -> Vec<StorageItem> {
        Vec::new()
    }
}
