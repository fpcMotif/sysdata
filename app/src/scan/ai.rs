use super::item::StorageItem;
use super::support::Probe;

#[derive(Default)]
pub struct AIModelProbe;

impl Probe for AIModelProbe {
    fn probe(&self) -> Vec<StorageItem> {
        Vec::new()
    }
}
