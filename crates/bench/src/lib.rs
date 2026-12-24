//! Runs a Blender case with several versions of a model and its skills, and keeps what came out. No UI.

mod claude;
mod files;
mod freeze;
mod model;
mod outside;
mod process;
mod prompt;
mod result;
mod runner;
mod store;

pub use model::*;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

pub type Result<T> = std::result::Result<T, String>;

/// The folder that holds `cases`, `versions` and `experiments` (docs/ARCHITECTURE.md).
#[derive(Clone)]
pub struct Store {
    root: PathBuf,
}

impl Store {
    pub fn open(root: &Path) -> Result<Self> {
        // Absolute, because builds run in another folder; not canonical, because `\\?\` upsets other programs.
        let root = std::path::absolute(root).map_err(|e| format!("{}: {e}", root.display()))?;
        Ok(Self { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn cases(&self) -> Result<Vec<Case>> {
        store::cases(self)
    }

    pub fn versions(&self) -> Result<Vec<Version>> {
        store::versions(self)
    }

    pub fn save_version(&self, version: &Version) -> Result<()> {
        store::save_version(self, version)
    }

    /// Newest first.
    pub fn experiments(&self) -> Result<Vec<Experiment>> {
        store::experiments(self)
    }

    pub fn experiment(&self, id: &str) -> Result<Experiment> {
        store::experiment(self, id)
    }

    /// Freezes the case and the skills of every version into the experiment, so later edits do not change it.
    pub fn create(&self, new: &NewExperiment) -> Result<String> {
        freeze::create(self, new)
    }
}

/// The commits of the skills repo, newest first, for the picker of a version.
pub fn skill_commits(repo: &Path, limit: usize) -> Result<Vec<SkillCommit>> {
    freeze::skill_commits(repo, limit)
}

/// One experiment at work on threads of its own. Dropping it stops it.
pub struct Runner {
    stop: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl Runner {
    /// Does every run that has no final state yet: also how an experiment goes on after a stop or a crash.
    /// `changed` is called from a worker thread after each change on disk; the caller reads the store again.
    pub fn start(
        store: Store,
        experiment: &str,
        changed: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self> {
        runner::start(store, experiment, Box::new(changed))
    }

    /// Ends the processes of this experiment. Runs that were building go back to `Waiting`.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        // A call from `changed` is on a worker, which must not wait for itself.
        if std::thread::current().name() == Some(runner::THREAD) {
            return;
        }
        // Locked until the end, so that a second caller also returns only when the processes are gone.
        let mut thread = self.thread.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(thread) = thread.take() {
            let _ = thread.join();
        }
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        self.stop();
    }
}
