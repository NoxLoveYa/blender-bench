//! A store on disk for the tests, in which nothing is ever built or reviewed.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use bench::{
    Activity, Case, Experiment, Judgement, NewExperiment, Result, Reviewer, Run, SkillCommit,
    Snapshot, Snapshots, Version,
};
use blender_bench::source::{Disk, Source};
use image::RgbaImage;
use nuk::testing;

use crate::support::{NOW, Opened};

/// A real store in a folder of its own. What runs is only told, not done.
pub struct Bench {
    disk: Disk,
    pub root: PathBuf,
    pub running: Mutex<Vec<String>>,
    pub stopped: Mutex<Vec<String>>,
    /// The benchmark and the run of each `build_again`.
    pub built_again: Mutex<Vec<(String, String)>>,
    /// The same of each `leave_out`.
    pub left_out: Mutex<Vec<(String, String)>>,
    /// The experiments that were read.
    pub read: Mutex<Vec<String>>,
    /// The benchmarks whose agents were looked at.
    pub looked: Mutex<Vec<String>>,
    /// What each `allow_converting` said.
    pub converting: Mutex<Vec<bool>>,
    /// What a build does now, by its run, in place of what its log tells.
    pub doing: Mutex<HashMap<String, Activity>>,
    /// Held by a test: a look at the agents hangs.
    pub hangs: Mutex<()>,
    /// The runs whose renders were asked for.
    pub asked: Mutex<Vec<String>>,
    /// What a build at work rendered since the last look, by its run.
    pub renders: Mutex<HashMap<String, RgbaImage>>,
    /// The folders of the runs whose models were asked for.
    pub models: Mutex<Vec<PathBuf>>,
    /// Held by a test: asking for a model hangs, as reading a large one takes its time.
    pub slow: Mutex<()>,
    /// The model that a build at work has written so far, by its run.
    pub so_far: Mutex<HashMap<String, Vec<u8>>>,
    /// What was given of those last.
    given: Mutex<HashMap<String, Vec<u8>>>,
    copies: Snapshots,
    /// Why nothing can be saved, started, stopped or given up now; "" when it can.
    pub refuses: Mutex<&'static str>,
    /// What another window writes about all of it just as the names are shown: the answer to the skip holds it.
    pub with_skip: Mutex<&'static str>,
    /// While a test holds it, a removal does not end.
    pub removal: Mutex<()>,
}

impl Bench {
    pub fn new(name: &str) -> Arc<Self> {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("live-{name}"));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        Arc::new(Self::at(root))
    }

    /// One that is there already.
    pub fn at(root: PathBuf) -> Self {
        Self {
            disk: Disk::at(&root),
            so_far: Mutex::default(),
            given: Mutex::default(),
            copies: Snapshots::new(&root.join("copies")).unwrap(),
            root,
            running: Mutex::default(),
            stopped: Mutex::default(),
            built_again: Mutex::default(),
            left_out: Mutex::default(),
            read: Mutex::default(),
            looked: Mutex::default(),
            converting: Mutex::default(),
            doing: Mutex::default(),
            hangs: Mutex::default(),
            asked: Mutex::default(),
            renders: Mutex::default(),
            models: Mutex::default(),
            slow: Mutex::default(),
            refuses: Mutex::default(),
            with_skip: Mutex::default(),
            removal: Mutex::default(),
        }
    }

    /// As another process does it: `experiment.json` comes last.
    pub fn add(&self, id: &str, title: &str, by: &str, age: u64, running: bool) {
        let folder = self.root.join("experiments").join(id);
        fs::create_dir_all(folder.join("case")).unwrap();
        fs::create_dir_all(folder.join("versions/opus")).unwrap();
        for run in ["opus-1", "opus-2"] {
            fs::create_dir_all(folder.join("runs").join(run)).unwrap();
        }
        fs::write(
            folder.join("case/case.json"),
            r#"{"title":"Crate","minutes":30,"views":[]}"#,
        )
        .unwrap();
        fs::write(
            folder.join("versions/opus/version.json"),
            r#"{"title":"Opus","model":"claude-opus-5-6","effort":"high","skills":"none"}"#,
        )
        .unwrap();
        let created = NOW - age;
        fs::write(
            folder.join("experiment.json"),
            format!(
                r#"{{"title":"{title}","by":"{by}","created":{created},"parallel":1,"case":"crate","versions":["opus"],"runs":["opus-1","opus-2"]}}"#
            ),
        )
        .unwrap();
        if running {
            self.running.lock().unwrap().push(id.into());
        }
    }

    /// Two finished builds that wait for the blind ranking of the user.
    pub fn add_blind(&self, id: &str) {
        self.add(id, "Which one?", "", 100, false);
        let file = self
            .root
            .join("experiments")
            .join(id)
            .join("experiment.json");
        let json = fs::read_to_string(&file).unwrap();
        let json = json.replacen('{', r#"{"human_first":true,"mixed":true,"#, 1);
        fs::write(&file, json).unwrap();
        for run in ["opus-1", "opus-2"] {
            self.write_outcome(id, run, r#"{"state":"done","seconds":60}"#);
        }
    }

    fn allowed(&self) -> Result<()> {
        match *self.refuses.lock().unwrap() {
            "" => Ok(()),
            why => Err(why.into()),
        }
    }

    pub fn set_running(&self, id: &str, running: bool) {
        let mut all = self.running.lock().unwrap();
        all.retain(|r| r != id);
        if running {
            all.push(id.into());
        }
    }

    pub fn write_review(&self, id: &str, json: &str) {
        let folder = self.root.join("experiments").join(id);
        let folder = folder.join("reviews/review-1");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("new"), json).unwrap();
        fs::rename(folder.join("new"), folder.join("review.json")).unwrap();
    }

    /// What is no model, but lies where one does. Returns its path.
    pub fn write_model(&self, id: &str, run: &str) -> PathBuf {
        let folder = self.root.join("experiments").join(id);
        let folder = folder.join("runs").join(run).join("out");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("model.glb"), "glTF").unwrap();
        folder.join("model.glb")
    }

    pub fn write_outcome(&self, id: &str, run: &str, json: &str) {
        let folder = self
            .root
            .join("experiments")
            .join(id)
            .join("runs")
            .join(run);
        fs::write(folder.join("new"), json).unwrap();
        fs::rename(folder.join("new"), folder.join("outcome.json")).unwrap();
    }
}

impl Source for Bench {
    fn cases(&self) -> Result<Vec<Case>> {
        self.disk.cases()
    }
    fn cases_dir(&self) -> PathBuf {
        self.disk.cases_dir()
    }
    fn versions(&self) -> Result<Vec<Version>> {
        self.disk.versions()
    }
    fn add_version(&self, version: &Version) -> Result<()> {
        self.disk.add_version(version)
    }
    fn remove_version(&self, id: &str) -> Result<()> {
        self.disk.remove_version(id)
    }
    fn commits(&self) -> Result<Vec<SkillCommit>> {
        Ok(Vec::new())
    }
    fn skills_repo(&self) -> Result<PathBuf> {
        self.disk.skills_repo()
    }
    fn set_skills_repo(&self, repo: &Path) -> Result<()> {
        self.disk.set_skills_repo(repo)
    }
    fn ids(&self) -> Result<Vec<String>> {
        // As the engine does it: also one whose main file is gone, but not the folder of its locks.
        let folders = fs::read_dir(self.root.join("experiments"));
        let folders = folders.into_iter().flatten().flatten();
        Ok(folders
            .map(|f| f.file_name().to_string_lossy().into_owned())
            // No id starts with a dot: the engine's own folders there do.
            .filter(|name| !name.starts_with('.'))
            .collect())
    }
    fn mark(&self, id: &str) -> u64 {
        self.disk.mark(id)
    }
    fn experiment(&self, id: &str) -> Result<Experiment> {
        self.read.lock().unwrap().push(id.into());
        self.disk.experiment(id)
    }
    fn folder(&self, id: &str) -> PathBuf {
        self.disk.folder(id)
    }
    /// No benchmark here notes a work folder, so nothing outside the store is looked at.
    fn remove_experiment(&self, id: &str) -> Result<()> {
        let _wait = self.removal.lock().unwrap_or_else(|e| e.into_inner());
        self.allowed()?;
        self.disk.remove_experiment(id)
    }
    fn create(&self, new: &NewExperiment) -> Result<String> {
        self.disk.create(new)
    }
    fn start(&self, id: &str, _asked: SystemTime) -> Result<()> {
        self.allowed()?;
        self.running.lock().unwrap().push(id.into());
        Ok(())
    }
    fn may_give_up(&self, run: &Run) -> bool {
        self.disk.may_give_up(run)
    }
    fn build_again(&self, id: &str, run: &str, asked: SystemTime) -> Result<()> {
        self.allowed()?;
        let again = (id.into(), run.into());
        self.built_again.lock().unwrap().push(again);
        self.start(id, asked)
    }
    fn leave_out(&self, id: &str, run: &str) -> Result<()> {
        self.allowed()?;
        let out = (id.into(), run.into());
        self.left_out.lock().unwrap().push(out);
        self.write_outcome(id, run, r#"{"state":"left-out"}"#);
        Ok(())
    }
    fn review(&self, id: &str, _reviewer: &Reviewer, asked: SystemTime) -> Result<String> {
        self.start(id, asked)?;
        Ok("review-1".into())
    }
    fn judge(&self, id: &str) -> Result<Judgement> {
        self.disk.judge(id)
    }
    fn save_judgement(&self, id: &str, judgement: &Judgement) -> Result<Judgement> {
        self.allowed()?;
        self.disk.save_judgement(id, judgement)
    }
    fn submit_ranking(&self, id: &str, judgement: &Judgement) -> Result<Judgement> {
        self.disk.submit_ranking(id, judgement)
    }
    fn skip_ranking(&self, id: &str, judgement: &Judgement) -> Result<Judgement> {
        self.allowed()?;
        let stored = self.disk.skip_ranking(id, judgement)?;
        match std::mem::take(&mut *self.with_skip.lock().unwrap()) {
            "" => Ok(stored),
            overall => self.disk.save_judgement(
                id,
                &Judgement {
                    overall: overall.into(),
                    ..stored
                },
            ),
        }
    }
    fn stop(&self, id: &str) -> Result<()> {
        self.allowed()?;
        self.running.lock().unwrap().retain(|r| r != id);
        self.stopped.lock().unwrap().push(id.into());
        Ok(())
    }
    fn is_running(&self, id: &str) -> bool {
        self.running.lock().unwrap().iter().any(|r| r == id)
    }
    fn activity(&self, experiment: &Experiment) -> HashMap<String, Activity> {
        self.looked.lock().unwrap().push(experiment.id.clone());
        drop(self.hangs.lock().unwrap_or_else(|e| e.into_inner()));
        let mut all = self.disk.activity(experiment);
        all.extend(self.doing.lock().unwrap().clone());
        all
    }
    fn render(&self, run: &Run, _anew: bool, _side: u32) -> Option<RgbaImage> {
        self.asked.lock().unwrap().push(run.id.clone());
        self.renders.lock().unwrap().remove(&run.id)
    }
    fn allow_converting(&self, allowed: bool) {
        self.converting.lock().unwrap().push(allowed);
    }
    fn model_so_far(&self, run: &Run, anew: bool) -> Option<Snapshot> {
        let bytes = self.so_far.lock().unwrap().get(&run.id)?.clone();
        let before = self
            .given
            .lock()
            .unwrap()
            .insert(run.id.clone(), bytes.clone());
        let is_news = anew || before.as_ref() != Some(&bytes);
        is_news.then(|| self.copies.copy(&bytes))?
    }
    fn finish(&self) {
        self.copies.close();
    }
    fn limit(&self) -> u32 {
        bench::DEFAULT_LIMIT
    }
    fn picture(&self, path: &Path, side: u32) -> Result<RgbaImage> {
        self.disk.picture(path, side)
    }
    fn model(&self, run: &Path) -> Option<PathBuf> {
        self.models.lock().unwrap().push(run.into());
        drop(self.slow.lock().unwrap_or_else(|e| e.into_inner()));
        self.disk.model(run)
    }
    fn open_folder(&self, folder: &Path) -> Result<()> {
        self.disk.open_folder(folder)
    }
}

/// The next look of the window.
pub fn a_second_later(opened: &Opened) {
    testing::advance(1000);
    opened.settle();
}
