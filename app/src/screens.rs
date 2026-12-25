//! One module per screen: it writes the global of its screen and does what the screen calls.

pub mod compare;
pub mod home;
pub mod live;
pub mod menu;
mod models;
pub mod new;
pub mod rank;
pub mod ranking;
pub mod review;
pub mod runs;
pub mod turn;
pub mod version;

use std::path::PathBuf;

use bench::{Case, Experiment, Run};
use slint::{Model as _, VecModel};

/// Writes only the rows that changed, so that a list keeps its place, its focus and what is open on it.
pub fn update<T: Clone + PartialEq + 'static>(model: &VecModel<T>, rows: Vec<T>) {
    let kept = model.row_count().min(rows.len());
    for i in (rows.len()..model.row_count()).rev() {
        model.remove(i);
    }
    for (i, row) in rows.into_iter().enumerate() {
        if i >= kept {
            model.push(row);
        } else if model.row_data(i).as_ref() != Some(&row) {
            model.set_row_data(i, row);
        }
    }
}

/// As `update`, for rows that come and go anywhere: each is known by its key, so the others keep their place.
pub fn update_by<T: Clone + PartialEq + 'static, K: PartialEq>(
    model: &VecModel<T>,
    rows: Vec<T>,
    key: impl Fn(&T) -> K,
) {
    for i in (0..model.row_count()).rev() {
        let old = model.row_data(i).map(|old| key(&old));
        if !rows.iter().any(|row| Some(key(row)) == old) {
            model.remove(i);
        }
    }
    let count = rows.len();
    for (i, row) in rows.into_iter().enumerate() {
        match model.row_data(i) {
            Some(old) if key(&old) == key(&row) => {
                if old != row {
                    model.set_row_data(i, row);
                }
            }
            _ => model.insert(i, row),
        }
    }
    // Left behind when two changed places.
    for i in (count..model.row_count()).rev() {
        model.remove(i);
    }
}

/// The picture of this run from an angle of the case.
fn shot(run: &Run, view: &str) -> PathBuf {
    run.dir.join("shots").join(format!("{view}.png"))
}

/// The picture that stands for a run in a list.
fn first_shot(experiment: &Experiment, run: &Run) -> Option<PathBuf> {
    experiment
        .case
        .views
        .first()
        .map(|view| shot(run, &view.name))
}

fn first_reference(case: &Case) -> Option<&PathBuf> {
    case.views.iter().find_map(|view| view.reference.as_ref())
}
