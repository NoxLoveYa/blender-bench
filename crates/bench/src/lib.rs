//! Runs a Blender case with several versions of a model and its skills, and keeps what came out. No UI.

mod model;

pub use model::*;

use std::path::{Path, PathBuf};

pub type Result<T> = std::result::Result<T, String>;

/// The folder that holds `cases`, `versions` and `experiments` (docs/ARCHITECTURE.md).
#[derive(Clone)]
pub struct Store {
    root: PathBuf,
}

impl Store {
    pub fn open(root: &Path) -> Result<Self> {
        Ok(Self { root: root.to_path_buf() })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn cases(&self) -> Result<Vec<Case>> {
        todo!()
    }

    pub fn versions(&self) -> Result<Vec<Version>> {
        todo!()
    }

    pub fn save_version(&self, _version: &Version) -> Result<()> {
        todo!()
    }

    /// Newest first.
    pub fn experiments(&self) -> Result<Vec<Experiment>> {
        todo!()
    }

    pub fn experiment(&self, _id: &str) -> Result<Experiment> {
        todo!()
    }

    /// Freezes the case and the skills of every version into the experiment, so later edits do not change it.
    pub fn create(&self, _new: &NewExperiment) -> Result<String> {
        todo!()
    }
}

/// The commits of the skills repo, newest first, for the picker of a version.
pub fn skill_commits(_repo: &Path, _limit: usize) -> Result<Vec<SkillCommit>> {
    todo!()
}

/// One experiment at work on threads of its own. Dropping it stops it.
pub struct Runner;

impl Runner {
    /// Does every run that has no final state yet: also how an experiment goes on after a stop or a crash.
    /// `changed` is called from a worker thread after each change on disk; the caller reads the store again.
    pub fn start(_store: Store, _experiment: &str, _changed: impl Fn() + Send + Sync + 'static) -> Result<Self> {
        todo!()
    }

    /// Ends the processes of this experiment. Runs that were building go back to `Waiting`.
    pub fn stop(&self) {
        todo!()
    }

    pub fn is_running(&self) -> bool {
        todo!()
    }
}