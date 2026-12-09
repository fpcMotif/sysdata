mod view;

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rune::{App, AppHandle, AppSpec, Key, KeyEvent, Tray, TrayEvent, TrayIcon, TrayItem, TraySpec, Tx};

use sysdata_menu::history::{self, Log};
use sysdata_menu::inventory::{Inventory, Item};
use sysdata_menu::reclaim::{auth, batch};
use sysdata_menu::scan::disk;
use sysdata_menu::scan::item::StorageItem;
use sysdata_menu::settings::{self, Settings};

pub enum Scan {
    Scanning,
    Ready(Inventory),
    Failed(String),
}

pub enum Deletion {
    Idle,
    Confirming,
    Running,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Items,
    Projects,
    History,
    Settings,
}

impl Tab {
    pub const ALL: [Tab; 4] = [Tab::Items, Tab::Projects, Tab::History, Tab::Settings];

    pub fn title(self) -> &'static str {
        match self {
            Tab::Items => "Items",
            Tab::Projects => "Projects",
            Tab::History => "History",
            Tab::Settings => "Settings",
        }
    }
}

pub struct State {
    pub scan: Scan,
    pub actions: HashMap<String, StorageItem>,
    pub selected: BTreeSet<String>,
    pub deletion: Deletion,
    pub notice: Option<String>,
    pub error: Option<String>,
    pub handle: Option<AppHandle<State>>,
    pub tab: Tab,
    pub settings: Settings,
    pub history: Log,
    pub capacity: i64,
    pub auth_available: bool,
    support: PathBuf,
    tray: Option<Arc<Tray>>,
}

fn init() -> State {
    let mut state = new_state(&settings::support_dir());
    state.capacity = disk::capacity();
    state.auth_available = auth::is_available();
    state
}

fn new_state(support: &Path) -> State {
    let scan = match std::env::var_os("SYSDATA_INVENTORY") {
        Some(path) => match Inventory::load(&PathBuf::from(path)) {
            Ok(inventory) => Scan::Ready(inventory),
            Err(err) => Scan::Failed(format!("{err:#}")),
        },
        None => Scan::Scanning,
    };
    State {
        scan,
        actions: HashMap::new(),
        selected: BTreeSet::new(),
        deletion: Deletion::Idle,
        notice: None,
        error: None,
        handle: None,
        tab: Tab::Items,
        settings: Settings::load(&support.join("settings.json")),
        history: Log::load(&support.join("history.json")),
        capacity: 0,
        auth_available: false,
        support: support.to_owned(),
        tray: None,
    }
}

fn start_scan(app: AppHandle<State>) {
    app.update(|s, _| {
        s.scan = Scan::Scanning;
        s.selected.clear();
        s.deletion = Deletion::Idle;
        s.refresh_tray();
    });
    std::thread::spawn(move || {
        let (inventory, items) = sysdata_menu::scan::snapshot_with_items();
        let capacity = disk::capacity();
        app.update(move |s, _| s.scanned(inventory, items, capacity, history::now()));
    });
}

impl State {
    pub fn inventory(&self) -> Option<&Inventory> {
        match &self.scan {
            Scan::Ready(inventory) => Some(inventory),
            _ => None,
        }
    }

    pub fn selected_items(&self) -> Vec<&Item> {
        match &self.scan {
            Scan::Ready(inventory) => inventory.items.iter().filter(|i| self.selected.contains(&i.id)).collect(),
            _ => Vec::new(),
        }
    }

    fn scanned(&mut self, inventory: Inventory, items: Vec<StorageItem>, capacity: i64, at: u64) {
        self.history.record_scan(&inventory, at);
        self.save_history();
        self.actions = items.into_iter().map(|i| (i.id.clone(), i)).collect();
        self.capacity = capacity;
        self.scan = Scan::Ready(inventory);
        self.refresh_tray();
    }

    fn save_history(&mut self) {
        if let Err(err) = self.history.save(&self.support.join("history.json")) {
            self.error = Some(format!("History was not saved: {err:#}"));
        }
    }

    pub fn forget_history(&mut self) {
        self.history = Log::default();
        let path = self.support.join("history.json");
        if let Err(err) = std::fs::remove_file(&path)
            && err.kind() != std::io::ErrorKind::NotFound
        {
            self.error = Some(format!("{}: {err}", path.display()));
        }
    }

    pub fn change_settings(&mut self, change: impl FnOnce(&mut Settings)) {
        change(&mut self.settings);
        if let Err(err) = self.settings.save(&self.support.join("settings.json")) {
            self.error = Some(format!("Settings were not saved: {err:#}"));
        }
        self.refresh_tray();
    }

    fn refresh_tray(&self) {
        if let Some(tray) = &self.tray {
            tray.set_title(self.settings.tray_title(self.inventory()));
        }
    }

    pub fn show(&mut self, tab: Tab) {
        self.tab = tab;
    }

    pub fn toggle_safe(&mut self) {
        if !matches!(self.deletion, Deletion::Idle) {
            return;
        }
        let safe: BTreeSet<String> = self.inventory().map(|i| i.safe_ids()).unwrap_or_default().into_iter().collect();
        if !safe.is_empty() && safe.is_subset(&self.selected) {
            self.selected.retain(|id| !safe.contains(id));
        } else {
            self.selected.extend(safe);
        }
    }

    pub fn all_safe_selected(&self) -> bool {
        let safe = self.inventory().map(|i| i.safe_ids()).unwrap_or_default();
        !safe.is_empty() && safe.iter().all(|id| self.selected.contains(id))
    }

    pub fn review_selection(&mut self, ids: Vec<String>) {
        if !matches!(self.deletion, Deletion::Idle) {
            return;
        }
        self.selected = ids.into_iter().collect();
        self.confirm();
    }

    pub fn toggle(&mut self, id: &str) {
        if !matches!(self.deletion, Deletion::Idle) {
            return;
        }
        if !self.selected.remove(id) {
            self.selected.insert(id.to_owned());
        }
    }

    pub fn confirm(&mut self) {
        if !self.selected.is_empty() {
            self.deletion = Deletion::Confirming;
        }
    }

    pub fn cancel(&mut self) {
        self.deletion = Deletion::Idle;
    }

    fn take_batch(&mut self) -> Vec<StorageItem> {
        let mut missing = Vec::new();
        let mut runnable = Vec::new();
        for item in self.selected_items() {
            match self.actions.get(&item.id) {
                Some(action) => runnable.push(action.clone()),
                None => missing.push(format!("{}: scan again before deleting it.", item.name)),
            }
        }
        self.notice = None;
        self.error = (!missing.is_empty()).then(|| missing.join("\n"));
        runnable
    }

    pub fn delete(&mut self) {
        let batch = self.take_batch();
        let Some(handle) = self.handle.clone() else { return };
        if batch.is_empty() {
            self.deletion = Deletion::Idle;
            return;
        }
        self.deletion = Deletion::Running;
        let reason = format!("delete {} items", batch.len());
        let required = self.settings.auth_required(std::env::var_os("SYSDATA_REQUIRE_AUTH"));
        std::thread::spawn(move || {
            let outcome = if auth::authorize(required, auth::is_available(), &reason, auth::ask_system) {
                batch::run(&batch, false, batch::Settings::default())
            } else {
                batch::Outcome {
                    stopped_with: Some(batch.iter().map(|i| i.id.clone()).collect()),
                    notice: Some("Not authorized. Nothing was deleted.".to_owned()),
                    ..batch::Outcome::default()
                }
            };
            let free = disk::free_space();
            handle.update(move |s, _| s.finish(outcome, free));
        });
    }

    pub fn finish(&mut self, outcome: batch::Outcome, free_bytes: i64) {
        self.finish_at(outcome, free_bytes, history::now());
    }

    fn finish_at(&mut self, outcome: batch::Outcome, free_bytes: i64, at: u64) {
        let removed: BTreeSet<&String> = outcome.removed.iter().collect();
        if let Scan::Ready(inventory) = &self.scan {
            let gone: Vec<&Item> = inventory.items.iter().filter(|i| removed.contains(&i.id)).collect();
            if !gone.is_empty() {
                self.history.record_deletions(&gone, at);
                if let Err(err) = self.history.save(&self.support.join("history.json")) {
                    self.error = Some(format!("History was not saved: {err:#}"));
                }
            }
        }
        if let Scan::Ready(inventory) = &mut self.scan {
            inventory.items.retain(|i| !removed.contains(&i.id));
            inventory.total_bytes = inventory.items.iter().filter_map(|i| i.size_bytes).sum();
            inventory.free_bytes = free_bytes;
        }
        self.actions.retain(|id, _| !removed.contains(id));
        self.selected.retain(|id| !removed.contains(id));
        if let Some(stopped) = &outcome.stopped_with {
            self.selected = stopped.iter().cloned().collect();
        }
        self.notice = outcome.notice.clone().or_else(|| {
            (outcome.reclaimed_bytes > 0)
                .then(|| format!("Freed {}.", sysdata_menu::inventory::byte_string(outcome.reclaimed_bytes)))
        });
        self.error = outcome.error_message();
        self.deletion = Deletion::Idle;
        self.refresh_tray();
    }
}

fn on_key(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    match ev.key {
        Key::Escape if matches!(s.deletion, Deletion::Confirming) => s.cancel(),
        Key::Command('w') | Key::Escape => tx.close_window(),
        Key::Command('q') => tx.quit(),
        _ => return false,
    }
    true
}

fn tray_icon() -> TrayIcon {
    const SIZE: u32 = 44;
    let mut pixels = vec![0u8; (SIZE * SIZE * 4) as usize];
    let (left, right, top, bottom) = (6.0, 37.0, 12.0, 31.0);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let inside = fx > left && fx < right && fy > top && fy < bottom;
            let edge = fx - left < 2.5 || right - fx < 2.5 || fy - top < 2.5 || bottom - fy < 2.5;
            let light = (fx - 31.0).powi(2) + (fy - 21.5).powi(2) < 6.25;
            if inside && (edge || light) {
                let idx = ((y * SIZE + x) * 4) as usize;
                pixels[idx..idx + 4].copy_from_slice(&[0, 0, 0, 255]);
            }
        }
    }
    TrayIcon::rgba(SIZE, SIZE, pixels).template(true)
}

fn tray_menu() -> Vec<TrayItem> {
    vec![
        TrayItem::action("open", "Open System Data"),
        TrayItem::action("rescan", "Scan Again"),
        TrayItem::Separator,
        TrayItem::action("quit", "Quit"),
    ]
}

fn main() {
    let headless = std::env::args().any(|a| {
        matches!(a.as_str(), "--snap" | "--tree" | "--script" | "--list-scenes" | "--trace" | "--strip" | "--video")
    });
    let app = App::new(AppSpec::<State> {
        on_key: Some(on_key),
        ..AppSpec::new("System Data", (400.0, 600.0), init, view::view)
    })
    .accessory()
    .keep_running();
    if headless {
        app.run();
        return;
    }
    let app = app.windowless();
    let handle = app.handle();
    handle.update({
        let shared = handle.clone();
        move |s, _| s.handle = Some(shared)
    });
    if std::env::var_os("SYSDATA_INVENTORY").is_none() {
        start_scan(handle.clone());
    }
    let spec = TraySpec::new("local.sysdata.rune", "System Data", tray_icon())
        .tooltip("System Data")
        .menu(tray_menu());
    let events = handle.clone();
    match Tray::new(spec, move |event| match event {
        TrayEvent::Activate { token: Some(token) } => events.activate(token),
        TrayEvent::Activate { token: None } => events.open(),
        TrayEvent::Menu(id) => match id.as_str() {
            "open" => events.open(),
            "rescan" => start_scan(events.clone()),
            "quit" => events.quit(),
            _ => {}
        },
        _ => {}
    }) {
        Ok(tray) => {
            let tray = Arc::new(tray);
            handle.update(move |s, _| {
                s.tray = Some(tray);
                s.refresh_tray();
            });
        }
        Err(err) => eprintln!("sysdata-menu: tray unavailable: {err}"),
    }
    app.run();
}

#[cfg(test)]
mod tests {
    use super::*;
    use sysdata_menu::model::{Category, Safety};
    use sysdata_menu::scan::item::ReclaimAction;

    fn scratch() -> PathBuf {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        std::env::temp_dir().join(format!("sysdata-ui-support-{}-{n}", std::process::id()))
    }

    fn ready(items: Vec<StorageItem>) -> State {
        let mut state = new_state(&scratch());
        let records = items
            .iter()
            .map(|i| Item {
                id: i.id.clone(),
                category: i.category,
                name: i.name.clone(),
                detail: String::new(),
                size_bytes: i.size_bytes,
                safety: i.safety,
                manual: i.action.is_manual(),
                path: None,
                last_modified: None,
                idle_days: None,
                plan: Vec::new(),
                needs_administrator: false,
                project: None,
                built_at: None,
            })
            .collect();
        state.scan = Scan::Ready(Inventory {
            generated_at: String::new(),
            free_bytes: 0,
            purgeable_bytes: 0,
            total_bytes: 0,
            items: records,
        });
        state.actions = items.into_iter().map(|i| (i.id.clone(), i)).collect();
        state
    }

    fn folder(id: &str, path: PathBuf) -> StorageItem {
        StorageItem::new(id, Category::Packages, id, "", Some(10), Safety::Safe, ReclaimAction::RemovePaths(vec![path]))
    }

    #[test]
    fn deleting_the_selection_removes_the_folder_and_its_row() {
        let root = std::env::temp_dir().join(format!("sysdata-ui-{}", std::process::id()));
        let doomed = root.join("doomed");
        let kept = root.join("kept");
        std::fs::create_dir_all(doomed.join("inner")).unwrap();
        std::fs::create_dir_all(&kept).unwrap();
        let mut state = ready(vec![folder("doomed", doomed.clone()), folder("kept", kept.clone())]);

        state.toggle("doomed");
        state.toggle("kept");
        state.toggle("kept");
        state.confirm();
        assert!(matches!(state.deletion, Deletion::Confirming));
        let work = state.take_batch();
        let outcome = batch::run(&work, false, batch::Settings::default());
        state.finish(outcome, 42);

        assert!(!doomed.exists());
        assert!(kept.exists());
        let Scan::Ready(inventory) = &state.scan else { panic!("scan is ready") };
        let ids: Vec<&str> = inventory.items.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, ["kept"]);
        assert_eq!(inventory.free_bytes, 42);
        assert!(state.selected.is_empty());
        assert!(matches!(state.deletion, Deletion::Idle));
        assert_eq!(state.error, None);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_cancelled_batch_keeps_what_was_left_selected() {
        let mut state = ready(vec![folder("a", "/nonexistent/a".into()), folder("b", "/nonexistent/b".into())]);
        state.toggle("a");
        state.toggle("b");
        let outcome = batch::Outcome {
            removed: vec!["a".into()],
            stopped_with: Some(vec!["b".into()]),
            notice: Some("Cancelled. 1 already deleted, the rest left alone.".into()),
            ..batch::Outcome::default()
        };
        state.finish(outcome, 0);
        assert_eq!(state.selected, BTreeSet::from(["b".to_owned()]));
        assert_eq!(state.notice.as_deref(), Some("Cancelled. 1 already deleted, the rest left alone."));
    }

    #[test]
    fn a_row_without_a_live_scan_behind_it_is_not_deleted() {
        let mut state = ready(vec![folder("a", "/nonexistent/a".into())]);
        state.actions.clear();
        state.toggle("a");
        assert!(state.take_batch().is_empty());
        assert!(state.error.as_deref().is_some_and(|e| e.contains("scan again")));
    }

    fn review(id: &str) -> StorageItem {
        StorageItem::new(id, Category::Trash, id, "", Some(5), Safety::Review, ReclaimAction::RemovePaths(Vec::new()))
    }

    #[test]
    fn select_safe_takes_every_safe_row_then_gives_them_back() {
        let mut state = ready(vec![folder("a", "/nonexistent/a".into()), folder("b", "/nonexistent/b".into()), review("r")]);
        state.toggle("r");
        state.toggle_safe();
        assert!(state.all_safe_selected());
        assert_eq!(state.selected, BTreeSet::from(["a".to_owned(), "b".to_owned(), "r".to_owned()]));
        state.toggle_safe();
        assert!(!state.all_safe_selected());
        assert_eq!(state.selected, BTreeSet::from(["r".to_owned()]));
    }

    #[test]
    fn archiving_a_project_asks_to_confirm_exactly_its_rows() {
        let mut state = ready(vec![folder("a", "/nonexistent/a".into()), folder("b", "/nonexistent/b".into())]);
        state.toggle("a");
        state.review_selection(vec!["b".into()]);
        assert_eq!(state.selected, BTreeSet::from(["b".to_owned()]));
        assert!(matches!(state.deletion, Deletion::Confirming));
    }

    #[test]
    fn a_settings_change_is_saved_and_read_back_by_the_next_launch() {
        let support = scratch();
        let mut state = new_state(&support);
        state.change_settings(|s| {
            s.requires_auth = true;
            s.tray_content = settings::TrayContent::FreeSpace;
        });
        assert_eq!(state.error, None);
        let relaunched = new_state(&support);
        assert!(relaunched.settings.requires_auth);
        assert_eq!(relaunched.settings.tray_content, settings::TrayContent::FreeSpace);
        std::fs::remove_dir_all(&support).unwrap();
    }

    #[test]
    fn scans_and_deletions_land_in_the_stored_history() {
        let mut state = ready(vec![folder("a", "/nonexistent/a".into()), review("r")]);
        let support = state.support.clone();
        let Scan::Ready(first) = std::mem::replace(&mut state.scan, Scan::Scanning) else { panic!("ready") };
        let mut second = first.clone();
        second.total_bytes = 99;
        state.scanned(first, Vec::new(), 1000, 100);
        state.scanned(second, Vec::new(), 1000, 200);
        state.finish_at(batch::Outcome { removed: vec!["a".into()], ..batch::Outcome::default() }, 0, 300);

        let stored = new_state(&support).history;
        assert_eq!(stored.trend(12), [0, 99]);
        let deleted: Vec<(&str, i64, u64)> =
            stored.deletions.iter().map(|d| (d.item_id.as_str(), d.bytes, d.at)).collect();
        assert_eq!(deleted, [("a", 10, 300)]);
        state.forget_history();
        assert!(new_state(&support).history.is_empty());
        std::fs::remove_dir_all(&support).unwrap();
    }
}
