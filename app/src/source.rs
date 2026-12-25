//! Where the window gets its data: the store on disk, or the demo. Nothing else in the app knows which one it is.

mod demo;
mod store;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use bench::{
    Activity, Case, Experiment, Judgement, NewExperiment, Result, Reviewer, Run, SkillCommit,
    Snapshot, Version,
};
use image::RgbaImage;

pub use demo::Demo;
pub use store::Disk;

/// Every call may take a while, so all are made off the UI thread, but `may_give_up`.
pub trait Source: Send + Sync {
    fn cases(&self) -> Result<Vec<Case>>;
    fn cases_dir(&self) -> PathBuf;
    fn versions(&self) -> Result<Vec<Version>>;
    /// Never over a version that has the id.
    fn add_version(&self, version: &Version) -> Result<()>;
    /// The benchmarks made with it keep their copy.
    fn remove_version(&self, id: &str) -> Result<()>;
    fn commits(&self) -> Result<Vec<SkillCommit>>;
    /// The folder that holds the skills and the agent prompt.
    fn skills_repo(&self) -> Result<PathBuf>;
    fn set_skills_repo(&self, repo: &Path) -> Result<()>;
    /// Of every experiment, in any order.
    fn ids(&self) -> Result<Vec<String>>;
    /// Another number after each change of the experiment's files. Quick: it reads none of them.
    fn mark(&self, id: &str) -> u64;
    fn experiment(&self, id: &str) -> Result<Experiment>;
    /// Where its files are, also when they do not read.
    fn folder(&self, id: &str) -> PathBuf;
    /// The benchmark and all that is its own, for good: `bench::Store::remove_experiment`.
    fn remove_experiment(&self, id: &str) -> Result<()>;
    fn create(&self, new: &NewExperiment) -> Result<String>;
    /// Does every run that is left, in the background, also after this window is gone. `asked` is the moment of the
    /// click, here and below: a stop that came later wins.
    fn start(&self, id: &str, asked: SystemTime) -> Result<()>;
    /// Whether the run is lost or was cut: only such a one is built again or left out. Quick, but it reads the disk.
    fn may_give_up(&self, run: &Run) -> bool;
    /// Builds a run anew that `may_give_up`, and does what else is left.
    fn build_again(&self, id: &str, run: &str, asked: SystemTime) -> Result<()>;
    /// Ends a run that `may_give_up` without building it: it counts for nothing, for good. Only while nothing is at
    /// work; it starts nothing.
    fn leave_out(&self, id: &str, run: &str) -> Result<()>;
    /// Asks the reviewer for one more review of a finished benchmark, which starts in the background. Gives its id.
    fn review(&self, id: &str, reviewer: &Reviewer, asked: SystemTime) -> Result<String>;
    /// The owner's ranking and notes, as `bench::Store` keeps them: the letters are drawn when it is asked for the first
    /// time. Each write gives what is stored now, for the next one.
    fn judge(&self, id: &str) -> Result<Judgement>;
    fn save_judgement(&self, id: &str, judgement: &Judgement) -> Result<Judgement>;
    /// Fixes the order, and saves the notes with it.
    fn submit_ranking(&self, id: &str, judgement: &Judgement) -> Result<Judgement>;
    /// The names may show without a ranking. Saves the notes with it, in the same write.
    fn skip_ranking(&self, id: &str, judgement: &Judgement) -> Result<Judgement>;
    /// Whoever started it.
    fn stop(&self, id: &str) -> Result<()>;
    /// Quick.
    fn is_running(&self, id: &str) -> bool;
    /// What each build at work of this benchmark does now, by the id of its run. A window that shows it asks once a
    /// second.
    fn activity(&self, experiment: &Experiment) -> HashMap<String, Activity>;
    /// The latest render that this build at work made for itself, only when it is another than at the last call; with
    /// `anew` in any case. Right after an `activity` that had the build. `side` as in `picture`.
    fn render(&self, run: &Run, anew: bool, side: u32) -> Option<RgbaImage>;
    /// A copy of the model that this build at work has written so far, only when its bytes are others than at the last
    /// call; with `anew` in any case. Right after an `activity` that had the build.
    fn model_so_far(&self, run: &Run, anew: bool) -> Option<Snapshot>;
    /// Whether a `.blend` of a build at work may be converted for `model_so_far`: only while a page shows the models.
    /// Not allowed, what is under way ends. Quick.
    fn allow_converting(&self, _allowed: bool) {}
    /// The app ends: no copy of a model stays.
    fn finish(&self) {}
    /// How many jobs may run at once on this PC.
    fn limit(&self) -> u32;
    /// `side` is how large it will be shown, for a source that draws it.
    fn picture(&self, path: &Path, side: u32) -> Result<RgbaImage>;
    /// The model of the run in this folder, a `.glb` file. `None` while it has none.
    fn model(&self, run: &Path) -> Option<PathBuf>;
    fn open_folder(&self, folder: &Path) -> Result<()>;
}
