mod view;

use std::path::PathBuf;

use rune::{App, AppHandle, AppSpec, Key, KeyEvent, Tray, TrayEvent, TrayIcon, TrayItem, TraySpec, Tx};

use sysdata_menu::inventory::Inventory;

pub enum Scan {
    Scanning,
    Ready(Inventory),
    Failed(String),
}

pub struct State {
    pub scan: Scan,
}

fn init() -> State {
    let scan = match std::env::var_os("SYSDATA_INVENTORY") {
        Some(path) => match Inventory::load(&PathBuf::from(path)) {
            Ok(inventory) => Scan::Ready(inventory),
            Err(err) => Scan::Failed(format!("{err:#}")),
        },
        None => Scan::Scanning,
    };
    State { scan }
}

fn start_scan(app: AppHandle<State>) {
    app.update(|s, _| s.scan = Scan::Scanning);
    std::thread::spawn(move || {
        let inventory = sysdata_menu::scan::snapshot();
        app.update(move |s, _| s.scan = Scan::Ready(inventory));
    });
}

fn on_key(_: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    match ev.key {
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
