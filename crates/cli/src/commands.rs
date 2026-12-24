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
    let file = store
        .root()
        .join("experiments")
        .join(id)
        .join("experiment.json");
    if !file.is_file() {
        return Err(format!(
            "there is no benchmark \"{id}\": `bbench list` shows them"
        ));
    }
    store.experiment(id)
}
