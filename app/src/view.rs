use rune::tok::{self, radius, space, type_};
use rune::{Align, Color, Cx, El, ScrollSpec, col, el, row, text};

use sysdata_menu::inventory::{Inventory, Item, Safety, Section, byte_string};
use crate::{Deletion, Scan, State};

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    let dark = cx.system_dark();
    let t = tok::theme(dark);
    let (subtitle, body) = match &s.scan {
        Scan::Scanning => ("Scanning…".to_owned(), message("Measuring what macOS files under System Data.", t)),
        Scan::Failed(reason) => ("Scan failed".to_owned(), message(reason, t)),
        Scan::Ready(inventory) => (summary(inventory), sections(inventory, s, t, dark)),
    };
    let mut window = header(subtitle, t).child(el().w_full().h(1.0).fill(t.separator));
    if let Some(notice) = &s.notice {
        window = window.child(banner("notice", notice, t.text, t));
    }
    if let Some(error) = &s.error {
        window = window.child(banner("error", error, tok::accent(2, dark), t));
    }
    window = window.child(body);
    let chosen = s.selected_items();
    if !chosen.is_empty() || matches!(s.deletion, Deletion::Running) {
        window = window.child(el().w_full().h(1.0).fill(t.separator)).child(match s.deletion {
            Deletion::Idle => selection_bar(&chosen, t, dark),
            Deletion::Confirming => confirmation(&chosen, t, dark),
            Deletion::Running => running_bar(t),
        });
    }
    window
}

fn header(subtitle: String, t: tok::Theme) -> El {
    col()
        .key("window")
        .w_full()
        .h_full()
        .fill(t.bg)
        .child(
            col()
                .key("header")
                .w_full()
                .px(space::S6)
                .pt(space::S6)
                .pb(space::S3)
                .gap(space::S1)
                .child(text("System Data").key("title").font(type_::TITLE).color(t.text))
                .child(text(subtitle).key("subtitle").font(type_::LABEL).color(t.text_secondary)),
        )
}

fn banner(key: &'static str, body: &str, color: Color, t: tok::Theme) -> El {
    row()
        .key(key)
        .w_full()
        .px(space::S6)
        .py(space::S2)
        .fill(t.card)
        .child(text(body.to_owned()).font(type_::LABEL).color(color))
}

fn total(items: &[&Item]) -> i64 {
    items.iter().filter_map(|i| i.size_bytes).sum()
}

fn button(key: &'static str, label: &str, fill: Color, ink: Color) -> El {
    row()
        .key(key)
        .h(28.0)
        .px(space::S3)
        .center()
        .radius(radius::SM)
        .fill(fill)
        .child(text(label.to_owned()).font(type_::LABEL).color(ink))
}

fn selection_bar(chosen: &[&Item], t: tok::Theme, dark: bool) -> El {
    let label = format!("{} selected · {}", chosen.len(), byte_string(total(chosen)));
    row()
        .key("selection")
        .w_full()
        .px(space::S6)
        .py(space::S3)
        .justify_between()
        .center_y()
        .fill(t.bg)
        .child(text(label).font(type_::BODY).color(t.text))
        .child(button("delete", "Delete…", tok::accent(2, dark), Color::WHITE).on_press(|s: &mut State| s.confirm()))
}

fn confirmation(chosen: &[&Item], t: tok::Theme, dark: bool) -> El {
    let mut steps = col().w_full().gap(space::S2);
    for item in chosen {
        let mut entry = col().w_full().gap(2.0).child(
            row()
                .w_full()
                .justify_between()
                .child(text(item.name.clone()).font(type_::BODY).color(t.text).single_line().truncate())
                .child(text(item.size_bytes.map(byte_string).unwrap_or_default()).font(type_::LABEL).color(t.text)),
        );
        for operation in &item.plan {
            entry = entry
                .child(text(operation.clone()).font(type_::LABEL).color(t.text_secondary).single_line().truncate());
        }
        steps = steps.child(entry);
    }
    let mut notes = col().w_full().gap(space::S1);
    if chosen.iter().any(|i| i.safety == Safety::Review) {
        notes = notes.child(
            text("Review items go to the Trash.").key("trash-note").font(type_::LABEL).color(t.text_secondary),
        );
    }
    if chosen.iter().any(|i| i.needs_administrator) {
        notes = notes.child(
            text("macOS will ask for an administrator password.")
                .key("admin-note")
                .font(type_::LABEL)
                .color(tok::accent(3, dark)),
        );
    }
    let title = format!("Delete {} items, {}?", chosen.len(), byte_string(total(chosen)));
    col()
        .key("confirmation")
        .w_full()
        .px(space::S6)
        .py(space::S3)
        .gap(space::S3)
        .fill(t.bg)
        .child(text(title).font(type_::TITLE).color(t.text))
        .child(steps.scroll(ScrollSpec::default()).max_h(180.0))
        .child(notes)
        .child(
            row()
                .w_full()
                .gap(space::S2)
                .justify_end()
                .child(button("cancel", "Cancel", t.control_off, t.text).on_press(|s: &mut State| s.cancel()))
                .child(
                    button("confirm", "Delete", tok::accent(2, dark), Color::WHITE)
                        .on_press(|s: &mut State| s.delete()),
                ),
        )
}

fn running_bar(t: tok::Theme) -> El {
    row()
        .key("running")
        .w_full()
        .px(space::S6)
        .py(space::S3)
        .fill(t.bg)
        .child(text("Deleting…").font(type_::BODY).color(t.text_secondary))
}

fn summary(inventory: &Inventory) -> String {
    format!(
        "{} safe to free now · {} free on disk · {} purgeable",
        byte_string(inventory.safe_bytes()),
        byte_string(inventory.free_bytes),
        byte_string(inventory.purgeable_bytes),
    )
}

fn message(body: &str, t: tok::Theme) -> El {
    col()
        .key("message")
        .w_full()
        .grow(1.0)
        .center()
        .px(space::S6)
        .child(text(body.to_owned()).font(type_::BODY).color(t.text_secondary))
}

fn sections(inventory: &Inventory, s: &State, t: tok::Theme, dark: bool) -> El {
    let mut list = col().key("sections").w_full().px(space::S3).py(space::S3).gap(space::S3);
    for section in inventory.sections() {
        list = list.child(section_card(&section, s, t, dark));
    }
    list.scroll(ScrollSpec::default()).grow(1.0).min_h(0.0)
}

fn section_card(section: &Section<'_>, s: &State, t: tok::Theme, dark: bool) -> El {
    let mut card = col()
        .key(section.title)
        .w_full()
        .radius(radius::LG)
        .fill(t.card)
        .border(1.0, t.card_border)
        .child(
            row()
                .w_full()
                .px(space::S3)
                .pt(space::S3)
                .pb(space::S2)
                .justify_between()
                .center_y()
                .child(text(section.title).font(type_::SECTION).color(t.text_secondary))
                .child(text(byte_string(section.bytes)).font(type_::SECTION).color(t.text_secondary)),
        );
    for item in &section.items {
        card = card.child(item_row(item, s.selected.contains(&item.id), t, dark));
    }
    card.pb(space::S1)
}

fn check(item: &Item, selected: bool, t: tok::Theme, dark: bool) -> El {
    let mark = el().w(16.0).h(16.0).radius(8.0);
    if item.manual {
        mark
    } else if selected {
        mark.fill(tok::accent(0, dark)).center().child(text("✓").font(type_::SECTION).color(Color::WHITE))
    } else {
        mark.border(1.5, t.control_off)
    }
}

fn item_row(item: &Item, selected: bool, t: tok::Theme, dark: bool) -> El {
    let size = item.size_bytes.map(byte_string).unwrap_or_else(|| "—".to_owned());
    let mut names = col().grow(1.0).min_w(0.0).gap(2.0).child(
        text(item.name.clone()).font(type_::BODY).color(t.text).single_line().truncate(),
    );
    if !item.detail.is_empty() {
        names = names.child(
            text(item.detail.clone()).font(type_::LABEL).color(t.text_secondary).single_line().truncate(),
        );
    }
    let line = row()
        .key(item.id.clone())
        .w_full()
        .px(space::S3)
        .py(space::S2)
        .gap(space::S2)
        .center_y()
        .child(check(item, selected, t, dark))
        .child(names)
        .child(badge(item.safety, t, dark))
        .child(text(size).font(type_::LABEL).color(t.text).w(64.0).align(Align::End));
    if item.manual {
        return line;
    }
    let id = item.id.clone();
    line.hover(t.hover).on_press(move |s: &mut State| s.toggle(&id))
}

fn badge(safety: Safety, t: tok::Theme, dark: bool) -> El {
    let tint = match safety {
        Safety::Safe => tok::accent(4, dark),
        Safety::Review => tok::accent(3, dark),
        Safety::Manual => t.text_secondary,
    };
    row()
        .h(18.0)
        .px(space::S2)
        .center()
        .radius(radius::SM)
        .border(1.0, tint)
        .child(text(safety.label()).font(type_::LABEL).color(tint))
}
