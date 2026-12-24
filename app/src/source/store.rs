//! The real thing: the store of `bench` on disk.

use std::fs::{self, Metadata};
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

use bench::{
    Case, Experiment, Judgement, NewExperiment, Result, Reviewer, SkillCommit, Store, Version,
};
use image::{ImageReader, RgbaImage};

use super::Source;

const SKILLS_REPO: &str = r"D:\Project\blender-dev-agents";
/// How many commits the picker of a version offers.
const COMMITS: usize = 40;

pub struct Disk {
    /// Why there is none, else.
    store: Result<Store>,
}

impl Disk {
    pub fn open() -> Self {
        Self {
            store: Store::find(),
        }
    }

    pub fn at(root: &Path) -> Self {
        Self {
            store: Store::open(root),
        }
    }

    fn store(&self) -> Result<&Store> {
        self.store.as_ref().map_err(Clone::clone)
    }

    /// The folder of all experiments.
    fn experiments_dir(&self) -> Result<PathBuf> {
        Ok(self.store()?.root().join("experiments"))
    }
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

    fn add_version(&self, version: &Version) -> Result<()> {
        self.store()?.add_version(version)
    }

    fn commits(&self) -> Result<Vec<SkillCommit>> {
        let repo = std::env::var_os("BENCH_SKILLS_REPO").unwrap_or_else(|| SKILLS_REPO.into());
        bench::skill_commits(Path::new(&repo), COMMITS)
    }

    fn ids(&self) -> Result<Vec<String>> {
        let folder = self.experiments_dir()?;
        let entries = match fs::read_dir(&folder) {
            Ok(entries) => entries,
            // The first benchmark makes it.
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(format!("{}: {e}", folder.display())),
        };
        // `experiment.json` is written last, so one without it is half made.
        Ok(entries
            .flatten()
            .filter(|entry| entry.path().join("experiment.json").is_file())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect())
    }

    /// Each outcome, review and judgement is written as a new file, so its time and size tell.
    fn mark(&self, id: &str) -> u64 {
        let Ok(folder) = self.experiments_dir().map(|all| all.join(id)) else {
            return 0;
        };
        let mut hash = DefaultHasher::new();
        let mut add = |file: PathBuf| {
            let of = |m: Metadata| (m.modified().ok(), m.len());
            let file_mark = fs::metadata(&file).ok().map(of);
            (file, file_mark).hash(&mut hash);
        };
        add(folder.join("experiment.json"));
        add(folder.join("judgement.json"));
        for (all, file) in [("runs", "outcome.json"), ("reviews", "review.json")] {
            let entries = fs::read_dir(folder.join(all)).into_iter().flatten();
            for entry in entries.flatten() {
                add(entry.path().join(file));
            }
        }
        hash.finish()
    }

    fn experiment(&self, id: &str) -> Result<Experiment> {
        self.store()?.experiment(id)
    }

    fn folder(&self, id: &str) -> PathBuf {
        self.experiments_dir().unwrap_or_default().join(id)
    }

    fn create(&self, new: &NewExperiment) -> Result<String> {
        self.store()?.create(new)
    }

    fn start(&self, id: &str, asked: SystemTime) -> Result<()> {
        self.store()?.start(id, asked)
    }

    fn build_again(&self, id: &str, run: &str, asked: SystemTime) -> Result<()> {
        self.store()?.build_again(id, run, asked)
    }

    fn review(&self, id: &str, reviewer: &Reviewer, asked: SystemTime) -> Result<String> {
        self.store()?.review(id, reviewer, "", asked)
    }

    fn judge(&self, id: &str) -> Result<Judgement> {
        self.store()?.judge(id)
    }

    fn save_judgement(&self, id: &str, judgement: &Judgement) -> Result<Judgement> {
        self.store()?.save_judgement(id, judgement)
    }

    fn submit_ranking(&self, id: &str, judgement: &Judgement) -> Result<Judgement> {
        self.store()?.submit_ranking(id, judgement)
    }

    fn skip_ranking(&self, id: &str) -> Result<Judgement> {
        self.store()?.skip_ranking(id)
    }

    fn stop(&self, id: &str) -> Result<()> {
        self.store()?.stop(id)
    }

    fn is_running(&self, id: &str) -> bool {
        self.store().is_ok_and(|store| store.is_running(id))
    }

    fn limit(&self) -> u32 {
        bench::limit()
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
