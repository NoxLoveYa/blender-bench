//! The menu of a row, by its "..." button and by a right click: the same rows.

use std::cell::RefCell;
use std::path::PathBuf;

use slint::{ComponentHandle as _, ModelRc};

use crate::App;
use crate::reviews;
use crate::screens::{compare, rank, runs};
use crate::ui::{CardMenu, Icons, MenuRow, RowMenu, Screen};

#[derive(Clone)]
enum Act {
    Open(String, Screen),
    /// In a window of its own.
    Window(String),
    /// What this window shows, in another one.
    ThisWindow,
    Start(String),
    Stop(String),
    Folder(PathBuf),
    Details(usize),
    Compare(String),
}

/// What the rows of the menu that opened last do.
#[derive(Default)]
pub struct State(RefCell<Vec<Act>>);

pub fn connect(app: &App) {
    let window = app.window();
    let button = window.global::<RowMenu>();
    let this = app.clone();
    button.on_opening(move |group, index| {
        this.window()
            .global::<RowMenu>()
            .set_rows(rows(&this, &group, index));
    });
    let this = app.clone();
    button.on_picked(move |i| pick(&this, i));

    let card = window.global::<CardMenu>();
    let this = app.clone();
    card.on_asked(move |group, index| {
        if index < 0 {
            return false;
        }
        let window = this.window();
        let card = window.global::<CardMenu>();
        card.set_rows(rows(&this, &group, index));
        card.set_name("More".into());
        true
    });
    let this = app.clone();
    card.on_picked(move |i| pick(&this, i));
}

fn rows(app: &App, group: &str, index: i32) -> ModelRc<MenuRow> {
    let window = app.window();
    let icons = window.global::<Icons>();
    let index = index.max(0) as usize;
    let acts = match group {
        "home" => of_experiment(app, &icons, index),
        "head" => of_opened(app, &icons),
        _ => of_run(app, &icons, index),
    };
    let (rows, acts): (Vec<_>, Vec<_>) = acts.into_iter().unzip();
    app.menu().0.replace(acts);
    ModelRc::from(rows.as_slice())
}

fn row(text: &str, icon: slint::SharedString) -> MenuRow {
    MenuRow {
        text: text.into(),
        icon,
        ..MenuRow::default()
    }
}

fn of_experiment(app: &App, icons: &Icons, index: usize) -> Vec<(MenuRow, Act)> {
    app.data(|data| {
        let Some(experiment) = data.experiments.get(index) else {
            return Vec::new();
        };
        let id = || experiment.id.clone();
        let hidden = experiment.hides_names();
        let mut rows = Vec::new();
        if !hidden {
            rows.extend([
                (
                    row("Compare", icons.get_layers()),
                    Act::Open(id(), Screen::Compare),
                ),
                (
                    row("Runs", icons.get_presets()),
                    Act::Open(id(), Screen::Runs),
                ),
                (
                    row("Ranking", icons.get_sliders()),
                    Act::Open(id(), Screen::Ranking),
                ),
            ]);
        }
        let own = match rank::way(experiment) {
            "" => "",
            _ if hidden => "Rank the results",
            way => way,
        };
        if !own.is_empty() {
            rows.push((row(own, icons.get_edit()), Act::Open(id(), Screen::Rank)));
        }
        rows.push((
            row("Open in a new window", icons.get_restore()),
            Act::Window(id()),
        ));
        let places = rows.len();
        if data.is_running(&experiment.id) {
            rows.push((
                MenuRow {
                    gap: true,
                    ..row("Stop", icons.get_pause())
                },
                Act::Stop(id()),
            ));
        } else if reviews::is_unfinished(experiment) {
            rows.push((
                MenuRow {
                    gap: true,
                    ..row("Continue", icons.get_play())
                },
                Act::Start(id()),
            ));
        }
        // The names of the folders in it tell who made which result.
        if let Some(folder) = experiment.case_dir.parent().filter(|_| !hidden) {
            let gap = rows.len() == places;
            let open = MenuRow {
                gap,
                ..row("Open its folder", icons.get_link_out())
            };
            rows.push((open, Act::Folder(folder.to_path_buf())));
        }
        rows
    })
}

/// Of the benchmark this window shows. Its screens and what stops it stand beside this menu.
fn of_opened(app: &App, icons: &Icons) -> Vec<(MenuRow, Act)> {
    let window = MenuRow {
        keys: "Ctrl+N".into(),
        ..row("Open in a new window", icons.get_restore())
    };
    let mut rows = vec![(window, Act::ThisWindow)];
    // Hidden, the names of the folders in it would tell who made which result.
    let folder = app.data(|d| Some(d.revealed()?.case_dir.parent()?.to_path_buf()));
    if let Some(folder) = folder {
        rows.push((
            row("Open its folder", icons.get_link_out()),
            Act::Folder(folder),
        ));
    }
    rows
}

fn of_run(app: &App, icons: &Icons, index: usize) -> Vec<(MenuRow, Act)> {
    let Some((run, is_done)) = runs::at(app, index) else {
        return Vec::new();
    };
    let mut rows = vec![(row("Details", icons.get_info()), Act::Details(index))];
    if is_done {
        rows.push((row("Compare", icons.get_layers()), Act::Compare(run.id)));
    }
    rows.push((
        row("Open its folder", icons.get_link_out()),
        Act::Folder(run.dir),
    ));
    rows
}

fn pick(app: &App, index: i32) {
    let act = app.menu().0.borrow().get(index.max(0) as usize).cloned();
    match act {
        Some(Act::Open(id, screen)) => app.open_at(&id, screen),
        Some(Act::Window(id)) => app.open_window(Some(id), None),
        Some(Act::ThisWindow) => app.open_this_in_a_window(),
        Some(Act::Start(id)) => app.start(id),
        Some(Act::Stop(id)) => app.ask_to_stop(id),
        Some(Act::Folder(folder)) => app.open_folder(folder),
        Some(Act::Details(index)) => runs::show_details(app, index),
        Some(Act::Compare(run)) => {
            compare::show_run(app, run);
            app.go(Screen::Compare);
        }
        None => {}
    }
}
