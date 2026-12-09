use rune::tok::{self, space, type_};
use rune::{Color, El, col, el, row, text};

use sysdata_menu::inventory::{Inventory, Safety, byte_string};

use super::{bar, button, caption, card, safety_color, sparkline};
use crate::{Deletion, State};

pub(super) fn view(inventory: &Inventory, s: &State, t: tok::Theme, dark: bool) -> El {
    let overview = inventory.overview(s.capacity);
    let split = overview.split;
    let other = t.text_secondary.alpha(0.45);
    let parts = [
        (split.safe, safety_color(Safety::Safe, t, dark)),
        (split.review, safety_color(Safety::Review, t, dark)),
        (split.manual, safety_color(Safety::Manual, t, dark)),
        (overview.other, other),
    ];
    let scale = if s.capacity > 0 { s.capacity } else { split.total() + overview.free };
    let select_label = if s.all_safe_selected() { "Deselect safe" } else { "Select safe" };
    let can_select = split.safe > 0 && matches!(s.deletion, Deletion::Idle);
    let mut select = button("select-safe", select_label, tok::accent(4, dark), Color::WHITE);
    if can_select {
        select = select.on_press(|s: &mut State| s.toggle_safe());
    }
    let free_note = (overview.purgeable > 0).then(|| format!("{} purgeable", byte_string(overview.purgeable)));
    let legend = col()
        .key("legend")
        .w_full()
        .gap(2.0)
        .child(key("Safe", split.safe, safety_color(Safety::Safe, t, dark), None, t))
        .child(key("Review", split.review, safety_color(Safety::Review, t, dark), None, t))
        .child(key("Manual", split.manual, safety_color(Safety::Manual, t, dark), None, t))
        .child(key("Other files", overview.other, other, None, t))
        .child(key("Free", overview.free, t.control_track, free_note, t));
    card("overview", t)
        .child(
            row()
                .w_full()
                .justify_between()
                .center_y()
                .child(
                    col()
                        .gap(2.0)
                        .child(text(byte_string(split.safe)).key("safe-total").font(type_::TITLE).color(safety_color(
                            Safety::Safe,
                            t,
                            dark,
                        )))
                        .child(caption("safe to free now", t)),
                )
                .child(select),
        )
        .child(bar("disk-bar", &parts, scale, 10.0, t))
        .child(legend)
        .child(trend(s, t, dark))
}

fn key(title: &str, bytes: i64, color: Color, note: Option<String>, t: tok::Theme) -> El {
    let line = row()
        .key(format!("legend-{title}"))
        .w_full()
        .gap(space::S2)
        .center_y()
        .child(el().w(9.0).h(9.0).radius(2.5).fill(color))
        .child(text(title.to_owned()).font(type_::LABEL).color(t.text_secondary).grow(1.0))
        .child(text(byte_string(bytes)).font(type_::LABEL).color(t.text));
    match note {
        Some(note) => col().w_full().child(line).child(caption(note, t).pl(17.0)),
        None => line,
    }
}

fn trend(s: &State, t: tok::Theme, dark: bool) -> El {
    let values = s.history.trend(12);
    let mut strip = col().key("trend").w_full().gap(space::S1);
    if let [first, .., last] = values[..] {
        let tint = if last > first { tok::accent(3, dark) } else { tok::accent(4, dark) };
        let change = last - first;
        let sign = if change >= 0 { "+" } else { "−" };
        strip = strip.child(sparkline(&values, 28.0, tint.alpha(0.7)).w_full()).child(caption(
            format!(
                "System Data {} · {sign}{} over {} scans",
                byte_string(last),
                byte_string(change.abs()),
                values.len()
            ),
            t,
        ));
    } else {
        strip = strip.child(caption("A trend appears after the second scan.", t));
    }
    strip
}

pub(super) fn low_space(inventory: &Inventory, s: &State, t: tok::Theme, dark: bool) -> Option<El> {
    let safe = inventory.safe_bytes();
    if !s.settings.is_low_on_space(inventory.free_bytes) || safe == 0 {
        return None;
    }
    let tint = tok::accent(3, dark);
    let mut action = button("free-safe", &format!("Free {}", byte_string(safe)), tint, Color::WHITE);
    if matches!(s.deletion, Deletion::Idle) {
        action = action.on_press(|s: &mut State| {
            let ids = s.inventory().map(|i| i.safe_ids()).unwrap_or_default();
            s.review_selection(ids);
        });
    }
    Some(
        row().w_full().px(space::S3).pt(space::S3).child(
            row()
                .key("low-space")
                .w_full()
                .padding(space::S3)
                .gap(space::S3)
                .center_y()
                .radius(12.0)
                .fill(tint.alpha(0.10))
                .border(1.0, tint.alpha(0.25))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(text("Low on disk space").font(type_::BODY).color(t.text))
                        .child(
                            caption(
                                format!(
                                    "{} free · {} of safe items can go now",
                                    byte_string(inventory.free_bytes),
                                    byte_string(safe)
                                ),
                                t,
                            )
                            .single_line()
                            .truncate(),
                        ),
                )
                .child(action),
        ),
    )
}
