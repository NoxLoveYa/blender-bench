//! The benchmarks, newest first.

use std::cell::Cell;
use std::rc::Rc;

use bench::{Experiment, State as RunState};
use slint::{ComponentHandle as _, ModelRc, VecModel};

use super::{first_shot, update};
use crate::App;
use crate::app::Data;
use crate::pictures::Want;
use crate::ui::{Home, HomeRow, Icons};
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
        let id = this.data(|d| d.experiments.get(i as usize).map(|e| e.id.clone()));
        if let Some(id) = id {
            this.open(&id);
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

/// One finished result of each of the first versions; `None` for a version without one.
fn wants(app: &App, experiment: &Experiment) -> Vec<Option<Want>> {
    let (width, height) = app.home().size.get();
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
    experiment
        .versions
        .iter()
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
    let (rows, running) = app.data(|data| {
        let row = |experiment| row(app, data, &icons, experiment);
        (
            data.experiments.iter().map(row).collect::<Vec<_>>(),
            data.running.len(),
        )
    });
    let home = window.global::<Home>();
    home.set_sub(words::benchmarks(rows.len(), running).into());
    update(&app.home().rows, rows);
}

fn row(app: &App, data: &Data, icons: &Icons, experiment: &Experiment) -> HomeRow {
    let counts = Counts::of(experiment);
    let (state, icon) = if data.is_running(&experiment.id) {
        ("Running", icons.get_play())
    } else if counts.is_finished() {
        ("Finished", icons.get_check_circle())
    } else if counts.done + counts.failed == 0 {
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
        title: experiment.title.as_str().into(),
        case: experiment.case.title.as_str().into(),
        versions: words::list(experiment.versions.iter().map(|v| v.title.as_str())).into(),
        state: state.into(),
        icon,
        progress: words::progress(counts).into(),
        share: counts.share(),
        when: words::ago(app.now().saturating_sub(experiment.created)).into(),
        pictures: shown.len() as i32,
        first: picture(0),
        second: picture(1),
        third: picture(2),
        ground: shown
            .iter()
            .find(|s| s.image.size().width > 0)
            .map(|s| s.ground)
            .unwrap_or_default(),
    }
}
