//! What a review spends and keeps.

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
];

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
    assert_eq!(sessions(&bench), 5, "the first pass again, and the third");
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
