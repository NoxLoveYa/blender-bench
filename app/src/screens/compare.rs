//! The reference beside the results, all at one angle. The slider turns all of them.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use bench::{Experiment, Run, State as RunState, View};
use slint::{ComponentHandle as _, ModelRc, VecModel};

use super::{ranking, shot, update};
use crate::App;
use crate::pictures::{Shown, Want};
use crate::reviews;
use crate::ui::{Choice, Compare, MenuRow, Pick, Tile};
use crate::words;

/// Around the model in steps of 10°, from its front.
pub const FRAMES: i32 = 36;
/// How far above the horizon the camera of the turntable is.
const TURN_PITCH: f32 = 10.0;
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
    /// The angle of the case that is shown; `None` while it is turned.
    view: Option<usize>,
    frame: i32,
    size: (u32, u32),
    /// The last picture of each tile, by its run ("" for the reference): it stays until the next one is there.
    last: Vec<(String, Shown)>,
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
    compare.on_turned(move |frame| turn(&this, frame, None));
    let this = app.clone();
    compare.on_angle_picked(move |i| {
        let view = i as usize;
        let yaw = this.data(|d| {
            d.opened()
                .and_then(|e| e.case.views.get(view))
                .map(|v| v.yaw)
        });
        if let Some(yaw) = yaw {
            turn(&this, nearest_frame(yaw), Some(view));
        }
    });
    let this = app.clone();
    compare.on_result_toggled(move |i| {
        if let Some(id) = this.data(|d| {
            d.opened()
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
    let first = app.data(|d| d.opened().and_then(|e| e.case.views.first()).map(|v| v.yaw));
    let mut now = app.compare().now.borrow_mut();
    let size = now.size;
    *now = Now {
        view: first.map(|_| 0),
        frame: first.map_or(0, nearest_frame),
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

fn nearest_frame(yaw: f32) -> i32 {
    ((yaw / 10.0).round() as i32).rem_euclid(FRAMES)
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
        let Some(experiment) = data.opened() else {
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

fn turn(app: &App, frame: i32, view: Option<usize>) {
    {
        let mut now = app.compare().now.borrow_mut();
        let frame = frame.rem_euclid(FRAMES);
        if (now.frame, now.view) == (frame, view) {
            return;
        }
        (now.frame, now.view) = (frame, view);
    }
    let window = app.window();
    let compare = window.global::<Compare>();
    compare.set_frame(frame);
    compare.set_angle(view.map_or(-1, |v| v as i32));
    load(app);
    draw_tiles(app);
}

/// Everything but the pictures changes only with the data and the choice of runs.
pub fn draw(app: &App) {
    let window = app.window();
    let compare = window.global::<Compare>();
    app.data(|data| {
        let Some(experiment) = data.opened() else {
            return;
        };
        let mut now = app.compare().now.borrow_mut();
        let one_of_each = one_of_each(experiment);
        if !now.chosen {
            now.runs.clone_from(&one_of_each);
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
        compare.set_angle(now.view.map_or(-1, |v| v as i32));
        compare.set_frame(now.frame);
        let is_same =
            now.runs.len() == one_of_each.len() && one_of_each.iter().all(|r| now.runs.contains(r));
        compare.set_one_of_each(is_same);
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

/// The camera now: around the model and above the horizon.
fn camera(now: &Now, views: &[View]) -> (f32, f32) {
    let view = now.view.and_then(|i| views.get(i));
    view.map_or((now.frame as f32 * 10.0, TURN_PITCH), |v| (v.yaw, v.pitch))
}

/// The reference picture taken from nearest to the camera, and whether it is the very same angle.
fn reference(now: &Now, views: &[View]) -> Option<(usize, bool)> {
    if let Some(view) = now
        .view
        .filter(|i| views.get(*i).is_some_and(|v| v.reference.is_some()))
    {
        return Some((view, true));
    }
    let towards = |yaw: f32, pitch: f32| {
        let ((sy, cy), (sp, cp)) = (yaw.to_radians().sin_cos(), pitch.to_radians().sin_cos());
        [sy * cp, cy * cp, sp]
    };
    let (yaw, pitch) = camera(now, views);
    let here = towards(yaw, pitch);
    let near = |v: &View| {
        towards(v.yaw, v.pitch)
            .iter()
            .zip(here)
            .map(|(a, b)| a * b)
            .sum::<f32>()
    };
    let with_picture = views
        .iter()
        .enumerate()
        .filter(|(_, v)| v.reference.is_some());
    with_picture
        .max_by(|a, b| near(a.1).total_cmp(&near(b.1)))
        .map(|(i, _)| (i, false))
}

fn turned(run: &Run, frame: i32) -> PathBuf {
    run.dir
        .join("shots")
        .join("turn")
        .join(format!("{:02}.png", frame.rem_euclid(FRAMES)))
}

/// What the tile of this run shows now.
fn current(now: &Now, views: &[View], run: &Run) -> PathBuf {
    let view = now.view.and_then(|i| views.get(i));
    view.map_or_else(|| turned(run, now.frame), |v| shot(run, &v.name))
}

/// Asks for what is shown now, then for the rest of the turn from here outwards, so that turning finds all in memory.
fn load(app: &App) {
    let wants = app.data(|data| {
        let Some(experiment) = data.opened() else {
            return Vec::new();
        };
        let now = app.compare().now.borrow();
        let (width, height) = now.size;
        if width == 0 {
            return Vec::new();
        }
        let views = &experiment.case.views;
        let runs = shown(&now, experiment);
        let picture = |v: &View| v.reference.as_ref().map(|r| experiment.case_dir.join(r));
        let first = reference(&now, views).and_then(|(i, _)| picture(&views[i]));
        let mut paths: Vec<_> = first.into_iter().collect();
        paths.extend(runs.iter().map(|run| current(&now, views, run)));
        for step in 0..=FRAMES / 2 {
            paths.extend(runs.iter().map(|run| turned(run, now.frame + step)));
            paths.extend(runs.iter().map(|run| turned(run, now.frame - step)));
        }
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
    let yaw = app
        .data(|d| Some(camera(&app.compare().now.borrow(), &d.opened()?.case.views).0))
        .unwrap_or_default();
    app.window()
        .global::<Compare>()
        .set_degrees(format!("{:.0}°", yaw.rem_euclid(360.0)).into());
    let tiles = app.data(|data| {
        let Some(experiment) = data.opened() else {
            return Vec::new();
        };
        let mut now = app.compare().now.borrow_mut();
        let (width, height) = now.size;
        let views = &experiment.case.views;
        let mut tiles = Vec::new();
        let mut last = Vec::new();
        let mut add = |id: &str, path: PathBuf, tile: Tile| {
            let there = app.picture(&Want {
                path,
                width,
                height,
                padded: false,
            });
            let old = || {
                now.last
                    .iter()
                    .find(|(of, _)| of == id)
                    .map(|(_, shown)| shown.clone())
            };
            let shown = there.or_else(old).unwrap_or_default();
            tiles.push(Tile {
                picture: shown.image.clone(),
                ground: shown.ground,
                ..tile
            });
            last.push((id.to_owned(), shown));
        };
        // Alone it would say nothing.
        let runs = shown(&now, experiment);
        if let Some((i, exact)) = reference(&now, views).filter(|_| !runs.is_empty()) {
            let view = &views[i];
            let angle = words::angle(view);
            let line = if exact {
                angle
            } else {
                format!("Nearest picture: {}", angle.to_lowercase())
            };
            let path = view
                .reference
                .as_ref()
                .map(|r| experiment.case_dir.join(r))
                .unwrap_or_default();
            add(
                "",
                path,
                Tile {
                    name: "Reference".into(),
                    line: line.into(),
                    ..Tile::default()
                },
            );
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
            add(&run.id, current(&now, views, run), tile);
        }
        now.last = last;
        tiles
    });
    update(&app.compare().tiles, tiles);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(yaw: f32, pitch: f32, has_reference: bool) -> View {
        View {
            name: "v".into(),
            yaw,
            pitch,
            reference: has_reference.then(PathBuf::new),
        }
    }

    #[test]
    fn the_reference_is_the_one_from_nearest_to_the_camera() {
        let views = [
            view(0.0, 5.0, true),
            view(90.0, 5.0, true),
            view(180.0, 5.0, false),
            view(0.0, 80.0, true),
        ];
        let at = |view, frame| {
            reference(
                &Now {
                    view,
                    frame,
                    ..Now::default()
                },
                &views,
            )
        };
        assert_eq!(at(Some(1), 0), Some((1, true)));
        assert_eq!(at(None, 35), Some((0, false)));
        assert_eq!(at(None, 11), Some((1, false)));
        // From the back only a picture from the side or the top is left.
        assert_ne!(at(Some(2), 18), Some((0, false)));
        assert_eq!(reference(&Now::default(), &views[2..3]), None);
        assert_eq!((nearest_frame(357.0), nearest_frame(-10.0)), (0, 35));
    }
}
