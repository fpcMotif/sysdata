use rune::tok::{self, radius, space, type_};
use rune::{Align, Cx, El, ScrollSpec, col, el, row, text};

use sysdata_menu::inventory::{Inventory, Item, Safety, Section, byte_string};
use crate::{Scan, State};

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    let dark = cx.system_dark();
    let t = tok::theme(dark);
    let (subtitle, body) = match &s.scan {
        Scan::Scanning => ("Scanning…".to_owned(), message("Measuring what macOS files under System Data.", t)),
        Scan::Failed(reason) => ("Scan failed".to_owned(), message(reason, t)),
        Scan::Ready(inventory) => (summary(inventory), sections(inventory, t, dark)),
    };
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
        .child(el().w_full().h(1.0).fill(t.separator))
        .child(body)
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

fn sections(inventory: &Inventory, t: tok::Theme, dark: bool) -> El {
    let mut list = col().key("sections").w_full().px(space::S3).py(space::S3).gap(space::S3);
    for section in inventory.sections() {
        list = list.child(section_card(&section, t, dark));
    }
    list.scroll(ScrollSpec::default()).grow(1.0).min_h(0.0)
}

fn section_card(section: &Section<'_>, t: tok::Theme, dark: bool) -> El {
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
        card = card.child(item_row(item, t, dark));
    }
    card.pb(space::S1)
}

fn item_row(item: &Item, t: tok::Theme, dark: bool) -> El {
    let size = item.size_bytes.map(byte_string).unwrap_or_else(|| "—".to_owned());
    let mut names = col().grow(1.0).min_w(0.0).gap(2.0).child(
        text(item.name.clone()).font(type_::BODY).color(t.text).single_line().truncate(),
    );
    if !item.detail.is_empty() {
        names = names.child(
            text(item.detail.clone()).font(type_::LABEL).color(t.text_secondary).single_line().truncate(),
        );
    }
    row()
        .key(item.id.clone())
        .w_full()
        .px(space::S3)
        .py(space::S2)
        .gap(space::S2)
        .center_y()
        .hover(t.hover)
        .child(names)
        .child(badge(item.safety, t, dark))
        .child(text(size).font(type_::LABEL).color(t.text).w(64.0).align(Align::End))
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
