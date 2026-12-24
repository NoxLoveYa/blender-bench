//! The owner's blind ranking and notes: `experiments/<id>/judgement.json`.

use std::path::Path;

use crate::figures::Counts;
use crate::files::read_json;
use crate::{Experiment, Judgement, Result, State, Store};

const FILE: &str = "judgement.json";

impl Experiment {
    /// Whether nobody is to be told who made which result: it waits for the owner's blind ranking, all pictures are
    /// there, and the owner has neither ranked nor skipped. With no picture at all there is nothing to rank.
    pub fn hides_names(&self) -> bool {
        let decided = self
            .judgement
            .as_ref()
            .is_some_and(|j| j.ranked.is_some() || j.skipped.is_some());
        self.human_first
            && !decided
            && Counts::of(self).is_finished()
            && self.runs.iter().any(|r| r.outcome.state == State::Done)
    }
}

impl Judgement {
    /// Whether the owner wrote a note; a ranking alone is none.
    pub fn has_notes(&self) -> bool {
        let written = |a: &str, b: &str| !a.trim().is_empty() || !b.trim().is_empty();
        !self.overall.trim().is_empty()
            || self.runs.iter().any(|n| written(&n.better, &n.worse))
            || self.versions.iter().any(|n| written(&n.better, &n.worse))
    }
}

/// The one of the experiment in this folder, if the owner has one.
pub fn read(experiment: &Path) -> Result<Option<Judgement>> {
    let file = experiment.join(FILE);
    file.is_file().then(|| read_json(&file)).transpose()
}

pub fn judge(store: &Store, id: &str) -> Result<Judgement> {
    todo!()
}

pub fn save(store: &Store, id: &str, given: &Judgement) -> Result<Judgement> {
    todo!()
}

pub fn submit(store: &Store, id: &str, given: &Judgement) -> Result<Judgement> {
    todo!()
}

pub fn skip(store: &Store, id: &str) -> Result<Judgement> {
    todo!()
}
