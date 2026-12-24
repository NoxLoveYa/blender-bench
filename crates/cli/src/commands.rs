//! One function for each command.

pub mod compare;
pub mod notes;
pub mod open;
pub mod review;
pub mod runs;
pub mod setup;

use bench::{Experiment, Result, Store};

/// The experiment of the id, with words of its own when there is none.
fn experiment(store: &Store, id: &str) -> Result<Experiment> {
    // As Windows finds the folder, whatever the case of the letters.
    let ids = store.experiment_ids()?;
    if !ids.iter().any(|known| known.eq_ignore_ascii_case(id)) {
        return Err(format!(
            "there is no benchmark \"{id}\": `bbench list` shows them"
        ));
    }
    store.experiment(id)
}
