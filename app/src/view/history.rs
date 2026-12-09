use rune::tok::{self, space, type_};
use rune::{Color, El, col, row, text};

use sysdata_menu::history::{Log, day};
use sysdata_menu::inventory::byte_string;

use super::{caption, card, message, scrolling, sparkline};
use crate::State;

pub(super) fn view(log: &Log, t: tok::Theme, dark: bool) -> El {
    if log.is_empty() {
        return message(
            "Nothing to compare yet. After a second scan this shows what grew, and whether anything you deleted came back.",
            t,
        );
    }
    let mut list = col().key("history").w_full().px(space::S3).py(space::S3).gap(space::S3);
    let totals = log.trend(90);
    if let [first, .., last] = &log.scans[log.scans.len() - totals.len()..] {
        list = list.child(
            card("over-time", t)
                .child(caption("Over time", t))
                .child(sparkline(&totals, 56.0, tok::accent(0, dark).alpha(0.7)).w_full())
                .child(caption(format!("{} scans, {} to {}", totals.len(), day(first.at), day(last.at)), t))
                .child(caption(
                    format!("System Data {} → {}", byte_string(first.total_bytes), byte_string(last.total_bytes)),
                    t,
                )),
        );
    }
    let returned = log.returned();
    if !returned.is_empty() {
        let mut section = card("came-back", t).child(caption("Came back", t));
        for entry in returned {
            let detail = format!("Deleted {}, back by {}", day(entry.deleted), day(entry.seen));
            section = section.child(entry_row(&entry.name, detail, byte_string(entry.bytes), tok::accent(3, dark), t));
        }
        list = list.child(section);
    }
    let growth = log.fastest_growing(5);
    if !growth.is_empty() {
        let mut section = card("grew-most", t).child(caption("Grew most", t));
        for entry in growth {
            let detail = format!("Since {}", day(entry.since));
            section = section.child(entry_row(
                &entry.name,
                detail,
                format!("+{}", byte_string(entry.bytes)),
                t.text_secondary,
                t,
            ));
        }
        list = list.child(section);
    }
    if !log.deletions.is_empty() {
        let mut section = card("deleted", t).child(
            row().w_full().justify_between().center_y().child(caption("Deleted", t)).child(
                text("Forget everything")
                    .key("forget-history")
                    .font(type_::LABEL)
                    .color(tok::accent(0, dark))
                    .help("Delete the history file")
                    .on_press(|s: &mut State| s.forget_history()),
            ),
        );
        for entry in log.deletions.iter().rev() {
            section =
                section.child(entry_row(&entry.name, day(entry.at), byte_string(entry.bytes), t.text_secondary, t));
        }
        list = list.child(section);
    }
    scrolling(list)
}

fn entry_row(title: &str, detail: String, trailing: String, tint: Color, t: tok::Theme) -> El {
    row()
        .w_full()
        .gap(space::S2)
        .center_y()
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(text(title.to_owned()).font(type_::BODY).color(t.text).single_line().truncate())
                .child(text(detail).font(type_::LABEL).color(t.text_secondary).single_line().truncate()),
        )
        .child(text(trailing).font(type_::LABEL).color(tint))
}
