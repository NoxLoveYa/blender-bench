//! The benchmarks, newest first.

use std::cell::Cell;
use std::rc::Rc;

use bench::{Experiment, PASSES, State as RunState};
use slint::{ComponentHandle as _, Model as _, ModelRc, VecModel};

use super::{first_reference, first_shot, rank, ranking, update_by};
use crate::App;
use crate::app::Data;
use crate::pictures::Want;
use crate::reviews;
use crate::ui::{CardMenu, Glyphs, Home, HomeRow, Icons, Screen};
use crate::watch::Damaged;
use crate::words;
use bench::figures::Counts;

/// So many versions have a picture on a row.
const PICTURES: usize = 3;

#[derive(Default)]
pub struct State {
    rows: Rc<VecModel<HomeRow>>,
    size: Cell<(u32, u32)>,
}

pub fn connect(app: &App) {
    let window = app.window();
    let home = window.global::<Home>();
    home.set_rows(ModelRc::from(app.home().rows.clone()));
    let this = app.clone();
    home.on_opened(move |i| {
        let Some(id) = id_at(&this, i) else {
            return;
        };
        if this.data(|d| d.is_removing(&id)) {
            return;
        }
        // Its folder is all there is to look at in a damaged one.
        match this.data(|d| d.damaged(&id).map(|d| d.folder.clone())) {
            Some(folder) => this.open_folder(folder),
            None => this.open(&id),
        }
    });
    let this = app.clone();
    home.on_acted(move |i| {
        let Some(id) = id_at(&this, i) else {
            return;
        };
        match this.data(|d| d.damaged(&id).map(|d| d.folder.clone())) {
            Some(_) if this.data(|d| d.is_running(&id)) => this.ask_to_stop(id),
            Some(folder) => this.open_folder(folder),
            None => this.open_at(&id, Screen::Rank),
        }
    });
    let this = app.clone();
    home.on_remove_asked(move |i| {
        if let Some(id) = id_at(&this, i) {
            this.ask_to_remove(id);
        }
    });
    let this = app.clone();
    home.on_retried(move || this.refresh());
    let this = app.clone();
    home.on_sized(move |width, height| {
        if this.home().size.replace((width as u32, height as u32)) != (width as u32, height as u32)
        {
            redraw(&this);
        }
    });
}

/// The benchmark on this row.
pub fn id_at(app: &App, row: i32) -> Option<String> {
    let row = usize::try_from(row).ok()?;
    Some(app.home().rows.row_data(row)?.id.into())
}

/// The number of the row of this benchmark.
pub fn row_of(app: &App, id: &str) -> Option<usize> {
    app.home().rows.iter().position(|row| row.id == id)
}

/// The keys go back to the list: to the row in place of the one that went, if the chosen one did.
pub fn focus(app: &App, row: Option<usize>) {
    let window = app.window();
    let home = window.global::<Home>();
    let last = app.home().rows.row_count().checked_sub(1);
    if home.get_current() < 0
        && let Some((row, last)) = row.zip(last)
    {
        home.set_current(row.min(last) as i32);
    }
    home.set_refocus(home.get_refocus() + 1);
}

/// One finished result of each of the first versions; `None` for a version without one.
fn wants(app: &App, experiment: &Experiment) -> Vec<Option<Want>> {
    let (width, height) = app.home().size.get();
    if experiment.hides_names() {
        // Its results in this order would tell who made them: what they are to look like stands for all.
        let reference = first_reference(&experiment.case);
        return vec![reference.map(|path| Want {
            path: experiment.case_dir.join(path),
            width,
            height,
            padded: false,
        })];
    }
    let of_version = |id: &str| {
        let mut runs = experiment.runs.iter().filter(|r| r.version == id);
        let run = runs.find(|r| r.outcome.state == RunState::Done)?;
        Some(Want {
            path: first_shot(experiment, run)?,
            width,
            height,
            padded: false,
        })
    };
    let versions = experiment.versions.iter();
    versions
        .filter(|v| !reviews::is_out(experiment, &v.id))
        .take(PICTURES)
        .map(|v| of_version(&v.id))
        .collect()
}

/// Asks for the pictures too.
pub fn redraw(app: &App) {
    if app.home().size.get().0 > 0 {
        app.want(app.data(|d| {
            d.experiments
                .iter()
                // None of its files is opened while it is removed.
                .filter(|e| !d.is_removing(&e.id))
                .flat_map(|e| wants(app, e))
                .flatten()
                .collect()
        }));
    }
    draw(app);
}

pub fn draw(app: &App) {
    let window = app.window();
    let icons = window.global::<Icons>();
    let (rows, line) = app.data(|data| {
        let damaged = |running| {
            let of = move |d: &&Damaged| data.is_running(&d.id) == running;
            let rows = data.damaged.iter().filter(of);
            rows.map(|d| damaged_row(data, &icons, d))
        };
        // One at work needs the user, and may be in no other list. One at rest pushes nothing down.
        let rows = damaged(true)
            .chain(data.experiments.iter().map(|e| row(app, data, &icons, e)))
            .chain(damaged(false))
            .map(|row| removal(data, &icons, row))
            .collect::<Vec<_>>();
        let line = words::benchmarks(rows.len(), data.running.len(), data.damaged.len());
        (rows, line)
    });
    let home = window.global::<Home>();
    home.set_sub(line.into());

    // The chosen row and the one whose menu is open are told by their number: they go with their benchmark.
    let model = &app.home().rows;
    let moved = |old: i32| {
        let id = usize::try_from(old)
            .ok()
            .and_then(|i| model.row_data(i))?
            .id;
        Some(rows.iter().position(|row| row.id == id)? as i32)
    };
    let current = moved(home.get_current()).unwrap_or(-1);
    let menu = window.global::<CardMenu>();
    let of_menu = (menu.get_group() == "home").then(|| moved(menu.get_index()).unwrap_or(-1));
    update_by(model, rows, |row| row.id.clone());
    home.set_current(current);
    if let Some(index) = of_menu {
        menu.set_index(index);
    }
}

/// Whether the bin of the row can be used, or the row says that it is being removed and offers nothing else.
fn removal(data: &Data, icons: &Icons, mut row: HomeRow) -> HomeRow {
    row.removable = !data.is_running(&row.id) && !data.is_changing(&row.id);
    row.removing = data.is_removing(&row.id);
    if row.removing {
        row.state = "Removing".into();
        row.icon = icons.get_trash();
        row.action = "".into();
    }
    row
}

fn damaged_row(data: &Data, icons: &Icons, damaged: &Damaged) -> HomeRow {
    let running = data.is_running(&damaged.id);
    let (state, icon, action) = if running {
        ("Running", icons.get_play(), "Stop")
    } else {
        ("Not running", icons.get_pause(), "Open its folder")
    };
    HomeRow {
        id: damaged.id.as_str().into(),
        title: damaged.id.as_str().into(),
        damage: words::damage(damaged).into(),
        state: state.into(),
        icon,
        action: action.into(),
        changing: data.is_changing(&damaged.id),
        blank: icons.get_alert(),
        pictures: 1,
        ..HomeRow::default()
    }
}

fn row(app: &App, data: &Data, icons: &Icons, experiment: &Experiment) -> HomeRow {
    let counts = Counts::of(experiment);
    let running = data.is_running(&experiment.id);
    let hidden = experiment.hides_names();
    let ready = hidden && rank::is_ready(experiment);
    let pending = reviews::pending(experiment, running);
    let pending = pending.filter(|_| counts.is_finished() && !ready);
    let (state, icon) = if ready {
        ("Ready for your ranking", icons.get_eye_off())
    } else if running && pending.is_some() {
        ("Reviewing", icons.get_eye())
    } else if running {
        ("Running", icons.get_play())
    } else if counts.is_finished() {
        ("Finished", icons.get_check_circle())
    } else if !reviews::is_begun(experiment) {
        ("Not started", icons.get_clock())
    } else {
        ("Stopped", icons.get_pause())
    };
    let shown: Vec<_> = wants(app, experiment)
        .iter()
        .map(|want| {
            want.as_ref()
                .and_then(|w| app.picture(w))
                .unwrap_or_default()
        })
        .collect();
    let picture = |i: usize| shown.get(i).cloned().unwrap_or_default().image;
    HomeRow {
        id: experiment.id.as_str().into(),
        title: experiment.title.as_str().into(),
        by: words::by(experiment).into(),
        case: words::other_case(experiment).unwrap_or_default().into(),
        versions: words::list(experiment.versions.iter().map(|v| v.title.as_str())).into(),
        state: state.into(),
        icon,
        action: if ready { "Rank the results" } else { "" }.into(),
        progress: match pending.filter(|_| running) {
            Some(review) => words::pass(review),
            None => words::progress(counts),
        }
        .into(),
        share: match pending.filter(|_| running) {
            Some(review) => review.passes as f32 / PASSES as f32,
            None => counts.share(),
        },
        outcome: if running || hidden {
            String::new()
        } else {
            let unfinished = || {
                pending.map(|r| {
                    if reviews::is_spent(r, running) {
                        "Its review has no result".into()
                    } else {
                        "Its review is not finished".into()
                    }
                })
            };
            reviews::outcome(experiment)
                .or_else(unfinished)
                .or_else(|| ranking::own_outcome(experiment))
                .unwrap_or_default()
        }
        .into(),
        held: words::held(experiment).into(),
        when: words::ago(app.now().saturating_sub(experiment.created)).into(),
        // Where every build is left out there is no picture to wait for.
        blank: if shown.is_empty() {
            app.window().global::<Glyphs>().get_left_out()
        } else {
            icons.get_clock()
        },
        pictures: shown.len().max(1) as i32,
        first: picture(0),
        second: picture(1),
        third: picture(2),
        ground: shown
            .iter()
            .find(|s| s.image.size().width > 0)
            .map(|s| s.ground)
            .unwrap_or_default(),
        ..HomeRow::default()
    }
}
