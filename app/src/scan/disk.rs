use std::collections::{HashMap, HashSet};
use std::fs::Metadata;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, mpsc};
use std::time::{Duration, SystemTime};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Measurement {
    pub bytes: i64,
    pub last_modified: Option<SystemTime>,
    pub stalled: bool,
}

impl Measurement {
    fn add(&mut self, other: Measurement) {
        self.bytes += other.bytes;
        if other.last_modified > self.last_modified {
            self.last_modified = other.last_modified;
        }
    }
}

#[derive(Default)]
pub struct WalkProgress(AtomicUsize);

impl WalkProgress {
    pub fn advance(&self) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }

    pub fn count(&self) -> usize {
        self.0.load(Ordering::Relaxed)
    }
}

#[derive(Default)]
struct HardLinks(HashSet<(u64, u64)>);

impl HardLinks {
    fn is_first_sighting(&mut self, meta: &Metadata) -> bool {
        meta.nlink() <= 1 || self.0.insert((meta.dev(), meta.ino()))
    }
}

struct WalkSlots {
    free: Mutex<usize>,
    freed: Condvar,
}

impl WalkSlots {
    fn shared() -> &'static WalkSlots {
        static SLOTS: OnceLock<WalkSlots> = OnceLock::new();
        SLOTS.get_or_init(|| WalkSlots {
            free: Mutex::new(std::thread::available_parallelism().map_or(4, |n| n.get())),
            freed: Condvar::new(),
        })
    }

    fn acquire(&self) {
        let mut free = self.free.lock().unwrap_or_else(|e| e.into_inner());
        while *free == 0 {
            free = self.freed.wait(free).unwrap_or_else(|e| e.into_inner());
        }
        *free -= 1;
    }

    fn release(&self) {
        *self.free.lock().unwrap_or_else(|e| e.into_inner()) += 1;
        self.freed.notify_one();
    }
}

pub const STALL_LIMIT: Duration = Duration::from_secs(30);
const CHECK_EVERY: Duration = Duration::from_secs(2);

pub fn watched<T, F>(walk: F) -> Option<T>
where
    T: Send + 'static,
    F: FnOnce(&WalkProgress) -> T + Send + 'static,
{
    watched_with(STALL_LIMIT, CHECK_EVERY, walk)
}

pub fn watched_with<T, F>(stall_limit: Duration, check_every: Duration, walk: F) -> Option<T>
where
    T: Send + 'static,
    F: FnOnce(&WalkProgress) -> T + Send + 'static,
{
    let slots = WalkSlots::shared();
    slots.acquire();
    let released = Arc::new(AtomicBool::new(false));
    let release = {
        let released = released.clone();
        move || {
            if !released.swap(true, Ordering::AcqRel) {
                slots.release();
            }
        }
    };
    let progress = Arc::new(WalkProgress::default());
    let (tx, rx) = mpsc::channel();
    {
        let progress = progress.clone();
        let release = release.clone();
        std::thread::spawn(move || {
            let value = walk(&progress);
            release();
            let _ = tx.send(value);
        });
    }
    let mut last_count = usize::MAX;
    let mut quiet = Duration::ZERO;
    loop {
        match rx.recv_timeout(check_every) {
            Ok(value) => return Some(value),
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                release();
                return None;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let count = progress.count();
                if count == last_count {
                    quiet += check_every;
                } else {
                    last_count = count;
                    quiet = Duration::ZERO;
                }
                if quiet >= stall_limit {
                    release();
                    return None;
                }
            }
        }
    }
}

pub fn measure(path: &Path, cutoff: Option<SystemTime>) -> Measurement {
    let path = path.to_path_buf();
    watched(move |progress| measure_sync(&path, cutoff, Some(progress)))
        .unwrap_or(Measurement { bytes: 0, last_modified: None, stalled: true })
}

pub fn allocated(path: &Path, cutoff: Option<SystemTime>) -> i64 {
    measure(path, cutoff).bytes
}

pub fn allocated_sync(path: &Path, cutoff: Option<SystemTime>) -> i64 {
    measure_sync(path, cutoff, None).bytes
}

pub fn measure_sync(path: &Path, cutoff: Option<SystemTime>, progress: Option<&WalkProgress>) -> Measurement {
    let Ok(meta) = std::fs::metadata(path) else { return Measurement::default() };
    let mut links = HardLinks::default();
    if !meta.is_dir() {
        return file_measurement(&meta, cutoff, &mut links);
    }
    let root_device = meta.dev();
    let mut total = Measurement::default();
    let mut pending = vec![path.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            if let Some(progress) = progress {
                progress.advance();
            }
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() {
                if meta.dev() == root_device {
                    pending.push(entry.path());
                }
            } else {
                total.add(file_measurement(&meta, cutoff, &mut links));
            }
        }
    }
    total
}

fn file_measurement(meta: &Metadata, cutoff: Option<SystemTime>, links: &mut HardLinks) -> Measurement {
    if !meta.is_file() {
        return Measurement::default();
    }
    let modified = meta.modified().ok();
    if let (Some(cutoff), Some(modified)) = (cutoff, modified)
        && modified > cutoff
    {
        return Measurement::default();
    }
    if !links.is_first_sighting(meta) {
        return Measurement::default();
    }
    Measurement { bytes: allocated_bytes(meta), last_modified: modified, stalled: false }
}

fn allocated_bytes(meta: &Metadata) -> i64 {
    (meta.blocks() * 512) as i64
}

pub fn directory_sizes(
    root: &Path,
    max_depth: usize,
    skipping: &HashSet<PathBuf>,
    progress: Option<&WalkProgress>,
) -> HashMap<PathBuf, i64> {
    let root = real_path(root);
    let skipped: HashSet<PathBuf> = skipping.iter().map(|p| real_path(p)).collect();
    let root_device = std::fs::metadata(&root).ok().map(|m| m.dev());
    let mut sizes: HashMap<PathBuf, i64> = HashMap::new();
    let mut links = HardLinks::default();
    let mut pending = vec![root.clone()];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            if let Some(progress) = progress {
                progress.advance();
            }
            let Ok(meta) = entry.metadata() else { continue };
            let path = entry.path();
            if meta.is_dir() {
                let other_volume = root_device.is_some_and(|device| device != meta.dev());
                if !other_volume && !skipped.contains(&path) {
                    pending.push(path);
                }
                continue;
            }
            if !meta.is_file() {
                continue;
            }
            let size = allocated_bytes(&meta);
            if size <= 0 || !links.is_first_sighting(&meta) {
                continue;
            }
            let Ok(relative) = path.strip_prefix(&root) else { continue };
            let mut directory = root.clone();
            *sizes.entry(directory.clone()).or_default() += size;
            let components: Vec<_> = relative.components().collect();
            let parents = components.len().saturating_sub(1);
            for component in components.into_iter().take(parents.min(max_depth)) {
                directory.push(component);
                *sizes.entry(directory.clone()).or_default() += size;
            }
        }
    }
    sizes
}

pub fn shallow_last_modified(path: &Path) -> Option<SystemTime> {
    let mut newest = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    for child in children(path, true) {
        let modified = std::fs::symlink_metadata(&child).and_then(|m| m.modified()).ok();
        if modified > newest {
            newest = modified;
        }
    }
    newest
}

pub fn is_on_boot_volume(path: &Path) -> bool {
    let Ok(device) = std::fs::metadata(path).map(|m| m.dev()) else { return true };
    let boot: Vec<u64> = ["/", "/System/Volumes/Data"]
        .iter()
        .filter_map(|p| std::fs::metadata(p).ok().map(|m| m.dev()))
        .collect();
    boot.is_empty() || boot.contains(&device)
}

pub fn real_path(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

pub fn largest_children(path: &Path, limit: usize) -> Vec<(PathBuf, i64)> {
    let mut sized: Vec<(PathBuf, i64)> = children(path, true)
        .into_iter()
        .map(|child| {
            let bytes = allocated_sync(&child, None);
            (child, bytes)
        })
        .filter(|(_, bytes)| *bytes > 0)
        .collect();
    sized.sort_by_key(|(_, bytes)| std::cmp::Reverse(*bytes));
    sized.truncate(limit);
    sized
}

pub fn home() -> &'static Path {
    static HOME: OnceLock<PathBuf> = OnceLock::new();
    HOME.get_or_init(|| std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/")))
}

pub fn home_path(relative: &str) -> PathBuf {
    home().join(relative)
}

pub fn exists(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

pub fn is_dir(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_dir())
}

pub fn children(path: &Path, include_hidden: bool) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(path) else { return Vec::new() };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .filter(|e| include_hidden || !e.file_name().to_string_lossy().starts_with('.'))
        .map(|e| e.path())
        .collect();
    paths.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
    paths
}

pub fn abbreviated(path: &Path) -> String {
    match path.strip_prefix(home()) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

pub fn free_space() -> i64 {
    volume::capacities().map_or(0, |c| c.available)
}

pub fn purgeable_space() -> i64 {
    volume::capacities().map_or(0, |c| (c.important - c.available).max(0))
}

pub fn capacity() -> i64 {
    volume::capacities().map_or(0, |c| c.total)
}

mod volume {
    use objc2::rc::Retained;
    use objc2_foundation::{NSArray, NSNumber, NSString, NSURL, NSURLResourceKey};

    pub struct Capacities {
        pub total: i64,
        pub available: i64,
        pub important: i64,
    }

    pub fn capacities() -> Option<Capacities> {
        let url = NSURL::fileURLWithPath(&NSString::from_str("/"));
        let keys: [&NSURLResourceKey; 3] = unsafe {
            [
                objc2_foundation::NSURLVolumeTotalCapacityKey,
                objc2_foundation::NSURLVolumeAvailableCapacityKey,
                objc2_foundation::NSURLVolumeAvailableCapacityForImportantUsageKey,
            ]
        };
        let values = url.resourceValuesForKeys_error(&NSArray::from_slice(&keys)).ok()?;
        let number = |key: &NSURLResourceKey| -> i64 {
            values
                .objectForKey(key)
                .and_then(|value| Retained::downcast::<NSNumber>(value).ok())
                .map_or(0, |n| n.longLongValue())
        };
        Some(Capacities { total: number(keys[0]), available: number(keys[1]), important: number(keys[2]) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sysdata-disk-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(path: &Path, bytes: usize) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::File::create(path).unwrap().write_all(&vec![7u8; bytes]).unwrap();
    }

    #[test]
    fn hard_links_count_once() {
        let dir = scratch("links");
        write(&dir.join("a"), 64 * 1024);
        std::fs::hard_link(dir.join("a"), dir.join("b")).unwrap();
        let single = allocated_sync(&dir.join("a"), None);
        assert!(single >= 64 * 1024);
        assert_eq!(allocated_sync(&dir, None), single);
    }

    #[test]
    fn symlinks_are_not_followed() {
        let dir = scratch("symlinks");
        let target = scratch("symlinks-target");
        write(&target.join("big"), 256 * 1024);
        std::os::unix::fs::symlink(&target, dir.join("link")).unwrap();
        assert_eq!(allocated_sync(&dir, None), 0);
    }

    #[test]
    fn cutoff_skips_newer_files_and_their_dates() {
        let dir = scratch("cutoff");
        write(&dir.join("new"), 8 * 1024);
        let before = SystemTime::now() - Duration::from_secs(3600);
        assert_eq!(measure_sync(&dir, Some(before), None), Measurement::default());
        assert!(measure_sync(&dir, None, None).last_modified.is_some());
    }

    #[test]
    fn directory_sizes_roll_up_to_max_depth() {
        let dir = real_path(&scratch("rollup"));
        write(&dir.join("a/b/c/file"), 32 * 1024);
        let sizes = directory_sizes(&dir, 2, &HashSet::new(), None);
        let file = sizes[&dir];
        assert!(file >= 32 * 1024);
        assert_eq!(sizes[&dir.join("a")], file);
        assert_eq!(sizes[&dir.join("a/b")], file);
        assert!(!sizes.contains_key(&dir.join("a/b/c")));
    }

    #[test]
    fn directory_sizes_skip_named_folders() {
        let dir = real_path(&scratch("skip"));
        write(&dir.join("keep/file"), 16 * 1024);
        write(&dir.join("skip/file"), 16 * 1024);
        let skipping: HashSet<PathBuf> = [dir.join("skip")].into();
        let sizes = directory_sizes(&dir, 1, &skipping, None);
        assert_eq!(sizes[&dir], sizes[&dir.join("keep")]);
        assert!(!sizes.contains_key(&dir.join("skip")));
    }

    #[test]
    fn a_silent_walk_is_given_up() {
        let result = watched_with(Duration::from_millis(100), Duration::from_millis(50), |_| {
            std::thread::sleep(Duration::from_secs(5));
        });
        assert!(result.is_none());
    }

    #[test]
    fn startup_volume_reports_space() {
        assert!(capacity() > 0);
        assert!(free_space() > 0);
    }
}
