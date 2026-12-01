mod view;

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;

use rune::{App, AppHandle, AppSpec, Key, KeyEvent, Tray, TrayEvent, TrayIcon, TrayItem, TraySpec, Tx};

use sysdata_menu::inventory::{Inventory, Item};
use sysdata_menu::reclaim::{auth, batch};
use sysdata_menu::scan::disk;
use sysdata_menu::scan::item::StorageItem;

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

pub struct State {
    pub scan: Scan,
    pub actions: HashMap<String, StorageItem>,
    pub selected: BTreeSet<String>,
    pub deletion: Deletion,
    pub notice: Option<String>,
    pub error: Option<String>,
    pub handle: Option<AppHandle<State>>,
}

fn init() -> State {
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
    }
}

fn start_scan(app: AppHandle<State>) {
    app.update(|s, _| {
        s.scan = Scan::Scanning;
        s.selected.clear();
        s.deletion = Deletion::Idle;
    });
    std::thread::spawn(move || {
        let (inventory, items) = sysdata_menu::scan::snapshot_with_items();
        app.update(move |s, _| {
            s.actions = items.into_iter().map(|i| (i.id.clone(), i)).collect();
            s.scan = Scan::Ready(inventory);
        });
    });
}

impl State {
    pub fn selected_items(&self) -> Vec<&Item> {
        match &self.scan {
            Scan::Ready(inventory) => inventory.items.iter().filter(|i| self.selected.contains(&i.id)).collect(),
            _ => Vec::new(),
        }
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
        std::thread::spawn(move || {
            let required = std::env::var_os("SYSDATA_REQUIRE_AUTH").is_some();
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
        let removed: BTreeSet<&String> = outcome.removed.iter().collect();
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
    let _tray = match Tray::new(spec, move |event| match event {
        TrayEvent::Activate { token: Some(token) } => handle.activate(token),
        TrayEvent::Activate { token: None } => handle.open(),
        TrayEvent::Menu(id) => match id.as_str() {
            "open" => handle.open(),
            "rescan" => start_scan(handle.clone()),
            "quit" => handle.quit(),
            _ => {}
        },
        _ => {}
    }) {
        Ok(tray) => Some(tray),
        Err(err) => {
            eprintln!("sysdata-menu: tray unavailable: {err}");
            None
        }
    };
    app.run();
}

#[cfg(test)]
mod tests {
    use super::*;
    use sysdata_menu::model::{Category, Safety};
    use sysdata_menu::scan::item::ReclaimAction;

    fn ready(items: Vec<StorageItem>) -> State {
        let mut state = init();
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
}
