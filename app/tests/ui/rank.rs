//! The user's own ranking and notes: what stays hidden before it, and that nothing written is lost.

use std::fmt::Write as _;
use std::sync::Arc;

use bench::{Judgement, RunNote};
use blender_bench::source::{Demo, Source as _};
use blender_bench::ui::{
    Answer, Benchmark, CardMenu, Compare, Details, Home, Keep, Nav, New, Note, Question, Rank,
    RankView, Ranking, RowMenu, Runs, Screen,
};
use nuk::testing;
use slint::{ComponentHandle as _, Model as _};

use crate::bench_on_disk::{Bench, a_second_later};
use crate::support::{NOW, Opened, open, open_with};

fn demo() -> (Arc<Demo>, Opened) {
    let demo = Arc::new(Demo::new(NOW));
    let opened = open_with(demo.clone(), 1280, 800);
    (demo, opened)
}

fn stored(demo: &Demo, id: &str) -> Judgement {
    demo.experiment(id).unwrap().judgement.unwrap_or_default()
}

/// Everything the screens of a benchmark are given to show or to say, but its title.
fn told(opened: &Opened) -> String {
    let window = &opened.window;
    let mut all = window.get_caption().to_string();
    macro_rules! texts {
        ($global:ident: $($get:ident)*) => {
            $(write!(all, "\n{:?}", window.global::<$global>().$get()).unwrap();)*
        };
    }
    macro_rules! rows {
        ($global:ident: $($get:ident)*) => {
            $(for row in window.global::<$global>().$get().iter() {
                write!(all, "\n{row:?}").unwrap();
            })*
        };
    }
    texts!(Benchmark: get_sub get_own get_hidden_title get_hidden_text get_hidden_count get_hidden_now);
    texts!(Details: get_title get_text get_outside get_own_line);
    texts!(Ranking: get_verdict get_own get_now);
    texts!(Rank: get_sub get_next get_tie get_reference_line get_their_order get_overall);
    rows!(Compare: get_tiles);
    rows!(Runs: get_rows);
    rows!(Ranking: get_rows);
    rows!(Rank: get_tiles get_large get_letters get_versions get_moves);
    rows!(RowMenu: get_rows);
    rows!(CardMenu: get_rows);
    all
}

#[test]
fn nothing_tells_who_made_a_result_before_the_blind_ranking() {
    let opened = open(1280, 800);
    let window = &opened.window;
    let says_nothing = |what: &str| {
        let told = told(&opened);
        for word in [
            "Opus",
            "Sonnet",
            "Haiku",
            "opus",
            "sonnet",
            "haiku",
            "Run 1",
            " min",
            "$",
            "triangles",
            "turns",
            "folder",
        ] {
            assert!(!told.contains(word), "{what}: {word} in {told}");
        }
    };
    for id in ["9-crate", "10-stool"] {
        let at = window.global::<Home>().get_rows();
        let at = at.iter().position(|r| r.id == id).unwrap();
        window
            .global::<RowMenu>()
            .invoke_opening("home".into(), at as i32);
        assert!(window.global::<RowMenu>().get_rows().row_count() > 0);
        says_nothing("its menu in the list");
        // The same screen shows one with names first; nothing of it may stay.
        opened.app.open_at("11-crate", Screen::Rank);
        opened.settle();
        assert!(told(&opened).contains("Opus"));
        for screen in [Screen::Rank, Screen::Compare, Screen::Runs, Screen::Ranking] {
            opened.app.open_at(id, screen);
            opened.settle();
            assert!(window.global::<Benchmark>().get_hidden());
            says_nothing(&format!("{id}, {screen:?}"));
        }
    }
    opened.app.open("9-crate");
    opened.settle();
    assert_eq!(opened.app.screen(), Screen::Rank);
    let rank = window.global::<Rank>();
    assert_eq!(rank.get_tiles().row_count(), 6);
    for view in [RankView::One, RankView::Two, RankView::Versions] {
        rank.invoke_view_picked(view);
        rank.invoke_placed(0);
        rank.invoke_moves_asked(0);
        opened.settle();
        says_nothing(&format!("{view:?}"));
    }
    // The letters are not in the order of the builds.
    let source = Demo::new(NOW);
    let labels = source.judge("9-crate").unwrap().labels;
    let runs = source.experiment("9-crate").unwrap().runs;
    assert!(!labels.iter().eq(runs.iter().map(|r| &r.id)));

    // The list has one picture for all of them, and no result of the review.
    opened.app.go(Screen::Home);
    opened.settle();
    let rows = window.global::<Home>().get_rows();
    let row = rows
        .iter()
        .find(|r| r.action == "Rank the results")
        .unwrap();
    assert_eq!(
        (row.state.as_str(), row.outcome.as_str()),
        ("Ready for your ranking", "")
    );
    assert_eq!(row.pictures, 1);
}

/// The builds that are there already are not of the provider that halted.
#[test]
fn a_halt_does_not_tell_whose_results_wait_for_the_blind_ranking() {
    let bench = Bench::new("rank-halted");
    bench.add_blind("a");
    std::fs::write(
        bench.root.join("experiments/a/versions/opus/version.json"),
        r#"{"title":"Astra","model":"gpt-6.3-astra","effort":"high","skills":"none"}"#,
    )
    .unwrap();
    let halted = r#"{"state":"waiting","reason":"Codex: You've hit your usage limit."}"#;
    bench.write_outcome("a", "opus-2", halted);
    let opened = open_with(bench.clone(), 1280, 800);
    let window = &opened.window;
    for running in [true, false] {
        bench.set_running("a", running);
        for screen in [Screen::Runs, Screen::Ranking, Screen::Compare, Screen::Rank] {
            opened.app.open_at("a", screen);
            a_second_later(&opened);
            let told = told(&opened);
            for word in ["Codex", "Claude", "GPT", "gpt", "Astra", "usage"] {
                assert!(
                    !told.contains(word),
                    "{running}, {screen:?}: {word} in {told}"
                );
            }
        }
        let row = window.global::<Home>().get_rows().row_data(0).unwrap();
        assert_eq!((row.held.as_str(), row.outcome.as_str()), ("", ""));
    }
    // It still says that something is up.
    let sub = window.global::<Benchmark>().get_sub();
    assert!(sub.contains("Some builds halted"), "{sub}");
}

#[test]
fn a_favourite_is_enough_and_then_only_the_notes_change() {
    let (demo, opened) = demo();
    let rank = opened.window.global::<Rank>();
    opened.app.open("9-crate");
    opened.settle();
    assert!(!rank.get_has_order());
    rank.invoke_placed(2);
    assert!(rank.get_has_order());
    rank.invoke_submitted();
    let question = opened.window.global::<Question>();
    assert!(question.get_text().contains("cannot change afterwards"));
    question.invoke_answered(Answer::Main);
    opened.settle();
    let first = stored(&demo, "9-crate");
    assert!(first.ranked.is_some() && first.blind);
    assert_eq!(first.order, [[first.labels[2].clone()]]);

    // Each letter has its name now, and the reviewer its say.
    assert!(rank.get_named() && !rank.get_editable());
    assert!(rank.get_tiles().iter().all(|t| !t.name.is_empty()));
    assert!(!opened.window.global::<Benchmark>().get_hidden());
    rank.invoke_placed(0);
    rank.invoke_typed(Note::Overall, 0, "Closer than I thought.".into());
    testing::advance(1000);
    opened.settle();
    let then = stored(&demo, "9-crate");
    assert_eq!(then.order, first.order);
    assert_eq!(then.overall, "Closer than I thought.");
}

#[test]
fn results_share_a_place_and_a_change_is_undone() {
    let (demo, opened) = demo();
    let rank = opened.window.global::<Rank>();
    opened.app.open("9-crate");
    opened.settle();
    rank.invoke_placed(1);
    rank.invoke_placed(4);
    assert_eq!(rank.get_tie(), "Tie with E");
    rank.invoke_tied(0);
    let places = || {
        let tiles = rank.get_tiles();
        tiles
            .iter()
            .map(|t| t.place.to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(places(), ["2nd", "1st", "", "", "2nd", ""]);
    // After two that share the second place comes the fourth.
    assert_eq!(rank.get_next(), "Place 4th");
    rank.invoke_undone();
    assert_eq!(places(), ["", "1st", "", "", "2nd", ""]);
    testing::advance(1000);
    opened.settle();
    let saved = stored(&demo, "9-crate");
    let label = |i: usize| vec![saved.labels[i].clone()];
    assert_eq!(saved.order, [label(1), label(4)]);
}

#[test]
fn what_is_typed_saves_itself_after_a_pause_and_when_the_screen_is_left() {
    let (demo, opened) = demo();
    let rank = opened.window.global::<Rank>();
    let better = |i: usize| {
        let now = stored(&demo, "9-crate");
        let note = now.runs.iter().find(|n| n.run == now.labels[i]);
        note.map(|n| n.better.clone()).unwrap_or_default()
    };
    opened.app.open("9-crate");
    opened.settle();
    rank.invoke_opened(0);
    opened.settle();
    // "b" is a letter of the text here, not the way to result B.
    testing::click((1088.0, 205.0));
    testing::press("b");
    testing::press("c");
    assert_eq!(rank.get_large().row_data(0).unwrap().letter, "A");
    assert_eq!(rank.get_large().row_data(0).unwrap().better.text, "bc");
    // A key of the test takes its time; this one does not.
    rank.invoke_typed(Note::Better, 0, "bc,".into());
    opened.app.wait();
    assert_ne!(better(0), "bc,");
    testing::advance(1000);
    opened.settle();
    assert_eq!(better(0), "bc,");
    assert!(rank.get_sub().ends_with("Saved"), "{}", rank.get_sub());

    rank.invoke_typed(Note::Better, 0, "bc, d".into());
    opened.app.go(Screen::Home);
    opened.app.wait();
    assert_eq!(better(0), "bc, d");

    // The window goes away while the last word is new.
    opened.app.open("9-crate");
    opened.settle();
    rank.invoke_typed(Note::Better, 1, "Last words".into());
    opened.app.finish();
    assert_eq!(better(1), "Last words");
}

#[test]
fn a_refused_save_keeps_the_text() {
    let bench = Bench::new("rank-refused");
    bench.add_blind("a");
    let opened = open_with(bench.clone(), 1280, 800);
    let rank = opened.window.global::<Rank>();
    opened.app.open("a");
    opened.settle();
    *bench.refuses.lock().unwrap() = "The disk is full.";
    rank.invoke_typed(Note::Worse, 0, "Too thin".into());
    testing::advance(1000);
    opened.settle();
    assert!(rank.get_alert() && rank.get_sub().starts_with("Not saved yet"));
    let text = || rank.get_tiles().row_data(0).unwrap().worse.text;
    assert_eq!(text(), "Too thin");
    // Not even leaving the screen drops it.
    opened.app.go(Screen::Home);
    opened.settle();
    opened.app.open("a");
    opened.settle();
    assert_eq!(text(), "Too thin");
    *bench.refuses.lock().unwrap() = "";
    testing::advance(6000);
    opened.settle();
    let saved = bench.experiment("a").unwrap().judgement.unwrap();
    assert_eq!(saved.runs[0].worse, "Too thin");
}

#[test]
fn a_window_asks_before_it_closes_on_a_text_it_could_not_save() {
    let bench = Bench::new("rank-close");
    bench.add_blind("a");
    let opened = open_with(bench.clone(), 1280, 800);
    let rank = opened.window.global::<Rank>();
    let question = opened.window.global::<Question>();
    opened.app.open("a");
    opened.settle();
    assert!(opened.app.may_close(), "nothing was written");
    opened.app.open("a");
    opened.settle();
    *bench.refuses.lock().unwrap() = "The disk is full.";
    rank.invoke_typed(Note::Worse, 0, "Too thin".into());
    for _ in 0..2 {
        assert!(!opened.app.may_close());
        opened.settle();
        assert!(question.get_open());
        assert_eq!(question.get_title(), "Close without saving your notes?");
        question.invoke_answered(Answer::Cancel);
        opened.settle();
        assert_eq!(rank.get_tiles().row_data(0).unwrap().worse.text, "Too thin");
    }
    // There is room again: it closes without a question.
    *bench.refuses.lock().unwrap() = "";
    let closes = opened.app.may_close();
    opened.settle();
    assert!(!closes && !question.get_open());
    let saved = bench.experiment("a").unwrap().judgement.unwrap();
    assert_eq!(saved.runs[0].worse, "Too thin");
}

#[test]
fn of_two_windows_none_loses_a_word() {
    let bench = Bench::new("rank-two");
    bench.add_blind("a");
    let opened = open_with(bench.clone(), 1280, 800);
    let rank = opened.window.global::<Rank>();
    opened.app.open("a");
    opened.settle();
    let write = |better: &str, worse: &str| {
        let mut theirs = bench.judge("a").unwrap();
        theirs.runs = vec![RunNote {
            run: theirs.labels[0].clone(),
            better: better.into(),
            worse: worse.into(),
        }];
        bench.save_judgement("a", &theirs).unwrap();
    };
    let tile = || rank.get_tiles().row_data(0).unwrap();
    // Their note shows by itself, where nobody writes here.
    write("", "Their worse");
    a_second_later(&opened);
    assert_eq!(tile().worse.text, "Their worse");

    rank.invoke_typed(Note::Better, 0, "Mine".into());
    write("Theirs", "Their worse");
    testing::advance(1000);
    opened.settle();
    let note = tile().better;
    assert_eq!(
        (note.text.as_str(), note.theirs.as_str()),
        ("Mine", "Theirs")
    );
    assert!(note.disputed);
    // Nothing is written over before the choice.
    let saved = || bench.judge("a").unwrap().runs[0].better.clone();
    assert_eq!(saved(), "Theirs");
    rank.invoke_settled(Note::Better, 0, Keep::Both);
    testing::advance(1000);
    opened.settle();
    assert!(!tile().better.disputed);
    assert_eq!(saved(), "Mine\n\nTheirs");
}

#[test]
fn of_two_orders_none_is_submitted_before_one_is_chosen() {
    let bench = Bench::new("rank-two-orders");
    bench.add_blind("a");
    let opened = open_with(bench.clone(), 1280, 800);
    let rank = opened.window.global::<Rank>();
    let question = opened.window.global::<Question>();
    opened.app.open("a");
    opened.settle();
    let labels = bench.judge("a").unwrap().labels;
    let saved = || bench.judge("a").unwrap();
    let submit = || {
        question.invoke_answered(Answer::Main);
        opened.settle();
    };
    rank.invoke_placed(0);
    rank.invoke_submitted();
    // The other window saves its order while the confirmation is open, and the save of this one is still under way.
    let mut theirs = saved();
    theirs.order = vec![vec![labels[1].clone()]];
    bench.save_judgement("a", &theirs).unwrap();
    testing::advance(1000);
    submit();
    assert_eq!(rank.get_their_order(), "1st B");
    assert!(saved().ranked.is_none());
    // Nor is it asked again.
    rank.invoke_submitted();
    assert!(!question.get_open());

    rank.invoke_order_settled(Keep::Mine);
    rank.invoke_submitted();
    submit();
    assert!(saved().ranked.is_some());
    assert_eq!(saved().order, [[labels[0].clone()]]);
}

#[test]
fn texts_of_two_benchmarks_that_could_not_be_saved_both_come_back() {
    let bench = Bench::new("rank-lost-two");
    bench.add_blind("a");
    bench.add_blind("b");
    let opened = open_with(bench.clone(), 1280, 800);
    let rank = opened.window.global::<Rank>();
    let written = [("a", "Too thin"), ("b", "Too thick")];
    *bench.refuses.lock().unwrap() = "The disk is full.";
    for (id, text) in written {
        opened.app.open(id);
        opened.settle();
        rank.invoke_typed(Note::Worse, 0, text.into());
        opened.app.go(Screen::Home);
        opened.settle();
    }
    *bench.refuses.lock().unwrap() = "";
    for (id, text) in written {
        opened.app.open(id);
        opened.settle();
        assert_eq!(rank.get_tiles().row_data(0).unwrap().worse.text, text);
    }
}

/// Its main file can go, and so can its whole folder: a text that is not saved stays until it is back.
#[test]
fn a_text_outlives_the_files_of_its_benchmark() {
    let bench = Bench::new("rank-files-gone");
    bench.add_blind("a");
    let opened = open_with(bench.clone(), 1280, 800);
    let rank = opened.window.global::<Rank>();
    let folder = bench.root.join("experiments/a");
    let away = bench.root.join("away");
    let (main, main_away) = (folder.join("experiment.json"), bench.root.join("main"));
    for (from, to, text) in [
        (&main, &main_away, "Without its main file"),
        (&folder, &away, "Without its folder"),
    ] {
        opened.app.open("a");
        opened.settle();
        *bench.refuses.lock().unwrap() = "The file is not there.";
        rank.invoke_typed(Note::Worse, 0, text.into());
        std::fs::rename(from, to).unwrap();
        // A folder that is gone is gone at the first look, a file that does not read at the second.
        a_second_later(&opened);
        a_second_later(&opened);
        assert_eq!(opened.app.screen(), Screen::Home, "{text}");
        let rows = opened.window.global::<Home>().get_rows();
        assert_eq!(rows.row_count(), usize::from(from == &main), "{text}");

        std::fs::rename(to, from).unwrap();
        *bench.refuses.lock().unwrap() = "";
        a_second_later(&opened);
        a_second_later(&opened);
        opened.app.open("a");
        opened.settle();
        assert_eq!(rank.get_tiles().row_data(0).unwrap().worse.text, text);
        testing::advance(1000);
        opened.settle();
        let saved = bench.experiment("a").unwrap().judgement.unwrap();
        assert_eq!(saved.runs[0].worse, text);
    }
}

/// Neither the last place nor one in the middle is for a version that has nothing to compare.
#[test]
fn a_version_whose_builds_are_all_left_out_has_no_place() {
    let opened = open_with(Arc::new(Demo::with_left_out(NOW)), 1280, 800);
    let window = &opened.window;
    let ranking = window.global::<Ranking>();
    for id in ["6-crate", "11-crate"] {
        opened.app.open_at(id, Screen::Ranking);
        opened.settle();
        let rows: Vec<_> = ranking.get_rows().iter().collect();
        let out = rows.iter().find(|r| r.out).unwrap();
        assert_eq!(out.name, "Opus alone");
        assert_eq!((out.place.as_str(), out.score.as_str()), ("", ""));
        assert_eq!(out.at as usize, rows.len() - 1);
        let mut at: Vec<_> = rows.iter().map(|r| r.at).collect();
        at.sort_unstable();
        assert!(at.into_iter().eq(0..rows.len() as i32), "{id}");
        assert!(rows.iter().any(|r| r.place == "1"), "{id}");
    }
    let tiles = || {
        let tiles = window.global::<Compare>().get_tiles();
        tiles.iter().filter(|t| !t.blank.is_empty()).count()
    };
    opened.app.go(Screen::Compare);
    opened.settle();
    assert_eq!(tiles(), 1);
    // Only beside one result of every other version, not beside those the user chose.
    window.global::<Compare>().invoke_result_toggled(0);
    opened.settle();
    assert_eq!(tiles(), 0);
}

#[test]
fn a_new_benchmark_waits_for_the_ranking_when_asked_to() {
    let (demo, opened) = demo();
    let new = opened.window.global::<New>();
    let start = || {
        if !new.get_ready() {
            new.invoke_version_toggled(0);
        }
        new.invoke_started();
        opened.settle();
        let id = demo.ids().unwrap()[0].clone();
        demo.experiment(&id).unwrap().human_first
    };
    opened.app.go(Screen::New);
    opened.settle();
    assert_eq!(new.get_own(), 0);
    assert!(!start());
    opened.app.go(Screen::New);
    opened.settle();
    new.invoke_own_picked(1);
    assert!(start());
    assert!(opened.window.global::<Benchmark>().get_hidden());
    // Remembered, as the reviewer.
    opened.app.go(Screen::New);
    opened.settle();
    assert_eq!(new.get_own(), 1);
}

#[test]
fn the_ranking_of_the_user_stands_apart_from_the_review() {
    let opened = open(1280, 800);
    let ranking = opened.window.global::<Ranking>();
    opened.app.open_at("11-crate", Screen::Ranking);
    opened.settle();
    let row = |name: &str| ranking.get_rows().iter().find(|r| r.name == name).unwrap();
    let (skills, alone) = (row("Opus with skills"), row("Opus alone"));
    assert_eq!((alone.place.as_str(), alone.own.as_str()), ("1", "3rd"));
    assert_eq!((skills.place.as_str(), skills.own.as_str()), ("2", "1st"));
    assert_eq!(ranking.get_verdict(), "Opus alone is best");
    let own = ranking.get_own();
    assert_eq!(own.title, "You prefer Opus with skills");
    assert!(own.text.contains("blind") && own.text.contains("disagrees"));
    // What counts for the review does not touch it, and stays for the next benchmark.
    ranking.invoke_shared(40.0);
    assert_eq!(row("Opus alone").own, "3rd");
    opened.app.open_at("6-crate", Screen::Ranking);
    opened.settle();
    assert_eq!(ranking.get_share(), 40.0);
    assert!(!ranking.get_own().there);

    // From the details of a run to its notes.
    opened.app.open_at("11-crate", Screen::Ranking);
    opened.settle();
    ranking.invoke_clicked(0);
    let details = opened.window.global::<Details>();
    assert_eq!(details.get_own_action(), "Edit your notes");
    details.invoke_own_asked();
    opened.settle();
    assert_eq!(opened.window.global::<Nav>().get_screen(), Screen::Rank);
    let rank = opened.window.global::<Rank>();
    assert_eq!(
        rank.get_large().iter().next().unwrap().name,
        "Opus with skills"
    );
}

/// What the engine says of a run names it, and that tells which version it is of.
#[test]
fn no_error_names_a_run_or_a_version_before_the_blind_ranking() {
    use blender_bench::ui::Shell;
    let bench = Bench::new("rank-errors");
    bench.add_blind("a");
    let lost = r#"{"state":"waiting","lost":true}"#;
    bench.write_outcome("a", "opus-1", lost);
    let opened = open_with(bench.clone(), 1280, 800);
    let window = &opened.window;
    let benchmark = window.global::<Benchmark>();
    let question = window.global::<Question>();
    let shell = window.global::<Shell>();
    let refused = "run \"opus-1\" holds no session: only a lost one is built again or left out";
    let says = |start: &str| {
        opened.settle();
        let text = shell.get_toast_text();
        assert!(shell.get_toast_open() && text.starts_with(start), "{text}");
        assert!(!text.to_lowercase().contains("opus"), "{text}");
        // The next one is not to pass on this one.
        opened.app.kit().dismiss_error();
    };
    opened.app.open_at("a", Screen::Runs);
    opened.settle();
    assert!(benchmark.get_hidden() && benchmark.get_again());

    // Another window left it out while the question was open.
    benchmark.invoke_leave_asked();
    bench.write_outcome("a", "opus-1", r#"{"state":"left-out"}"#);
    *bench.refuses.lock().unwrap() = refused;
    question.invoke_answered(Answer::Main);
    says("The build was not left out.");
    assert!(!benchmark.get_again(), "the list was not read again");

    bench.write_outcome("a", "opus-1", lost);
    opened.app.refresh();
    opened.settle();
    benchmark.invoke_again_asked();
    question.invoke_answered(Answer::Main);
    says("The build was not built again.");
    benchmark.invoke_continued();
    says("The benchmark did not go on.");
    opened.app.ask_for_review(bench::Reviewer::default());
    says("The review did not start.");
    bench.set_running("a", true);
    opened.app.refresh();
    opened.settle();
    benchmark.invoke_stopped();
    says("The benchmark was not stopped.");
    opened.app.quit(|_| ());
    opened.settle();
    question.invoke_answered(Answer::Far);
    says("The benchmark was not stopped.");
    bench.set_running("a", false);

    // Its notes too.
    bench.write_outcome("a", "opus-1", r#"{"state":"done","seconds":60}"#);
    opened.app.refresh();
    opened.settle();
    opened.app.open("a");
    opened.settle();
    let rank = window.global::<Rank>();
    rank.invoke_typed(Note::Worse, 0, "Too thin".into());
    testing::advance(1000);
    says("Not saved: ");
    opened.app.go(Screen::Home);
    says("Your notes were not saved: ");

    // The list, of a file that does not read.
    bench.write_outcome("a", "opus-1", "{");
    opened.app.refresh();
    opened.settle();
    opened.app.refresh();
    opened.settle();
    let row = window.global::<Home>().get_rows().row_data(0).unwrap();
    let damage = row.damage;
    assert!(damage.starts_with("outcome.json of a build"), "{damage}");

    // Where nothing is hidden, the engine has the word.
    bench.add("b", "Open", "", 50, false);
    opened.app.refresh();
    opened.settle();
    opened.app.start("b".into(), std::time::SystemTime::now());
    opened.settle();
    assert_eq!(shell.get_toast_text(), refused);
}
