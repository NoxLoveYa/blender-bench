//! The runs of the open benchmark, by version, and what there is to know about one.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use bench::{Experiment, Run, State as RunState};
use slint::{ComponentHandle as _, ModelRc, VecModel};

use super::{first_shot, update};
use crate::App;
use crate::pictures::Want;
use crate::ui::{Details, Icons, RunItem, Runs};
use crate::words;

#[derive(Default)]
pub struct State {
    rows: Rc<VecModel<RunItem>>,
    size: Cell<(u32, u32)>,
    /// The folder of the run whose details are open.
    folder: RefCell<PathBuf>,
}

pub fn connect(app: &App) {
    let window = app.window();
    let runs = window.global::<Runs>();
    runs.set_rows(ModelRc::from(app.runs().rows.clone()));
    let this = app.clone();
    runs.on_clicked(move |i| show_details(&this, i as usize));
    let this = app.clone();
    runs.on_outside_asked(move |i| show_details(&this, i as usize));
    let this = app.clone();
    runs.on_sized(move |width, height| {
        if this.runs().size.replace((width as u32, height as u32)) != (width as u32, height as u32)
        {
            redraw(&this);
        }
    });
    let details = window.global::<Details>();
    let this = app.clone();
    details.on_closed(move || this.window().global::<Details>().set_open(false));
    let this = app.clone();
    details.on_folder_asked(move || this.open_folder(this.runs().folder.borrow().clone()));
}

/// Another benchmark is open now.
pub fn opened(app: &App) {
    let window = app.window();
    let runs = window.global::<Runs>();
    runs.set_current(-1);
    runs.set_at(0.0);
}

/// The rows as they are shown: `None` is the name of the version over its runs.
fn listed(experiment: &Experiment) -> impl Iterator<Item = (&bench::Version, Option<&Run>)> {
    experiment.versions.iter().flat_map(|version| {
        let runs = experiment.runs.iter().filter(|r| r.version == version.id);
        std::iter::once((version, None)).chain(runs.map(move |run| (version, Some(run))))
    })
}

/// The run on this row, and whether it has a result.
pub fn at(app: &App, index: usize) -> Option<(Run, bool)> {
    app.data(|data| {
        let run = listed(data.opened()?).nth(index)?.1?;
        Some((run.clone(), run.outcome.state == RunState::Done))
    })
}

fn want(app: &App, experiment: &Experiment, run: &Run) -> Option<Want> {
    let (width, height) = app.runs().size.get();
    let is_done = run.outcome.state == RunState::Done && width > 0;
    is_done
        .then(|| first_shot(experiment, run))
        .flatten()
        .map(|path| Want {
            path,
            width,
            height,
            padded: false,
        })
}

/// Asks for the pictures too.
pub fn redraw(app: &App) {
    let wants = app.data(|data| {
        let Some(experiment) = data.opened() else {
            return Vec::new();
        };
        experiment
            .runs
            .iter()
            .filter_map(|run| want(app, experiment, run))
            .collect()
    });
    app.want(wants);
    draw(app);
    // Details that are open tell what the run came to since.
    let folder = app.runs().folder.borrow().clone();
    let window = app.window();
    if window.global::<Details>().get_open()
        && let Some(run) = app.data(|d| d.opened()?.runs.iter().find(|r| r.dir == folder).cloned())
    {
        write_details(app, run);
    }
}

pub fn draw(app: &App) {
    let window = app.window();
    let icons = window.global::<Icons>();
    let rows = app.data(|data| {
        let Some(experiment) = data.opened() else {
            return Vec::new();
        };
        let row = |(version, run): (&bench::Version, Option<&Run>)| match run {
            Some(run) => row(app, &icons, experiment, run),
            None => RunItem {
                heading: true,
                name: format!("{}: {}", version.title, words::version_then(version)).into(),
                ..RunItem::default()
            },
        };
        listed(experiment).map(row).collect()
    });
    update(&app.runs().rows, rows);
}

fn row(app: &App, icons: &Icons, experiment: &Experiment, run: &Run) -> RunItem {
    let outcome = &run.outcome;
    let live = outcome.state == RunState::Building;
    let has_ended = !matches!(outcome.state, RunState::Waiting | RunState::Building);
    let time = match outcome.started {
        Some(started) if live => words::duration(app.now().saturating_sub(started) as f64),
        _ if has_ended => words::duration(outcome.seconds),
        _ => String::new(),
    };
    let shown = want(app, experiment, run)
        .and_then(|w| app.picture(&w))
        .unwrap_or_default();
    RunItem {
        heading: false,
        name: words::run(run.number).into(),
        line: words::outcome(outcome).into(),
        icon: match outcome.state {
            RunState::Waiting => icons.get_clock(),
            RunState::Building => icons.get_play(),
            RunState::Built | RunState::Photographing | RunState::Done => icons.get_check(),
            RunState::Failed => icons.get_alert(),
        },
        live,
        time: time.into(),
        cost: if has_ended {
            words::money(outcome.cost_usd)
        } else {
            String::new()
        }
        .into(),
        triangles: outcome
            .checks
            .as_ref()
            .map(|c| words::number(c.triangles.into()))
            .unwrap_or_default()
            .into(),
        outside: !outcome.outside.is_empty(),
        picture: shown.image,
        ground: shown.ground,
    }
}

pub fn show_details(app: &App, index: usize) {
    let Some((run, _)) = at(app, index) else {
        return;
    };
    write_details(app, run);
    app.window().global::<Details>().set_open(true);
}

fn write_details(app: &App, run: Run) {
    let version = app.data(|data| {
        let versions = &data.opened()?.versions;
        versions
            .iter()
            .find(|v| v.id == run.version)
            .map(|v| v.title.clone())
    });
    let window = app.window();
    let details = window.global::<Details>();
    let name = words::run(run.number).to_lowercase();
    details.set_title(format!("{}, {name}", version.unwrap_or_default()).into());
    details.set_text(words::details(&run.outcome).into());
    details.set_outside(run.outcome.outside.join("\n").into());
    app.runs().folder.replace(run.dir);
}
