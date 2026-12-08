use std::ffi::OsString;
use std::path::{Path, PathBuf};

use anyhow::Context;
use serde::{Deserialize, Serialize};

use crate::inventory::{Inventory, byte_string};

pub const GIGABYTE: i64 = 1_073_741_824;
pub const LOW_SPACE_CHOICES: [i64; 4] = [10 * GIGABYTE, 20 * GIGABYTE, 50 * GIGABYTE, 100 * GIGABYTE];
const SYSTEM_DATA_LABEL_MINIMUM: i64 = 100_000_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TrayContent {
    #[default]
    SystemData,
    FreeSpace,
    IconOnly,
}

impl TrayContent {
    pub const ALL: [TrayContent; 3] = [TrayContent::SystemData, TrayContent::FreeSpace, TrayContent::IconOnly];

    pub fn title(self) -> &'static str {
        match self {
            TrayContent::SystemData => "System Data size",
            TrayContent::FreeSpace => "Free space",
            TrayContent::IconOnly => "Icon only",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub requires_auth: bool,
    pub tray_content: TrayContent,
    pub warns_low_space: bool,
    pub low_space_threshold: i64,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            requires_auth: false,
            tray_content: TrayContent::SystemData,
            warns_low_space: false,
            low_space_threshold: 20 * GIGABYTE,
        }
    }
}

impl Settings {
    pub fn load(path: &Path) -> Settings {
        std::fs::read_to_string(path).ok().and_then(|json| serde_json::from_str(&json).ok()).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        write_json(path, self)
    }

    pub fn auth_required(&self, env_override: Option<OsString>) -> bool {
        self.requires_auth || env_override.is_some()
    }

    pub fn is_low_on_space(&self, free_bytes: i64) -> bool {
        self.warns_low_space && free_bytes < self.low_space_threshold
    }

    pub fn tray_title(&self, inventory: Option<&Inventory>) -> String {
        let Some(inventory) = inventory else { return String::new() };
        match self.tray_content {
            TrayContent::SystemData if inventory.total_bytes >= SYSTEM_DATA_LABEL_MINIMUM => {
                byte_string(inventory.total_bytes)
            }
            TrayContent::FreeSpace => byte_string(inventory.free_bytes),
            TrayContent::SystemData | TrayContent::IconOnly => String::new(),
        }
    }
}

pub fn support_dir() -> PathBuf {
    match std::env::var_os("SYSDATA_SUPPORT_DIR") {
        Some(dir) => PathBuf::from(dir),
        None => crate::scan::disk::home_path("Library/Application Support/SysDataMenu/rune"),
    }
}

pub(crate) fn write_json<T: Serialize>(path: &Path, value: &T) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    }
    let json = serde_json::to_string_pretty(value).context("encoding JSON")?;
    let staging = path.with_extension("json.tmp");
    std::fs::write(&staging, json).with_context(|| format!("writing {}", staging.display()))?;
    std::fs::rename(&staging, path).with_context(|| format!("replacing {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inventory(total: i64, free: i64) -> Inventory {
        Inventory {
            generated_at: String::new(),
            free_bytes: free,
            purgeable_bytes: 0,
            total_bytes: total,
            items: Vec::new(),
        }
    }

    fn scratch(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("sysdata-settings-{name}-{}", std::process::id()))
    }

    #[test]
    fn saved_settings_come_back_after_a_restart() {
        let dir = scratch("roundtrip");
        let path = dir.join("settings.json");
        let chosen = Settings {
            requires_auth: true,
            tray_content: TrayContent::FreeSpace,
            warns_low_space: true,
            low_space_threshold: 50 * GIGABYTE,
        };
        chosen.save(&path).unwrap();
        assert_eq!(Settings::load(&path), chosen);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_missing_or_broken_file_gives_the_defaults() {
        let dir = scratch("broken");
        assert_eq!(Settings::load(&dir.join("absent.json")), Settings::default());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("settings.json"), "{not json").unwrap();
        assert_eq!(Settings::load(&dir.join("settings.json")), Settings::default());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_older_file_without_new_keys_keeps_its_other_choices() {
        let settings: Settings = serde_json::from_str(r#"{"requiresAuth": true}"#).unwrap();
        assert!(settings.requires_auth);
        assert_eq!(settings.low_space_threshold, 20 * GIGABYTE);
    }

    #[test]
    fn the_environment_variable_forces_authentication_on() {
        let off = Settings::default();
        assert!(!off.auth_required(None));
        assert!(off.auth_required(Some("1".into())));
        let on = Settings { requires_auth: true, ..Settings::default() };
        assert!(on.auth_required(None));
    }

    #[test]
    fn low_space_warns_only_when_switched_on_and_under_the_threshold() {
        let mut settings = Settings { low_space_threshold: 20 * GIGABYTE, ..Settings::default() };
        assert!(!settings.is_low_on_space(GIGABYTE));
        settings.warns_low_space = true;
        assert!(settings.is_low_on_space(GIGABYTE));
        assert!(!settings.is_low_on_space(30 * GIGABYTE));
    }

    #[test]
    fn the_tray_title_follows_the_chosen_content() {
        let scanned = inventory(61_530_000_000, 48_200_000_000);
        let mut settings = Settings::default();
        assert_eq!(settings.tray_title(Some(&scanned)), "61.5 GB");
        assert_eq!(settings.tray_title(None), "");
        assert_eq!(settings.tray_title(Some(&inventory(50_000_000, 1))), "");
        settings.tray_content = TrayContent::FreeSpace;
        assert_eq!(settings.tray_title(Some(&scanned)), "48.2 GB");
        settings.tray_content = TrayContent::IconOnly;
        assert_eq!(settings.tray_title(Some(&scanned)), "");
    }
}
