//! What each agent does now: the page that stands for a blind benchmark while it runs, and the line of a build in Runs.
//! The page names versions, but shows nothing by which a result could be known again: no picture, no name of a file, no
//! words of an agent, and neither time nor cost of a build that ended.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use bench::figures::Counts;
use bench::{Activity, Experiment, Run, State as RunState, Step};
use slint::{ComponentHandle as _, ModelRc, VecModel};

use super::{runs, update, update_by};
use crate::App;
use crate::reviews;
use crate::ui::{Glyphs, Icons, Live, LiveBuild, LiveCell, LiveVersion, Screen, StepKind};
use crate::words;

/// So many of the latest steps go to the page: more than fit into the widest window.
const MOST_STEPS: usize = 320;

#[derive(Default)]
pub struct State {
    builds: Rc<VecModel<LiveBuild>>,
    versions: Rc<VecModel<LiveVersion>>,
    /// Of each build on the page, by its run.
    steps: RefCell<HashMap<String, Rc<VecModel<StepKind>>>>,
    /// Of each version, in the same order.
    cells: RefCell<Vec<Rc<VecModel<LiveCell>>>>,
    /// What the last look at the open benchmark brought, by run.
    seen: RefCell<HashMap<String, Activity>>,
    /// A look is under way: no other one is needed.
    looking: Cell<bool>,
}

pub fn connect(app: &App) {
    let window = app.window();
    let live = window.global::<Live>();
    live.set_builds(ModelRc::from(app.live().builds.clone()));
    live.set_versions(ModelRc::from(app.live().versions.clone()));
}

/// Another benchmark is open now.
pub fn opened(app: &App) {
    app.live().seen.borrow_mut().clear();
    app.window().global::<Live>().set_at(0.0);
}

/// What this build of the open benchmark does now, in words. `None` until a look brought it.
pub fn doing(app: &App, run: &Run) -> Option<String> {
    let seen = app.live().seen.borrow();
    let activity = seen.get(&run.id)?;
    let silence = words::silence(activity.heard, app.now());
    let now = words::step(activity.now);
    Some(if silence.is_empty() {
        now.into()
    } else {
        format!("{now}. {silence}")
    })
}

/// The open benchmark, if this screen tells what its builds do and one is at work.
fn watched(app: &App) -> Option<Arc<Experiment>> {
    let screen = app.screen();
    app.data(|data| {
        let id = data.open.as_deref()?;
        let experiment = data.experiments.iter().find(|e| e.id == id)?;
        let tells = match screen {
            Screen::Runs => true,
            Screen::Compare | Screen::Ranking | Screen::Rank => experiment.hides_names(),
            _ => false,
        };
        let mut runs = experiment.runs.iter();
        let builds = runs.any(|r| r.outcome.state == RunState::Building);
        (tells && builds && data.is_running(id)).then(|| experiment.clone())
    })
}

/// Reads what the builds at work do, if the screen that is open tells it.
pub fn look(app: &App) {
    let Some(experiment) = watched(app) else {
        return;
    };
    if app.live().looking.replace(true) {
        return;
    }
    let id = experiment.id.clone();
    app.work(
        move |source| source.activity(&experiment),
        move |app, seen| {
            app.live().looking.set(false);
            if app.data(|d| d.open.as_deref() != Some(&id)) {
                return look(app);
            }
            app.live().seen.replace(seen);
            draw(app);
            if app.screen() == Screen::Runs {
                runs::draw(app);
            }
        },
    );
}

pub fn draw(app: &App) {
    let window = app.window();
    let live = window.global::<Live>();
    let state = app.live();
    app.data(|data| {
        let shown = data.opened().filter(|e| e.hides_names());
        let Some(experiment) = shown.filter(|e| data.is_running(&e.id)) else {
            // Names of a blind one must not stay behind another.
            update(&state.builds, Vec::new());
            update(&state.versions, Vec::new());
            return;
        };
        update_by(&state.builds, builds(app, experiment), |b| {
            (b.name.clone(), b.build.clone())
        });
        update(&state.versions, versions(app, experiment));
        let of = |v: &bench::Version| of_version(experiment, &v.id).count();
        let most = experiment.versions.iter().map(of).max().unwrap_or(0);
        live.set_most(most as i32);
        let (pause, text) = words::pause(experiment);
        live.set_pause(pause.into());
        live.set_pause_text(text.into());
        let counts = Counts::of(experiment);
        live.set_share(counts.share());
        live.set_finished(words::finished(counts).into());
        let building = match counts.building {
            0 => String::new(),
            n => format!("{n} building"),
        };
        live.set_building(building.into());
        live.set_note(words::RANK_LATER.into());
    });
}

fn of_version<'a>(experiment: &'a Experiment, version: &'a str) -> impl Iterator<Item = &'a Run> {
    experiment.runs.iter().filter(move |r| r.version == version)
}

fn builds(app: &App, experiment: &Experiment) -> Vec<LiveBuild> {
    let seen = app.live().seen.borrow();
    let mut steps = app.live().steps.borrow_mut();
    let runs = experiment.runs.iter();
    let runs: Vec<_> = runs
        .filter(|r| r.outcome.state == RunState::Building)
        .collect();
    steps.retain(|id, _| runs.iter().any(|r| r.id == *id));
    let build = |run: &&Run| {
        let mut versions = experiment.versions.iter();
        let version = versions.find(|v| v.id == run.version);
        let activity = seen.get(&run.id);
        let did = activity.map_or(&[][..], |a| &a.steps);
        let latest = &did[did.len().saturating_sub(MOST_STEPS)..];
        let model = steps.entry(run.id.clone()).or_default();
        update(model, latest.iter().filter_map(|s| kind(*s)).collect());
        let count = |step: Step| did.iter().filter(|s| **s == step).count();
        let started = run.outcome.started.unwrap_or(app.now());
        LiveBuild {
            name: version.map_or("", |v| v.title.as_str()).into(),
            build: words::build_of(run.number, of_version(experiment, &run.version).count()).into(),
            now: activity.map_or("", |a| words::step(a.now)).into(),
            silence: activity
                .map(|a| words::silence(a.heard, app.now()))
                .unwrap_or_default()
                .into(),
            time: words::duration(app.now().saturating_sub(started) as f64).into(),
            limit: format!("of {}", words::minutes(experiment.case.minutes)).into(),
            steps: ModelRc::from(model.clone()),
            count: did.len() as i32,
            blender: count(Step::Blender) as i32,
            looking: count(Step::Looking) as i32,
            writing: count(Step::Writing) as i32,
            reading: count(Step::Reading) as i32,
            command: count(Step::Command) as i32,
            said: words::did(did).into(),
        }
    };
    runs.iter().map(build).collect()
}

/// The mark of a step in the strip; the other two are no steps.
fn kind(step: Step) -> Option<StepKind> {
    Some(match step {
        Step::Reading => StepKind::Reading,
        Step::Writing => StepKind::Writing,
        Step::Blender => StepKind::Blender,
        Step::Command => StepKind::Command,
        Step::Looking => StepKind::Looking,
        Step::Starting | Step::Thinking => return None,
    })
}

fn versions(app: &App, experiment: &Experiment) -> Vec<LiveVersion> {
    let window = app.window();
    let icons = window.global::<Icons>();
    let left_out = window.global::<Glyphs>().get_left_out();
    let cell = |run: &Run| {
        let state = run.outcome.state;
        let lost = reviews::is_lost(&run.outcome);
        LiveCell {
            icon: match state {
                _ if lost => icons.get_alert(),
                RunState::Waiting => icons.get_clock(),
                RunState::Building => icons.get_play(),
                RunState::Photographing => icons.get_presets(),
                RunState::Built | RunState::Done => icons.get_check(),
                RunState::Failed => icons.get_alert(),
                RunState::LeftOut => left_out.clone(),
            },
            text: words::short_state(&run.outcome).into(),
            works: state == RunState::Building,
            rests: !lost && matches!(state, RunState::Waiting | RunState::LeftOut),
        }
    };
    let mut cells = app.live().cells.borrow_mut();
    cells.resize_with(experiment.versions.len(), Rc::default);
    let one = |(version, model): (&bench::Version, &Rc<VecModel<LiveCell>>)| {
        update(
            model,
            of_version(experiment, &version.id).map(cell).collect(),
        );
        LiveVersion {
            name: version.title.as_str().into(),
            builds: ModelRc::from(model.clone()),
            said: words::builds_said(of_version(experiment, &version.id)).into(),
        }
    };
    let versions = experiment.versions.iter().zip(cells.iter());
    versions.map(one).collect()
}
