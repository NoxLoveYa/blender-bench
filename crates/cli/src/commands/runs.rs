//! Benchmarks: plan, start, look at them, wait for them, stop and go on.

use std::thread;
use std::time::{Duration, Instant, SystemTime};

use bench::{NewExperiment, Provider, Result, Store, figures};
use serde_json::{Value, json};

use super::{experiment, review};
use crate::Output;
use crate::args::Args;
use crate::blind;
use crate::report::{self, Status};

/// The options of `plan` and `start`, checked, and what they would do.
fn planned(store: &Store, args: &Args) -> Result<(NewExperiment, Value)> {
    args.none()?;
    let new = NewExperiment {
        title: args.get("title")?.unwrap_or_default().into(),
        case: args.need("case")?.into(),
        versions: args
            .need("versions")?
            .split(',')
            .map(str::to_string)
            .collect(),
        repeats: args.number("builds")?.ok_or("--builds is missing")?,
        parallel: args.number("parallel")?.unwrap_or(2),
        minutes: None,
        by: args.get("by")?.unwrap_or_default().trim().into(),
        review: args.get("reviewer")?.map(review::reviewer),
        human_first: match args.get("human")? {
            None | Some("later") => false,
            Some("first") => true,
            Some(_) => return Err("--human is first or later".into()),
        },
    };
    if !(1..=4).contains(&new.parallel) {
        return Err("--parallel is 1 to 4".into());
    }
    let (case, versions) = store.check(&new)?;
    let builds = new.repeats * versions.len() as u32;
    let places = bench::limit();
    let plan = json!({
        "case": case.id,
        "versions": versions.iter().map(report::version).collect::<Vec<_>>(),
        "builds_per_version": new.repeats,
        "parallel": new.parallel,
        "builds": builds,
        "minutes_per_build": case.minutes,
        "longest_minutes": figures::longest_minutes(builds, new.parallel.min(places), case.minutes),
        "places": places,
        "human_first": new.human_first,
        "reviewer": new.review.as_ref().map(report::reviewer),
        "review_sessions": new.review.as_ref().map_or(0, |_| bench::PASSES),
        "review_sessions_most": new.review.as_ref().map_or(0, |_| bench::MOST_SESSIONS),
        "spends": report::spends(&versions, new.repeats, new.review.as_ref()),
        "warning": new.review.as_ref().and_then(|r| report::warning(&versions, r)),
    });
    Ok((new, plan))
}

pub fn plan(args: Args) -> Result<Output> {
    let (_, plan) = planned(&Store::find()?, &args)?;
    Ok(Output::Json(plan))
}

pub fn start(args: Args) -> Result<Output> {
    // Before the benchmark is there: a `stop` of it wins from the first moment.
    let asked = SystemTime::now();
    let store = Store::find()?;
    let (new, mut plan) = planned(&store, &args)?;
    if new.by.is_empty() {
        return Err("--by is missing: say who asks, such as the name of your agent".into());
    }
    let id = store.create(&new)?;
    store
        .start(&id, asked)
        .map_err(|e| match store.hides_names(&id) {
            true => format!(
                "\"{id}\" is made but did not start. {}",
                blind::error(&store, &id, e)
            ),
            false => {
                format!(
                    "\"{id}\" is made but did not start: {e}. `bbench continue {id}` tries again."
                )
            }
        })?;
    plan["id"] = json!(id);
    plan["dir"] = json!(report::path(&store.root().join("experiments").join(&id)));
    Ok(Output::Json(plan))
}

/// Whether it runs and what is on disk, in that order: a run that ends in between then shows as ended.
fn look(store: &Store, id: &str) -> Result<(bench::Experiment, Status)> {
    let running = store.is_running(id);
    let experiment = experiment(store, id)?;
    let status = Status::of(&experiment, running, store.was_stopped(id));
    Ok((experiment, status))
}

pub fn list(args: Args) -> Result<Output> {
    args.none()?;
    let store = Store::find()?;
    let (experiments, damaged) = store.scan_experiments()?;
    let all = experiments
        .iter()
        .filter_map(|e| match look(&store, &e.id) {
            // The owner removed it in the window since the scan.
            Err(_) if !store.root().join("experiments").join(&e.id).is_dir() => None,
            Err(error) => Some(Err(blind::error(&store, &e.id, error))),
            Ok((e, status)) => Some(Ok(report::summary(&e, &status))),
        })
        .collect::<Result<Vec<_>>>()?;
    let damaged: Vec<Value> = damaged
        .into_iter()
        .map(|d| {
            let error = blind::error(&store, &d.id, d.error);
            json!({ "id": d.id, "error": error })
        })
        .collect();
    Ok(Output::Json(json!({
        "root": report::path(store.root()),
        "experiments": all,
        "damaged": damaged,
    })))
}

pub fn show(args: Args) -> Result<Output> {
    let id = args.word("the id of the benchmark")?;
    let (experiment, status) = look(&Store::find()?, id)?;
    Ok(Output::Json(report::whole(&experiment, &status)))
}

pub fn wait(args: Args) -> Result<Output> {
    let id = args.word("the id of the benchmark")?;
    let minutes: u64 = args.number("minutes")?.unwrap_or(5);
    let store = Store::find()?;
    let end = Instant::now() + Duration::from_secs(minutes.saturating_mul(60));
    let mut failures = 0;
    loop {
        let late = Instant::now() >= end;
        match look(&store, id) {
            Ok((experiment, status)) => {
                failures = 0;
                let result = match status.name {
                    "finished" => Some(("finished", 0)),
                    // Not waited for: a person may take days.
                    "waits-for-owner" => Some(("waits-for-owner", 5)),
                    "running" => late.then_some(("time-up", 4)),
                    _ => Some(("stands-still", 3)),
                };
                if let Some((result, code)) = result {
                    let mut value = report::brief(&experiment, &status);
                    value["result"] = json!(result);
                    return Ok(Output::Exit(value, code));
                }
            }
            // A file that is being replaced right now can fail to read.
            Err(e) if failures == 20 || late => return Err(blind::error(&store, id, e)),
            Err(_) => failures += 1,
        }
        thread::sleep(Duration::from_millis(200));
    }
}

pub fn stop(args: Args) -> Result<Output> {
    let id = args.word("the id of the benchmark")?;
    let store = Store::find()?;
    // One that is not there, in the words of the other commands. A damaged one must still stop.
    if !store.root().join("experiments").join(id).is_dir() {
        experiment(&store, id)?;
    }
    store.stop(id).map_err(|e| blind::error(&store, id, e))?;
    Ok(Output::Json(match look(&store, id) {
        Ok((experiment, status)) => report::summary(&experiment, &status),
        Err(damaged) => {
            let damaged = blind::error(&store, id, damaged);
            json!({ "id": id, "status": "stopped", "running": false, "damaged": damaged })
        }
    }))
}

/// Builds a lost or cut run anew: one more session, so it says whose.
pub fn again(args: Args) -> Result<Output> {
    // A `stop` from now on wins.
    let asked = SystemTime::now();
    let id = args.word("the id of the benchmark")?;
    let run = args.need("run")?;
    let store = Store::find()?;
    let told = |e| blind::error(&store, id, e);
    let found = experiment(&store, id).map_err(told)?;
    store.build_again(id, run, asked).map_err(told)?;
    let version = found
        .runs
        .iter()
        .find(|r| r.id == run)
        .and_then(|r| found.versions.iter().find(|v| v.id == r.version));
    let (experiment, status) = look(&store, id).map_err(told)?;
    let mut value = report::summary(&experiment, &status);
    let mut providers = found.versions.iter().map(|v| Provider::of(&v.model));
    let first = providers.next();
    // Where not all build on one account, that of this run would tell which version it is of.
    if experiment.hides_names() && providers.any(|other| Some(other) != first) {
        value["note"] = json!(format!(
            "One more session is spent on the account of its version. `bbench show {id}` says which, and may tell \
             which version is which."
        ));
    } else if let Some(version) = version {
        value["spends"] = json!(report::spends(std::slice::from_ref(version), 1, None));
    }
    Ok(Output::Json(value))
}

/// Ends a lost or cut run without another session.
pub fn leave_out(args: Args) -> Result<Output> {
    let id = args.word("the id of the benchmark")?;
    let run = args.need("run")?;
    let store = Store::find()?;
    let told = |e| blind::error(&store, id, e);
    experiment(&store, id).map_err(told)?;
    store.leave_out(id, run).map_err(told)?;
    let (experiment, status) = look(&store, id).map_err(told)?;
    Ok(Output::Json(report::summary(&experiment, &status)))
}

pub fn resume(args: Args) -> Result<Output> {
    // A `stop` from now on wins.
    let asked = SystemTime::now();
    let id = args.word("the id of the benchmark")?;
    let store = Store::find()?;
    let told = |e| blind::error(&store, id, e);
    experiment(&store, id).map_err(told)?;
    store.start(id, asked).map_err(told)?;
    let (experiment, status) = look(&store, id).map_err(told)?;
    Ok(Output::Json(report::summary(&experiment, &status)))
}
