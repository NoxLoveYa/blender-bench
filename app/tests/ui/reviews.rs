//! Who reviews, what a review says, and that it shows by itself.

use std::fs;
use std::sync::Arc;

use bench::{Review, Reviewer};
use blender_bench::source::{Demo, Source as _};
use blender_bench::ui::{Benchmark, Details, Home, New, NewReview, Ranking, Runs, Screen};
use slint::{ComponentHandle as _, Model as _};

use crate::bench_on_disk::{Bench, a_second_later};
use crate::support::{NOW, Opened, open, open_with};

fn demo() -> (Arc<Demo>, Opened) {
    let demo = Arc::new(Demo::new(NOW));
    let opened = open_with(demo.clone(), 1280, 800);
    (demo, opened)
}

fn reviews(demo: &Demo, id: &str) -> Vec<Review> {
    demo.experiment(id).unwrap().reviews
}

/// The names of the versions as they stand on the screen, with their places.
fn ranked(opened: &Opened) -> Vec<(String, String)> {
    let rows = opened.window.global::<Ranking>().get_rows();
    let mut rows: Vec<_> = rows.iter().collect();
    rows.sort_by_key(|r| r.at);
    let named = |r: &blender_bench::ui::RankRow| (r.name.to_string(), r.place.to_string());
    rows.iter().map(named).collect()
}

fn places(names: [(&str, &str); 3]) -> Vec<(String, String)> {
    names
        .map(|(name, place)| (name.into(), place.into()))
        .into()
}

#[test]
fn the_chosen_reviewer_goes_into_the_benchmark_and_no_review_leaves_it_out() {
    let (demo, opened) = demo();
    let new = opened.window.global::<New>();
    let start = || {
        new.invoke_started();
        opened.settle();
        reviews(&demo, &demo.ids().unwrap()[0])
    };
    opened.app.go(Screen::New);
    opened.settle();
    assert_eq!(new.get_review().model, "Fable 5.2");
    new.invoke_version_toggled(0);
    new.invoke_reviewer_picked(3);
    new.invoke_reviewer_effort_picked(0);
    let made = start();
    assert_eq!(made.len(), 1);
    let chosen = Reviewer {
        model: "claude-sonnet-5-6".into(),
        effort: bench::EFFORTS[0].into(),
    };
    assert_eq!((&made[0].reviewer, made[0].by.as_str()), (&chosen, ""));

    // The choice is still there for the next one. The row after the models is "No review".
    opened.app.go(Screen::New);
    opened.settle();
    assert_eq!(new.get_review().model, "Sonnet 5.6");
    let models = new.get_review().models.row_count();
    new.invoke_reviewer_picked(models as i32 - 1);
    assert_eq!(new.get_review().model, "No review");
    if !new.get_ready() {
        new.invoke_version_toggled(0);
    }
    assert!(start().is_empty());
}

#[test]
fn a_finished_benchmark_is_reviewed_only_after_the_dialog_is_accepted() {
    let (demo, opened) = demo();
    let window = &opened.window;
    let dialog = window.global::<NewReview>();
    opened.app.open_at("1-stool", Screen::Ranking);
    opened.settle();
    assert!(window.global::<Ranking>().get_now().invites);
    dialog.invoke_asked();
    dialog.invoke_model_picked(2);
    dialog.invoke_cancelled();
    opened.settle();
    assert!(!dialog.get_open() && reviews(&demo, "1-stool").is_empty());

    dialog.invoke_asked();
    dialog.invoke_model_picked(2);
    dialog.invoke_started();
    opened.settle();
    let made = reviews(&demo, "1-stool");
    assert_eq!(made.len(), 1);
    assert_eq!(made[0].reviewer.model, "claude-opus-5-6");
    let now = window.global::<Ranking>().get_now();
    assert!(now.live && now.title.contains("Opus 5.6 is reviewing"));
    assert!(window.global::<Benchmark>().get_running());
}

#[test]
fn the_slider_reorders_the_versions() {
    let opened = open(1280, 800);
    opened.app.open_at("6-crate", Screen::Ranking);
    opened.settle();
    let ranking = opened.window.global::<Ranking>();
    let (opus, sonnet, alone) = ("Opus with skills", "Sonnet with skills", "Opus alone");
    assert_eq!(ranking.get_share(), 75.0);
    let by_quality = places([(opus, "1"), (sonnet, "2"), (alone, "3")]);
    assert_eq!(ranked(&opened), by_quality);
    ranking.invoke_shared(40.0);
    assert_eq!(
        ranked(&opened),
        places([(sonnet, "1"), (opus, "2"), (alone, "3")])
    );
    assert_eq!(ranking.get_verdict(), "Sonnet with skills is best");
    // The other reviewer sees another second place.
    ranking.invoke_shared(75.0);
    ranking.invoke_review_picked(1);
    assert_eq!(
        ranked(&opened),
        places([(opus, "1"), (alone, "2"), (sonnet, "3")])
    );
}

#[test]
fn a_tie_is_not_shown_as_a_win() {
    let opened = open(1280, 800);
    let home = opened.window.global::<Home>().get_rows();
    let outcome = |title: &str| home.iter().find(|r| r.title == title).unwrap().outcome;
    assert_eq!(
        outcome("Opus or Sonnet for the stool?"),
        "Too close to call"
    );
    let clear = outcome("Which model builds the best crate?");
    assert_eq!(clear, "Best: Opus with skills");

    opened.app.open_at("7-stool", Screen::Ranking);
    opened.settle();
    let ranking = opened.window.global::<Ranking>();
    assert_eq!(ranking.get_verdict(), "Too close to call");
    let rows = ranking.get_rows();
    let leads: Vec<_> = rows.iter().map(|r| (r.leads, r.place)).collect();
    let row = |leads, place: &str| (leads, place.into());
    assert_eq!(leads, [row(true, "1"), row(true, "1"), row(false, "3")]);
}

#[test]
fn it_says_when_the_reviewer_may_favour_its_own_work() {
    let opened = open(1280, 800);
    opened.app.go(Screen::New);
    opened.settle();
    let new = opened.window.global::<New>();
    let favour = || new.get_review().favour.to_string();
    // Opus with skills and Opus alone: whom could Opus favour?
    new.invoke_version_toggled(0);
    new.invoke_version_toggled(2);
    new.invoke_reviewer_picked(2);
    assert_eq!(favour(), "");
    new.invoke_version_toggled(1);
    assert!(favour().contains("Opus 5.6"), "{}", favour());
    new.invoke_reviewer_picked(1);
    assert_eq!(favour(), "");

    opened.app.open_at("6-crate", Screen::Ranking);
    opened.settle();
    let ranking = opened.window.global::<Ranking>();
    assert_eq!(ranking.get_favour(), "");
    ranking.invoke_review_picked(1);
    assert!(ranking.get_favour().contains("Opus 5.6"));
}

#[test]
fn an_unknown_cost_never_looks_free() {
    let opened = open(1280, 800);
    opened.app.open_at("13-crate", Screen::Runs);
    opened.settle();
    let runs = opened.window.global::<Runs>();
    let costs: Vec<_> = runs.get_rows().iter().map(|r| r.cost.to_string()).collect();
    let of_each = ["", "$1.94", "$2.12", "", "$1.71", "-", "", "-", "-"];
    assert_eq!(costs, of_each);
    // Nor does a model time that Codex does not tell read as none.
    runs.invoke_clicked(7);
    let text = opened.window.global::<Details>().get_text();
    assert!(text.contains("cost is unknown"), "{text}");
    assert!(!text.contains('$') && !text.contains(" 0 s"), "{text}");

    // The average is that of the known ones, and says so.
    opened.app.go(Screen::Ranking);
    opened.settle();
    let ranking = opened.window.global::<Ranking>();
    let costs: Vec<_> = ranking
        .get_rows()
        .iter()
        .map(|r| r.cost.to_string())
        .collect();
    assert_eq!(costs, ["$2.03", "$1.71", "-"]);
    assert!(ranking.get_cost_unknown());
}

#[test]
fn a_refused_review_left_on_disk_is_no_work_to_continue() {
    let bench = Bench::new("left-over");
    bench.add("a", "Do the skills help?", "", 100, false);
    for run in ["opus-1", "opus-2"] {
        bench.write_outcome("a", run, r#"{"state":"done","seconds":60}"#);
    }
    bench.write_review(
        "a",
        r#"{"reviewer":{"model":"claude-fable-5-2","effort":"high"},"state":"waiting","reason":"Not started yet","sessions":0,"passes":0,"scores":[]}"#,
    );
    // A starter is still at it.
    let starting = fs::File::create(bench.root.join("experiments/a/starting")).unwrap();
    starting.lock().unwrap();
    let opened = open_with(bench.clone(), 1280, 800);
    opened.app.open_at("a", Screen::Ranking);
    opened.settle();
    assert!(opened.window.global::<Benchmark>().get_unfinished());

    // It gives up, and no file changes: seen at the latest with the next look at those at rest.
    drop(starting);
    for _ in 0..10 {
        a_second_later(&opened);
    }
    assert!(!opened.window.global::<Benchmark>().get_unfinished());
}

#[test]
fn a_review_on_disk_shows_by_itself() {
    let bench = Bench::new("review");
    bench.add("a", "Do the skills help?", "", 100, false);
    for run in ["opus-1", "opus-2"] {
        bench.write_outcome("a", run, r#"{"state":"done","seconds":60}"#);
    }
    let opened = open_with(bench.clone(), 1280, 800);
    opened.app.open_at("a", Screen::Ranking);
    opened.settle();
    let ranking = opened.window.global::<Ranking>();
    assert!(ranking.get_now().invites && !ranking.get_ranked());

    // As the engine does it: the file, and then its process ends or goes on.
    let write = |state: &str, scores: &str, running: bool| {
        let started = NOW - 90;
        let json = format!(
            r#"{{"reviewer":{{"model":"claude-fable-5-2","effort":"high"}},"started":{started},"passes":1,"state":{state},"scores":[{scores}]}}"#
        );
        bench.write_review("a", &json);
        bench.set_running("a", running);
        a_second_later(&opened);
    };
    write(r#""reviewing","sessions":2"#, "", true);
    let now = ranking.get_now();
    assert!(now.live);
    assert_eq!(now.pass, "Pass 2 of 3");

    // It halts, and Continue is there for it.
    let halted = r#""waiting","reason":"Claude Code: You've hit your limit.","sessions":2"#;
    write(halted, "", false);
    let now = ranking.get_now();
    assert!(!now.live && now.text.contains("hit your limit"));
    assert!(opened.window.global::<Benchmark>().get_unfinished());

    // It has used all its sessions: only a new one helps, and the card asks for it.
    write(r#""waiting","sessions":6"#, "", false);
    // One at rest is looked at less often.
    opened.app.refresh();
    opened.settle();
    let now = ranking.get_now();
    assert_eq!(now.action, "Ask for a new review");
    assert!(!opened.window.global::<Benchmark>().get_unfinished());

    let score = |run: &str| {
        format!(
            r#"{{"run":"{run}","shape":8,"joins":8,"materials":8,"details":8,"quality":80,"spread":2,"notes":["The lid is flush."]}}"#
        )
    };
    let scores = [score("opus-1"), score("opus-2")].join(",");
    write(r#""done","sessions":3"#, &scores, true);
    assert!(ranking.get_ranked() && !ranking.get_now().there);
    assert_eq!(ranking.get_rows().row_data(0).unwrap().quality, "80");
}
