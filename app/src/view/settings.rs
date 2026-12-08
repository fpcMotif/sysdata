use rune::tok::{self, space, type_};
use rune::{Color, El, col, el, row, text};

use sysdata_menu::inventory::byte_string;
use sysdata_menu::settings::{LOW_SPACE_CHOICES, Settings, TrayContent};

use super::{button, caption, card, scrolling};
use crate::State;

pub(super) fn view(s: &State, t: tok::Theme, dark: bool) -> El {
    let settings = s.settings;
    let forced = std::env::var_os("SYSDATA_REQUIRE_AUTH").is_some();
    let mut deleting = card("settings-deleting", t).child(caption("Deleting", t));
    if s.auth_available {
        deleting = deleting.child(switch(
            "setting-auth",
            "Ask for Touch ID before deleting",
            settings.auth_required(forced.then(Default::default)),
            |s| s.requires_auth = !s.requires_auth,
            t,
            dark,
        ));
        if forced {
            deleting = deleting.child(caption("SYSDATA_REQUIRE_AUTH is set, so every delete asks.", t));
        }
    } else {
        deleting = deleting.child(caption("Touch ID and a Mac password are not available here.", t));
    }

    let mut tray = row().w_full().gap(space::S1);
    for content in TrayContent::ALL {
        tray = tray.child(choice(
            tray_key(content),
            content.title(),
            settings.tray_content == content,
            move |s| s.tray_content = content,
            t,
            dark,
        ));
    }
    let menu_bar = card("settings-menu-bar", t).child(caption("Menu bar shows", t)).child(tray);

    let mut low_space = card("settings-low-space", t).child(caption("Low space", t)).child(switch(
        "setting-low-space",
        "Warn when free space runs low",
        settings.warns_low_space,
        |s| s.warns_low_space = !s.warns_low_space,
        t,
        dark,
    ));
    if settings.warns_low_space {
        let mut thresholds = row().w_full().gap(space::S1);
        for bytes in LOW_SPACE_CHOICES {
            thresholds = thresholds.child(choice(
                format!("threshold-{}", bytes / sysdata_menu::settings::GIGABYTE),
                &byte_string(bytes),
                settings.low_space_threshold == bytes,
                move |s| s.low_space_threshold = bytes,
                t,
                dark,
            ));
        }
        low_space = low_space.child(caption("Warn below", t)).child(thresholds);
    }

    scrolling(
        col()
            .key("settings")
            .w_full()
            .px(space::S3)
            .py(space::S3)
            .gap(space::S3)
            .child(deleting)
            .child(menu_bar)
            .child(low_space),
    )
}

fn tray_key(content: TrayContent) -> &'static str {
    match content {
        TrayContent::SystemData => "tray-system-data",
        TrayContent::FreeSpace => "tray-free-space",
        TrayContent::IconOnly => "tray-icon-only",
    }
}

fn switch(key: &'static str, label: &str, on: bool, flip: fn(&mut Settings), t: tok::Theme, dark: bool) -> El {
    let knob = el().w(16.0).h(16.0).radius(8.0).fill(t.knob);
    let track = row()
        .w(36.0)
        .h(20.0)
        .px(2.0)
        .center_y()
        .radius(10.0)
        .fill(if on { tok::accent(4, dark) } else { t.control_off })
        .child(knob);
    let track = if on { track.justify_end() } else { track };
    row()
        .key(key)
        .w_full()
        .gap(space::S2)
        .center_y()
        .child(text(label.to_owned()).font(type_::BODY).color(t.text).grow(1.0))
        .child(track)
        .on_press(move |s: &mut State| s.change_settings(flip))
}

fn choice(
    key: impl Into<String>,
    label: &str,
    chosen: bool,
    pick: impl Fn(&mut Settings) + Copy + 'static,
    t: tok::Theme,
    dark: bool,
) -> El {
    let (fill, ink) = if chosen { (tok::accent(0, dark), Color::WHITE) } else { (t.control_off, t.text) };
    button(key, label, fill, ink).grow(1.0).on_press(move |s: &mut State| s.change_settings(pick))
}
