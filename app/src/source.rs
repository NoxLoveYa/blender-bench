//! Where the window gets its data: the store on disk, or the demo. Nothing else in the app knows which one it is.

mod demo;
mod store;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use bench::{Case, Experiment, NewExperiment, Result, SkillCommit, Version};
use image::RgbaImage;

pub use demo::Demo;
pub use store::Disk;

/// Called from any thread after each change of an experiment.
pub type Changed = Arc<dyn Fn() + Send + Sync>;

/// Every call may take a while, so all but `running` are made off the UI thread.
pub trait Source: Send + Sync {
    fn cases(&self) -> Result<Vec<Case>>;
    fn cases_dir(&self) -> PathBuf;
    fn versions(&self) -> Result<Vec<Version>>;
    fn save_version(&self, version: &Version) -> Result<()>;
    fn commits(&self) -> Result<Vec<SkillCommit>>;
    /// Newest first.
    fn experiments(&self) -> Result<Vec<Experiment>>;
    fn create(&self, new: &NewExperiment) -> Result<String>;
    /// Does every run that is left.
    fn start(&self, id: &str, changed: Changed) -> Result<()>;
    fn stop(&self, id: &str);
    fn stop_all(&self);
    /// The experiments at work.
    fn running(&self) -> Vec<String>;
    /// `side` is how large it will be shown, for a source that draws it.
    fn picture(&self, path: &Path, side: u32) -> Result<RgbaImage>;
    fn open_folder(&self, folder: &Path) -> Result<()>;
}
