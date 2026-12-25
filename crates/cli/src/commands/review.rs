//! Blind reviews of a finished benchmark, and the ranking from one.

use std::time::SystemTime;

use bench::{Experiment, Provider, Result, Review, ReviewState, Reviewer, State, Store, figures};
use serde_json::{Value, json};

use super::experiment;
use crate::Output;
use crate::args::Args;
use crate::blind;
use crate::report;

/// `<model>[:<effort>]`; the engine checks both.
pub fn reviewer(text: &str) -> Reviewer {
    match text.split_once(':') {
        Some((model, effort)) => Reviewer {
            model: model.into(),
            effort: effort.into(),
        },
        None => Reviewer {
            model: text.into(),
            ..Reviewer::default()
        },
    }
}

pub fn reviewers(args: Args) -> Result<Output> {
    args.none()?;
    let all: Vec<Value> = bench::reviewers()
        .iter()
        .map(|offered| {
            let mut value = report::reviewer(&offered.reviewer);
            value["title"] = json!(offered.title);
            value["account"] = json!(Provider::of(&offered.reviewer.model).map(Provider::account));
            value["default"] = json!(offered.reviewer == Reviewer::default());
            value
        })
        .collect();
    Ok(Output::Json(json!({
        "reviewers": all,
        "review_sessions": bench::PASSES,
        "review_sessions_most": bench::MOST_SESSIONS,
    })))
}

pub fn review(args: Args) -> Result<Output> {
    // A `stop` from now on wins.
    let now = SystemTime::now();
    let id = args.word("the id of the benchmark")?;
    let asked = args.get("reviewer")?.map(reviewer).unwrap_or_default();
    let by = args.get("by")?.unwrap_or_default().trim();
    if by.is_empty() {
        return Err("--by is missing: say who asks, such as the name of your agent".into());
    }
    let store = Store::find()?;
    let told = |e| blind::error(&store, id, e);
    let versions = figures::compared(&experiment(&store, id).map_err(told)?);
    let review = store.review(id, &asked, by, now).map_err(told)?;
    Ok(Output::Json(json!({
        "id": id,
        "review": review,
        "reviewer": report::reviewer(&asked),
        "review_sessions": bench::PASSES,
        "review_sessions_most": bench::MOST_SESSIONS,
        "warning": report::warning(&versions, &asked),
    })))
}

/// The review asked for; else the newest that is done.
fn chosen<'e>(experiment: &'e Experiment, asked: Option<&str>) -> Result<&'e Review> {
    let id = &experiment.id;
    let review = match asked {
        Some(asked) => experiment
            .reviews
            .iter()
            .find(|r| r.id == asked)
            .ok_or_else(|| {
                format!("there is no review \"{asked}\": `bbench show {id}` has them")
            })?,
        None => experiment
            .reviews
            .iter()
            .rev()
            .find(|r| r.state == ReviewState::Done)
            // Waiting for one that is spent would be in vain.
            .or_else(|| experiment.reviews.last().filter(|r| r.is_spent()))
            .ok_or_else(|| {
                if experiment.reviews.is_empty() {
                    format!("\"{id}\" has no review: `bbench review {id} --by <name>` asks for one")
                } else {
                    format!("no review of \"{id}\" is done yet: `bbench wait {id}`")
                }
            })?,
    };
    if review.state == ReviewState::Waiting && review.is_spent() {
        return Err(format!(
            "{} of \"{id}\": {}",
            review.id,
            bench::spent_reason()
        ));
    }
    if review.state != ReviewState::Done {
        return Err(format!(
            "{} of \"{id}\" is not done yet: `bbench wait {id}`",
            review.id
        ));
    }
    Ok(review)
}

/// What the review says about one run; a failed run counts 0.
fn marks(review: &Review, run: &bench::Run) -> Value {
    let score = review.scores.iter().find(|s| s.run == run.id);
    let mut value = score.map_or_else(|| json!({ "run": run.id, "quality": 0.0 }), report::score);
    value["failed"] = json!(run.outcome.state == State::Failed);
    value
}

pub fn ranking(args: Args) -> Result<Output> {
    let id = args.word("the id of the benchmark")?;
    let percent: f32 = args
        .number("quality")?
        .unwrap_or(figures::QUALITY_SHARE * 100.0);
    if !(0.0..=100.0).contains(&percent) {
        return Err("--quality is 0 to 100".into());
    }
    let store = Store::find()?;
    let experiment = experiment(&store, id).map_err(|e| blind::error(&store, id, e))?;
    if experiment.hides_names() {
        return Err(format!(
            "\"{id}\" waits for the owner's blind ranking: no scores until they have ranked or skipped, in the window"
        ));
    }
    let review = chosen(&experiment, args.get("review")?)?;
    let ranking: Vec<Value> = figures::ranking(&experiment, review, percent / 100.0)
        .into_iter()
        .map(|rank| {
            let runs: Vec<Value> = experiment
                .runs
                .iter()
                .filter(|r| r.version == rank.version && r.outcome.state != State::LeftOut)
                .map(|r| marks(review, r))
                .collect();
            json!({
                "place": rank.place,
                "version": rank.version,
                "score": rank.score,
                "close": rank.close,
                "quality": rank.quality,
                "speed": rank.speed,
                "seconds": rank.seconds,
                "runs": runs,
            })
        })
        .collect();
    Ok(Output::Json(json!({
        "id": id,
        "review": review.id,
        "reviewer": report::reviewer(&review.reviewer),
        "quality_share": percent,
        "warning": report::warning(&figures::compared(&experiment), &review.reviewer),
        "ranking": ranking,
    })))
}
