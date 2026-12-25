//! While the names of a benchmark are hidden, no command of the normal way says which version is which.

use std::fs;
use std::path::PathBuf;

use serde_json::Value;

use super::Bench;

pub const TESTS: &[(&str, fn())] = &[(
    "a_blind_benchmark_names_nothing_until_it_is_ranked",
    a_blind_benchmark_names_nothing_until_it_is_ranked,
)];

/// The ids of the two versions, and so of their runs and the paths of those; then their models and programs.
const NAMES: [&str; 6] = ["quince", "sorrel", "claude", "gpt", "codex", "openai"];

fn names_nothing(said: &Value) {
    assert_eq!(said.get("runs"), None, "{said}");
    let text = said.to_string().to_lowercase();
    for name in NAMES {
        assert!(!text.contains(name), "{name}: {said}");
    }
}

/// `said` is a reason or an error of the trouble `what`, which names nothing and says where there is more.
fn is_told(said: &Value, what: &str) {
    let text = said.as_str().unwrap();
    for part in [what, "may tell which version is which"] {
        assert!(text.contains(part), "{part}: {text}");
    }
    names_nothing(said);
}

/// A Claude version that hits its usage limit beside a GPT one that delivers, with files that get damaged.
fn a_blind_benchmark_names_nothing_until_it_is_ranked() {
    let bench = Bench::new("nameless");
    for (id, model) in [("quince", "claude-limit"), ("sorrel", "gpt-6-luna")] {
        bench.ok(&[
            "version", "add", id, "--title", id, "--model", model, "--effort", "low", "--skills",
            "none",
        ]);
    }
    let started = bench.ok(&[
        "start",
        "--by",
        "test",
        "--case",
        "box",
        "--versions",
        "quince,sorrel",
        "--builds",
        "1",
        "--human",
        "first",
    ]);
    let id = started["id"].as_str().unwrap();
    let folder: PathBuf = bench.root.join("experiments").join(id);
    // Without it the window takes the order of the runs for that of 0.1.0, and shows nothing of one build.
    let file = fs::read_to_string(folder.join("experiment.json")).unwrap();
    assert!(file.contains(r#""mixed": true"#), "{file}");
    let outcome = folder.join("runs/quince-1/outcome.json");
    let version = folder.join("versions/quince/version.json");
    let stands = |what: &str| {
        let (code, said) = bench.run(&["wait", id]);
        assert_eq!(code, 3, "{said}");
        names_nothing(&said);
        is_told(&said["reason"], what);
    };
    let fails = |args: &[&str], what: &str| {
        let (code, said) = bench.run(args);
        assert_eq!(code, 1, "{args:?}: {said}");
        is_told(&said["error"], what);
    };

    // The halt of one program.
    stands("cannot go on");
    let listed = bench.ok(&["list"]);
    names_nothing(&listed);
    is_told(&listed["experiments"][0]["reason"], "cannot go on");
    names_nothing(&bench.ok(&["stop", id]));
    names_nothing(&bench.ok(&["continue", id]));
    stands("cannot go on");
    fails(
        &["leave-out", id, "--run", "sorrel-1"],
        "cannot be built again",
    );
    fails(&["again", id, "--run", "sorrel-9"], "cannot be built again");

    // A lost build: whose account another session is spent on is not said.
    let lost = serde_json::json!({ "state": "waiting", "lost": true,
        "reason": format!("{}: Access is denied.", outcome.display()) });
    fs::write(&outcome, lost.to_string()).unwrap();
    stands("needs a decision");
    let again = bench.ok(&["again", id, "--run", "quince-1"]);
    names_nothing(&again);
    assert_eq!(again.get("spends"), None, "{again}");
    stands("cannot go on");

    // A reason the engine is not known for, which names the run's file.
    let went_wrong = "Something else went wrong";
    let odd = serde_json::json!({ "state": "waiting",
        "reason": format!("{}: Access is denied.", outcome.display()) });
    fs::write(&outcome, odd.to_string()).unwrap();
    stands(went_wrong);

    // A run file that does not read: every command that reads it fails on it.
    let sound = fs::read(&outcome).unwrap();
    fs::write(&outcome, "{").unwrap();
    fails(&["wait", id, "--minutes", "0"], went_wrong);
    fails(&["continue", id], went_wrong);
    fails(&["again", id, "--run", "quince-1"], went_wrong);
    fails(&["leave-out", id, "--run", "quince-1"], went_wrong);
    fails(&["review", id, "--by", "test"], went_wrong);
    fails(&["ranking", id], went_wrong);
    fails(&["notes", id], went_wrong);
    fails(&["open", id], went_wrong);
    is_told(&bench.ok(&["list"])["damaged"][0]["error"], went_wrong);
    is_told(&bench.ok(&["stop", id])["damaged"], went_wrong);
    // `show` is the way to all of it.
    let (_, shown) = bench.run(&["show", id]);
    assert!(shown.to_string().contains("quince-1"), "{shown}");
    fs::write(&outcome, sound).unwrap();

    // A frozen version that does not read, and one that reads but cannot be used.
    let mut frozen: Value = serde_json::from_slice(&fs::read(&version).unwrap()).unwrap();
    let write = |frozen: &Value| fs::write(&version, frozen.to_string()).unwrap();
    fs::write(&version, "{").unwrap();
    fails(&["wait", id, "--minutes", "0"], went_wrong);
    frozen["effort"] = "turbo".into();
    write(&frozen);
    fails(&["continue", id], went_wrong);

    // Its program is well again: everything is built, and the owner ranks.
    (frozen["effort"], frozen["model"]) = ("low".into(), "claude-a".into());
    write(&frozen);
    names_nothing(&bench.ok(&["continue", id]));
    let (code, said) = bench.run(&["wait", id]);
    assert_eq!(code, 5, "{said}");
    names_nothing(&said);
    let store = bench::Store::open(&bench.root).unwrap();
    let mut judgement = store.judge(id).unwrap();
    judgement.order = vec![vec!["quince-1".into()]];
    store.submit_ranking(id, &judgement).unwrap();

    // Ranked, it says all in full.
    let listed = bench.ok(&["list"]);
    assert_eq!(
        listed["experiments"][0]["version_ids"],
        serde_json::json!(["quince", "sorrel"])
    );
    fs::write(bench.stub().join("limit-review"), "1").unwrap();
    bench.ok(&["review", id, "--by", "test"]);
    let (code, said) = bench.run(&["wait", id]);
    assert_eq!(code, 3, "{said}");
    assert_eq!(said["reason"], "Claude Code: You've hit your limit");
    assert_eq!(said["reviews"][0]["reason"], said["reason"]);
    assert_eq!(said["runs"][0]["id"], "quince-1");
    frozen["effort"] = "turbo".into();
    write(&frozen);
    let (_, said) = bench.run(&["continue", id]);
    let error = said["error"].as_str().unwrap();
    assert!(error.starts_with("version \"quince\": "), "{error}");
    fs::write(&outcome, "{").unwrap();
    let (_, said) = bench.run(&["wait", id, "--minutes", "0"]);
    assert!(
        said["error"].as_str().unwrap().contains("quince-1"),
        "{said}"
    );
}
