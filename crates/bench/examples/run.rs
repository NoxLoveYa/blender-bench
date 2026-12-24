//! `cargo run -p bench --example run -- <case> <repeats> <version>...`: a new experiment, run to its end.

use std::path::Path;
use std::sync::mpsc;

use bench::{NewExperiment, Result, Runner, Store};

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [case, repeats, versions @ ..] = args.as_slice() else {
        return Err("use: run <case> <repeats> <version>...".into());
    };
    let store = Store::open(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))?;
    let id = store.create(&NewExperiment {
        title: String::new(),
        case: case.clone(),
        versions: versions.to_vec(),
        repeats: repeats.parse().map_err(|_| "repeats is a number")?,
        parallel: 2,
        by: String::new(),
    })?;
    println!("experiments/{id}");

    let (send, changes) = mpsc::channel();
    let runner = Runner::start(store.clone(), &id, move || {
        let _ = send.send(());
    })?;
    let mut shown = Vec::new();
    for () in changes {
        let experiment = store.experiment(&id)?;
        shown.resize(experiment.runs.len(), None);
        for (run, last) in experiment.runs.iter().zip(&mut shown) {
            let now = (run.outcome.state, run.outcome.reason.clone());
            if last.as_ref() != Some(&now) {
                println!("{}: {:?} {}", run.id, now.0, now.1);
                *last = Some(now);
            }
        }
        if !runner.is_running() {
            break;
        }
    }
    Ok(())
}
