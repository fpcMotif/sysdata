use std::path::{Path, PathBuf};

use objc2::rc::Retained;
use objc2_foundation::{NSArray, NSNumber, NSString, NSURL, NSURLResourceKey};

use super::{disk, is_directory};

pub const PROJECT_FOLDER_NAMES: [&str; 5] = ["Developer", "Projects", "Projeler", "Code", "dev"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Facts {
    pub path: PathBuf,
    pub is_internal: bool,
    pub is_local: bool,
    pub is_read_only: bool,
    pub is_startup_volume: bool,
    pub holds_time_machine_backups: bool,
}

pub fn is_scannable(facts: &Facts) -> bool {
    facts.path.to_string_lossy().starts_with("/Volumes/")
        && !facts.is_startup_volume
        && !facts.is_internal
        && facts.is_local
        && !facts.is_read_only
        && !facts.holds_time_machine_backups
}

pub fn project_roots() -> Vec<PathBuf> {
    mounted().iter().filter(|f| is_scannable(f)).flat_map(|f| project_roots_on(&f.path)).collect()
}

pub fn project_roots_on(volume: &Path) -> Vec<PathBuf> {
    PROJECT_FOLDER_NAMES.iter().map(|name| volume.join(name)).filter(|p| is_directory(p)).collect()
}

fn mounted() -> Vec<Facts> {
    disk::children(Path::new("/Volumes"), false).into_iter().filter(|p| disk::is_dir(p)).map(|p| facts(&p)).collect()
}

fn facts(path: &Path) -> Facts {
    let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
    let keys: [&NSURLResourceKey; 4] = unsafe {
        [
            objc2_foundation::NSURLVolumeIsInternalKey,
            objc2_foundation::NSURLVolumeIsLocalKey,
            objc2_foundation::NSURLVolumeIsReadOnlyKey,
            objc2_foundation::NSURLVolumeIsRootFileSystemKey,
        ]
    };
    let values = url.resourceValuesForKeys_error(&NSArray::from_slice(&keys)).ok();
    let flag = |key: &NSURLResourceKey, fallback: bool| -> bool {
        values
            .as_ref()
            .and_then(|v| v.objectForKey(key))
            .and_then(|value| Retained::downcast::<NSNumber>(value).ok())
            .map_or(fallback, |n| n.boolValue())
    };
    Facts {
        path: path.to_path_buf(),
        is_internal: flag(keys[0], true),
        is_local: flag(keys[1], false),
        is_read_only: flag(keys[2], true),
        is_startup_volume: flag(keys[3], true),
        holds_time_machine_backups: disk::exists(&path.join("Backups.backupdb")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::user_data::{file_name, scratch};

    fn facts(path: &str) -> Facts {
        Facts {
            path: PathBuf::from(path),
            is_internal: false,
            is_local: true,
            is_read_only: false,
            is_startup_volume: false,
            holds_time_machine_backups: false,
        }
    }

    #[test]
    fn a_plugged_in_writable_drive_qualifies() {
        assert!(is_scannable(&facts("/Volumes/Work")));
    }

    #[test]
    fn nothing_else_does() {
        let drive = facts("/Volumes/Work");
        assert!(!is_scannable(&Facts { is_internal: true, ..drive.clone() }), "the Mac's own disks are scanned already");
        assert!(!is_scannable(&Facts { is_local: false, ..drive.clone() }), "a network share is slow and not this Mac's data");
        assert!(!is_scannable(&Facts { is_read_only: true, ..drive.clone() }), "a mounted installer cannot be cleaned");
        assert!(!is_scannable(&Facts { is_startup_volume: true, ..drive.clone() }));
        assert!(
            !is_scannable(&Facts { holds_time_machine_backups: true, ..drive }),
            "a backup disk holds hard links by the million"
        );
        assert!(!is_scannable(&facts("/System/Volumes/Data")));
    }

    #[test]
    fn only_the_folders_people_keep_code_in_are_searched() {
        let volume = scratch("drive-roots");
        for name in ["Developer", "Movies", "dev"] {
            std::fs::create_dir_all(volume.join(name)).expect("drive folder");
        }
        let names: Vec<String> = project_roots_on(&volume).iter().map(|p| file_name(p)).collect();
        let _ = std::fs::remove_dir_all(&volume);
        assert_eq!(names, ["Developer", "dev"]);
    }
}
