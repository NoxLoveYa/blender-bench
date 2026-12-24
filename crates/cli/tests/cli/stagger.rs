//! Builds of one version that would start together: one goes first, and the others wait for its answer.
//!
//! The stand-in's Claude answers only once `<stub>/hold-answer` is gone.

use super::resume::{args, calls, finishes, runs};
use super::*;

/// Run by `main.rs`.
pub const TESTS: &[(&str, fn())] = &[
    (
        "builds_of_one_version_start_after_the_first_answer",
        builds_of_one_version_start_after_the_first_answer,
    ),
    (
        "a_stop_while_waiting_for_an_answer_starts_nothing",
        a_stop_while_waiting_for_an_answer_starts_nothing,
    ),
    (
        "a_first_build_that_never_answers_holds_no_other",
        a_first_build_that_never_answers_holds_no_other,
    ),
];

/// Until `calls` builds are started and `held` others say that they wait for one.
fn held_back(bench: &Bench, id: &str, calls: usize, held: usize) {
    let reason = "Waits for the first answer of another build of its version";
    wait_until("build held back", || {
        count(&bench.stub(), "call-") == calls
            && bench
                .states(id)
                .iter()
                .filter(|(state, why)| state == "waiting" && why == reason)
                .count()
                == held
    });
}

fn hold_answer(bench: &Bench) -> PathBuf {
    let file = bench.stub().join("hold-answer");
    fs::write(&file, "").unwrap();
    file
}

fn builds_of_one_version_start_after_the_first_answer() {
    let bench = Bench::new("stagger");
    let answer = hold_answer(&bench);
    // No build ends before all have started.
    bench.hold();
    let said = bench.ok(&[
        "start",
        "--case",
        "box",
        "--versions",
        "a,b",
        "--builds",
        "2",
        "--parallel",
        "4",
        "--by",
        "test",
    ]);
    let id = said["id"].as_str().unwrap();
    // One of each version: they do not wait for each other.
    held_back(&bench, id, 2, 2);
    let started = calls(&bench, "-p");
    let mut models: Vec<&str> = started
        .iter()
        .map(|call| {
            let args = args(call);
            args[args.iter().position(|a| *a == "--model").unwrap() + 1]
        })
        .collect();
    models.sort();
    assert_eq!(models, ["claude-a", "claude-b"]);
    fs::remove_file(answer).unwrap();
    // The others start while the first ones are still at work.
    wait_until("all builds", || count(&bench.stub(), "build-") == 4);
    bench.release();
    finishes(&bench, id);
}

fn a_stop_while_waiting_for_an_answer_starts_nothing() {
    let bench = Bench::new("stagger-stop");
    let answer = hold_answer(&bench);
    let id = bench.start("a", "2");
    held_back(&bench, &id, 1, 1);
    bench.ok(&["stop", &id]);
    let stopped = runs(&bench, &id);
    let mut untried = 0;
    for run in &stopped {
        assert_eq!(
            (&run["state"], &run["reason"], &run["lost"]),
            (&"waiting".into(), &"Stopped".into(), &false.into()),
            "{run}"
        );
        let dir = Path::new(run["dir"].as_str().unwrap());
        untried += u32::from(!dir.join("session.txt").exists());
    }
    assert_eq!(untried, 1);
    assert_eq!(count(&bench.stub(), "call-"), 1);
    fs::remove_file(answer).unwrap();
    bench.ok(&["continue", &id]);
    finishes(&bench, &id);
}

fn a_first_build_that_never_answers_holds_no_other() {
    let bench = Bench::new("stagger-died");
    let answer = hold_answer(&bench);
    fs::write(bench.stub().join("die-first"), "").unwrap();
    let id = bench.start("a", "2");
    held_back(&bench, &id, 1, 1);
    let since = Instant::now();
    fs::remove_file(answer).unwrap();
    finishes(&bench, &id);
    // Well before the minute that an answer is waited for at most.
    assert!(since.elapsed() < Duration::from_secs(45));
    let mut states: Vec<String> = bench.states(&id).into_iter().map(|s| s.0).collect();
    states.sort();
    assert_eq!(states, ["done", "failed"]);
}
