//! What is on disk, as types. The UI and the runner share only this file and `lib.rs`.

use std::ops::RangeInclusive;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::{MOST_SESSIONS, PASSES};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Case {
    /// The folder's name; not in the file.
    #[serde(skip)]
    pub id: String,
    pub title: String,
    /// The time limit of one build.
    pub minutes: u32,
    pub views: Vec<View>,
}

/// One angle that every result is rendered from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct View {
    /// Also the file name of the render: `shots/<name>.png`.
    pub name: String,
    /// Degrees around the model: 0 is its front, 90 its left side.
    pub yaw: f32,
    /// Degrees above the horizon.
    pub pitch: f32,
    /// The reference picture of this angle, relative to the case folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Version {
    /// The file's name without `.json`; not in the file.
    #[serde(skip)]
    pub id: String,
    pub title: String,
    /// A full model id, such as `claude-opus-5-6` or `gpt-6.3-astra`: `Provider::of` tells which program runs it.
    pub model: String,
    /// `low`, `medium`, `high`, `xhigh` or `max`.
    pub effort: String,
    pub skills: Skills,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Skills {
    /// The model alone: no skills and no agent prompt.
    None,
    /// The files of the skills repo as they are now, with edits that are not committed.
    WorkingCopy,
    Commit(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct SkillCommit {
    pub hash: String,
    pub date: String,
    pub subject: String,
}

/// One day.
pub const MOST_MINUTES: u32 = 24 * 60;

#[derive(Clone, Debug, PartialEq)]
pub struct NewExperiment {
    pub title: String,
    pub case: String,
    pub versions: Vec<String>,
    /// 1 to 5 builds of each version.
    pub repeats: u32,
    /// Builds at the same time.
    pub parallel: u32,
    /// For each build, in place of the case's own: 1 to `MOST_MINUTES`. The case itself keeps its number.
    pub minutes: Option<u32>,
    /// Who asks for it, such as the name of an agent. Empty: the user, in the window.
    pub by: String,
    /// Reviewed by itself once all pictures are there. None: no review.
    pub review: Option<Reviewer>,
    /// The benchmark waits for the owner's blind ranking. Else the owner ranks whenever they like, or never.
    pub human_first: bool,
}

/// The model that reviews, chosen by the user. `default` is the first of `reviewers`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reviewer {
    /// A full model id of either provider, as `Version::model`.
    pub model: String,
    /// One of `EFFORTS`.
    pub effort: String,
}

/// A reviewer to offer in a picker, with its title.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OfferedReviewer {
    pub title: &'static str,
    pub reviewer: Reviewer,
}

/// One blind review of a benchmark: `experiments/<id>/reviews/<review id>/review.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Review {
    /// The folder's name; not in the file.
    #[serde(skip)]
    pub id: String,
    pub reviewer: Reviewer,
    /// Who asked for it; empty for the user.
    #[serde(default)]
    pub by: String,
    #[serde(default)]
    pub state: ReviewState,
    /// Why it waits, in words for the user.
    #[serde(default)]
    pub reason: String,
    /// Unix seconds, of the latest start of the work.
    #[serde(default)]
    pub started: Option<u64>,
    /// All its sessions together, also those that gave no usable answer.
    #[serde(default)]
    pub seconds: f64,
    /// At list price; 0 is unknown, never free.
    #[serde(default)]
    pub cost_usd: f64,
    /// Passes done, of `PASSES`.
    #[serde(default)]
    pub passes: u32,
    /// Sessions that did any work, over every start of this review: never more than `MOST_SESSIONS`.
    #[serde(default)]
    pub sessions: u32,
    /// One for each run with pictures, once the state is `Done`; a failed run has none.
    #[serde(default)]
    pub scores: Vec<Score>,
}

impl Review {
    /// It has used all its sessions without an end: continuing does nothing for it, only a new review does.
    pub fn is_spent(&self) -> bool {
        self.state != ReviewState::Done && self.passes < PASSES && self.sessions >= MOST_SESSIONS
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReviewState {
    #[default]
    Waiting,
    Reviewing,
    Done,
}

/// What the passes of a review say about one run: the means.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Score {
    /// The id of the run.
    pub run: String,
    /// The four marks are 0 to 10.
    pub shape: f64,
    pub joins: f64,
    pub materials: f64,
    pub details: f64,
    /// 0 to 100.
    pub quality: f64,
    /// The highest minus the lowest quality of the passes.
    pub spread: f64,
    /// One of each pass.
    pub notes: Vec<String>,
}

/// The owner's ranking and notes, one per benchmark: `experiments/<id>/judgement.json`. Only `Store` writes it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Judgement {
    /// Run ids in a random order drawn once and kept: the first is shown as `letter(0)`, "A". Only runs with pictures.
    pub labels: Vec<String>,
    /// Run ids, the best first; one inner list is a tie. The runs left out share the place below the last one named.
    /// With `grades`, the store derives it from them at each write.
    #[serde(default)]
    pub order: Vec<Vec<String>>,
    /// The owner's grades of single results, one for each graded run; the store keeps them in the order of `labels`.
    /// Empty in a judgement made before there were grades, which has only its `order`.
    #[serde(default)]
    pub grades: Vec<Grade>,
    /// Notes on single results.
    #[serde(default)]
    pub runs: Vec<RunNote>,
    /// Notes on a version as a whole, over all its builds.
    #[serde(default)]
    pub versions: Vec<VersionNote>,
    /// About the whole comparison.
    #[serde(default)]
    pub overall: String,
    /// Unix seconds, when the ranking was submitted. From then on `order`, `grades`, `labels` and `blind` are fixed.
    #[serde(default)]
    pub ranked: Option<u64>,
    /// Unix milliseconds of the last write; every write gives a greater one. A save with an older one is refused.
    #[serde(default)]
    pub changed: u64,
    /// The ranking was submitted while the benchmark hid its names.
    #[serde(default)]
    pub blind: bool,
    /// Unix seconds, when the owner chose to see the names without ranking.
    #[serde(default)]
    pub skipped: Option<u64>,
}

/// The grades the owner can give, the higher the better.
pub const GRADES: RangeInclusive<u8> = 1..=10;

/// The owner's grade of one result.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Grade {
    /// The id of the run.
    pub run: String,
    /// One of `GRADES`.
    pub grade: u8,
}

/// What is better and what is worse about one result; either may be empty.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RunNote {
    /// The id of the run.
    pub run: String,
    #[serde(default)]
    pub better: String,
    #[serde(default)]
    pub worse: String,
}

/// The same for a version.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct VersionNote {
    /// The id of the version.
    pub version: String,
    #[serde(default)]
    pub better: String,
    #[serde(default)]
    pub worse: String,
}

/// A case to be added to the store.
#[derive(Clone, Debug, PartialEq)]
pub struct NewCase {
    pub id: String,
    pub title: String,
    /// The time limit of one build.
    pub minutes: u32,
    /// A file with the prompt; it is copied.
    pub prompt: PathBuf,
    /// `reference` of a view is a file anywhere; it is copied into `refs/`.
    pub views: Vec<View>,
    /// More reference files; they are copied into `refs/`.
    pub refs: Vec<PathBuf>,
}

/// A folder of an experiment that does not read.
#[derive(Clone, Debug, PartialEq)]
pub struct Damaged {
    pub id: String,
    pub error: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Experiment {
    pub id: String,
    pub title: String,
    /// Unix seconds.
    pub created: u64,
    /// Who asked for it; empty for the user.
    pub by: String,
    pub parallel: u32,
    /// Both as they were at the start.
    pub case: Case,
    pub versions: Vec<Version>,
    /// In the order they are built: the first of every version, then the second of every version.
    pub runs: Vec<Run>,
    /// Where the frozen case is, for the reference pictures.
    pub case_dir: PathBuf,
    /// The reviews asked for, the newest last.
    pub reviews: Vec<Review>,
    /// The benchmark waits for the owner's blind ranking.
    pub human_first: bool,
    /// The order of the runs says nothing of the versions. Not so for a blind one of 0.1.0.
    pub mixed: bool,
    /// The owner's; none until the owner looked at it.
    pub judgement: Option<Judgement>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub id: String,
    /// The id of its version.
    pub version: String,
    /// From 1.
    pub number: u32,
    pub dir: PathBuf,
    pub outcome: Outcome,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Outcome {
    pub state: State,
    /// Why it failed or waits, in words for the user.
    #[serde(default)]
    pub reason: String,
    /// Unix seconds; the UI counts the elapsed time from it.
    #[serde(default)]
    pub started: Option<u64>,
    /// The whole build, from the start of the process to its end.
    #[serde(default)]
    pub seconds: f64,
    /// The part of it spent waiting for the model; 0 is unknown, which it always is with Codex.
    #[serde(default)]
    pub model_seconds: f64,
    /// At list price, also on a subscription. 0 is unknown (a build cut off before its end, a model with no known
    /// price), never free: show it as unknown.
    #[serde(default)]
    pub cost_usd: f64,
    /// Turns of the agent. Codex calls a whole run one turn, so for it these are the steps in its log.
    #[serde(default)]
    pub turns: u32,
    #[serde(default)]
    pub checks: Option<Checks>,
    /// Paths outside the work folder that its log shows it opened. Blender and the frozen files do not count.
    #[serde(default)]
    pub outside: Vec<String>,
    /// How often its session was cut off, by a stop, a crash or a limit, and then gone on with. `seconds` and
    /// `cost_usd` are of all its parts.
    #[serde(default)]
    pub resumed: u32,
    /// With `Waiting`: its session was cut off and cannot be gone on with. Only `Store::build_again` builds it, as that
    /// spends one more session.
    #[serde(default)]
    pub lost: bool,
    /// The share, 0 to 1, of all input tokens of all its parts that came from the prompt cache. None is unknown.
    #[serde(default)]
    pub cached: Option<f64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum State {
    #[default]
    Waiting,
    Building,
    /// Built, and waits for its pictures: they start when no build is left, so that they slow none down.
    Built,
    Photographing,
    Done,
    /// The model's fault: no file, a broken file, out of time. It counts in the averages.
    Failed,
    /// Cut off for good, and the owner did not want to pay for it again: it ended, but counts for nothing.
    LeftOut,
}

/// Measured by `blender/photograph.py`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Checks {
    pub triangles: u32,
    pub objects: u32,
    pub materials: u32,
    pub textures: u32,
    pub non_manifold_edges: u32,
    /// Metres: width, depth, height.
    pub size: [f32; 3],
}
