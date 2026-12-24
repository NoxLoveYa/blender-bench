//! The real thing: files on disk and the runner of `bench`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, MutexGuard};

use bench::{Case, Experiment, NewExperiment, Result, Runner, SkillCommit, Store, Version};
use image::{ImageReader, RgbaImage};

use super::{Changed, Source};

const SKILLS_REPO: &str = r"D:\Project\blender-dev-agents";
/// How many commits the picker of a version offers.
const COMMITS: usize = 40;

pub struct Disk {
    /// Why there is none, else.
    store: Result<Store>,
    runners: Mutex<HashMap<String, Runner>>,
}

impl Disk {
    pub fn open() -> Self {
        let missing = "The folder with the cases and versions was not found. Set BLENDER_BENCH_ROOT to it, then start again.";
        Self {
            store: root()
                .ok_or_else(|| missing.into())
                .and_then(|root| Store::open(&root)),
            runners: Mutex::default(),
        }
    }

    fn store(&self) -> Result<&Store> {
        self.store.as_ref().map_err(Clone::clone)
    }

    fn runners(&self) -> MutexGuard<'_, HashMap<String, Runner>> {
        self.runners.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// `BLENDER_BENCH_ROOT`, else the nearest folder over the exe or the current one that holds the cases and versions.
fn root() -> Option<PathBuf> {
    if let Some(root) = std::env::var_os("BLENDER_BENCH_ROOT") {
        return Some(root.into());
    }
    let starts = [std::env::current_exe(), std::env::current_dir()];
    starts.iter().flatten().find_map(|start| {
        let holds =
            |folder: &&Path| folder.join("cases").is_dir() && folder.join("versions").is_dir();
        start.ancestors().find(holds).map(Path::to_path_buf)
    })
}

impl Source for Disk {
    fn cases(&self) -> Result<Vec<Case>> {
        self.store()?.cases()
    }

    fn cases_dir(&self) -> PathBuf {
        self.store
            .as_ref()
            .map_or_else(|_| PathBuf::new(), |s| s.root().join("cases"))
    }

    fn versions(&self) -> Result<Vec<Version>> {
        self.store()?.versions()
    }

    fn save_version(&self, version: &Version) -> Result<()> {
        self.store()?.save_version(version)
    }

    fn commits(&self) -> Result<Vec<SkillCommit>> {
        let repo = std::env::var_os("BENCH_SKILLS_REPO").unwrap_or_else(|| SKILLS_REPO.into());
        bench::skill_commits(Path::new(&repo), COMMITS)
    }

    fn experiments(&self) -> Result<Vec<Experiment>> {
        self.store()?.experiments()
    }

    fn create(&self, new: &NewExperiment) -> Result<String> {
        self.store()?.create(new)
    }

    fn start(&self, id: &str, changed: Changed) -> Result<()> {
        if self.runners().get(id).is_some_and(Runner::is_running) {
            return Ok(());
        }
        let runner = Runner::start(self.store()?.clone(), id, move || changed())?;
        // Kept until the lock is free: the old one ends its thread when it goes.
        let _old = self.runners().insert(id.to_owned(), runner);
        Ok(())
    }

    fn stop(&self, id: &str) {
        // Not under the lock: it waits for the processes, and `running` is asked from the UI thread.
        let runner = self.runners().remove(id);
        if let Some(runner) = runner {
            runner.stop();
        }
    }

    fn stop_all(&self) {
        let all = std::mem::take(&mut *self.runners());
        all.values().for_each(Runner::stop);
    }

    fn running(&self) -> Vec<String> {
        let runners = self.runners();
        let at_work = runners.iter().filter(|(_, runner)| runner.is_running());
        at_work.map(|(id, _)| id.clone()).collect()
    }

    fn picture(&self, path: &Path, _side: u32) -> Result<RgbaImage> {
        // By its content: a reference may have the wrong ending.
        let picture = ImageReader::open(path)
            .and_then(ImageReader::with_guessed_format)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let picture = picture
            .decode()
            .map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(picture.into_rgba8())
    }

    fn open_folder(&self, folder: &Path) -> Result<()> {
        if !folder.is_dir() {
            return Err(format!("The folder {} is not there.", folder.display()));
        }
        let opened = Command::new("explorer.exe").arg(folder).spawn();
        opened
            .map(drop)
            .map_err(|e| format!("The folder did not open: {e}"))
    }
}
