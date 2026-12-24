//! Invented data, for a look at the app without a store: nothing is built and nothing is written.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use bench::{
    Case, Checks, Experiment, NewExperiment, Outcome, Result, Run, SkillCommit, Skills, State,
    Version, View,
};
use image::RgbaImage;

use super::Source;
use crate::art::{self, Look, Thing};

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
    running: Vec<String>,
    changes: u64,
    now: u64,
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
            runs.push(Run {
                dir: root.join("runs").join(&id),
                id,
                version: version.id.clone(),
                number: n as u32 + 1,
                outcome: outcomes[n].clone(),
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
        ..ended(State::Done, "", seconds, cost_usd)
    }
}

fn waiting(reason: &str) -> Outcome {
    Outcome {
        reason: reason.into(),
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
const LIMIT: &str = "The usage limit of your Claude plan is reached. It resets at 16:00.";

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
        ];
        let [opus, sonnet, alone, haiku] = [0, 1, 2, 3].map(|i| &versions[i]);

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
                    waiting(LIMIT),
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
        Self {
            state: Mutex::new(Data {
                cases: vec![crate_case, stool],
                versions,
                experiments: vec![of_agent, of_tuner, running, stopped, finished],
                running: ["5-crate", "4-stool", "3-crate"].map(String::from).to_vec(),
                changes: 0,
                now,
            }),
        }
    }

    /// As one who starts for the first time sees it.
    pub fn empty(now: u64) -> Self {
        let demo = Self::new(now);
        demo.state().experiments.clear();
        demo.state().running.clear();
        demo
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

    fn save_version(&self, version: &Version) -> Result<()> {
        self.state().versions.push(version.clone());
        Ok(())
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
        Ok(state.experiments.iter().map(|e| e.id.clone()).collect())
    }

    /// They change only by `start` and `stop`, which count.
    fn mark(&self, _id: &str) -> u64 {
        self.state().changes
    }

    fn experiment(&self, id: &str) -> Result<Experiment> {
        let state = self.state();
        let found = state.experiments.iter().find(|e| e.id == id);
        found.cloned().ok_or_else(|| "It is not there.".into())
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
        state.experiments.insert(0, made);
        Ok(id)
    }

    /// Its next builds seem to begin, and stay so.
    fn start(&self, id: &str) -> Result<()> {
        let mut state = self.state();
        state.changes += 1;
        let started = Some(state.now);
        if let Some(experiment) = state.experiments.iter_mut().find(|e| e.id == id) {
            let waiting = experiment
                .runs
                .iter_mut()
                .filter(|r| r.outcome.state == State::Waiting);
            for (i, run) in waiting.enumerate() {
                run.outcome = Outcome::default();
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

    fn stop(&self, id: &str) -> Result<()> {
        let mut state = self.state();
        state.changes += 1;
        state.running.retain(|r| r != id);
        let runs = state
            .experiments
            .iter_mut()
            .filter(|e| e.id == id)
            .flat_map(|e| &mut e.runs);
        for run in runs.filter(|r| r.outcome.state == State::Building) {
            run.outcome = Outcome::default();
        }
        Ok(())
    }

    fn is_running(&self, id: &str) -> bool {
        self.state().running.iter().any(|r| r == id)
    }

    fn picture(&self, path: &Path, side: u32) -> Result<RgbaImage> {
        draw(path, side).ok_or_else(|| format!("{} is not a picture of the demo.", path.display()))
    }

    fn open_folder(&self, _folder: &Path) -> Result<()> {
        Err("The demo has no folders.".into())
    }
}

fn draw(path: &Path, side: u32) -> Option<RgbaImage> {
    let parts: Vec<_> = path.iter().filter_map(|p| p.to_str()).collect();
    let name = path.file_stem()?.to_str()?;
    let thing = if parts.iter().any(|p| p.contains("stool")) {
        Thing::Stool
    } else {
        Thing::Crate
    };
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
    Some(art::draw(thing, look, yaw, pitch, side, Some(ground)))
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
    if run.starts_with("opus-skills") {
        plain
    } else if run.starts_with("sonnet") {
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
