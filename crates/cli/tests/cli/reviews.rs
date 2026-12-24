//! What a review spends and keeps.

use std::os::windows::fs::OpenOptionsExt;

use super::*;

/// Run by `main.rs`.
pub const TESTS: &[(&str, fn())] = &[
    (
        "a_pass_on_disk_is_not_paid_for_again",
        a_pass_on_disk_is_not_paid_for_again,
    ),
    (
        "unusable_answers_take_at_most_six_sessions_and_a_refusal_one",
        unusable_answers_take_at_most_six_sessions_and_a_refusal_one,
    ),
    (
        "a_new_review_leaves_stopped_ones_to_continue",
        a_new_review_leaves_stopped_ones_to_continue,
    ),
    (
        "a_review_never_starts_a_seventh_session",
        a_review_never_starts_a_seventh_session,
    ),
    (
        "a_refused_continue_does_not_wake_a_stopped_review",
        a_refused_continue_does_not_wake_a_stopped_review,
    ),
    (
        "a_review_asked_for_before_a_stop_never_runs",
        a_review_asked_for_before_a_stop_never_runs,
    ),
    (
        "a_stop_written_before_a_launch_prevents_the_review",
        a_stop_written_before_a_launch_prevents_the_review,
    ),
    (
        "a_review_that_was_not_admitted_is_never_paid_for",
        a_review_that_was_not_admitted_is_never_paid_for,
    ),
    (
        "a_late_worker_of_a_review_that_is_gone_does_nothing",
        a_late_worker_of_a_review_that_is_gone_does_nothing,
    ),
    (
        "a_finished_answer_is_used_without_a_new_session",
        a_finished_answer_is_used_without_a_new_session,
    ),
    (
        "a_log_that_cannot_be_read_buys_nothing",
        a_log_that_cannot_be_read_buys_nothing,
    ),
    (
        "a_review_finds_an_answer_after_a_gap_in_its_sessions",
        a_review_finds_an_answer_after_a_gap_in_its_sessions,
    ),
    (
        "a_review_session_after_a_gap_writes_over_nothing",
        a_review_session_after_a_gap_writes_over_nothing,
    ),
    (
        "a_review_skips_letters_of_other_runs",
        a_review_skips_letters_of_other_runs,
    ),
    (
        "a_refused_review_that_is_held_is_asked_for_again",
        a_refused_review_that_is_held_is_asked_for_again,
    ),
];

/// A done review whose first pass took two sessions, with the files of its first session and its marks lost: gives the
/// review's folder, the id and the lost marks.
fn lose_the_first_log(bench: &Bench, sessions_used: u32) -> (PathBuf, String, Vec<u8>) {
    fs::write(bench.stub().join("bad"), "1").unwrap();
    let id = reviewed(bench);
    assert_eq!(bench.run(&["wait", &id]).0, 0);
    let folder = review_folder(bench, &id, "review-1");
    let marks = fs::read(folder.join("pass-1.json")).unwrap();
    fs::remove_file(folder.join("pass-1.json")).unwrap();
    fs::remove_file(folder.join("pass-1.log.jsonl")).unwrap();
    rewrite(&folder, |review| {
        review["state"] = "reviewing".into();
        (review["passes"], review["sessions"]) = (2.into(), sessions_used.into());
    });
    (folder, id, marks)
}

fn a_review_finds_an_answer_after_a_gap_in_its_sessions() {
    let bench = Bench::new("gap-answer");
    let (folder, id, marks) = lose_the_first_log(&bench, 6);
    bench.ok(&["continue", &id]);
    assert_eq!(bench.run(&["wait", &id]).0, 0);
    assert_eq!(review_states(&bench, &id), ["done"]);
    assert_eq!(fs::read(folder.join("pass-1.json")).unwrap(), marks);
    assert_eq!(sessions(&bench), 4);
}

fn a_review_session_after_a_gap_writes_over_nothing() {
    let bench = Bench::new("gap-session");
    let (folder, id, _) = lose_the_first_log(&bench, 4);
    // Nothing tells the letters of the second session, so the pass is bought again.
    fs::remove_file(folder.join("pass-1-2.letters.json")).unwrap();
    let left = [
        "pass-1.prompt.md",
        "pass-1.stderr.log",
        "pass-1-2.prompt.md",
        "pass-1-2.log.jsonl",
    ];
    for name in left {
        fs::write(folder.join(name), "as it was").unwrap();
    }
    bench.ok(&["continue", &id]);
    assert_eq!(bench.run(&["wait", &id]).0, 0);
    assert_eq!(review_states(&bench, &id), ["done"]);
    assert_eq!(sessions(&bench), 5);
    for name in left {
        let now = fs::read_to_string(folder.join(name)).unwrap();
        assert_eq!(now, "as it was", "{name}");
    }
    assert!(folder.join("pass-1-3.log.jsonl").is_file());
}

fn a_review_skips_letters_of_other_runs() {
    let bench = Bench::new("other-letters");
    let id = reviewed(&bench);
    assert_eq!(bench.run(&["wait", &id]).0, 0);
    let folder = review_folder(&bench, &id, "review-1");
    lose_the_second_pass(&folder, 3);
    fs::write(folder.join("pass-2.letters.json"), r#"[["A","a-9"]]"#).unwrap();
    bench.ok(&["continue", &id]);
    let (code, said) = bench.run(&["wait", &id]);
    assert_eq!(code, 0, "{said}");
    assert_eq!(sessions(&bench), 4);

    // With no session left, such letters do not keep it from being spent.
    lose_the_second_pass(&folder, 6);
    fs::write(folder.join("pass-2-2.letters.json"), r#"[["A","a-9"]]"#).unwrap();
    rewrite(&folder, |review| review["state"] = "waiting".into());
    let shown = bench.ok(&["show", &id]);
    let spent = bench::spent_reason();
    assert_eq!(shown["reviews"][0]["reason"], spent.as_str(), "{shown}");
}

fn a_refused_review_that_is_held_is_asked_for_again() {
    let bench = Bench::new("held-refusal");
    let id = reviewed(&bench);
    assert_eq!(bench.run(&["wait", &id]).0, 0);
    let folder = review_folder(&bench, &id, "review-2");
    let args = ["review", &id, "--by", "test"];
    // Shared for reading only: it cannot be written or removed.
    let (error, held) = control::stopped_on_the_way_after(&bench, &id, &args, || {
        fs::File::options()
            .read(true)
            .share_mode(1)
            .open(folder.join("review.json"))
            .unwrap()
    });
    assert!(error.contains("Ask for it again"), "{error}");
    assert!(folder.is_dir());
    drop(held);
    bench.ok(&["continue", &id]);
    assert_eq!(bench.run(&["wait", &id]).0, 0);
    assert!(!folder.exists());
    assert_eq!(sessions(&bench), 3);
}

fn review_folder(bench: &Bench, id: &str, review: &str) -> PathBuf {
    let reviews = bench.root.join("experiments").join(id).join("reviews");
    reviews.join(review)
}

/// Changes `review.json`, as a crash or an older run left it.
fn rewrite(folder: &Path, change: impl FnOnce(&mut Value)) {
    let file = folder.join("review.json");
    let mut review: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    change(&mut review);
    fs::write(&file, review.to_string()).unwrap();
}

fn a_stop_written_before_a_launch_prevents_the_review() {
    let bench = Bench::new("stop-review-launch");
    bench.hold();
    let id = reviewed(&bench);
    wait_until("build", || count(&bench.stub(), "build-") == 1);
    let record = review_folder(&bench, &id, "review-1").join("review.json");
    let counted = || -> Option<u64> {
        let review: Value = serde_json::from_slice(&fs::read(&record).ok()?).ok()?;
        review["sessions"].as_u64()
    };
    let folder = bench.root.join("experiments").join(&id);
    control::stop_before_the_launch(&folder, || bench.release(), || counted() == Some(1));
    assert_eq!(bench.run(&["wait", &id]).0, 3);
    assert_eq!((sessions(&bench), counted()), (0, Some(0)));
    bench.ok(&["continue", &id]);
    assert_eq!(bench.run(&["wait", &id]).0, 0);
    assert_eq!(sessions(&bench), 3);
}

fn a_review_that_was_not_admitted_is_never_paid_for() {
    let bench = Bench::new("unadmitted");
    let id = reviewed(&bench);
    assert_eq!(bench.run(&["wait", &id]).0, 0);
    control::stopped_on_the_way(&bench, &id, &["review", &id, "--by", "test"]);
    assert_eq!(review_states(&bench, &id), ["done"]);

    // As a starter that died before its request was admitted left one.
    let left = review_folder(&bench, &id, "review-2");
    fs::create_dir(&left).unwrap();
    let first = review_folder(&bench, &id, "review-1").join("review.json");
    fs::copy(first, left.join("review.json")).unwrap();
    rewrite(&left, |review| {
        review["state"] = "waiting".into();
        review["reason"] = "Not started yet".into();
        (review["passes"], review["sessions"]) = (0.into(), 0.into());
    });
    // While a starter is at it, it is work. After that it is none.
    let starting = bench.root.join("experiments").join(&id).join("starting");
    let starting = fs::File::create(starting).unwrap();
    starting.lock().unwrap();
    assert_eq!(bench.run(&["wait", &id]).0, 3);
    drop(starting);
    assert_eq!(bench.run(&["wait", &id]).0, 0);
    assert_eq!(review_states(&bench, &id), ["done"]);
    bench.ok(&["continue", &id]);
    assert_eq!(bench.run(&["wait", &id]).0, 0);
    assert!(!left.exists());
    assert_eq!(sessions(&bench), 3);
}

fn a_late_worker_of_a_review_that_is_gone_does_nothing() {
    let bench = Bench::new("late-gone");
    let id = reviewed(&bench);
    assert_eq!(bench.run(&["wait", &id]).0, 0);
    // One that waits, which the request of another review would set aside.
    let other = review_folder(&bench, &id, "review-2");
    fs::create_dir(&other).unwrap();
    let first = review_folder(&bench, &id, "review-1").join("review.json");
    fs::copy(first, other.join("review.json")).unwrap();
    rewrite(&other, |review| {
        review["state"] = "waiting".into();
        (review["passes"], review["sessions"]) = (0.into(), 0.into());
    });
    let before = fs::read(other.join("review.json")).unwrap();

    // As the worker of `review-3` comes once its starter could not take back the note, only the review.
    let folder = bench.root.join("experiments").join(&id);
    let note = format!("start-{}-{}", std::process::id(), nanos());
    fs::write(folder.join(&note), "").unwrap();
    let mut worker = Command::new(env!("CARGO_BIN_EXE_bbench"));
    worker.arg("--bench-reviewer").arg(&bench.root);
    worker.args([&id, &note, "review-3"]);
    bench.set_up(&mut worker);
    let mut worker = worker.spawn().unwrap();
    let answer = folder.join(format!("{note}.answer"));
    wait_until("answer", || answer.is_file());
    worker.wait().unwrap();

    let said = fs::read_to_string(answer).unwrap();
    assert!(said.contains("not there"), "{said}");
    assert_eq!(fs::read(other.join("review.json")).unwrap(), before);
    assert_eq!(sessions(&bench), 3);
}

/// A review of one build as a crash before the file of its second pass left it; gives that file's bytes.
fn lose_the_second_pass(folder: &Path, sessions: u32) -> Vec<u8> {
    let file = folder.join("pass-2.json");
    let marks = fs::read(&file).unwrap();
    fs::remove_file(file).unwrap();
    rewrite(folder, |review| {
        review["state"] = "reviewing".into();
        (review["passes"], review["sessions"]) = (1.into(), sessions.into());
    });
    marks
}

fn a_finished_answer_is_used_without_a_new_session() {
    let bench = Bench::new("kept-answer");
    let id = reviewed(&bench);
    assert_eq!(bench.run(&["wait", &id]).0, 0);
    let folder = review_folder(&bench, &id, "review-1");
    // With no session left to buy one.
    let marks = lose_the_second_pass(&folder, 6);
    bench.ok(&["continue", &id]);
    assert_eq!(bench.run(&["wait", &id]).0, 0);
    assert_eq!(review_states(&bench, &id), ["done"]);
    assert_eq!(fs::read(folder.join("pass-2.json")).unwrap(), marks);
    assert_eq!(sessions(&bench), 3);
}

fn a_log_that_cannot_be_read_buys_nothing() {
    let bench = Bench::new("locked-log");
    let id = reviewed(&bench);
    assert_eq!(bench.run(&["wait", &id]).0, 0);
    let folder = review_folder(&bench, &id, "review-1");
    lose_the_second_pass(&folder, 3);
    // Shared with no one, as a virus scanner can hold it.
    let held = fs::File::options()
        .read(true)
        .share_mode(0)
        .open(folder.join("pass-2.log.jsonl"))
        .unwrap();
    bench.ok(&["continue", &id]);
    let (code, said) = bench.run(&["wait", &id]);
    assert_eq!(code, 3, "{said}");
    assert!(
        said["reason"].as_str().unwrap().contains("cannot be read"),
        "{said}"
    );
    assert_eq!(sessions(&bench), 3);
    drop(held);
    bench.ok(&["continue", &id]);
    assert_eq!(bench.run(&["wait", &id]).0, 0);
    assert_eq!(sessions(&bench), 3);
}

/// A benchmark of one build with a review.
fn reviewed(bench: &Bench) -> String {
    let args = [
        "start",
        "--case",
        "box",
        "--versions",
        "a",
        "--builds",
        "1",
        "--reviewer",
        "claude-b:low",
        "--by",
        "test",
    ];
    bench.ok(&args)["id"].as_str().unwrap().into()
}

fn sessions(bench: &Bench) -> usize {
    count(&bench.stub(), "prompt-")
}

fn review_states(bench: &Bench, id: &str) -> Vec<String> {
    bench.ok(&["show", id])["reviews"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["state"].as_str().unwrap().into())
        .collect()
}

fn a_pass_on_disk_is_not_paid_for_again() {
    let bench = Bench::new("passes");
    // Two pictures whose names differ in the ending only.
    picture(&bench.root.join("cases/box/refs/side.png"), 9);
    picture(&bench.root.join("cases/box/refs/side.jpg"), 200);
    fs::write(bench.stub().join("limit-review"), "3").unwrap();
    let id = reviewed(&bench);
    assert_eq!(bench.run(&["wait", &id]).0, 3);
    assert_eq!(sessions(&bench), 3);

    let copies = fs::read_dir(bench.stub().join("blind-1/refs")).unwrap();
    let mut bright: Vec<bool> = copies
        .map(|copy| {
            let picture = image::open(copy.unwrap().path()).unwrap().to_rgb8();
            picture.get_pixel(8, 8).0[0] > 100
        })
        .collect();
    bright.sort();
    assert_eq!(bright, [false, true], "both pictures of the case");

    // As after a crash between the second pass and its count, and with the first one's file damaged.
    let folder = bench
        .root
        .join("experiments")
        .join(&id)
        .join("reviews/review-1");
    let record = folder.join("review.json");
    let mut review: Value = serde_json::from_slice(&fs::read(&record).unwrap()).unwrap();
    review["passes"] = 1.into();
    review["state"] = "reviewing".into();
    review["reason"] = "".into();
    fs::write(&record, review.to_string()).unwrap();
    fs::write(folder.join("pass-1.json"), "half a li").unwrap();
    let second = fs::read(folder.join("pass-2.json")).unwrap();

    bench.ok(&["continue", &id]);
    assert_eq!(bench.run(&["wait", &id]).0, 0);
    assert_eq!(
        sessions(&bench),
        4,
        "the third only: the first is in its log"
    );
    assert_eq!(fs::read(folder.join("pass-2.json")).unwrap(), second);
    assert_eq!(
        fs::read_to_string(folder.join("pass-1.damaged-1.json")).unwrap(),
        "half a li"
    );
    assert_eq!(bench.ok(&["show", &id])["reviews"][0]["passes"], 3);
}

fn unusable_answers_take_at_most_six_sessions_and_a_refusal_one() {
    let bench = Bench::new("sessions");
    fs::write(bench.stub().join("every-other-bad"), "").unwrap();
    let id = reviewed(&bench);
    assert_eq!(bench.run(&["wait", &id]).0, 0);
    assert_eq!(sessions(&bench), 6);

    fs::write(bench.stub().join("refuse"), "").unwrap();
    bench.ok(&["review", &id, "--by", "test"]);
    let (code, said) = bench.run(&["wait", &id]);
    assert_eq!(code, 3, "{said}");
    assert!(
        said["reason"]
            .as_str()
            .unwrap()
            .contains("I will not score"),
        "{said}"
    );
    assert_eq!(sessions(&bench), 7);
}

fn a_review_never_starts_a_seventh_session() {
    let bench = Bench::new("seventh");
    // The limit at the first request: that session is not one of the review's.
    fs::write(bench.stub().join("limit-review"), "1").unwrap();
    let id = reviewed(&bench);
    assert_eq!(bench.run(&["wait", &id]).0, 3);
    let folder = bench.root.join("experiments").join(&id);
    let record = folder.join("reviews/review-1/review.json");
    let on_disk = || -> Value { serde_json::from_slice(&fs::read(&record).unwrap()).unwrap() };
    assert_eq!(on_disk()["sessions"], 0);

    // A crash in a session: of a worker that this test starts as `Store::start` does, and can kill.
    let hold = bench.stub().join("hold-review");
    fs::write(&hold, "").unwrap();
    let token = format!("start-{}-1", std::process::id());
    fs::write(folder.join(&token), "").unwrap();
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
    let mut worker = command.spawn().unwrap();
    wait_until("second session", || sessions(&bench) == 2);
    assert_eq!(on_disk()["sessions"], 1);
    worker.kill().unwrap();
    worker.wait().unwrap();
    fs::remove_file(&hold).unwrap();

    // Answers that never fit: two sessions a time, and only one is left the third time.
    fs::write(bench.stub().join("bad"), "100").unwrap();
    for (total, code) in [(3, 3), (5, 3), (6, 0), (6, 0)] {
        bench.ok(&["continue", &id]);
        let (got, said) = bench.run(&["wait", &id]);
        assert_eq!(got, code, "{said}");
        assert_eq!(on_disk()["sessions"], total, "{said}");
    }
    assert_eq!(sessions(&bench), 7);
    // Every session kept its own log, the one that was given back too.
    let logs = fs::read_dir(folder.join("reviews/review-1"))
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".log.jsonl"))
        .count();
    assert_eq!(logs, 7);
    let spent = bench::spent_reason();
    let shown = bench.ok(&["show", &id]);
    assert_eq!(shown["reviews"][0]["sessions"], 6, "{shown}");
    assert_eq!(shown["reviews"][0]["reason"], spent.as_str(), "{shown}");
    assert_eq!(shown["reason"], format!("review-1: {spent}"), "{shown}");
    let (code, said) = bench.run(&["ranking", &id]);
    assert_eq!(code, 1, "{said}");
    assert!(said["error"].as_str().unwrap().contains(&spent), "{said}");

    // As a program that kept no count left it: its logs can tell of fewer sessions than it had.
    let old = folder.join("reviews/review-2");
    fs::create_dir(&old).unwrap();
    let mut review = on_disk();
    review.as_object_mut().unwrap().remove("sessions");
    review["reason"] = "".into();
    fs::write(old.join("review.json"), review.to_string()).unwrap();
    fs::write(old.join("pass-1.log.jsonl"), "").unwrap();
    let shown = bench.ok(&["show", &id]);
    assert_eq!(shown["reviews"][1]["reason"], spent.as_str(), "{shown}");
    bench.ok(&["continue", &id]);
    assert_eq!(bench.run(&["wait", &id]).0, 0);
    assert_eq!(sessions(&bench), 7);

    fs::remove_file(bench.stub().join("bad")).unwrap();
    bench.ok(&["review", &id, "--by", "test"]);
    assert_eq!(bench.run(&["wait", &id]).0, 0);
    assert_eq!(review_states(&bench, &id), ["waiting", "waiting", "done"]);
    assert_eq!(sessions(&bench), 10);
}

fn a_new_review_leaves_stopped_ones_to_continue() {
    let bench = Bench::new("stopped-review");
    let hold = bench.stub().join("hold-review");
    fs::write(&hold, "").unwrap();
    let id = reviewed(&bench);
    wait_until("first session", || sessions(&bench) == 1);
    // One more waits its turn while the first is at work.
    bench.ok(&["review", &id, "--by", "test"]);
    bench.ok(&["stop", &id]);
    fs::remove_file(&hold).unwrap();

    bench.ok(&["review", &id, "--by", "test"]);
    assert_eq!(bench.run(&["wait", &id]).0, 3);
    assert_eq!(review_states(&bench, &id), ["waiting", "waiting", "done"]);
    assert_eq!(sessions(&bench), 4);

    bench.ok(&["continue", &id]);
    assert_eq!(bench.run(&["wait", &id]).0, 0);
    assert_eq!(review_states(&bench, &id), ["done", "done", "done"]);
    assert_eq!(sessions(&bench), 10);
}

fn a_refused_continue_does_not_wake_a_stopped_review() {
    let bench = Bench::new("refused-continue");
    let hold = bench.stub().join("hold-review");
    fs::write(&hold, "").unwrap();
    let id = reviewed(&bench);
    wait_until("first session", || sessions(&bench) == 1);
    bench.ok(&["stop", &id]);
    fs::remove_file(&hold).unwrap();

    control::stopped_on_the_way(&bench, &id, &["continue", &id]);
    // Only the new one runs.
    bench.ok(&["review", &id, "--by", "test"]);
    assert_eq!(bench.run(&["wait", &id]).0, 3);
    assert_eq!(review_states(&bench, &id), ["waiting", "done"]);
    assert_eq!(sessions(&bench), 4);
}

fn a_review_asked_for_before_a_stop_never_runs() {
    let bench = Bench::new("late-review");
    let id = reviewed(&bench);
    assert_eq!(bench.run(&["wait", &id]).0, 0);
    let store = bench::Store::open(&bench.root).unwrap();
    // Asked for before the stop, it gets to the benchmark only after a newer one, which is at work.
    let asked = std::time::SystemTime::now();
    bench.ok(&["stop", &id]);
    let hold = bench.stub().join("hold-review");
    fs::write(&hold, "").unwrap();
    bench.ok(&["review", &id, "--by", "test"]);
    wait_until("session", || sessions(&bench) == 4);
    let error = store
        .review(&id, &bench::Reviewer::default(), "late", asked)
        .unwrap_err();
    assert!(error.contains("stopped"), "{error}");
    fs::remove_file(&hold).unwrap();
    assert_eq!(bench.run(&["wait", &id]).0, 0);
    assert_eq!(review_states(&bench, &id), ["done", "done"]);
    assert_eq!(sessions(&bench), 6);
}
