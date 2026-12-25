//! The results as models that turn together, with their names, and the reference beside them.

use std::cell::RefCell;
use std::rc::Rc;

use bench::{Experiment, Run, State as RunState};
use slint::{ComponentHandle as _, ModelRc, VecModel};

use super::turn::Held;
use super::{ranking, update};
use crate::App;
use crate::pictures::Want;
use crate::reviews;
use crate::ui::{Choice, Compare, Glyphs, MenuRow, Pick, Screen, Tile};
use crate::viewport::{self, Arrangement};
use crate::words;

#[derive(Default)]
pub struct State {
    tiles: Rc<VecModel<Tile>>,
    /// Written in place, as the tiles: the list of results may be open.
    picks: Rc<VecModel<Pick>>,
    angles: Rc<VecModel<Choice>>,
    now: RefCell<Now>,
}

#[derive(Default)]
struct Now {
    /// The ids of the runs that are shown.
    runs: Vec<String>,
    /// The user chose them; else they follow the results as these come.
    chosen: bool,
    /// Of the reference.
    size: (u32, u32),
    held: Held,
}

pub fn connect(app: &App) {
    let window = app.window();
    let compare = window.global::<Compare>();
    compare.set_tiles(ModelRc::from(app.compare().tiles.clone()));
    compare.set_results(ModelRc::from(app.compare().picks.clone()));
    compare.set_angles(ModelRc::from(app.compare().angles.clone()));
    let this = app.clone();
    compare.on_sized(move |width, height| {
        let size = (width as u32, height as u32);
        let old = std::mem::replace(&mut this.compare().now.borrow_mut().size, size);
        if old != size {
            camera_moved(&this);
        }
    });
    let this = app.clone();
    compare.on_angle_picked(move |i| {
        let angle = i as usize;
        let angle = if viewport::is_flat(&this) {
            Some(angle)
        } else {
            // The first one is the models.
            angle.checked_sub(1)
        };
        viewport::show_picture(&this, angle);
    });
    let this = app.clone();
    compare.on_key(move |text, shift, control| viewport::key(&this, &text, shift, control));
    let this = app.clone();
    compare.on_result_toggled(move |i| {
        if let Some(id) = this.data(|d| {
            d.revealed()
                .and_then(|e| results(e).nth(i as usize))
                .map(|r| r.id.clone())
        }) {
            toggle(&this, id);
        }
    });
    let this = app.clone();
    compare.on_results_cleared(move || choose(&this, Vec::new()));
    let this = app.clone();
    compare.on_one_of_each_asked(move || {
        this.compare().now.borrow_mut().chosen = false;
        draw(&this);
    });
    let this = app.clone();
    compare.on_other_runs_asked(move |tile| {
        this.window()
            .global::<Compare>()
            .set_other_runs(other_runs(&this, tile as usize));
    });
    let this = app.clone();
    compare.on_run_picked(move |tile, i| pick_run(&this, tile as usize, i as usize));
}

/// Another benchmark is open now: one result of every version.
pub fn opened(app: &App) {
    app.window().global::<Compare>().set_at(0.0);
    let mut now = app.compare().now.borrow_mut();
    let size = now.size;
    *now = Now {
        size,
        ..Now::default()
    };
}

/// Shows this result, beside the others that are shown.
pub fn show_run(app: &App, id: String) {
    let mut runs = app.compare().now.borrow().runs.clone();
    if !runs.contains(&id) {
        runs.push(id);
    }
    choose(app, runs);
}

/// The runs with a result, by version.
fn results(experiment: &Experiment) -> impl Iterator<Item = &Run> {
    experiment.versions.iter().flat_map(|version| {
        let runs = experiment.runs.iter().filter(|r| r.version == version.id);
        runs.filter(|r| r.outcome.state == RunState::Done)
    })
}

fn one_of_each(experiment: &Experiment) -> Vec<String> {
    let first = |version: &bench::Version| results(experiment).find(|r| r.version == version.id);
    experiment
        .versions
        .iter()
        .filter_map(first)
        .map(|r| r.id.clone())
        .collect()
}

fn is_one_of_each(now: &Now, experiment: &Experiment) -> bool {
    let all = one_of_each(experiment);
    now.runs.len() == all.len() && all.iter().all(|r| now.runs.contains(r))
}

fn toggle(app: &App, id: String) {
    let mut runs = app.compare().now.borrow().runs.clone();
    if let Some(at) = runs.iter().position(|r| *r == id) {
        runs.remove(at);
    } else {
        runs.push(id);
    }
    choose(app, runs);
}

fn choose(app: &App, runs: Vec<String>) {
    {
        let mut now = app.compare().now.borrow_mut();
        now.runs = runs;
        now.chosen = true;
    }
    draw(app);
}

/// The other results of the version on this tile.
fn siblings(app: &App, tile: usize) -> (Vec<Run>, String) {
    app.data(|data| {
        let Some(experiment) = data.revealed() else {
            return (Vec::new(), String::new());
        };
        let now = app.compare().now.borrow();
        let shown = shown(&now, experiment);
        let Some(run) = shown.get(tile) else {
            return (Vec::new(), String::new());
        };
        (
            results(experiment)
                .filter(|r| r.version == run.version)
                .cloned()
                .collect(),
            run.id.clone(),
        )
    })
}

fn other_runs(app: &App, tile: usize) -> ModelRc<MenuRow> {
    let (runs, current) = siblings(app, tile);
    let now = app.compare().now.borrow();
    let row = |run: &Run| {
        let elsewhere = run.id != current && now.runs.contains(&run.id);
        MenuRow {
            text: words::run(run.number).into(),
            sub: words::result(&run.outcome).into(),
            checked: run.id == current,
            disabled: elsewhere,
            tip: if elsewhere {
                "It is shown beside this one"
            } else {
                ""
            }
            .into(),
            ..MenuRow::default()
        }
    };
    ModelRc::from(runs.iter().map(row).collect::<Vec<_>>().as_slice())
}

fn pick_run(app: &App, tile: usize, index: usize) {
    let (siblings, current) = siblings(app, tile);
    let Some(run) = siblings.get(index) else {
        return;
    };
    let mut runs = app.compare().now.borrow().runs.clone();
    if let Some(at) = runs.iter().position(|r| *r == current) {
        runs[at].clone_from(&run.id);
    }
    choose(app, runs);
}

/// Everything but the pictures changes only with the data and the choice of runs.
pub fn draw(app: &App) {
    let window = app.window();
    let compare = window.global::<Compare>();
    app.data(|data| {
        let Some(experiment) = data.revealed() else {
            update(&app.compare().picks, Vec::new());
            return;
        };
        let mut now = app.compare().now.borrow_mut();
        if !now.chosen {
            now.runs = one_of_each(experiment);
        }
        now.runs
            .retain(|id| results(experiment).any(|r| r.id == *id));
        let name = |version: &str| {
            experiment
                .versions
                .iter()
                .find(|v| v.id == version)
                .map_or("", |v| v.title.as_str())
        };
        let picks = results(experiment).map(|run| Pick {
            text: format!(
                "{} ({})",
                name(&run.version),
                words::run(run.number).to_lowercase()
            )
            .into(),
            checked: now.runs.contains(&run.id),
        });
        update(&app.compare().picks, picks.collect());
        compare.set_one_of_each(is_one_of_each(&now, experiment));
    });
    let runs = app.data(|data| {
        let runs = shown(&app.compare().now.borrow(), data.revealed()?);
        Some(runs.into_iter().cloned().collect())
    });
    // A screen that is not there has no viewports.
    if let Some(runs) = runs.filter(|_| app.screen() == Screen::Compare) {
        viewport::arrange(app, Arrangement::Compare);
        viewport::show(app, runs, Vec::new());
    }
    camera_moved(app);
}

/// The chosen runs, by version.
fn shown<'a>(now: &Now, experiment: &'a Experiment) -> Vec<&'a Run> {
    results(experiment)
        .filter(|r| now.runs.contains(&r.id))
        .collect()
}

/// The models turned: the reference and the flat pictures go with them.
pub fn camera_moved(app: &App) {
    let mut wants: Vec<_> = reference(app).into_iter().map(|(want, _)| want).collect();
    wants.extend(viewport::wants(app));
    app.want(wants);
    draw_tiles(app);
}

/// The picture of the reference from nearest to the camera, and what it says. Alone it would say nothing.
fn reference(app: &App) -> Option<(Want, String)> {
    let now = app.compare().now.borrow();
    let (width, height) = now.size;
    let reference = app.data(|d| viewport::angle(app).reference(d.revealed()?))?;
    let want = Want {
        path: reference.path,
        width,
        height,
        padded: false,
    };
    (!now.runs.is_empty()).then_some((want, reference.line))
}

/// The angles of the case: from these there are the pictures that a reviewer sees. Before them the models, where they
/// can be drawn.
fn draw_angles(app: &App) {
    let window = app.window();
    let compare = window.global::<Compare>();
    let is_flat = viewport::is_flat(app);
    let choice = |text: String, tip: &str| Choice {
        text: text.into(),
        tip: tip.into(),
        ..Choice::default()
    };
    let models = (!is_flat).then(|| choice("3D".into(), "The models"));
    let angles = app.data(|data| {
        let views = data.revealed().map(|e| e.case.views.iter());
        let views = views.into_iter().flatten();
        let angle = |v| choice(words::angle(v), "The pictures a reviewer sees");
        views.map(angle).collect::<Vec<_>>()
    });
    update(
        &app.compare().angles,
        models.into_iter().chain(angles).collect(),
    );
    let at = if is_flat {
        viewport::angle(app).view
    } else {
        Some(viewport::picture(app).map_or(0, |angle| angle + 1))
    };
    compare.set_angle(at.map_or(-1, |i| i as i32));
}

pub fn draw_tiles(app: &App) {
    draw_angles(app);
    let window = app.window();
    let compare = window.global::<Compare>();
    let reference = reference(app);
    compare.set_has_reference(reference.is_some());
    let (picture, line) = match reference {
        Some((want, line)) => {
            let mut now = app.compare().now.borrow_mut();
            (now.held.show(app, "", &want), line)
        }
        None => Default::default(),
    };
    compare.set_reference(picture.image);
    compare.set_reference_ground(picture.ground);
    compare.set_reference_line(line.into());
    let tiles = app.data(|data| {
        let Some(experiment) = data.revealed() else {
            return Vec::new();
        };
        let now = app.compare().now.borrow();
        let runs = shown(&now, experiment);
        // Beside one result of every other version, those that have none say why.
        let out = experiment.versions.iter();
        let out: Vec<_> = out
            .filter(|v| !runs.is_empty() && reviews::is_out(experiment, &v.id))
            .filter(|_| is_one_of_each(&now, experiment))
            .collect();
        let review = ranking::chosen(app, experiment);
        let tile = |run: &Run| {
            let score = review.and_then(|r| reviews::score(r, &run.id));
            let version = experiment.versions.iter().find(|v| v.id == run.version);
            Tile {
                name: version.map_or("", |v| v.title.as_str()).into(),
                run: words::run(run.number).into(),
                line: words::result(&run.outcome).into(),
                quality: score
                    .map(|s| words::quality(s.quality))
                    .unwrap_or_default()
                    .into(),
                ..Tile::default()
            }
        };
        let mut tiles: Vec<_> = runs.into_iter().map(tile).collect();
        // Last: the slots and the menus of the results go by their place.
        tiles.extend(out.into_iter().map(|version| Tile {
            name: version.title.as_str().into(),
            line: "Every build was left out".into(),
            blank: app.window().global::<Glyphs>().get_left_out(),
            ..Tile::default()
        }));
        tiles
    });
    update(&app.compare().tiles, tiles);
}
