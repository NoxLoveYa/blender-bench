//! What a crash, a full disk or a damaged file leaves behind.

use super::*;

/// Run by `main.rs`.
pub const TESTS: &[(&str, fn())] = &[
    (
        "a_build_that_ended_is_finished_not_built_again",
        a_build_that_ended_is_finished_not_built_again,
    ),
    (
        "a_lost_outcome_is_no_permission_to_build_again",
        a_lost_outcome_is_no_permission_to_build_again,
    ),
    (
        "a_damaged_experiment_does_not_start",
        a_damaged_experiment_does_not_start,
    ),
];

fn experiment_dir(bench: &Bench, id: &str) -> PathBuf {
    bench.root.join("experiments").join(id)
}

/// The build sessions that were ever started.
fn sessions(bench: &Bench) -> usize {
    count(&bench.stub(), "seen-build-")
}

/// Waits for the end and gives the only run, which has its pictures and its files.
fn finished(bench: &Bench, id: &str) -> Value {
    let (code, said) = bench.run(&["wait", id]);
    assert_eq!((code, &said["result"]), (0, &"finished".into()), "{said}");
    let run = bench.ok(&["show", id])["runs"][0].clone();
    assert_eq!(run["state"], "done", "{run}");
    let dir = Path::new(run["dir"].as_str().unwrap());
    let blend = fs::read_to_string(dir.join("out/model.blend")).unwrap();
    assert_eq!(blend, "BLENDER stand-in");
    assert!(dir.join("work/env.txt").is_file());
    run
}

fn a_build_that_ended_is_finished_not_built_again() {
    let bench = Bench::new("ended");
    let id = bench.start("a", "1");
    let started = finished(&bench, &id)["started"].clone();
    let run = experiment_dir(&bench, &id).join("runs/a-1");
    let lose_the_end = |outcome: Value| {
        fs::write(run.join("outcome.json"), outcome.to_string()).unwrap();
        bench.ok(&["continue", &id]);
        finished(&bench, &id)
    };
    // Without the numbers of the session: its log tells them.
    let shown = lose_the_end(serde_json::json!({ "state": "building", "started": started }));
    assert_eq!(
        (&shown["cost_usd"], &shown["turns"]),
        (&0.5.into(), &3.into())
    );
    // Asked to build it again, it is looked at first: a finished session is not given up.
    let building = serde_json::json!({ "state": "building", "started": started });
    fs::write(run.join("outcome.json"), building.to_string()).unwrap();
    let (code, said) = bench.run(&["again", &id, "--run", "a-1"]);
    assert_eq!(code, 1, "{said}");
    // Nor is it left out: it is finished first, too.
    fs::write(run.join("outcome.json"), building.to_string()).unwrap();
    let (code, said) = bench.run(&["leave-out", &id, "--run", "a-1"]);
    assert_eq!(code, 1, "{said}");
    assert_eq!(bench.states(&id)[0].0, "built");
    bench.ok(&["continue", &id]);
    finished(&bench, &id);
    // With them, and a log that says nothing.
    fs::write(run.join("log.jsonl"), "").unwrap();
    let shown = lose_the_end(serde_json::json!(
        { "state": "building", "started": started, "seconds": 321.0, "cost_usd": 0.25 }
    ));
    assert_eq!(
        (&shown["seconds"], &shown["cost_usd"]),
        (&321.0.into(), &0.25.into())
    );
    assert_eq!(sessions(&bench), 1);

    // The files are still in the work folder, and something is in their way.
    bench.hold();
    let id = bench.start("a", "1");
    wait_until("build", || count(&bench.stub(), "build-") == 1);
    let blocker = experiment_dir(&bench, &id).join("runs/a-1/work");
    fs::create_dir_all(blocker.join("env.txt")).unwrap();
    bench.release();
    let (code, said) = bench.run(&["wait", &id]);
    assert_eq!(
        (code, &said["result"]),
        (3, &"stands-still".into()),
        "{said}"
    );
    let (code, said) = bench.run(&["continue", &id]);
    assert_eq!(code, 1, "{said}");
    assert!(said["error"].as_str().unwrap().contains("a-1"), "{said}");
    fs::remove_dir_all(blocker).unwrap();
    bench.ok(&["continue", &id]);
    finished(&bench, &id);
    assert_eq!(sessions(&bench), 2);
}

fn a_lost_outcome_is_no_permission_to_build_again() {
    let bench = Bench::new("lost");
    let id = bench.start("a", "1");
    finished(&bench, &id);
    let run = experiment_dir(&bench, &id).join("runs/a-1");
    fs::remove_file(run.join("outcome.json")).unwrap();
    fs::write(run.join("log.jsonl"), "half a li").unwrap();
    let mut before = Vec::new();
    files(&run, &run, &mut before);

    let (code, said) = bench.run(&["continue", &id]);
    assert_eq!(code, 1, "{said}");
    let error = said["error"].as_str().unwrap();
    assert!(error.contains("\"a-1\""), "{error}");
    assert!(error.contains(&run.components().collect::<PathBuf>().display().to_string()));
    let mut after = Vec::new();
    files(&run, &run, &mut after);
    assert_eq!(before, after);
    assert_eq!(sessions(&bench), 1);
}

fn a_damaged_experiment_does_not_start() {
    let bench = Bench::new("damaged");
    // `A` is the file of `a` on Windows.
    let (code, said) = bench.run(&[
        "plan",
        "--case",
        "box",
        "--versions",
        "a,A",
        "--builds",
        "1",
    ]);
    assert_eq!(code, 1, "{said}");
    let id = bench.start("a", "1");
    finished(&bench, &id);
    for (name, from, to, why) in [
        ("case/case.json", r#""front""#, r#""..\\x""#, "plain name"),
        (
            "experiment.json",
            r#""a-1""#,
            r#""a-1","A-1""#,
            "one folder",
        ),
    ] {
        let file = experiment_dir(&bench, &id).join(name);
        let good = fs::read_to_string(&file).unwrap();
        fs::write(&file, good.replace(from, to)).unwrap();
        // It can still be looked at.
        bench.ok(&["show", &id]);
        let (code, said) = bench.run(&["continue", &id]);
        assert_eq!(code, 1, "{said}");
        assert!(said["error"].as_str().unwrap().contains(why), "{said}");
        fs::write(&file, good).unwrap();
    }
    bench.ok(&["continue", &id]);
}
