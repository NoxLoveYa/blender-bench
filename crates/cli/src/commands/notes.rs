//! The owner's ranking and notes, to read: only the owner writes them, in the window.

use bench::{Experiment, Judgement, Result, Store, figures};
use serde_json::{Value, json};

use super::experiment;
use crate::Output;
use crate::args::Args;
use crate::blind;
use crate::report;

fn written(better: &str, worse: &str) -> bool {
    !better.trim().is_empty() || !worse.trim().is_empty()
}

/// The grades, the order and what comes of them only once it is submitted: until then it is a draft.
fn of(experiment: &Experiment) -> Value {
    let judgement = experiment.judgement.clone().unwrap_or_default();
    let shown = match judgement.ranked {
        Some(_) => judgement.clone(),
        None => Judgement::default(),
    };
    let title = |version: &str| {
        let found = experiment.versions.iter().find(|v| v.id == version);
        found.map(|v| &v.title)
    };
    let version_of = |run: &str| {
        let found = experiment.runs.iter().find(|r| r.id == run);
        found.map(|r| &*r.version)
    };
    let letter = |run: &str| {
        let at = judgement.labels.iter().position(|r| r == run);
        at.map(bench::letter)
    };
    let ranking: Vec<Value> = figures::human_ranking(experiment, &shown)
        .iter()
        .map(|rank| {
            json!({
                "place": rank.place,
                "version": rank.version,
                "title": title(&rank.version),
                "wins": rank.wins,
                "mean_grade": rank.mean_grade,
            })
        })
        .collect();
    let letters: Vec<Value> = judgement
        .labels
        .iter()
        .map(|run| {
            json!({
                "letter": letter(run),
                "run": run,
                "version": version_of(run),
                "grade": shown.grade(run),
            })
        })
        .collect();
    let versions: Vec<Value> = judgement
        .versions
        .iter()
        .filter(|n| written(&n.better, &n.worse))
        .map(|n| {
            json!({
                "version": n.version,
                "title": title(&n.version),
                "better": n.better,
                "worse": n.worse,
            })
        })
        .collect();
    let runs: Vec<Value> = judgement
        .runs
        .iter()
        .filter(|n| written(&n.better, &n.worse))
        .map(|n| {
            let version = version_of(&n.run);
            json!({
                "run": n.run,
                "letter": letter(&n.run),
                "version": version,
                "title": version.and_then(title),
                "better": n.better,
                "worse": n.worse,
            })
        })
        .collect();
    json!({
        "id": experiment.id,
        "title": experiment.title,
        "human": report::human(experiment),
        "ranked": judgement.ranked,
        "blind": judgement.blind,
        "skipped": judgement.skipped,
        "ranking": ranking,
        "order": shown.order,
        "letters": letters,
        "overall": judgement.overall,
        "versions": versions,
        "runs": runs,
    })
}

pub fn notes(args: Args) -> Result<Output> {
    let id = args.word("the id of the benchmark")?;
    let store = Store::find()?;
    let experiment = experiment(&store, id).map_err(|e| blind::error(&store, id, e))?;
    if experiment.hides_names() {
        return Err(format!(
            "\"{id}\" waits for the owner's blind ranking: the notes can be read once they have ranked or skipped"
        ));
    }
    Ok(Output::Json(of(&experiment)))
}
