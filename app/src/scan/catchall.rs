use std::path::PathBuf;

use super::item::StorageItem;
use super::support::Probe;

#[derive(Default)]
pub struct DeveloperToolProbe;

impl Probe for DeveloperToolProbe {
    fn probe(&self) -> Vec<StorageItem> {
        Vec::new()
    }
}

pub struct LargeFolderProbe {
    claimed: Vec<PathBuf>,
}

impl LargeFolderProbe {
    pub fn new(claimed: Vec<PathBuf>) -> Self {
        LargeFolderProbe { claimed }
    }
}

impl Probe for LargeFolderProbe {
    fn probe(&self) -> Vec<StorageItem> {
        let _ = &self.claimed;
        Vec::new()
    }
}
