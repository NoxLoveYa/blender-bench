//! Starting and stopping the background process.

use super::*;

/// Run by `main.rs`.
pub const TESTS: &[(&str, fn())] = &[
    (
        "a_stop_during_a_start_ends_with_no_session",
        a_stop_during_a_start_ends_with_no_session,
    ),
    (
        "a_running_benchmark_with_a_damaged_file_still_stops",
        a_running_benchmark_with_a_damaged_file_still_stops,
    ),
    (
        "a_worker_that_cannot_answer_starts_no_session",
        a_worker_that_cannot_answer_starts_no_session,
    ),
];

/// A benchmark of one build that nothing has started yet, and its folder.
pub fn created(bench: &Bench) -> (String, PathBuf) {
    let new = bench::NewExperiment {
        title: String::new(),
        case: "box".into(),
        versions: vec!["a".into()],
        repeats: 1,
        parallel: 1,
        by: "test".into(),
        review: None,
        human_first: false,
    };
    let id = bench::Store::open(&bench.root)
        .unwrap()
        .create(&new)
        .unwrap();
    let folder = bench.root.join("experiments").join(&id);
    (id, folder)
}

fn a_stop_during_a_start_ends_with_no_session() {
    let bench = Bench::new("stop-start");
    let (id, folder) = created(&bench);
    // A worker takes this lock before it answers, so it waits here, not at work yet.
    let alive = fs::File::create(folder.join("alive")).unwrap();
    alive.lock().unwrap();
    thread::scope(|scope| {
        let started = scope.spawn(|| bench.run(&["continue", &id]));
        wait_until("start under way", || is_held(&folder.join("starting")));
        // Now, as a rule, the worker is launched and holds nothing yet.
        let stopped = scope.spawn(|| bench.ok(&["stop", &id]));
        wait_until("stop that reached the worker", || {
            is_held(&folder.join("lock")) && folder.join("stop").exists()
        });
        alive.unlock().unwrap();
        let (code, said) = started.join().unwrap();
        assert_eq!(code, 1, "{said}");
        assert!(
            said["error"].as_str().unwrap().contains("stopped"),
            "{said}"
        );
        let said = stopped.join().unwrap();
        assert_eq!(said["status"], "stopped", "{said}");
    });
    assert_eq!(count(&bench.stub(), "seen-build-"), 0);
    assert_eq!(bench.states(&id)[0].0, "waiting");
    // The next start removes the stop.
    bench.ok(&["continue", &id]);
    let (code, said) = bench.run(&["wait", &id]);
    assert_eq!((code, &said["result"]), (0, &"finished".into()), "{said}");
}

fn a_running_benchmark_with_a_damaged_file_still_stops() {
    let bench = Bench::new("damaged-stop");
    bench.hold();
    let id = bench.start("a", "1");
    wait_until("build", || count(&bench.stub(), "build-") == 1);
    let file = bench
        .root
        .join("experiments")
        .join(&id)
        .join("experiment.json");
    let whole = fs::read(&file).unwrap();
    fs::write(&file, "{").unwrap();
    let said = bench.ok(&["stop", &id]);
    assert_eq!(said["id"], id.as_str(), "{said}");
    assert_eq!(said["status"], "stopped", "{said}");
    assert!(said["damaged"].is_string(), "{said}");
    let store = bench::Store::open(&bench.root).unwrap();
    assert!(!store.is_running(&id));
    fs::write(&file, whole).unwrap();
    assert_eq!(bench.states(&id)[0].0, "waiting");
}

fn a_worker_that_cannot_answer_starts_no_session() {
    let bench = Bench::new("answer");
    let (id, folder) = created(&bench);
    // As `Store::start` launches it, with this test as its starter.
    let token = format!("start-{}-1", std::process::id());
    let worker = || {
        let mut command = Command::new(env!("CARGO_BIN_EXE_bbench"));
        command
            .arg("--bench-worker")
            .arg(&bench.root)
            .args([&id, &token]);
        bench.set_up(&mut command);
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let mut child = command.spawn().unwrap();
        wait_until("end of the worker", || child.try_wait().unwrap().is_some());
    };
    // No note: the starter has taken it back.
    worker();
    assert_eq!(count(&bench.stub(), "seen-build-"), 0);
    assert_eq!(bench.states(&id)[0].0, "waiting");
    // With its note the same worker answers and works.
    fs::write(folder.join(&token), "").unwrap();
    worker();
    let answer = fs::read(folder.join(format!("{token}.answer"))).unwrap();
    assert!(answer.is_empty(), "{}", String::from_utf8_lossy(&answer));
    assert_eq!(count(&bench.stub(), "seen-build-"), 1);
}
