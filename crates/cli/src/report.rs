//! What the JSON of the commands is made of. `docs/AGENT-GUIDE.md` names every field.

use std::cmp::Reverse;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use bench::{
    Case, Experiment, Provider, Review, ReviewState, Reviewer, Run, Score, Skills, State, Version,
    figures,
};
use serde_json::{Map, Value, json};

pub fn path(path: &Path) -> String {
    // `refs/x` from a case file gets the separators of the rest.
    path.components().collect::<PathBuf>().display().to_string()
}

pub fn case(case: &Case, folder: &Path) -> Value {
    let views: Vec<Value> = case
        .views
        .iter()
        .map(|v| {
            json!({
                "name": v.name,
                "yaw": v.yaw,
                "pitch": v.pitch,
                "reference": v.reference.as_ref().map(|r| path(&folder.join(r))),
            })
        })
        .collect();
    json!({
        "id": case.id,
        "title": case.title,
        "minutes": case.minutes,
        "dir": path(folder),
        "prompt": path(&folder.join("prompt.md")),
        "views": views,
    })
}

pub fn version(version: &Version) -> Value {
    let skills = match &version.skills {
        Skills::None => "none",
        Skills::WorkingCopy => "working-copy",
        Skills::Commit(commit) => commit,
    };
    json!({
        "id": version.id,
        "title": version.title,
        "model": version.model,
        "effort": version.effort,
        "skills": skills,
    })
}

pub fn state_name(state: State) -> &'static str {
    match state {
        State::Waiting => "waiting",
        State::Building => "building",
        State::Built => "built",
        State::Photographing => "photographing",
        State::Done => "done",
        State::Failed => "failed",
        State::LeftOut => "left-out",
    }
}

pub fn reviewer(reviewer: &Reviewer) -> Value {
    json!({ "model": reviewer.model, "effort": reviewer.effort })
}

/// What a benchmark takes from the owner's accounts: builds and review sessions, per account that gets any.
pub fn spends(
    versions: &[Version],
    builds_per_version: u32,
    reviewer: Option<&Reviewer>,
) -> Vec<Value> {
    [Provider::Claude, Provider::OpenAi]
        .into_iter()
        .filter_map(|provider| {
            let of = |model: &str| Provider::of(model) == Some(provider);
            let builds =
                versions.iter().filter(|v| of(&v.model)).count() as u32 * builds_per_version;
            let reviews = reviewer.is_some_and(|r| of(&r.model));
            let (sessions, most) = if reviews {
                (bench::PASSES, bench::MOST_SESSIONS)
            } else {
                (0, 0)
            };
            (builds + sessions > 0).then(|| {
                json!({
                    "account": provider.account(),
                    "builds": builds,
                    "review_sessions": sessions,
                    "review_sessions_most": most,
                })
            })
        })
        .collect()
}

/// Said when the reviewer may favour its own work.
pub fn warning(versions: &[Version], reviewer: &Reviewer) -> Option<String> {
    figures::may_favour_own(versions, reviewer).then(|| {
        format!(
            "The reviewer's model, {}, is one of the compared models and not all versions use it: it may favour its \
             own work.",
            reviewer.model
        )
    })
}

pub fn score(score: &Score) -> Value {
    json!({
        "run": score.run,
        "shape": score.shape,
        "joins": score.joins,
        "materials": score.materials,
        "details": score.details,
        "quality": score.quality,
        "spread": score.spread,
        "notes": score.notes,
    })
}

/// Whether it used all its sessions; not while its last one is at work.
fn gave_up(review: &Review, running: bool) -> bool {
    review.is_spent() && !(running && review.state == ReviewState::Reviewing)
}

/// State and reason of a review. Without a process, what was at work was interrupted.
fn review_brief(review: &Review, running: bool) -> Value {
    let (state, reason) = match review.state {
        _ if gave_up(review, running) => (ReviewState::Waiting, bench::spent_reason()),
        ReviewState::Reviewing if !running => (ReviewState::Waiting, INTERRUPTED.into()),
        state => (state, review.reason.clone()),
    };
    let state = match state {
        ReviewState::Waiting => "waiting",
        ReviewState::Reviewing => "reviewing",
        ReviewState::Done => "done",
    };
    json!({
        "id": review.id,
        "reviewer": reviewer(&review.reviewer),
        "state": state,
        "reason": reason,
        "passes": review.passes,
    })
}

fn review(review: &Review, experiment: &Experiment, running: bool) -> Value {
    let mut value = review_brief(review, running);
    for (name, field) in [
        ("by", json!(review.by)),
        ("started", json!(review.started)),
        ("sessions", json!(review.sessions)),
        ("seconds", json!(review.seconds)),
        ("cost_usd", json!(known(review.cost_usd))),
        (
            "cached",
            json!(bench::review_cached(folder(experiment), review)),
        ),
        (
            "scores",
            // Kept from the owner until their blind ranking, so that it does not sway them.
            review
                .scores
                .iter()
                .filter(|_| !experiment.hides_names())
                .map(score)
                .collect(),
        ),
        (
            "warning",
            json!(warning(&figures::compared(experiment), &review.reviewer)),
        ),
        (
            "dir",
            json!(path(&folder(experiment).join("reviews").join(&review.id))),
        ),
    ] {
        value[name] = field;
    }
    value
}

/// A cost of 0 is unknown: null, so that it does not look free.
fn known(cost: f64) -> Option<f64> {
    (cost > 0.0).then_some(cost)
}

/// How a benchmark stands.
pub struct Status {
    /// `running`, `finished`, `waits-for-owner`, `stopped` or `stands-still`.
    pub name: &'static str,
    pub reason: String,
    pub running: bool,
}

impl Status {
    pub fn of(experiment: &Experiment, running: bool, stopped: bool) -> Self {
        let outcomes = || experiment.runs.iter().map(|r| &r.outcome);
        let open = || outcomes().filter(|o| matches!(o.state, State::Waiting | State::Built));
        let reviews = || {
            experiment
                .reviews
                .iter()
                .filter(|r| r.state != ReviewState::Done && !gave_up(r, running))
        };
        // A review that is asked for is part of the work, but not one that can do no more.
        let built = figures::Counts::of(experiment).is_finished();
        let finished = built && reviews().next().is_none();
        // Said until a later review takes its place.
        let spent = || {
            experiment
                .reviews
                .last()
                .filter(|r| gave_up(r, running))
                .map(|r| format!("{}: {}", r.id, bench::spent_reason()))
        };
        let reason_of_one = || {
            open()
                .map(|o| &o.reason)
                .chain(reviews().map(|r| &r.reason))
                .find(|reason| !reason.is_empty())
                .cloned()
        };
        let (name, reason) = if running {
            // Why nothing happens, when nothing does.
            let busy = outcomes()
                .any(|o| matches!(o.state, State::Building | State::Photographing))
                || reviews().any(|r| r.state == ReviewState::Reviewing);
            (
                "running",
                reason_of_one().filter(|_| !busy).unwrap_or_default(),
            )
        } else if finished && experiment.hides_names() {
            (
                "waits-for-owner",
                "The owner has not ranked the results yet".into(),
            )
        } else if finished {
            ("finished", spent().unwrap_or_default())
        } else if stopped {
            ("stopped", "Stopped".into())
        } else {
            let reason = reason_of_one().unwrap_or_else(|| {
                if built {
                    "Only a review is left: `continue` does it".into()
                } else {
                    "Its background process ended early: `continue` does the rest".into()
                }
            });
            ("stands-still", reason)
        };
        Self {
            name,
            reason,
            running,
        }
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

const INTERRUPTED: &str = "Interrupted: `continue` goes on with it";

/// State and reason of a run. Without a process, what was at work was interrupted.
fn state_of(run: &Run, running: bool) -> (State, &str) {
    match run.outcome.state {
        State::Building if !running => (State::Waiting, INTERRUPTED),
        State::Photographing if !running => (State::Built, INTERRUPTED),
        state => (state, &run.outcome.reason),
    }
}

fn short_run(run: &Run, running: bool) -> Map<String, Value> {
    let (state, reason) = state_of(run, running);
    let elapsed = run
        .outcome
        .started
        .filter(|_| state == State::Building)
        .map(|started| now().saturating_sub(started));
    let mut map = Map::new();
    map.insert("id".into(), json!(run.id));
    map.insert("state".into(), json!(state_name(state)));
    map.insert("reason".into(), json!(reason));
    map.insert("seconds".into(), json!(run.outcome.seconds));
    map.insert("elapsed_seconds".into(), json!(elapsed));
    map
}

fn run(run: &Run, case: &Case, running: bool) -> Value {
    let outcome = &run.outcome;
    let mut map = short_run(run, running);
    let file = |name: &str| {
        let file = run.dir.join("out").join(name);
        file.is_file().then(|| path(&file))
    };
    let pictures = (outcome.state == State::Done).then(|| {
        let shots = run.dir.join("shots");
        let views: Map<String, Value> = case
            .views
            .iter()
            .map(|v| {
                let file = shots.join(format!("{}.png", v.name));
                (v.name.clone(), json!(path(&file)))
            })
            .collect();
        json!({ "views": views, "turn_dir": path(&shots.join("turn")) })
    });
    let checks = outcome.checks.as_ref().map(|c| {
        json!({
            "triangles": c.triangles,
            "objects": c.objects,
            "materials": c.materials,
            "textures": c.textures,
            "non_manifold_edges": c.non_manifold_edges,
            "size": c.size,
        })
    });
    for (name, value) in [
        ("version", json!(run.version)),
        ("number", json!(run.number)),
        ("started", json!(outcome.started)),
        ("model_seconds", json!(outcome.model_seconds)),
        ("cost_usd", json!(known(outcome.cost_usd))),
        ("turns", json!(outcome.turns)),
        ("resumed", json!(outcome.resumed)),
        ("lost", json!(outcome.lost)),
        ("cached", json!(outcome.cached)),
        ("checks", json!(checks)),
        ("outside", json!(outcome.outside)),
        ("dir", json!(path(&run.dir))),
        ("model_blend", json!(file("model.blend"))),
        ("model_glb", json!(file("model.glb"))),
        ("pictures", json!(pictures)),
    ] {
        map.insert(name.into(), value);
    }
    Value::Object(map)
}

fn counts(experiment: &Experiment, running: bool) -> Value {
    let count = |state| {
        experiment
            .runs
            .iter()
            .filter(|r| state_of(r, running).0 == state)
            .count()
    };
    let mut map = Map::new();
    map.insert("all".into(), json!(experiment.runs.len()));
    for state in [
        State::Waiting,
        State::Building,
        State::Built,
        State::Photographing,
        State::Done,
        State::Failed,
        State::LeftOut,
    ] {
        map.insert(state_name(state).into(), json!(count(state)));
    }
    Value::Object(map)
}

/// The folder of an experiment, which holds its frozen case.
fn folder(experiment: &Experiment) -> &Path {
    experiment.case_dir.parent().unwrap_or(&experiment.case_dir)
}

/// Said with all that could tell the owner who is who, while they rank blind.
pub const HIDDEN: &str = "The owner ranks these results blind and has not yet: do not tell them which result or \
                          version is whose, or which scores better.";

/// How far the owner is with their ranking and notes.
pub fn human(experiment: &Experiment) -> &'static str {
    let judgement = experiment.judgement.as_ref();
    if experiment.hides_names() {
        "waiting"
    } else if judgement.is_some_and(|j| j.ranked.is_some()) {
        "ranked"
    } else if judgement.is_some_and(|j| j.skipped.is_some()) {
        "skipped"
    } else if judgement
        .is_some_and(|j| !j.order.is_empty() || !j.grades.is_empty() || j.has_notes())
    {
        "draft"
    } else {
        "none"
    }
}

/// What the engine says, without the ids of runs while the names are hidden: a reason or an error can name a run, as
/// in the path of one of its files.
pub fn told(experiment: &Experiment, text: &str) -> String {
    let runs = experiment.runs.iter().filter(|_| experiment.hides_names());
    let mut ids: Vec<&str> = runs.map(|r| r.id.as_str()).collect();
    // The longer first: one id can be the end of another.
    ids.sort_by_key(|id| Reverse(id.len()));
    ids.iter()
        .fold(text.into(), |text, id| text.replace(id, "(hidden)"))
}

/// One benchmark in a few fields, as in `list`.
pub fn summary(experiment: &Experiment, status: &Status) -> Value {
    json!({
        "id": experiment.id,
        "title": experiment.title,
        "by": experiment.by,
        "created": experiment.created,
        "case_id": experiment.case.id,
        "version_ids": experiment.versions.iter().map(|v| &v.id).collect::<Vec<_>>(),
        "status": status.name,
        "reason": told(experiment, &status.reason),
        "running": status.running,
        "human": human(experiment),
        "counts": counts(experiment, status.running),
        "dir": path(folder(experiment)),
    })
}

/// Round by round, the versions in their order: the order they are built in can be mixed for a blind ranker, and
/// is not told.
fn listed(experiment: &Experiment) -> Vec<&Run> {
    let mut runs: Vec<&Run> = experiment.runs.iter().collect();
    runs.sort_by_key(|r| {
        let version = experiment.versions.iter().position(|v| v.id == r.version);
        (r.number, version)
    });
    runs
}

/// As `wait` gives it: with the state of each run, but while the names are hidden only the counts. The owner's window
/// shows each build at work with its time, so a time or a state of one run would tell which it is.
pub fn brief(experiment: &Experiment, status: &Status) -> Value {
    let mut value = summary(experiment, status);
    if !experiment.hides_names() {
        value["runs"] = listed(experiment)
            .into_iter()
            .map(|r| Value::Object(short_run(r, status.running)))
            .collect();
    }
    value["reviews"] = experiment
        .reviews
        .iter()
        .map(|r| {
            let mut review = review_brief(r, status.running);
            let reason = told(experiment, review["reason"].as_str().unwrap_or_default());
            review["reason"] = json!(reason);
            review
        })
        .collect();
    value
}

/// Everything, as `show` gives it.
pub fn whole(experiment: &Experiment, status: &Status) -> Value {
    let versions: Vec<Value> = experiment
        .versions
        .iter()
        .map(|v| {
            let averages = figures::averages(experiment, &v.id);
            let mut value = version(v);
            value["averages"] = json!({
                "done": averages.done,
                "failed": averages.failed,
                "seconds": averages.time.map(|t| json!({
                    "average": t.average,
                    "fastest": t.fastest,
                    "slowest": t.slowest,
                })),
                "cost_usd": averages.cost,
                "cost_known_of": { "known": averages.cost_known, "ended": averages.ended },
                "triangles": averages.triangles,
                "cached": averages.cached,
            });
            value
        })
        .collect();
    let mut value = summary(experiment, status);
    // Who asks for everything is told the runs, so also the reason as it is.
    value["reason"] = json!(status.reason);
    value["parallel"] = json!(experiment.parallel);
    value["human_first"] = json!(experiment.human_first);
    value["has_notes"] = json!(experiment.judgement.as_ref().is_some_and(|j| j.has_notes()));
    if experiment.hides_names() {
        value["note"] = json!(HIDDEN);
    }
    value["case"] = case(&experiment.case, &experiment.case_dir);
    value["versions"] = json!(versions);
    value["runs"] = listed(experiment)
        .into_iter()
        .map(|r| run(r, &experiment.case, status.running))
        .collect();
    value["reviews"] = experiment
        .reviews
        .iter()
        .map(|r| review(r, experiment, status.running))
        .collect();
    value
}
