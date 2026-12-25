//! The runs of the open benchmark, by version, and what there is to know about one.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use bench::{Experiment, Run, State as RunState};
use slint::{ComponentHandle as _, ModelRc, VecModel};

use super::{first_shot, live, rank, ranking, update};
use crate::App;
use crate::app::Data;
use crate::pictures::Want;
use crate::reviews;
use crate::ui::{Choice, Details, Glyphs, Icons, QualityMark, RunItem, Runs, Screen};
use crate::words;

#[derive(Default)]
pub struct State {
    rows: Rc<VecModel<RunItem>>,
    size: Cell<(u32, u32)>,
    /// The folder of the run whose details are open.
    folder: RefCell<PathBuf>,
    /// Whether that run may be given up, as the disk said when the details opened or the benchmark changed.
    may_give_up: Cell<bool>,
    /// Of the picture in the details.
    details_size: Cell<(u32, u32)>,
}

impl State {
    /// Of the picture on a row, in pixels of the screen.
    pub fn picture_size(&self) -> (u32, u32) {
        self.size.get()
    }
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
    runs.on_again_asked(move |i| {
        if let Some(run) = at(&this, i as usize) {
            this.ask_to_build_again(run.id);
        }
    });
    let this = app.clone();
    runs.on_leave_asked(move |i| {
        if let Some(run) = at(&this, i as usize) {
            this.ask_to_leave_out(run.id);
        }
    });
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
    details.on_sized(move |width, height| {
        let size = (width as u32, height as u32);
        if this.runs().details_size.replace(size) != size {
            ask_for_pictures(&this);
            redraw_details(&this);
        }
    });
    let this = app.clone();
    details.on_sibling_picked(move |i| {
        let folder = this.runs().folder.borrow().clone();
        let run = this.data(|d| {
            let experiment = d.revealed()?;
            let now = experiment.runs.iter().find(|r| r.dir == folder)?;
            siblings(experiment, now)
                .nth(i as usize)
                .map(|r| r.id.clone())
        });
        if let Some(run) = run {
            show_run(&this, &run);
        }
    });
    // Closes them and goes on with their run.
    let go_on = |act: fn(&App, String)| {
        let this = app.clone();
        move || {
            let folder = this.runs().folder.borrow().clone();
            let run = this.data(|d| {
                let run = d.revealed()?.runs.iter().find(|r| r.dir == folder)?;
                Some(run.id.clone())
            });
            if let Some(run) = run {
                this.window().global::<Details>().set_open(false);
                act(&this, run);
            }
        }
    };
    details.on_own_asked(go_on(rank::open_run));
    details.on_again_asked(go_on(App::ask_to_build_again));
    details.on_leave_asked(go_on(App::ask_to_leave_out));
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

/// The run on this row.
pub fn at(app: &App, index: usize) -> Option<Run> {
    app.data(|data| listed(data.revealed()?).nth(index)?.1.cloned())
}

/// Nothing works on the open benchmark: a run of it that may be given up can be built again or left out.
pub fn is_at_rest(data: &Data) -> bool {
    let open = data.open.as_deref();
    open.is_some_and(|id| !data.is_running(id) && !data.is_changing(id))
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

fn siblings<'a>(experiment: &'a Experiment, run: &'a Run) -> impl Iterator<Item = &'a Run> {
    let runs = experiment.runs.iter();
    runs.filter(move |r| r.version == run.version)
}

fn details_want(app: &App, experiment: &Experiment, run: &Run) -> Option<Want> {
    let (width, height) = app.runs().details_size.get();
    let is_done = run.outcome.state == RunState::Done && width > 0;
    Some(Want {
        path: is_done.then(|| first_shot(experiment, run)).flatten()?,
        width,
        height,
        padded: false,
    })
}

/// Of the open details first, then those of the screen behind them.
pub fn ask_for_pictures(app: &App) {
    let folder = app.runs().folder.borrow().clone();
    let of_details = app.data(|data| {
        let experiment = data.revealed()?;
        let run = experiment.runs.iter().find(|r| r.dir == folder)?;
        details_want(app, experiment, run)
    });
    let behind = match app.screen() {
        Screen::Ranking => ranking::wants(app),
        Screen::Runs => wants(app),
        _ => return,
    };
    app.want(of_details.into_iter().chain(behind).collect());
}

fn wants(app: &App) -> Vec<Want> {
    app.data(|data| {
        let Some(experiment) = data.revealed() else {
            return Vec::new();
        };
        experiment
            .runs
            .iter()
            .filter_map(|run| want(app, experiment, run))
            .collect()
    })
}

/// Asks for the pictures too.
pub fn redraw(app: &App) {
    ask_for_pictures(app);
    draw(app);
    redraw_details(app);
}

/// The run whose details are open.
fn of_details(app: &App) -> Option<Run> {
    if !app.window().global::<Details>().get_open() {
        return None;
    }
    let folder = app.runs().folder.borrow().clone();
    app.data(|d| d.revealed()?.runs.iter().find(|r| r.dir == folder).cloned())
}

/// A look at the store brought something: what the disk says of the run in the details may be old.
pub fn refreshed(app: &App) {
    if let Some(run) = of_details(app) {
        app.runs().may_give_up.set(app.may_give_up(&run));
    }
}

/// Details that are open tell what the run came to since.
pub fn redraw_details(app: &App) {
    if let Some(run) = of_details(app) {
        write_details(app, run);
    }
}

pub fn draw(app: &App) {
    let window = app.window();
    let icons = window.global::<Icons>();
    let rows = app.data(|data| {
        let Some(experiment) = data.revealed() else {
            return Vec::new();
        };
        let running = data.is_running(&experiment.id);
        let row = |(version, run): (&bench::Version, Option<&Run>)| match run {
            Some(run) => row(app, &icons, experiment, run, running),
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

fn row(app: &App, icons: &Icons, experiment: &Experiment, run: &Run, running: bool) -> RunItem {
    let outcome = &run.outcome;
    let at_work = outcome.state == RunState::Building;
    let has_ended = reviews::counts(outcome);
    let time = match outcome.started {
        Some(started) if at_work => words::duration(app.now().saturating_sub(started) as f64),
        _ if has_ended => words::duration(outcome.seconds),
        _ => String::new(),
    };
    let shown = if at_work && running {
        live::render(app, run)
    } else {
        want(app, experiment, run).and_then(|w| app.picture(&w))
    };
    let shown = shown.unwrap_or_default();
    let line = words::run_line(experiment, run, running);
    let doing = live::doing(app, run).filter(|_| at_work && running);
    RunItem {
        heading: false,
        name: words::run(run.number).into(),
        line: doing
            .map_or(line.clone(), |doing| format!("{line}. {doing}"))
            .into(),
        icon: match outcome.state {
            RunState::Waiting if outcome.lost => icons.get_alert(),
            RunState::Waiting => icons.get_clock(),
            RunState::Building => icons.get_play(),
            RunState::Built | RunState::Photographing | RunState::Done => icons.get_check(),
            RunState::Failed => icons.get_alert(),
            RunState::LeftOut => app.window().global::<Glyphs>().get_left_out(),
        },
        live: at_work,
        time: time.into(),
        cost: if has_ended {
            words::cost(outcome.cost_usd)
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
        again: reviews::is_lost(outcome) && !running,
        picture: shown.image,
        ground: shown.ground,
    }
}

pub fn show_details(app: &App, index: usize) {
    if let Some(run) = at(app, index) {
        show_run(app, &run.id);
    }
}

pub fn show_run(app: &App, id: &str) {
    let Some(run) = app.data(|d| d.revealed()?.runs.iter().find(|r| r.id == id).cloned()) else {
        return;
    };
    app.runs().folder.replace(run.dir.clone());
    app.runs().may_give_up.set(app.may_give_up(&run));
    ask_for_pictures(app);
    write_details(app, run);
    app.window().global::<Details>().set_open(true);
}

fn write_details(app: &App, run: Run) {
    let window = app.window();
    let details = window.global::<Details>();
    app.data(|data| {
        let Some(experiment) = data.revealed() else {
            return;
        };
        let mut versions = experiment.versions.iter();
        let version = versions.find(|v| v.id == run.version);
        details.set_title(version.map_or("", |v| v.title.as_str()).into());

        let runs: Vec<_> = siblings(experiment, &run).collect();
        let choices: Vec<_> = runs
            .iter()
            .map(|r| Choice {
                text: words::run(r.number).into(),
                ..Choice::default()
            })
            .collect();
        details.set_siblings(ModelRc::from(choices.as_slice()));
        let at = runs.iter().position(|r| r.id == run.id);
        details.set_sibling(at.map_or(-1, |at| at as i32));

        let shown = details_want(app, experiment, &run)
            .and_then(|w| app.picture(&w))
            .unwrap_or_default();
        details.set_done(run.outcome.state == RunState::Done);
        details.set_picture(shown.image);
        details.set_ground(shown.ground);

        let review = ranking::chosen(app, experiment);
        let score = review.and_then(|r| reviews::score(r, &run.id));
        details.set_scored(score.is_some());
        if let (Some(review), Some(score)) = (review, score) {
            details.set_quality(words::whole(score.quality).into());
            details.set_spread(words::spread(score.spread).into());
            details.set_reviewer(words::reviewer(&review.reviewer).into());
            let marks = [
                ("Shape", score.shape),
                ("Joins", score.joins),
                ("Materials", score.materials),
                ("Details", score.details),
            ]
            .map(|(name, mark)| QualityMark {
                name: name.into(),
                share: mark as f32 / 10.0,
                text: format!("{mark:.1}").into(),
            });
            details.set_marks(ModelRc::from(marks.as_slice()));
            let notes: Vec<_> = score.notes.iter().map(|n| n.as_str().into()).collect();
            details.set_notes(ModelRc::from(notes.as_slice()));
        }

        let running = data.is_running(&experiment.id);
        details.set_text(words::details(experiment, &run, running).into());
        details.set_again(app.runs().may_give_up.get() && is_at_rest(data));

        let own = rank::of_run(experiment, &run);
        details.set_own_action(own.action.into());
        details.set_own_line(own.line.into());
        details.set_own_better(own.better.into());
        details.set_own_worse(own.worse.into());
    });
    details.set_outside(run.outcome.outside.join("\n").into());
}
