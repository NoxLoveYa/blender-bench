//! The reference beside the results, all at one angle. The slider turns all of them.

use std::cell::RefCell;
use std::rc::Rc;

use bench::{Experiment, Run, State as RunState};
use slint::{ComponentHandle as _, ModelRc, VecModel};

use super::turn::{Camera, FRAMES, Held};
use super::{ranking, shot, update};
use crate::App;
use crate::pictures::Want;
use crate::reviews;
use crate::ui::{Choice, Compare, Glyphs, MenuRow, Pick, Tile};
use crate::words;

/// So many results fit beside each other.
const MOST: usize = 4;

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
    camera: Camera,
    size: (u32, u32),
    /// By the run; "" for the reference.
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
            load(&this);
            draw_tiles(&this);
        }
    });
    let this = app.clone();
    compare.on_turned(move |frame| turn(&this, Camera::turned(frame)));
    let this = app.clone();
    compare.on_angle_picked(move |i| {
        let at = this.data(|d| Camera::at_angle(&d.revealed()?.case.views, i as usize));
        if let Some(camera) = at {
            turn(&this, camera);
        }
    });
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

/// Another benchmark is open now: one result of every version, from the first angle of the case.
pub fn opened(app: &App) {
    let camera = app.data(|d| d.opened().map(|e| Camera::first(&e.case.views)));
    let mut now = app.compare().now.borrow_mut();
    let size = now.size;
    *now = Now {
        camera: camera.unwrap_or_default(),
        size,
        ..Now::default()
    };
}

/// Shows this result, beside the others that are shown when there is room.
pub fn show_run(app: &App, id: String) {
    let mut runs = app.compare().now.borrow().runs.clone();
    if !runs.contains(&id) {
        runs.truncate(MOST - 1);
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
    } else if runs.len() >= MOST {
        app.kit()
            .toast("Four results fit side by side. Remove one first.");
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
        let first = usize::from(has_reference(experiment));
        let Some(run) = tile.checked_sub(first).and_then(|i| shown.get(i)) else {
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

fn turn(app: &App, camera: Camera) {
    if std::mem::replace(&mut app.compare().now.borrow_mut().camera, camera) == camera {
        return;
    }
    let window = app.window();
    let compare = window.global::<Compare>();
    compare.set_frame(camera.frame);
    compare.set_angle(camera.view.map_or(-1, |v| v as i32));
    load(app);
    draw_tiles(app);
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
        let angles = experiment.case.views.iter().map(|v| Choice {
            text: words::angle(v).into(),
            ..Choice::default()
        });
        update(&app.compare().angles, angles.collect());
        compare.set_angle(now.camera.view.map_or(-1, |v| v as i32));
        compare.set_frame(now.camera.frame);
        compare.set_one_of_each(is_one_of_each(&now, experiment));
    });
    load(app);
    draw_tiles(app);
}

/// The chosen runs, by version.
fn shown<'a>(now: &Now, experiment: &'a Experiment) -> Vec<&'a Run> {
    results(experiment)
        .filter(|r| now.runs.contains(&r.id))
        .collect()
}

fn has_reference(experiment: &Experiment) -> bool {
    experiment.case.views.iter().any(|v| v.reference.is_some())
}

/// Asks for what is shown now, then for the rest of the turn from here outwards, so that turning finds all in memory.
fn load(app: &App) {
    let wants = app.data(|data| {
        let Some(experiment) = data.revealed() else {
            return Vec::new();
        };
        let now = app.compare().now.borrow();
        let (width, height) = now.size;
        if width == 0 {
            return Vec::new();
        }
        let views = &experiment.case.views;
        let runs = shown(&now, experiment);
        let picture = |v: &bench::View| v.reference.as_ref().map(|r| experiment.case_dir.join(r));
        let first = now.camera.reference(experiment).map(|r| r.path);
        let mut paths: Vec<_> = first.into_iter().collect();
        paths.extend(runs.iter().map(|run| now.camera.picture(views, run)));
        paths.extend(now.camera.around(&runs, FRAMES));
        paths.extend(views.iter().filter_map(picture));
        paths.extend(
            views
                .iter()
                .flat_map(|v| runs.iter().map(|run| shot(run, &v.name))),
        );
        let mut known = std::collections::HashSet::new();
        paths.retain(|path| known.insert(path.clone()));
        paths
            .into_iter()
            .map(|path| Want {
                path,
                width,
                height,
                padded: false,
            })
            .collect()
    });
    app.want(wants);
}

pub fn draw_tiles(app: &App) {
    let tiles = app.data(|data| {
        let Some(experiment) = data.revealed() else {
            return Vec::new();
        };
        let mut now = app.compare().now.borrow_mut();
        let now = &mut *now;
        let (width, height) = now.size;
        let views = &experiment.case.views;
        app.window()
            .global::<Compare>()
            .set_degrees(now.camera.degrees(views).into());
        let runs = shown(now, experiment);
        // Beside one result of every other version, those that have none say why.
        let out = experiment.versions.iter();
        let out: Vec<_> = out
            .filter(|v| !runs.is_empty() && reviews::is_out(experiment, &v.id))
            .filter(|_| is_one_of_each(now, experiment))
            .take(MOST.saturating_sub(runs.len()))
            .collect();
        now.held
            .keep(|place| place.is_empty() || runs.iter().any(|r| r.id == place));
        let mut add = |id: &str, path, tile: Tile| {
            let want = Want {
                path,
                width,
                height,
                padded: false,
            };
            let shown = now.held.show(app, id, &want);
            Tile {
                picture: shown.image,
                ground: shown.ground,
                ..tile
            }
        };
        let mut tiles = Vec::new();
        // Alone it would say nothing.
        let reference = now.camera.reference(experiment);
        if let Some(reference) = reference.filter(|_| !runs.is_empty()) {
            let tile = Tile {
                name: "Reference".into(),
                line: reference.line.into(),
                ..Tile::default()
            };
            tiles.push(add("", reference.path, tile));
        }
        let review = ranking::chosen(app, experiment);
        for run in runs {
            let score = review.and_then(|r| reviews::score(r, &run.id));
            let version = experiment.versions.iter().find(|v| v.id == run.version);
            let tile = Tile {
                name: version.map_or("", |v| v.title.as_str()).into(),
                run: words::run(run.number).into(),
                line: words::result(&run.outcome).into(),
                quality: score
                    .map(|s| words::quality(s.quality))
                    .unwrap_or_default()
                    .into(),
                ..Tile::default()
            };
            tiles.push(add(&run.id, now.camera.picture(views, run), tile));
        }
        // Last: the menus of the results go by their place.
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
