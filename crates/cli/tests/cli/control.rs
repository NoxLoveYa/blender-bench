//! Starting and stopping the background process.

use std::time::SystemTime;

use super::*;

/// Run by `main.rs`.
pub const TESTS: &[(&str, fn())] = &[
    (
        "a_damaged_skills_setting_holds_back_only_versions_with_skills",
        a_damaged_skills_setting_holds_back_only_versions_with_skills,
    ),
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
    (
        "a_stop_wins_over_a_start_asked_for_before_it",
        a_stop_wins_over_a_start_asked_for_before_it,
    ),
    (
        "a_start_from_before_a_stop_stays_refused_after_a_newer_one",
        a_start_from_before_a_stop_stays_refused_after_a_newer_one,
    ),
    (
        "a_refused_again_leaves_the_run_and_its_session",
        a_refused_again_leaves_the_run_and_its_session,
    ),
    (
        "a_benchmark_without_its_experiment_file_is_listed_and_stops",
        a_benchmark_without_its_experiment_file_is_listed_and_stops,
    ),
    (
        "a_stop_written_before_a_launch_prevents_the_build",
        a_stop_written_before_a_launch_prevents_the_build,
    ),
    (
        "an_again_whose_starter_gave_up_removes_nothing",
        an_again_whose_starter_gave_up_removes_nothing,
    ),
    (
        "a_refused_start_leaves_a_crashed_run_as_it_was",
        a_refused_start_leaves_a_crashed_run_as_it_was,
    ),
];

/// Writes a stop while a session is about to start: `go_on` lets the runner get there, where it waits for `stop.lock`,
/// which this holds.
pub fn stop_before_the_launch(folder: &Path, go_on: impl FnOnce(), there: impl FnMut() -> bool) {
    let guard = fs::File::create(folder.join("stop.lock")).unwrap();
    guard.lock().unwrap();
    go_on();
    wait_until("session about to start", there);
    fs::write(folder.join("stop"), "").unwrap();
}

fn a_stop_written_before_a_launch_prevents_the_build() {
    let bench = Bench::new("stop-launch");
    bench.hold();
    let args = [
        "start",
        "--case",
        "box",
        "--versions",
        "a",
        "--builds",
        "2",
        "--parallel",
        "1",
        "--by",
        "test",
    ];
    let id = bench.ok(&args)["id"].as_str().unwrap().to_string();
    wait_until("build", || count(&bench.stub(), "build-") == 1);
    let folder = bench.root.join("experiments").join(&id);
    let about_to_start = folder.join("runs/a-2/stderr.log");
    stop_before_the_launch(&folder, || bench.release(), || about_to_start.exists());
    assert_eq!(bench.run(&["wait", &id]).0, 3);
    assert_eq!(count(&bench.stub(), "call-"), 1);
    assert_eq!(bench.states(&id)[1].0, "waiting");
}

fn an_again_whose_starter_gave_up_removes_nothing() {
    let bench = Bench::new("late-again");
    bench.hold();
    let id = bench.start("a", "1");
    wait_until("build", || count(&bench.stub(), "build-") == 1);
    bench.ok(&["stop", &id]);
    bench.release();
    let folder = bench.root.join("experiments").join(&id);
    let left = || {
        let files = ["outcome.json", "session.txt", "log.jsonl", "prompt.md"]
            .map(|name| fs::read(folder.join("runs/a-1").join(name)).ok());
        (files, count(&bench.state_transcripts(), ""))
    };
    let before = left();
    assert!(before.0.iter().all(Option::is_some) && before.1 > 0);
    // The worker waits for this lock before it claims the request.
    let alive = fs::File::create(folder.join("alive")).unwrap();
    alive.lock().unwrap();
    let token = format!("start-{}-{}", std::process::id(), nanos());
    fs::write(folder.join(&token), "").unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_bbench"));
    command
        .arg("--bench-again")
        .arg(&bench.root)
        .args([&id, &token, "a-1"]);
    bench.set_up(&mut command);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut worker = command.spawn().unwrap();
    wait_until("worker under way", || is_held(&folder.join("lock")));
    // As a starter that gives up does.
    fs::remove_file(folder.join(&token)).unwrap();
    alive.unlock().unwrap();
    wait_until("end of the worker", || worker.try_wait().unwrap().is_some());
    assert_eq!(left(), before);
}

fn a_refused_start_leaves_a_crashed_run_as_it_was() {
    let bench = Bench::new("refused-crashed");
    let (id, folder) = created(&bench);
    let outcome = folder.join("runs/a-1/outcome.json");
    let crashed = r#"{"state":"building"}"#;
    fs::write(&outcome, crashed).unwrap();
    stopped_on_the_way(&bench, &id, &["continue", &id]);
    assert_eq!(fs::read_to_string(&outcome).unwrap(), crashed);
}

/// A benchmark of one build that nothing has started yet, and its folder.
pub fn created(bench: &Bench) -> (String, PathBuf) {
    let new = bench::NewExperiment {
        title: String::new(),
        case: "box".into(),
        versions: vec!["a".into()],
        repeats: 1,
        parallel: 1,
        minutes: None,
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

fn a_stop_wins_over_a_start_asked_for_before_it() {
    let bench = Bench::new("stop-later");
    let store = bench::Store::open(&bench.root).unwrap();
    let (id, _) = created(&bench);
    // As a `continue` that was called before the stop and gets to the benchmark only after it.
    let asked = SystemTime::now();
    bench.ok(&["stop", &id]);
    let error = store.start(&id, asked).unwrap_err();
    assert!(error.contains("stopped"), "{error}");
    assert_eq!(bench.ok(&["show", &id])["status"], "stopped");
    assert_eq!(count(&bench.stub(), "seen-build-"), 0);
    // One asked for after it works, and a stop of what has finished changes nothing.
    bench.ok(&["continue", &id]);
    assert_eq!(bench.run(&["wait", &id]).0, 0);
    assert_eq!(bench.ok(&["stop", &id])["status"], "finished");

    // Nor does a stop where nothing runs put other words in place of why it stands still.
    let id = bench.start("limit", "1");
    assert_eq!(bench.run(&["wait", &id]).0, 3);
    let said = bench.ok(&["stop", &id]);
    assert_eq!(said["status"], "stands-still", "{said}");
    assert_eq!(said["reason"], "Claude Code: You've hit your limit");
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

/// Stops the benchmark while the command starts it: once the worker has the lock and has not answered.
pub fn stopped_on_the_way(bench: &Bench, id: &str, args: &[&str]) {
    stopped_on_the_way_after(bench, id, args, || ());
}

/// The same, with `first` done before the stop; gives the error and what `first` gave.
pub fn stopped_on_the_way_after<T>(
    bench: &Bench,
    id: &str,
    args: &[&str],
    first: impl FnOnce() -> T,
) -> (String, T) {
    let folder = bench.root.join("experiments").join(id);
    // As after a start that took the stop away: an older one that is there would make this one wait for `alive`.
    let _ = fs::remove_file(folder.join("stop"));
    // A worker takes this lock before it answers, so it waits here.
    let alive = fs::File::create(folder.join("alive")).unwrap();
    alive.lock().unwrap();
    thread::scope(|scope| {
        let started = scope.spawn(|| bench.run(args));
        wait_until("worker under way", || is_held(&folder.join("lock")));
        let kept = first();
        let stopped = scope.spawn(|| bench.ok(&["stop", id]));
        wait_until("stop", || folder.join("stop").exists());
        alive.unlock().unwrap();
        let (code, said) = started.join().unwrap();
        stopped.join().unwrap();
        assert_eq!(code, 1, "{said}");
        let error = said["error"].as_str().unwrap();
        assert!(error.contains("stopped"), "{said}");
        (error.to_string(), kept)
    })
}

fn a_start_from_before_a_stop_stays_refused_after_a_newer_one() {
    let bench = Bench::new("stop-older");
    let store = bench::Store::open(&bench.root).unwrap();
    let (id, _) = created(&bench);
    let asked = SystemTime::now();
    bench.ok(&["stop", &id]);
    // The newer one takes the stop away.
    bench.hold();
    bench.ok(&["continue", &id]);
    let error = store.start(&id, asked).unwrap_err();
    assert!(error.contains("stopped"), "{error}");
    // Which does not end the newer one.
    assert!(store.is_running(&id));
    bench.release();
    resume::finishes(&bench, &id);
}

fn a_refused_again_leaves_the_run_and_its_session() {
    let bench = Bench::new("refused-again");
    bench.hold();
    let id = bench.start("a", "1");
    wait_until("build", || count(&bench.stub(), "build-") == 1);
    bench.ok(&["stop", &id]);
    bench.release();
    let run = bench.root.join("experiments").join(&id).join("runs/a-1");
    let left = || {
        let files = ["outcome.json", "session.txt", "log.jsonl", "prompt.md"]
            .map(|name| fs::read(run.join(name)).ok());
        let transcripts = count(&bench.root.join("state/claude/projects/work"), "");
        (files, transcripts)
    };
    let before = left();
    assert!(before.0.iter().all(Option::is_some) && before.1 > 0);
    stopped_on_the_way(&bench, &id, &["again", &id, "--run", "a-1"]);
    assert_eq!(left(), before);
    // The session that was paid for is gone on with.
    bench.ok(&["continue", &id]);
    resume::finishes(&bench, &id);
    assert_eq!(resume::runs(&bench, &id)[0]["resumed"], 1);
}

fn a_benchmark_without_its_experiment_file_is_listed_and_stops() {
    let bench = Bench::new("unlisted");
    let (never_run, folder) = created(&bench);
    bench.hold();
    let id = bench.start("a", "1");
    wait_until("build", || count(&bench.stub(), "build-") == 1);
    let experiments = bench.root.join("experiments");
    fs::remove_file(experiments.join(&id).join("experiment.json")).unwrap();
    fs::remove_file(folder.join("experiment.json")).unwrap();
    // As a `create` that died half way left it.
    fs::create_dir_all(experiments.join("half/case")).unwrap();
    let list = bench.ok(&["list"]);
    let mut damaged: Vec<&str> = list["damaged"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["id"].as_str().unwrap())
        .collect();
    damaged.sort();
    let mut published = [id.as_str(), never_run.as_str()];
    published.sort();
    assert_eq!(damaged, published, "{list}");
    let said = bench.ok(&["stop", &id]);
    assert_eq!(said["status"], "stopped", "{said}");
    assert!(!bench::Store::open(&bench.root).unwrap().is_running(&id));
}

fn a_damaged_skills_setting_holds_back_only_versions_with_skills() {
    let bench = Bench::new("skills-setting");
    fs::write(bench.root.join("state/skills-repo.txt"), [0xff, 0xfe, 0xff]).unwrap();
    let mut start = Command::new(env!("CARGO_BIN_EXE_bbench"));
    start.args([
        "start",
        "--case",
        "box",
        "--versions",
        "a",
        "--builds",
        "1",
        "--by",
        "test",
    ]);
    bench.set_up(&mut start);
    // It would win over the setting.
    start.env_remove("BENCH_SKILLS_REPO");
    let output = start.output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let said: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(bench.run(&["wait", said["id"].as_str().unwrap()]).0, 0);
}
