//! Invented data, for a look at the app without a store: nothing is built, and nothing is written but the small models
//! that the 3D viewer reads, into the folder for temporary files.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Instant, SystemTime};

use bench::figures::Counts;
use bench::{
    Activity, Case, Checks, Experiment, Judgement, MOST_SESSIONS, NewExperiment, Outcome, Result,
    Review, ReviewState, Reviewer, Run, SkillCommit, Skills, Snapshot, State, Step, Version, View,
};
use image::{RgbaImage, imageops};

use super::Source;
use crate::art::{self, Look, Thing};

mod judgements;
mod reviews;
mod work;

/// The grey behind the real pictures, and the paper of a reference.
const GREY: [f32; 3] = [0.486; 3];
const PAPER: [f32; 3] = [0.86, 0.835, 0.79];
const TURN_PITCH: f32 = 10.0;

pub struct Demo {
    state: Mutex<Data>,
}

struct Data {
    cases: Vec<Case>,
    versions: Vec<Version>,
    /// Newest first.
    experiments: Vec<Experiment>,
    /// The ids of those whose files do not read.
    damaged: Vec<String>,
    running: Vec<String>,
    /// When each one was stopped last.
    stopped: HashMap<String, SystemTime>,
    changes: u64,
    now: u64,
    /// The work of the agents goes on from here.
    opened: Instant,
    /// How many renders of a build at work were there at the last look, by its folder.
    rendered: HashMap<PathBuf, usize>,
}

fn view(name: &str, yaw: f32, pitch: f32, has_reference: bool) -> View {
    let reference = has_reference.then(|| Path::new("refs").join(format!("{name}.png")));
    View {
        name: name.into(),
        yaw,
        pitch,
        reference,
    }
}

fn version(id: &str, title: &str, model: &str, effort: &str, skills: Skills) -> Version {
    Version {
        id: id.into(),
        title: title.into(),
        model: model.into(),
        effort: effort.into(),
        skills,
    }
}

/// The first of every version, then the second, as the real ones.
fn experiment(
    id: &str,
    title: &str,
    created: u64,
    case: &Case,
    versions: &[&Version],
    outcomes: Vec<Vec<Outcome>>,
) -> Experiment {
    let root = Path::new("demo").join(id);
    let repeats = outcomes.first().map_or(0, Vec::len);
    let mut runs = Vec::new();
    for n in 0..repeats {
        for (version, outcomes) in versions.iter().zip(&outcomes) {
            let id = format!("{}-{}", version.id, n + 1);
            let mut outcome = outcomes[n].clone();
            if let Some(checks) = &mut outcome.checks {
                checks.size = art::size(thing(&root), look(&id));
            }
            runs.push(Run {
                dir: root.join("runs").join(&id),
                id,
                version: version.id.clone(),
                number: n as u32 + 1,
                outcome,
            });
        }
    }
    Experiment {
        id: id.into(),
        title: title.into(),
        created,
        by: String::new(),
        parallel: 2,
        case: case.clone(),
        versions: versions.iter().map(|v| (*v).clone()).collect(),
        runs,
        case_dir: root.join("case"),
        reviews: Vec::new(),
        human_first: false,
        mixed: true,
        judgement: None,
    }
}

fn ended(state: State, reason: &str, seconds: f64, cost_usd: f64) -> Outcome {
    Outcome {
        state,
        reason: reason.into(),
        seconds,
        model_seconds: seconds * 0.8,
        cost_usd,
        turns: 40,
        ..Outcome::default()
    }
}

fn done(seconds: f64, cost_usd: f64, triangles: u32) -> Outcome {
    let checks = Checks {
        triangles,
        objects: 6,
        materials: 2,
        textures: 2,
        non_manifold_edges: 0,
        size: [1.0; 3],
    };
    Outcome {
        checks: Some(checks),
        cached: Some(0.84),
        ..ended(State::Done, "", seconds, cost_usd)
    }
}

/// Of a GPT model: Codex does not tell how long the model worked. `cost_usd` 0 is unknown.
fn by_codex(outcome: Outcome) -> Outcome {
    Outcome {
        model_seconds: 0.0,
        ..outcome
    }
}

fn waiting(reason: &str) -> Outcome {
    Outcome {
        reason: reason.into(),
        ..Outcome::default()
    }
}

/// Its session was cut off and cannot be gone on with.
fn lost() -> Outcome {
    Outcome {
        lost: true,
        reason: "Its session was cut off and cannot be gone on with: the program does not know it any more. Building \
                 it again spends one more session."
            .into(),
        ..Outcome::default()
    }
}

/// Its session was cut off, and Continue goes on with it. Only such a run waits with a start.
fn cut(started: u64) -> Outcome {
    Outcome {
        started: Some(started),
        ..waiting("Stopped")
    }
}

fn left_out() -> Outcome {
    Outcome {
        state: State::LeftOut,
        ..Outcome::default()
    }
}

fn building(started: u64) -> Outcome {
    Outcome {
        state: State::Building,
        started: Some(started),
        ..Outcome::default()
    }
}

/// As the engine says it.
const FREE_PLACE: &str = "Waits for a free place";
const LIMIT: &str = "Claude Code: You've hit your limit. It resets at 4pm.";
const CODEX_LIMIT: &str = "Codex: You've hit your usage limit. Try again at 4:00 PM.";

impl Demo {
    pub fn new(now: u64) -> Self {
        let crate_case = Case {
            id: "wooden-crate".into(),
            title: "Wooden crate".into(),
            minutes: 30,
            views: vec![
                view("corner", 35.0, 22.0, true),
                view("front", 0.0, 5.0, true),
                view("left", 90.0, 5.0, true),
                view("back", 180.0, 5.0, false),
                view("top", 0.0, 80.0, false),
            ],
        };
        let stool = Case {
            id: "workshop-stool".into(),
            title: "Workshop stool".into(),
            minutes: 20,
            views: vec![
                view("corner", 35.0, 22.0, false),
                view("front", 0.0, 5.0, false),
                view("left", 90.0, 5.0, false),
            ],
        };
        let commit = || Skills::Commit("9f3c2e1ab47d05c86e21f0b9d3a7c4e85512f6a0".into());
        let versions = vec![
            version(
                "opus-skills",
                "Opus with skills",
                "claude-opus-5-6",
                "high",
                commit(),
            ),
            version(
                "sonnet-skills",
                "Sonnet with skills",
                "claude-sonnet-5-6",
                "high",
                commit(),
            ),
            version(
                "opus-alone",
                "Opus alone",
                "claude-opus-5-6",
                "high",
                Skills::None,
            ),
            version(
                "haiku-skills",
                "Haiku with new skills",
                "claude-haiku-5-5",
                "medium",
                Skills::WorkingCopy,
            ),
            version(
                "astra-skills",
                "GPT-6.3 Astra with skills",
                "gpt-6.3-astra",
                "high",
                commit(),
            ),
            version(
                "terra-skills",
                "GPT-6.1 Terra with skills",
                "gpt-6.1-terra",
                "high",
                commit(),
            ),
        ];
        let [opus, sonnet, alone, haiku, astra, terra] = [0, 1, 2, 3, 4, 5].map(|i| &versions[i]);

        let mut looked = done(1021.0, 2.31, 5120);
        looked.outside = [
            r"C:\Users\Sam\Documents\Blender\crate-old.blend",
            r"C:\Users\Sam\Pictures\wood\planks.png",
        ]
        .map(String::from)
        .to_vec();
        let running = experiment(
            "3-crate",
            "Do the skills help?",
            now - 4200,
            &crate_case,
            &[opus, sonnet, alone],
            vec![
                vec![
                    done(872.0, 1.94, 3264),
                    done(941.0, 2.12, 3890),
                    looked,
                    building(now - 412),
                    waiting(""),
                ],
                vec![
                    done(604.0, 0.71, 2048),
                    ended(
                        State::Failed,
                        "It ended without a file. There was no out/model.glb.",
                        388.0,
                        0.42,
                    ),
                    done(655.0, 0.78, 2416),
                    ended(State::Photographing, "", 631.0, 0.74),
                    waiting(""),
                ],
                vec![
                    done(1310.0, 2.88, 11_840),
                    done(1187.0, 2.54, 9612),
                    ended(
                        State::Failed,
                        "It ran out of time after 30 min.",
                        1800.0,
                        3.60,
                    ),
                    ended(State::Built, "", 1264.0, 2.67),
                    waiting(""),
                ],
            ],
        );
        let stopped = experiment(
            "2-crate",
            "Small model, new skills",
            now - 93_000,
            &crate_case,
            &[haiku, sonnet],
            vec![
                vec![
                    done(421.0, 0.12, 1432),
                    done(388.0, 0.11, 1290),
                    Outcome {
                        started: Some(now - 91_000),
                        ..waiting(LIMIT)
                    },
                ],
                vec![done(618.0, 0.73, 2210), waiting(LIMIT), waiting(LIMIT)],
            ],
        );
        let finished = experiment(
            "1-stool",
            "Stool before the new skills",
            now - 4 * 86_400,
            &stool,
            &[opus, haiku],
            vec![
                vec![
                    done(702.0, 1.52, 1880),
                    done(688.0, 1.49, 1764),
                    done(745.0, 1.66, 2012),
                ],
                vec![
                    done(312.0, 0.09, 940),
                    done(355.0, 0.10, 1012),
                    ended(
                        State::Failed,
                        "The file could not be opened. out/model.glb is broken.",
                        290.0,
                        0.08,
                    ),
                ],
            ],
        );
        // With the title of its case, as an agent leaves it.
        let mut of_agent = experiment(
            "5-crate",
            "Wooden crate",
            now - 660,
            &crate_case,
            &[opus, alone],
            vec![
                vec![done(498.0, 1.21, 2980), building(now - 148), waiting("")],
                vec![building(now - 655), waiting(FREE_PLACE), waiting("")],
            ],
        );
        of_agent.by = "blender-agent".into();
        let mut of_tuner = experiment(
            "4-stool",
            "Shorter rules for UVs",
            now - 2520,
            &stool,
            &[opus, sonnet, haiku],
            vec![
                vec![done(664.0, 1.44, 1820), building(now - 236)],
                vec![done(571.0, 0.66, 1688), waiting("")],
                vec![done(322.0, 0.09, 956), waiting("")],
            ],
        );
        of_tuner.by = "skills-tuner".into();

        let mut reviewing = experiment(
            "8-crate",
            "A small model on the crate",
            now - 9000,
            &crate_case,
            &[opus, haiku],
            vec![
                vec![done(884.0, 1.97, 3310), done(912.0, 2.04, 3522)],
                vec![done(402.0, 0.12, 1388), done(436.0, 0.13, 1467)],
            ],
        );
        let mut review = reviews::asked(&reviewing, Reviewer::default());
        review.state = ReviewState::Reviewing;
        review.started = Some(now - 252);
        review.passes = 1;
        reviewing.reviews.push(review);

        // Two reviewers that do not agree on the second place.
        let mut reviewed = experiment(
            "6-crate",
            "Which model builds the best crate?",
            now - 2 * 86_400,
            &crate_case,
            &[opus, sonnet, alone],
            vec![
                vec![
                    done(872.0, 1.94, 3264),
                    done(941.0, 2.12, 3890),
                    done(903.0, 2.01, 3518),
                ],
                vec![
                    done(604.0, 0.71, 2048),
                    done(655.0, 0.78, 2416),
                    done(618.0, 0.73, 2210),
                ],
                vec![
                    done(1310.0, 2.88, 11_840),
                    done(1187.0, 2.54, 9612),
                    done(1264.0, 2.67, 10_428),
                ],
            ],
        );
        for (i, of) in reviews::of_crates().into_iter().enumerate() {
            let started = now - 86_400 * (2 - i as u64) + 21_600;
            let review = reviews::finished(&reviewed, of, started);
            reviewed.reviews.push(review);
        }

        let mut tie = experiment(
            "7-stool",
            "Opus or Sonnet for the stool?",
            now - 3 * 86_400,
            &stool,
            &[opus, sonnet, haiku],
            vec![
                vec![
                    done(664.0, 1.44, 1820),
                    done(702.0, 1.52, 1880),
                    done(690.0, 1.49, 1764),
                ],
                vec![
                    done(571.0, 0.66, 1688),
                    done(588.0, 0.69, 1712),
                    done(560.0, 0.64, 1650),
                ],
                vec![
                    done(312.0, 0.09, 940),
                    done(322.0, 0.09, 956),
                    ended(
                        State::Failed,
                        "The file could not be opened. out/model.glb is broken.",
                        296.0,
                        0.08,
                    ),
                ],
            ],
        );
        let review = reviews::finished(&tie, reviews::of_stools(), now - 3 * 86_400 + 5400);
        tie.reviews.push(review);

        let mut blind = experiment(
            "9-crate",
            "A blind look at three crates",
            now - 5400,
            &crate_case,
            &[opus, sonnet, haiku],
            vec![
                vec![done(884.0, 1.97, 3310), done(912.0, 2.04, 3522)],
                vec![done(604.0, 0.71, 2048), done(655.0, 0.78, 2416)],
                vec![done(402.0, 0.12, 1388), done(436.0, 0.13, 1467)],
            ],
        );
        blind.human_first = true;
        let review = reviews::finished(&blind, reviews::of_the_blind_one(), now - 1900);
        blind.reviews.push(review);
        let mut blind_at_work = experiment(
            "10-stool",
            "A blind look at three stools",
            now - 1500,
            &stool,
            &[opus, sonnet, haiku],
            vec![
                vec![done(664.0, 1.44, 1820), building(now - 236)],
                vec![done(571.0, 0.66, 1688), waiting("")],
                vec![building(now - 180), waiting("")],
            ],
        );
        blind_at_work.human_first = true;
        let mut ranked = experiment(
            "11-crate",
            "Skills or a larger model?",
            now - 86_400 - 7200,
            &crate_case,
            &[opus, sonnet, alone],
            vec![
                vec![done(872.0, 1.94, 3264), done(941.0, 2.12, 3890)],
                vec![done(604.0, 0.71, 2048), done(655.0, 0.78, 2416)],
                vec![done(1010.0, 2.38, 11_840), done(987.0, 2.24, 9612)],
            ],
        );
        ranked.human_first = true;
        let review = reviews::finished(&ranked, reviews::of_the_ranked_one(), now - 86_400);
        ranked.reviews.push(review);
        ranked.judgement = Some(judgements::of_crates(&ranked, now - 82_000));
        let mut later = experiment(
            "12-stool",
            "Is the small model enough?",
            now - 86_400 - 30_000,
            &stool,
            &[opus, haiku],
            vec![
                vec![done(702.0, 1.52, 1880), done(688.0, 1.49, 1764)],
                vec![done(312.0, 0.09, 940), done(355.0, 0.10, 1012)],
            ],
        );
        later.judgement = Some(judgements::draft_of_stools(&later));

        // Codex came to its limit, and Claude Code builds on.
        let one_halted = experiment(
            "14-stool",
            "Claude or GPT for the stool?",
            now - 1980,
            &stool,
            &[opus, astra],
            vec![
                vec![
                    done(664.0, 1.44, 1820),
                    done(702.0, 1.52, 1880),
                    building(now - 236),
                ],
                vec![
                    by_codex(done(598.0, 1.12, 1934)),
                    waiting(CODEX_LIMIT),
                    waiting(""),
                ],
            ],
        );
        // One build ended before Codex told what it used, and those of Terra never told it.
        let timeout = "It ran out of time after 30 min.";
        let mut mixed = experiment(
            "13-crate",
            "Claude or GPT for the crate?",
            now - 95_000,
            &crate_case,
            &[opus, astra, terra],
            vec![
                vec![done(872.0, 1.94, 3264), done(941.0, 2.12, 3890)],
                vec![
                    by_codex(done(806.0, 1.71, 3602)),
                    by_codex(ended(State::Failed, timeout, 1800.0, 0.0)),
                ],
                vec![
                    by_codex(done(518.0, 0.0, 2190)),
                    by_codex(done(547.0, 0.0, 2254)),
                ],
            ],
        );
        let review = reviews::finished(&mixed, reviews::of_the_mixed_one(), now - 90_000);
        mixed.reviews.push(review);

        // One build was stopped twice and went on, and two could not: one of those is left out.
        let cut_off = experiment(
            "15-stool",
            "One stool, a longer brief",
            now - 5 * 86_400,
            &stool,
            &[opus, sonnet],
            vec![
                vec![
                    done(688.0, 1.49, 1764),
                    // Claude Code does not say what a stopped part took.
                    Outcome {
                        resumed: 2,
                        model_seconds: 0.0,
                        turns: 0,
                        ..done(1012.0, 0.0, 1902)
                    },
                    done(716.0, 1.55, 1846),
                ],
                vec![done(571.0, 0.66, 1688), lost(), left_out()],
            ],
        );
        let mut spent = experiment(
            "16-crate",
            "Is Haiku enough?",
            now - 6 * 86_400,
            &crate_case,
            &[sonnet, haiku],
            vec![
                vec![done(604.0, 0.71, 2048), done(655.0, 0.78, 2416)],
                vec![done(402.0, 0.12, 1388), done(436.0, 0.13, 1467)],
            ],
        );
        let review = reviews::asked(&spent, Reviewer::default());
        spent.reviews.push(Review {
            started: Some(now - 6 * 86_400 + 5400),
            passes: 1,
            sessions: MOST_SESSIONS,
            ..review
        });

        Self {
            state: Mutex::new(Data {
                cases: vec![crate_case, stool],
                versions,
                experiments: vec![
                    of_agent,
                    blind_at_work,
                    one_halted,
                    of_tuner,
                    running,
                    blind,
                    reviewing,
                    stopped,
                    mixed,
                    ranked,
                    later,
                    reviewed,
                    tie,
                    finished,
                    cut_off,
                    spent,
                ],
                damaged: vec![format!("{}-wooden-crate", now - 7 * 86_400)],
                running: [
                    "5-crate", "10-stool", "14-stool", "4-stool", "3-crate", "8-crate",
                ]
                .map(String::from)
                .to_vec(),
                stopped: HashMap::new(),
                changes: 0,
                now,
                opened: Instant::now(),
                rendered: HashMap::new(),
            }),
        }
    }

    /// As one who starts for the first time sees it.
    pub fn empty(now: u64) -> Self {
        let demo = Self::new(now);
        demo.state().experiments.clear();
        demo.state().damaged.clear();
        demo.state().running.clear();
        demo
    }

    /// Only blind ones that run, in every stage: "one", "usual" with two, "four", "many",
    /// "first", "pictures" and "review".
    pub fn blind_at_work(now: u64) -> Self {
        let demo = Self::new(now);
        let mut state = demo.state();
        let stages = work::stages(now, &state.cases[0], &state.versions);
        state.running = stages.iter().map(|e| e.id.clone()).collect();
        state.experiments = stages;
        state.damaged.clear();
        drop(state);
        demo
    }

    /// The files of "5-crate" were damaged while it ran, and what was left of "10-stool" is lost.
    pub fn troubled(now: u64) -> Self {
        let demo = Self::new(now);
        demo.damage("5-crate");
        let mut state = demo.state();
        state.running.retain(|r| r != "10-stool");
        let blind = state.experiments.iter_mut().find(|e| e.id == "10-stool");
        for run in blind.into_iter().flat_map(|e| &mut e.runs) {
            if run.outcome.state != State::Done {
                run.outcome = lost();
            }
        }
        drop(state);
        demo
    }

    /// Of "6-crate" and "11-crate", which have their places, every build of "Opus alone" is left out, and one of
    /// Sonnet; of "2-crate" every build.
    pub fn with_left_out(now: u64) -> Self {
        let demo = Self::new(now);
        for experiment in &mut demo.state().experiments {
            let is_ranked = ["6-crate", "11-crate"].contains(&experiment.id.as_str());
            for run in &mut experiment.runs {
                let is_out = run.version == "opus-alone" || run.id == "sonnet-skills-2";
                if experiment.id == "2-crate" || is_ranked && is_out {
                    run.outcome = left_out();
                }
            }
            let runs = &experiment.runs;
            let counts = |id: &String| {
                let mut runs = runs.iter();
                runs.any(|r| r.id == *id && r.outcome.state != State::LeftOut)
            };
            for review in &mut experiment.reviews {
                review.scores.retain(|s| counts(&s.run));
            }
            if let Some(judgement) = &mut experiment.judgement {
                judgement.labels.retain(counts);
                judgement.runs.retain(|n| counts(&n.run));
                judgement
                    .order
                    .iter_mut()
                    .for_each(|tie| tie.retain(counts));
                judgement.order.retain(|tie| !tie.is_empty());
            }
        }
        demo
    }

    /// The files of this one do not read from now on.
    pub fn damage(&self, id: &str) {
        let mut state = self.state();
        state.experiments.retain(|e| e.id != id);
        state.damaged.push(id.into());
        state.changes += 1;
    }

    /// The review of "8-crate" came to the usage limit.
    pub fn halted(now: u64) -> Self {
        let demo = Self::new(now);
        let mut state = demo.state();
        state.running.retain(|r| r != "8-crate");
        for review in state.experiments.iter_mut().flat_map(|e| &mut e.reviews) {
            if review.state == ReviewState::Reviewing {
                review.state = ReviewState::Waiting;
                review.reason = LIMIT.into();
            }
        }
        drop(state);
        demo
    }

    /// Of a finished benchmark, as the engine does it: `change` gives what is stored next.
    fn judged(
        &self,
        id: &str,
        change: impl FnOnce(&Experiment, Judgement, u64) -> Result<Judgement>,
    ) -> Result<Judgement> {
        let mut state = self.state();
        let now = state.now;
        let mut experiments = state.experiments.iter_mut();
        let experiment = experiments.find(|e| e.id == id).ok_or("It is not there.")?;
        if !Counts::of(experiment).is_finished() {
            return Err("It is not finished: a ranking needs all its pictures.".into());
        }
        let stored = experiment
            .judgement
            .clone()
            .unwrap_or_else(|| judgements::drawn(experiment));
        let mut next = change(experiment, stored, now)?;
        next.changed += 1;
        experiment.judgement = Some(next.clone());
        state.changes += 1;
        Ok(next)
    }

    fn state(&self) -> MutexGuard<'_, Data> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Source for Demo {
    fn cases(&self) -> Result<Vec<Case>> {
        Ok(self.state().cases.clone())
    }

    fn cases_dir(&self) -> PathBuf {
        "cases".into()
    }

    fn versions(&self) -> Result<Vec<Version>> {
        Ok(self.state().versions.clone())
    }

    fn add_version(&self, version: &Version) -> Result<()> {
        let mut state = self.state();
        let id = &version.id;
        if state.versions.iter().any(|v| v.id.eq_ignore_ascii_case(id)) {
            return Err(format!("the version {id} is there already"));
        }
        state.versions.push(version.clone());
        Ok(())
    }

    fn remove_version(&self, id: &str) -> Result<()> {
        self.state().versions.retain(|v| v.id != id);
        Ok(())
    }

    fn model_so_far(&self, _run: &Run, _anew: bool) -> Option<Snapshot> {
        None
    }

    fn limit(&self) -> u32 {
        bench::DEFAULT_LIMIT
    }

    fn skills_repo(&self) -> Result<PathBuf> {
        Ok(r"C:\Users\Sam\blender-skills".into())
    }

    fn set_skills_repo(&self, _repo: &Path) -> Result<()> {
        Err("The demo has no folders.".into())
    }

    fn commits(&self) -> Result<Vec<SkillCommit>> {
        let commit = |hash: &str, date: &str, subject: &str| SkillCommit {
            hash: hash.into(),
            date: date.into(),
            subject: subject.into(),
        };
        Ok(vec![
            commit(
                "9f3c2e1ab47d05c86e21f0b9d3a7c4e85512f6a0",
                "2026-12-21",
                "Shorter rules for UV unwrapping",
            ),
            commit(
                "41be07d2f95ac3680e17bd24c9a5f3e608d17b42",
                "2026-12-18",
                "Check the scale before the export",
            ),
            commit(
                "c70a9958be13d4f627a0c5e81f94b36d2a5e0c19",
                "2026-12-14",
                "Add a skill for wooden props",
            ),
        ])
    }

    fn ids(&self) -> Result<Vec<String>> {
        let state = self.state();
        let ids = state.experiments.iter().map(|e| &e.id);
        Ok(ids.chain(&state.damaged).cloned().collect())
    }

    /// They change only by `start`, `stop`, `review` and the judgements, which count.
    fn mark(&self, _id: &str) -> u64 {
        self.state().changes
    }

    fn experiment(&self, id: &str) -> Result<Experiment> {
        let state = self.state();
        if state.damaged.iter().any(|d| d == id) {
            let file = self.folder(id).join("experiment.json");
            let why = "EOF while parsing an object at line 9 column 0";
            return Err(format!("{}: {why}", file.display()));
        }
        let found = state.experiments.iter().find(|e| e.id == id);
        found.cloned().ok_or_else(|| "It is not there.".into())
    }

    fn folder(&self, id: &str) -> PathBuf {
        Path::new("demo").join(id)
    }

    fn remove_experiment(&self, id: &str) -> Result<()> {
        let mut state = self.state();
        if state.running.iter().any(|r| r == id) {
            return Err(format!("\"{id}\" is running."));
        }
        state.changes += 1;
        state.experiments.retain(|e| e.id != id);
        state.damaged.retain(|d| d != id);
        Ok(())
    }

    fn create(&self, new: &NewExperiment) -> Result<String> {
        let mut state = self.state();
        let case = state
            .cases
            .iter()
            .find(|c| c.id == new.case)
            .ok_or("This case is not there any more.")?;
        let versions: Vec<_> = state
            .versions
            .iter()
            .filter(|v| new.versions.contains(&v.id))
            .collect();
        let id = format!("{}-{}", state.experiments.len() + 1, case.id);
        let outcomes = vec![vec![waiting(""); new.repeats as usize]; versions.len()];
        let mut made = experiment(&id, &new.title, state.now, case, &versions, outcomes);
        made.parallel = new.parallel;
        made.case.minutes = new.minutes.unwrap_or(made.case.minutes);
        made.human_first = new.human_first;
        if let Some(reviewer) = &new.review {
            made.reviews.push(reviews::asked(&made, reviewer.clone()));
        }
        state.experiments.insert(0, made);
        Ok(id)
    }

    /// Its next builds seem to begin, or its review, and stay so.
    fn start(&self, id: &str, asked: SystemTime) -> Result<()> {
        let mut state = self.state();
        if state.stopped.get(id).is_some_and(|stop| *stop >= asked) {
            return Err("it was stopped before it began".into());
        }
        state.changes += 1;
        let started = Some(state.now);
        if let Some(experiment) = state.experiments.iter_mut().find(|e| e.id == id) {
            if Counts::of(experiment).is_finished() {
                let mut reviews = experiment.reviews.iter_mut();
                let is_next = |r: &&mut Review| r.state == ReviewState::Waiting && !r.is_spent();
                if let Some(review) = reviews.find(is_next) {
                    review.state = ReviewState::Reviewing;
                    review.reason = String::new();
                    review.started = started;
                }
            }
            let waiting = experiment
                .runs
                .iter_mut()
                .filter(|r| r.outcome.state == State::Waiting && !r.outcome.lost);
            for (i, run) in waiting.enumerate() {
                run.outcome = Outcome {
                    started: run.outcome.started,
                    ..Outcome::default()
                };
                if i < experiment.parallel as usize {
                    run.outcome = Outcome {
                        state: State::Building,
                        started,
                        ..Outcome::default()
                    };
                }
            }
        }
        state.running.push(id.into());
        Ok(())
    }

    fn may_give_up(&self, run: &Run) -> bool {
        let of = &run.outcome;
        of.state == State::Waiting && (of.lost || of.started.is_some())
    }

    fn build_again(&self, id: &str, run: &str, asked: SystemTime) -> Result<()> {
        let mut state = self.state();
        let mut experiments = state.experiments.iter_mut();
        let experiment = experiments.find(|e| e.id == id).ok_or("It is not there.")?;
        if let Some(run) = experiment.runs.iter_mut().find(|r| r.id == run) {
            run.outcome = Outcome::default();
        }
        drop(state);
        self.start(id, asked)
    }

    fn leave_out(&self, id: &str, run: &str) -> Result<()> {
        let mut state = self.state();
        state.changes += 1;
        let mut experiments = state.experiments.iter_mut();
        let experiment = experiments.find(|e| e.id == id).ok_or("It is not there.")?;
        let mut runs = experiment.runs.iter_mut();
        let given_up = runs.find(|r| r.id == run && self.may_give_up(r));
        given_up.ok_or("It holds no session.")?.outcome = left_out();
        Ok(())
    }

    fn review(&self, id: &str, reviewer: &Reviewer, asked: SystemTime) -> Result<String> {
        let mut state = self.state();
        let mut experiments = state.experiments.iter_mut();
        let experiment = experiments.find(|e| e.id == id).ok_or("It is not there.")?;
        let review = reviews::asked(experiment, reviewer.clone());
        let made = review.id.clone();
        experiment.reviews.push(review);
        drop(state);
        self.start(id, asked)?;
        Ok(made)
    }

    fn judge(&self, id: &str) -> Result<Judgement> {
        let there = self.experiment(id)?.judgement;
        there.map_or_else(|| self.judged(id, |_, stored, _| Ok(stored)), Ok)
    }

    fn save_judgement(&self, id: &str, given: &Judgement) -> Result<Judgement> {
        self.judged(id, |_, stored, _| judgements::saved(stored, given))
    }

    fn submit_ranking(&self, id: &str, given: &Judgement) -> Result<Judgement> {
        self.judged(id, |experiment, stored, now| {
            if stored.ranked.is_some() {
                return Err("It is ranked already.".into());
            }
            let next = judgements::saved(stored, given)?;
            if next.grades.len() < next.labels.len() {
                return Err("Every result needs a grade.".into());
            }
            Ok(Judgement {
                ranked: Some(now),
                blind: experiment.hides_names(),
                ..next
            })
        })
    }

    fn skip_ranking(&self, id: &str, given: &Judgement) -> Result<Judgement> {
        self.judged(id, |_, stored, now| {
            Ok(Judgement {
                skipped: Some(now),
                ..judgements::saved(stored, given)?
            })
        })
    }

    fn stop(&self, id: &str) -> Result<()> {
        let mut state = self.state();
        state.changes += 1;
        state.running.retain(|r| r != id);
        state.stopped.insert(id.into(), SystemTime::now());
        let mut experiments = state.experiments.iter_mut().filter(|e| e.id == id);
        for review in experiments.by_ref().flat_map(|e| &mut e.reviews) {
            if review.state == ReviewState::Reviewing {
                review.state = ReviewState::Waiting;
                review.reason = "Stopped".into();
            }
        }
        let runs = state
            .experiments
            .iter_mut()
            .filter(|e| e.id == id)
            .flat_map(|e| &mut e.runs);
        for run in runs.filter(|r| r.outcome.state == State::Building) {
            run.outcome = cut(run.outcome.started.unwrap_or_default());
        }
        Ok(())
    }

    fn is_running(&self, id: &str) -> bool {
        self.state().running.iter().any(|r| r == id)
    }

    fn activity(&self, experiment: &Experiment) -> HashMap<String, Activity> {
        let state = self.state();
        let now = state.now + state.opened.elapsed().as_secs();
        let runs = experiment.runs.iter();
        let at_work = runs.filter(|r| r.outcome.state == State::Building);
        let look = |run: &Run| {
            let started = run.outcome.started.unwrap_or(now);
            let activity = work::of(&run.id, started, now.saturating_sub(started));
            (run.id.clone(), activity)
        };
        at_work.map(look).collect()
    }

    fn render(&self, run: &Run, anew: bool, side: u32) -> Option<RgbaImage> {
        let mut state = self.state();
        let now = state.now + state.opened.elapsed().as_secs();
        let started = run.outcome.started.unwrap_or(now);
        let steps = work::of(&run.id, started, now.saturating_sub(started)).steps;
        let count = steps.iter().filter(|s| **s == Step::Blender).count();
        let before = state.rendered.insert(run.dir.clone(), count);
        drop(state);
        (count > 0 && (anew || before != Some(count))).then(|| draw_work(run, count, side))
    }

    fn picture(&self, path: &Path, side: u32) -> Result<RgbaImage> {
        draw(path, side).ok_or_else(|| format!("{} is not a picture of the demo.", path.display()))
    }

    fn model(&self, run: &Path) -> Option<PathBuf> {
        let id = {
            let state = self.state();
            let mut runs = state.experiments.iter().flat_map(|e| &e.runs);
            let of = runs.find(|r| r.dir == run)?;
            (of.outcome.state == State::Done).then(|| of.id.clone())?
        };
        let thing = thing(run);
        let folder = std::env::temp_dir().join("blender-bench-demo");
        let file = folder.join(format!("{thing:?}-{id}.glb"));
        fs::create_dir_all(&folder).ok()?;
        // Whole at once: another demo may read it now, and has the same in it.
        let new = file.with_extension(format!("{}.new", std::process::id()));
        fs::write(&new, art::model(thing, look(&id))).ok()?;
        if fs::rename(&new, &file).is_err() {
            let _ = fs::remove_file(&new);
        }
        file.is_file().then_some(file)
    }

    fn open_folder(&self, _folder: &Path) -> Result<()> {
        Err("The demo has no folders.".into())
    }
}

/// What a build at work made of itself so far: every agent has its own angle, ground and shape of picture.
fn draw_work(run: &Run, count: usize, side: u32) -> RgbaImage {
    let thing = thing(&run.dir);
    let done = look(&run.id);
    let look = Look {
        // It begins with a plain block.
        boards: done.boards.min(count as u32 + 1),
        braces: done.braces.min(count as u32 / 4),
        metal: done.metal && count > 5,
        ..done
    };
    let seed = run.id.bytes().map(usize::from).sum::<usize>();
    let (wide, tall, ground) = [
        (16, 9, [0.09, 0.09, 0.1]),
        (1, 1, GREY),
        (3, 4, [0.95, 0.95, 0.94]),
        (4, 3, [0.24, 0.25, 0.28]),
    ][seed % 4];
    let yaw = 25.0 + (seed % 5) as f32 * 14.0 + (count % 3) as f32 * 40.0;
    let picture = art::draw(thing, look, yaw, 20.0, side, ground);
    let short = wide.min(tall);
    let (width, height) = (
        picture.width() * wide / short,
        picture.height() * tall / short,
    );
    let mut whole = RgbaImage::from_pixel(width, height, *picture.get_pixel(0, 0));
    let at = |all: u32, part: u32| i64::from((all - part) / 2);
    let at = (at(width, picture.width()), at(height, picture.height()));
    imageops::overlay(&mut whole, &picture, at.0, at.1);
    whole
}

fn thing(path: &Path) -> Thing {
    let mut parts = path.iter();
    if parts.any(|p| p.to_string_lossy().contains("stool")) {
        Thing::Stool
    } else {
        Thing::Crate
    }
}

fn draw(path: &Path, side: u32) -> Option<RgbaImage> {
    let parts: Vec<_> = path.iter().filter_map(|p| p.to_str()).collect();
    let name = path.file_stem()?.to_str()?;
    let thing = thing(path);
    let (yaw, pitch) = if parts.contains(&"turn") {
        (name.parse::<f32>().ok()? * 10.0, TURN_PITCH)
    } else {
        match name {
            "corner" => (35.0, 22.0),
            "front" => (0.0, 5.0),
            "left" => (90.0, 5.0),
            "back" => (180.0, 5.0),
            "top" => (0.0, 80.0),
            _ => return None,
        }
    };
    let run = parts
        .iter()
        .position(|p| *p == "runs")
        .and_then(|at| parts.get(at + 1));
    let look = run.map_or(REFERENCE, |run| look(run));
    let ground = if run.is_some() { GREY } else { PAPER };
    Some(art::draw(thing, look, yaw, pitch, side, ground))
}

const REFERENCE: Look = Look {
    wood: [0.72, 0.49, 0.29],
    boards: 5,
    braces: 1,
    height: 0.82,
    frame: 0.13,
    metal: true,
};

/// Each run a little different, by its name.
fn look(run: &str) -> Look {
    let seed = run
        .bytes()
        .fold(17u32, |a, b| a.wrapping_mul(31).wrapping_add(u32::from(b)));
    let pick = |of: u32, shift: u32| (seed >> shift) % of;
    let vary = |shift: u32| pick(9, shift) as f32 / 8.0 - 0.5;
    let wood = [
        0.70 + 0.14 * vary(3),
        0.48 + 0.10 * vary(3) + 0.05 * vary(6),
        0.29 + 0.10 * vary(9),
    ];
    let plain = Look {
        wood,
        boards: 4 + pick(3, 4),
        braces: 1,
        height: 0.82 + 0.1 * vary(7),
        frame: 0.13 + 0.03 * vary(5),
        metal: true,
    };
    // The better the version, the nearer to the reference.
    if run.starts_with("opus-skills") || run.starts_with("astra") {
        plain
    } else if run.starts_with("sonnet") || run.starts_with("terra") {
        Look {
            braces: 2,
            metal: false,
            ..plain
        }
    } else if run.starts_with("opus") {
        Look {
            boards: 3,
            braces: 0,
            height: 1.0,
            frame: 0.2 + 0.04 * vary(5),
            ..plain
        }
    } else {
        Look {
            boards: 2,
            braces: 0,
            metal: false,
            height: 0.66,
            ..plain
        }
    }
}
