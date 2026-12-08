use std::path::Path;
use std::time::{Duration, SystemTime};

use rune::tok::{self, space, type_};
use rune::{El, col, row, text};

use sysdata_menu::inventory::{Inventory, Project, byte_string, idle_phrase};
use sysdata_menu::scan::disk;

use super::{button, caption, card, message, pill, scrolling};
use crate::{Deletion, State};

const RECENT_BUILD: Duration = Duration::from_secs(7 * 86_400);
const IDLE_PROJECT_DAYS: i64 = 60;

pub(super) fn view(inventory: &Inventory, s: &State, t: tok::Theme, dark: bool) -> El {
    let built_since = SystemTime::now() - RECENT_BUILD;
    let projects = inventory.projects(built_since, Path::exists);
    if projects.is_empty() {
        return message("No project build folders were found.", t);
    }
    let idle = matches!(s.deletion, Deletion::Idle);
    let mut list = col().key("projects").w_full().px(space::S3).py(space::S3).gap(space::S3);
    for project in &projects {
        list = list.child(project_row(project, idle, t, dark));
    }
    scrolling(list)
}

fn project_row(project: &Project<'_>, idle: bool, t: tok::Theme, dark: bool) -> El {
    let mut title = row()
        .gap(space::S2)
        .center_y()
        .child(text(project.name.clone()).font(type_::BODY).color(t.text).single_line().truncate());
    if !project.exists {
        title = title.child(
            pill("Project deleted", tok::accent(2, dark))
                .help("The project folder no longer exists, so nothing will rebuild or use this."),
        );
    } else if let Some(days) = project.idle_days
        && let Some(phrase) = idle_phrase(days)
    {
        let tint = if days >= IDLE_PROJECT_DAYS { tok::accent(0, dark) } else { t.text_secondary };
        title = title.child(pill(&phrase, tint));
    }
    let mut details = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(3.0)
        .child(title)
        .child(caption(disk::abbreviated(Path::new(&project.folder)), t).single_line().truncate())
        .child(caption(project.breakdown(), t));
    if project.built_recently {
        details = details.child(caption("Built this week: archiving frees this only until the next build.", t));
    }
    let ids = project.archivable_ids();
    let mut archive = button(format!("archive-{}", project.folder), "Archive…", t.control_off, t.text)
        .help("Delete what this project's build recreates. Its source files are never touched.");
    if idle && !ids.is_empty() {
        archive = archive.on_press(move |s: &mut State| s.review_selection(ids.clone()));
    } else {
        archive = archive.fill(t.control_off.alpha(0.4));
    }
    card(format!("project-{}", project.folder), t).child(
        row().w_full().gap(space::S3).child(details).child(
            col()
                .gap(space::S2)
                .items_end()
                .child(text(byte_string(project.total_bytes())).font(type_::BODY).color(t.text))
                .child(archive),
        ),
    )
}
