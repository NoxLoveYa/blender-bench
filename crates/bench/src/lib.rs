//! Runs a Blender case with several versions of a model and its skills, and keeps what came out. No UI.

/// Says on stderr what is no failure of a request, such as a file that could not be removed.
macro_rules! aside {
    ($($text:tt)*) => {
        if !crate::QUIET.load(std::sync::atomic::Ordering::Relaxed) {
            eprintln!($($text)*);
        }
    };
}

mod agent;
mod claude;
mod codex;
mod convert;
mod detach;
pub mod figures;
mod files;
mod freeze;
mod glb;
mod judgement;
mod lent;
mod letters;
mod listing;
mod live;
mod model;
mod models;
mod outside;
mod owned;
mod places;
mod process;
mod prompt;
mod providers;
mod remove;
mod renders;
mod result;
mod reviews;
mod runner;
mod store;
mod textures;
mod worker;
mod written;

pub use agent::blender;
pub use convert::{Converter, Pace, Want};
pub use detach::{ascii, launch};
pub use freeze::{set_skills_repo, skills_repo};
pub use letters::letter;
pub use live::{Activity, Follower, Step};
pub use model::*;
pub use models::{Models, Snapshot, Snapshots};
pub use places::{DEFAULT_LIMIT, MOST_PLACES, jobs_at_work, limit, set_limit, state_dir, testing};
pub use providers::{MODELS, OfferedModel, Provider};
pub use renders::Renders;
pub use reviews::{MOST_SESSIONS, PASSES, cached as review_cached, reviewers, spent_reason};
pub use runner::may_give_up;
pub use store::EFFORTS;
/// For the test with the real Blender, which notes what is opened.
#[doc(hidden)]
pub use textures::answer as answer_textures;

use runner::Start;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::SystemTime;

pub type Result<T> = std::result::Result<T, String>;

static QUIET: AtomicBool = AtomicBool::new(false);

/// For a program whose stderr is read as JSON: asides would garble it, and can name a run of a blind benchmark. The
/// background process of a benchmark still writes its own to its log.
pub fn no_asides() {
    QUIET.store(true, Ordering::Relaxed);
}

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

    /// The store of this PC: `BLENDER_BENCH_ROOT`, else the folder with `cases` and `versions` over the exe, the
    /// source it was built from or the current folder.
    pub fn find() -> Result<Self> {
        let root = store::find_root().ok_or(
            "The folder with the cases and versions was not found. Set BLENDER_BENCH_ROOT to it.",
        )?;
        Self::open(&root)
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

    /// As `save_version`, but never over a version that is there.
    pub fn add_version(&self, version: &Version) -> Result<()> {
        store::add_version(self, version)
    }

    /// New benchmarks cannot use it any more. Those that are made keep their own copy of it.
    pub fn remove_version(&self, id: &str) -> Result<()> {
        store::remove_version(self, id)
    }

    /// Copies the files of a new case into the store.
    pub fn add_case(&self, new: &NewCase) -> Result<Case> {
        store::add_case(self, new)
    }

    /// The ids of all experiments, also of those that do not read.
    pub fn experiment_ids(&self) -> Result<Vec<String>> {
        store::ids(self)
    }

    /// As `experiments`, and apart the folders that do not read.
    pub fn scan_experiments(&self) -> Result<(Vec<Experiment>, Vec<Damaged>)> {
        store::scan(self)
    }

    /// Newest first.
    pub fn experiments(&self) -> Result<Vec<Experiment>> {
        store::experiments(self)
    }

    pub fn experiment(&self, id: &str) -> Result<Experiment> {
        store::experiment(self, id)
    }

    /// `Experiment::hides_names` of the benchmark of this id, also of a damaged one: there only what can still be read
    /// says that nothing is hidden, so one of which that cannot be told counts as blind. False where there is none.
    pub fn hides_names(&self, id: &str) -> bool {
        store::hides_names(self, id)
    }

    /// What `create` would refuse, without making anything; else the case and the versions it would freeze.
    pub fn check(&self, new: &NewExperiment) -> Result<(Case, Vec<Version>)> {
        freeze::check(self, new)
    }

    /// Freezes the case and the skills of every version into the experiment, so later edits do not change it.
    pub fn create(&self, new: &NewExperiment) -> Result<String> {
        let id = freeze::create(self, new)?;
        store::mark_published(&self.experiment_dir(&id));
        Ok(id)
    }

    /// Does every run that is left, in a background process of its own: it goes on when the caller ends. Also how a
    /// benchmark continues after a stop or a crash. Returns once that process has the benchmark, or says why it has not.
    /// `asked` is when the user or the agent asked for it: a `stop` that came later wins.
    pub fn start(&self, id: &str, asked: SystemTime) -> Result<()> {
        worker::start(self, id, Start::Continue, asked)
    }

    /// Builds a `lost` or cut run anew and does what else is left, as `start`. It spends one more session. What the
    /// old session left is removed only once no `stop` wins over this call.
    pub fn build_again(&self, id: &str, run: &str, asked: SystemTime) -> Result<()> {
        worker::start(self, id, Start::Again(run), asked)
    }

    /// Ends a `lost` or cut run without paying for it again: it becomes `State::LeftOut`, for good. Only while nothing
    /// works on the benchmark. It starts nothing.
    pub fn leave_out(&self, id: &str, run: &str) -> Result<()> {
        runner::leave_out(self, id, run)
    }

    /// The owner's ranking and notes: the stored one, or a new one that holds only the letters of the results, drawn
    /// now and kept. All pictures must be there.
    pub fn judge(&self, id: &str) -> Result<Judgement> {
        judgement::judge(self, id)
    }

    /// Writes the grades, the order and the notes, for drafts and later notes, and gives what is stored now: take
    /// its `changed` for the next call. With grades the stored `order` is the one they give, and the given one is not
    /// used; taking back the last grade leaves no order. `ranked`, `blind` and `skipped` stay as stored, and after
    /// `ranked` the grades, the order and the letters cannot change. Refused when another save came after the one that
    /// `judgement` was read from, and for a grade outside `GRADES`, of a run without a letter or of a run twice.
    pub fn save_judgement(&self, id: &str, judgement: &Judgement) -> Result<Judgement> {
        judgement::save(self, id, judgement)
    }

    /// `save_judgement` that also submits the ranking. With grades, every lettered result needs one; without any, at
    /// least a favourite in `order`. Once per benchmark.
    pub fn submit_ranking(&self, id: &str, judgement: &Judgement) -> Result<Judgement> {
        judgement::submit(self, id, judgement)
    }

    /// The owner sees the names without ranking, and can still rank later, not blind. In one write with that, it
    /// saves `judgement` as `save_judgement` does, and is refused as that is.
    pub fn skip_ranking(&self, id: &str, judgement: &Judgement) -> Result<Judgement> {
        judgement::skip(self, id, judgement)
    }

    /// Rewrites what a preview of 0.2.0 stored with grades, so that programs before 0.2.0 cannot drop them: the window
    /// does it once. What this version writes is safe from them.
    pub fn protect_grades(&self) -> Result<()> {
        judgement::protect(self)
    }

    /// Asks for a blind review of a finished benchmark and starts the background process if none runs; gives the id
    /// of the review. No review is ever overwritten: each call adds one. `by` is empty for the user; `asked`
    /// as in `start`.
    pub fn review(
        &self,
        id: &str,
        reviewer: &Reviewer,
        by: &str,
        asked: SystemTime,
    ) -> Result<String> {
        worker::review(self, id, reviewer, by, asked)
    }

    /// Removes a benchmark for good: its folder, the work folders of its runs and reviews and what Claude Code or Codex
    /// still keep of its sessions. The case and the versions stay. Refused, with nothing changed, while anything works
    /// on it or another program has one of its files open. An error after it left the list says what is left, which a
    /// later removal or `finish_removals` takes away. It starts nothing and costs nothing.
    pub fn remove_experiment(&self, id: &str) -> Result<()> {
        remove::remove(self, id)
    }

    /// Finishes the removals that a crash or an error cut short.
    pub fn finish_removals(&self) -> Result<()> {
        remove::finish_all(self)
    }

    /// Stops a benchmark, whoever started it, and waits until its processes are gone. None at work is no error. A
    /// start asked for before the stop starts nothing, also one that has not got that far.
    pub fn stop(&self, id: &str) -> Result<()> {
        worker::stop(self, id)
    }

    /// Whether any process works on it now. Quick: a look at its lock.
    pub fn is_running(&self, id: &str) -> bool {
        worker::is_running(self, id)
    }

    /// As `is_running`, and also while a request for it is under way.
    pub fn is_starting_or_running(&self, id: &str) -> bool {
        worker::is_starting_or_at_work(&self.experiment_dir(id))
    }

    /// Whether `stop` ended the last work on it.
    pub fn was_stopped(&self, id: &str) -> bool {
        worker::was_stopped(self, id)
    }
}

/// Every program that calls `Store::start` calls this first in `main`. `Store::start` starts the same exe again as the
/// background process; there this does the work and returns true, and `main` ends.
pub fn is_worker() -> bool {
    worker::run_if_asked()
}

/// The commits of the skills repo, newest first, for the picker of a version.
pub fn skill_commits(repo: &Path, limit: usize) -> Result<Vec<SkillCommit>> {
    freeze::skill_commits(repo, limit)
}

/// One experiment at work on threads of its own. Dropping it stops it.
struct Runner {
    stop: Arc<AtomicBool>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl Runner {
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

    /// Waits until the work is done, without stopping it.
    fn join(&self) {
        let mut thread = self.thread.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(thread) = thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        self.stop();
    }
}
