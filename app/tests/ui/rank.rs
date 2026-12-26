//! The user's own ranking and notes: what stays hidden before it, and that nothing written is lost.

use std::fmt::Write as _;
use std::sync::Arc;

use bench::{Grade, Judgement, RunNote};
use blender_bench::source::{Demo, Source as _};
use blender_bench::ui::{
    Answer, Benchmark, CardMenu, Compare, Details, Home, Keep, Nav, New, Note, Question, Rank,
    RankTile, RankView, Ranking, ReferencePlace, RowMenu, Runs, Screen, Viewports,
};
use nuk::testing;
use slint::platform::Key;
use slint::{ComponentHandle as _, Model as _};

use crate::bench_on_disk::{Bench, a_second_later};
use crate::support::{NOW, Opened, Stand, open, open_with};

fn demo() -> (Arc<Demo>, Opened) {
    let demo = Arc::new(Demo::new(NOW));
    let opened = open_with(demo.clone(), 1280, 800);
    (demo, opened)
}

fn stored(demo: &Demo, id: &str) -> Judgement {
    demo.experiment(id).unwrap().judgement.unwrap_or_default()
}

/// A result by its place among the letters.
fn result(rank: &Rank, index: i32) -> RankTile {
    rank.get_strip().iter().find(|t| t.index == index).unwrap()
}

/// The letters that are large.
fn large(rank: &Rank) -> String {
    rank.get_large()
        .iter()
        .map(|t| t.letter.to_string())
        .collect()
}

fn grades(judgement: &Judgement) -> Vec<Option<u8>> {
    let labels = judgement.labels.iter();
    labels.map(|run| judgement.grade(run)).collect()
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
    texts!(Benchmark: get_sub get_own get_hidden_title get_hidden_text get_hidden_count);
    texts!(Details: get_title get_text get_outside get_own_line);
    texts!(Ranking: get_verdict get_own get_now);
    texts!(Rank: get_sub get_missing get_reference_line get_overall);
    rows!(Compare: get_tiles);
    rows!(Runs: get_rows);
    rows!(Ranking: get_rows);
    rows!(Rank: get_tiles get_strip get_large get_versions);
    rows!(Viewports: get_all);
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
    assert_eq!(rank.get_strip().row_count(), 6);
    rank.set_notes(1);
    for view in [
        RankView::One,
        RankView::Two,
        RankView::Overview,
        RankView::Versions,
    ] {
        rank.invoke_view_picked(view);
        rank.invoke_graded(0, 7);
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
fn a_grade_goes_to_its_letter_and_outlives_the_window() {
    let (demo, opened) = demo();
    let rank = opened.window.global::<Rank>();
    opened.app.open("9-crate");
    opened.settle();
    assert_eq!(large(&rank), "A");
    let press = |key: slint::SharedString, then: &str| {
        testing::press(key.clone());
        opened.settle();
        assert_eq!(large(&rank), then, "after {key:?}");
    };
    // A first grade leads on to the next result, another grade does not.
    press("7".into(), "B");
    press("0".into(), "C");
    press(Key::LeftArrow.into(), "B");
    press("3".into(), "B");
    press("f".into(), "F");
    press("9".into(), "C");
    press("4".into(), "D");
    press("c".into(), "C");
    press(Key::Backspace.into(), "C");
    assert_eq!(rank.get_sub(), "3 of 6 graded. Saved");
    // The best first, then those without a grade.
    let strip = rank.get_strip();
    let strip: String = strip.iter().map(|t| t.letter.to_string()).collect();
    assert_eq!(strip, "FABCDE");
    opened.app.finish();
    let saved = stored(&demo, "9-crate");
    assert_eq!(
        grades(&saved),
        [Some(7), Some(3), None, None, None, Some(9)]
    );
    drop(opened);

    let opened = open_with(demo.clone(), 1280, 800);
    let rank = opened.window.global::<Rank>();
    opened.app.open("9-crate");
    opened.settle();
    assert_eq!(large(&rank), "C");
    assert_eq!(result(&rank, 5).grade, 9);
}

/// The ring of a button would look like a grade of the result that shows by then.
#[test]
fn a_click_on_a_grade_leaves_no_ring_on_the_next_result() {
    let (_, opened) = demo();
    let rank = opened.window.global::<Rank>();
    opened.app.open("9-crate");
    opened.settle();
    // The button of a grade, and the row of them without the pointer.
    let button = |grade: u8| (644.0 - 238.0 + 22.0 + 48.0 * f32::from(grade - 1), 680.0);
    let row = || {
        testing::move_to((640.0, 300.0));
        opened.settle();
        let picture = testing::render();
        let width = picture.width() as usize;
        picture.as_slice()[652 * width..708 * width].to_vec()
    };
    let press = |key: slint::SharedString, then: &str| {
        testing::press(key.clone());
        opened.settle();
        assert_eq!(large(&rank), then, "after {key:?}");
    };
    press(Key::RightArrow.into(), "B");
    press(Key::RightArrow.into(), "C");
    let without = row();
    press("a".into(), "A");

    testing::click(button(4));
    opened.settle();
    assert_eq!((large(&rank).as_str(), result(&rank, 0).grade), ("B", 4));
    press(Key::RightArrow.into(), "C");
    assert!(row() == without, "a ring on C");
    // Nor is the button pressed.
    press(" ".into(), "C");
    assert_eq!(result(&rank, 2).grade, 0);
    // The keys go on.
    press("7".into(), "D");
    assert_eq!(result(&rank, 2).grade, 7);

    // Tab goes to the grades. There the ring shows, and a click takes it away, also one on the same button.
    let without = row();
    testing::press(Key::Tab);
    assert!(row() != without, "no ring after Tab");
    testing::click(button(1));
    opened.settle();
    assert_eq!((large(&rank).as_str(), result(&rank, 3).grade), ("E", 1));
    press(Key::RightArrow.into(), "F");
    assert!(row() == without, "a ring on F");
    testing::press(Key::Tab);
    press(" ".into(), "B");
    assert_eq!(result(&rank, 5).grade, 1);
}

/// The button that takes a grade back goes with the grade. The focus may not go with it, or no key does anything.
#[test]
fn the_keys_go_on_after_a_grade_is_taken_back() {
    for view in [RankView::One, RankView::Two] {
        let (_, opened) = demo();
        let rank = opened.window.global::<Rank>();
        opened.app.open("9-crate");
        opened.settle();
        rank.invoke_view_picked(view);
        opened.settle();
        let is_two = view == RankView::Two;
        let press = |key: slint::SharedString| {
            testing::press(key);
            opened.settle();
        };
        let click = |at: (f32, f32)| {
            testing::click(at);
            opened.settle();
        };
        // A button of the grades of A, and the row of them without the pointer.
        let button = |grade: u8| {
            let (first, step) = if is_two { (143.0, 43.0) } else { (428.0, 48.0) };
            (first + step * f32::from(grade - 1), 680.0)
        };
        let take_back = (if is_two { 613.0 } else { 60.0 }, 680.0);
        let row = || {
            testing::move_to((640.0, 300.0));
            opened.settle();
            let picture = testing::render();
            let width = picture.width() as usize;
            picture.as_slice()[652 * width..708 * width].to_vec()
        };
        let grade = || result(&rank, 0).grade;
        let shown = large(&rank);
        // A without a grade, and no button of it with the focus.
        let blank = row();
        // By a click. Alone, a first grade leads on, so back to A.
        let give = || {
            click(button(4));
            if !is_two {
                press("a".into());
            }
            assert_eq!((large(&rank), grade()), (shown.clone(), 4), "{view:?}");
        };
        // From a click on a grade to the button that takes it back.
        let go_to_take_back = || {
            let key = if is_two { Key::Tab } else { Key::Backtab };
            press(key.into());
            press(key.into());
        };

        give();
        click(take_back);
        assert_eq!(grade(), 0, "{view:?}");
        press(Key::RightArrow.into());
        assert_ne!(large(&rank), shown, "{view:?}: no arrow after a click");
        press(Key::LeftArrow.into());
        assert!(row() == blank, "{view:?}: a ring after a click");
        press("7".into());
        assert_eq!(grade(), 7, "{view:?}: no digit after a click");

        for key in [Key::Return, Key::Backspace] {
            press("a".into());
            press(Key::Backspace.into());
            give();
            go_to_take_back();
            // Tab goes on from the button as from any other.
            press(Key::Tab.into());
            press(Key::Backtab.into());
            press(key.into());
            assert_eq!(grade(), 0, "{view:?}, {key:?}");
            assert!(row() == blank, "{view:?}: a ring after {key:?}");
            press("7".into());
            assert_eq!(grade(), 7, "{view:?}: no digit after {key:?}");
        }

        // What leaves the button where it is leaves the focus on it: a turn of the camera, and the letter of a result
        // that is large already.
        let turn = || {
            testing::press_with(Key::Shift, Key::RightArrow);
            opened.settle();
        };
        let name = || press(if is_two { "b" } else { "a" }.into());
        for (stays, what) in [(&turn as &dyn Fn(), "a turn"), (&name, "a letter")] {
            press("a".into());
            press(Key::Backspace.into());
            give();
            go_to_take_back();
            stays();
            assert_eq!((large(&rank), grade()), (shown.clone(), 4), "{view:?}");
            press(Key::Return.into());
            assert_eq!(grade(), 0, "{view:?}: the button lost the focus to {what}");
        }

        // An arrow on the button leads to a result without a grade, which has none.
        press("a".into());
        press(Key::Backspace.into());
        give();
        go_to_take_back();
        press(Key::RightArrow.into());
        press("7".into());
        let next = if is_two { 2 } else { 1 };
        assert_eq!(result(&rank, next).grade, 7, "{view:?}: after an arrow");
    }
}

#[test]
fn it_ends_only_when_every_result_has_a_grade() {
    let (demo, opened) = demo();
    let rank = opened.window.global::<Rank>();
    let question = opened.window.global::<Question>();
    opened.app.open("9-crate");
    opened.settle();
    for (i, grade) in [8, 3, 6, 9, 2].into_iter().enumerate() {
        rank.invoke_graded(i as i32, grade);
    }
    assert_eq!(rank.get_missing(), "1 result has no grade yet");
    rank.invoke_submitted();
    assert!(!question.get_open());
    rank.invoke_graded(5, 7);
    assert_eq!(rank.get_missing(), "");
    rank.invoke_submitted();
    assert!(question.get_open() && question.get_text().contains("fixed after this"));
    question.invoke_answered(Answer::Main);
    opened.settle();
    let first = stored(&demo, "9-crate");
    assert!(first.ranked.is_some() && first.blind);

    // Each letter has its name now, and the reviewer its say.
    assert!(rank.get_named() && !rank.get_editable());
    assert!(rank.get_strip().iter().all(|t| !t.name.is_empty()));
    assert!(!opened.window.global::<Benchmark>().get_hidden());
    let versions = rank.get_versions();
    assert!(versions.iter().all(|v| v.standing.ends_with(" of 10")));
    rank.invoke_graded(0, 1);
    rank.invoke_typed(Note::Overall, 0, "Closer than I thought.".into());
    testing::advance(1000);
    opened.settle();
    let then = stored(&demo, "9-crate");
    assert_eq!(grades(&then), grades(&first));
    assert_eq!(then.overall, "Closer than I thought.");
}

#[test]
fn side_by_side_the_keys_mean_one_of_the_two() {
    let (_, opened) = demo();
    let rank = opened.window.global::<Rank>();
    opened.app.open("9-crate");
    opened.settle();
    rank.invoke_view_picked(RankView::Two);
    opened.settle();
    assert_eq!(large(&rank), "AB");
    // A click on the model at the right.
    testing::click((900.0, 300.0));
    opened.settle();
    assert_eq!(rank.get_side(), 1);
    testing::press("8");
    opened.settle();
    assert_eq!((large(&rank).as_str(), result(&rank, 1).grade), ("AB", 8));
    rank.invoke_opened(4);
    opened.settle();
    assert_eq!(large(&rank), "AE");
    // One that is there already is only meant.
    rank.invoke_opened(0);
    assert_eq!((large(&rank).as_str(), rank.get_side()), ("AE", 0));
}

/// Until a model is drawn, and when it cannot be, its flat picture stands there.
#[test]
fn flat_pictures_stand_in_for_what_is_not_drawn() {
    let (demo, opened) = demo();
    let stand = Stand::under(&opened);
    let rank = opened.window.global::<Rank>();
    let viewports = opened.window.global::<Viewports>();
    opened.app.open("9-crate");
    opened.settle();
    let model = || viewports.get_all().row_data(0).unwrap();
    // A flat picture is square, the viewport is not.
    let is_flat = || model().picture.size().width == model().picture.size().height;
    assert!(is_flat() && model().width > 300.0 && !model().stuck);
    stand.draw();
    opened.settle();
    assert!(!is_flat());
    let first = stand.views.lock().unwrap()[0].clone();
    assert_eq!(model().width, first.width as f32);

    // Dragged: another camera for all, and no work once it rests.
    testing::drag((500.0, 300.0), (560.0, 300.0));
    opened.settle();
    let turned = stand.views.lock().unwrap()[0].clone();
    assert_eq!(turned.id, first.id);
    assert!(turned.camera.yaw != first.camera.yaw);

    // One that is damaged, and then the whole graphics card.
    stand.fail(turned.model.clone());
    opened.settle();
    assert!(is_flat() && model().stuck && !viewports.get_flat());
    rank.invoke_opened(1);
    opened.settle();
    stand.draw();
    opened.settle();
    assert!(!is_flat());
    stand.lose();
    opened.settle();
    assert!(is_flat() && !model().stuck && viewports.get_flat());
    testing::press("6");
    opened.app.finish();
    assert_eq!(grades(&stored(&demo, "9-crate"))[1], Some(6));
}

#[test]
fn a_result_keeps_its_camera_and_turns_about_the_middle_of_its_model() {
    let (_, opened) = demo();
    let stand = Stand::under(&opened);
    let rank = opened.window.global::<Rank>();
    opened.app.open("9-crate");
    opened.settle();
    // Of the one that shows.
    let view = || stand.views.lock().unwrap()[0].clone();
    let middle = || view().camera.middle((view().width, view().height));
    let start = view().camera;
    testing::wheel((450.0, 250.0), 600.0);
    opened.settle();
    let at = middle();
    assert!(view().camera.zoom > start.zoom && at.0.abs() > 5.0 && at.1.abs() > 5.0);
    for to in [(660.0, 300.0), (500.0, 420.0), (380.0, 180.0)] {
        let before = view().camera;
        testing::drag((500.0, 300.0), to);
        opened.settle();
        let (turned, now) = (view().camera, middle());
        assert!((turned.yaw, turned.pitch) != (before.yaw, before.pitch));
        assert!(
            (now.0 - at.0).abs() < 0.1 && (now.1 - at.1).abs() < 0.1,
            "{now:?} {at:?}"
        );
    }

    // The next one starts where all do; back, it is as it was left.
    let left = view().camera;
    rank.invoke_stepped(1);
    opened.settle();
    assert_eq!(
        (view().camera.yaw, view().camera.pitch),
        (start.yaw, start.pitch)
    );
    assert_eq!(middle(), (0.0, 0.0));
    rank.invoke_stepped(-1);
    opened.settle();
    assert_eq!(view().camera, left);

    // Zooming out brings the model back to the middle.
    testing::wheel((450.0, 250.0), -6000.0);
    opened.settle();
    let (x, y) = middle();
    assert!(x.abs() < 0.1 && y.abs() < 0.1, "{x} {y}");
}
#[test]
fn only_what_is_on_the_screen_is_drawn() {
    let (_, opened) = demo();
    let stand = Stand::under(&opened);
    let rank = opened.window.global::<Rank>();
    let count = || stand.views.lock().unwrap().len();
    opened.app.open("9-crate");
    opened.settle();
    rank.invoke_view_picked(RankView::Overview);
    opened.settle();
    assert_eq!(count(), 6);
    testing::resize(900, 300);
    opened.settle();
    assert!((1..6).contains(&count()), "{} are drawn", count());
    opened.app.go(Screen::Home);
    opened.settle();
    assert_eq!(count(), 0);
    assert_eq!(stand.forgotten.lock().unwrap().len(), 6);
    // And they come back.
    opened.app.open("9-crate");
    opened.settle();
    assert!(count() > 0);
}

/// One that was submitted, and one that was only begun, from before there were grades.
#[test]
fn a_ranking_without_grades_still_opens() {
    let (_, opened) = demo();
    let rank = opened.window.global::<Rank>();
    opened.app.open_at("11-crate", Screen::Rank);
    opened.settle();
    assert!(!rank.get_editable() && rank.get_named());
    let marks = rank.get_strip();
    let marks: Vec<_> = marks.iter().map(|t| t.mark.to_string()).collect();
    assert_eq!(marks[..5], ["1st", "2nd", "3rd", "3rd", ""]);
    let first = rank.get_versions().row_data(0).unwrap();
    assert_eq!(
        (first.title.as_str(), first.standing.as_str()),
        ("Opus with skills", "1st")
    );

    opened.app.open_at("12-stool", Screen::Rank);
    opened.settle();
    assert!(rank.get_editable());
    assert!(rank.get_strip().iter().all(|t| t.mark.is_empty()));
    assert!(!rank.get_missing().is_empty());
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
    rank.set_notes(1);
    rank.set_reference_place(ReferencePlace::Hidden);
    opened.settle();
    // "b" is a letter of the text here, not the way to result B, and "5" is no grade.
    testing::click((1080.0, 175.0));
    testing::press("b");
    testing::press("5");
    assert_eq!(large(&rank), "A");
    let shown = rank.get_large().row_data(0).unwrap();
    assert_eq!((shown.better.text.as_str(), shown.grade), ("b5", 0));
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
    let text = || result(&rank, 0).worse.text;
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
        assert_eq!(result(&rank, 0).worse.text, "Too thin");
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
    let tile = || result(&rank, 0);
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
fn of_two_grades_none_is_fixed_before_one_is_chosen() {
    let bench = Bench::new("rank-two-grades");
    bench.add_blind("a");
    let opened = open_with(bench.clone(), 1280, 800);
    let rank = opened.window.global::<Rank>();
    let question = opened.window.global::<Question>();
    opened.app.open("a");
    opened.settle();
    let saved = || bench.judge("a").unwrap();
    let write = |index: usize, grade: u8| {
        let mut theirs = saved();
        let run = theirs.labels[index].clone();
        theirs.grades.retain(|g| g.run != run);
        theirs.grades.push(Grade { run, grade });
        bench.save_judgement("a", &theirs).unwrap();
    };
    // Each window graded another result: both count.
    rank.invoke_graded(0, 8);
    write(1, 4);
    testing::advance(1000);
    opened.settle();
    assert_eq!(grades(&saved()), [Some(8), Some(4)]);
    assert_eq!(result(&rank, 1).grade, 4);

    // The other window changes one while the question is open.
    rank.invoke_graded(0, 9);
    rank.invoke_submitted();
    write(0, 2);
    testing::advance(1000);
    question.invoke_answered(Answer::Main);
    opened.settle();
    assert!(saved().ranked.is_none());
    let tile = result(&rank, 0);
    assert_eq!(tile.dispute, "Another window gave it 2");
    assert_eq!(
        (tile.keep.as_str(), tile.take.as_str()),
        ("Keep 9", "Take 2")
    );
    // Nor is it asked again.
    rank.invoke_submitted();
    assert!(!question.get_open());

    // The button that is clicked goes, and the keys go on.
    testing::press("a");
    opened.settle();
    testing::click((704.0, 680.0));
    opened.settle();
    let tile = result(&rank, 0);
    assert_eq!((tile.dispute.as_str(), tile.grade), ("", 9));
    testing::press("6");
    opened.settle();
    assert_eq!(result(&rank, 0).grade, 6);
    testing::press("9");
    opened.settle();
    rank.invoke_submitted();
    question.invoke_answered(Answer::Main);
    opened.settle();
    assert!(saved().ranked.is_some());
    assert_eq!(grades(&saved()), [Some(9), Some(4)]);
}

#[test]
fn what_another_window_wrote_while_the_names_were_shown_is_kept() {
    let bench = Bench::new("rank-skip");
    bench.add_blind("a");
    let opened = open_with(bench.clone(), 1280, 800);
    let rank = opened.window.global::<Rank>();
    opened.app.open("a");
    opened.settle();
    rank.invoke_typed(Note::Worse, 0, "Too thin".into());
    *bench.with_skip.lock().unwrap() = "Their words";
    rank.invoke_skipped();
    opened
        .window
        .global::<Question>()
        .invoke_answered(Answer::Main);
    opened.settle();
    testing::advance(1000);
    opened.settle();
    let saved = bench.judge("a").unwrap();
    assert_eq!(saved.overall, "Their words");
    assert_eq!(saved.runs[0].worse, "Too thin");
}

#[test]
fn leaving_the_ranking_chooses_no_grade_for_the_user() {
    let bench = Bench::new("rank-leave-grade");
    bench.add_blind("a");
    let opened = open_with(bench.clone(), 1280, 800);
    let rank = opened.window.global::<Rank>();
    let question = opened.window.global::<Question>();
    opened.app.open("a");
    opened.settle();
    let first = || grades(&bench.judge("a").unwrap())[0];
    rank.invoke_graded(0, 8);
    let mut theirs = bench.judge("a").unwrap();
    theirs.grades = vec![Grade {
        run: theirs.labels[0].clone(),
        grade: 2,
    }];
    bench.save_judgement("a", &theirs).unwrap();
    // First before the choice was on the screen, then with it there.
    for _ in 0..2 {
        opened.app.go(Screen::Home);
        opened.settle();
        assert_eq!(first(), Some(2));
        opened.app.open("a");
        opened.settle();
        let tile = result(&rank, 0);
        assert_eq!(
            (tile.grade, tile.dispute.as_str()),
            (8, "Another window gave it 2")
        );
    }
    // Nor does the end of the window: it asks.
    assert!(!opened.app.may_close());
    opened.settle();
    assert!(question.get_open());
    question.invoke_answered(Answer::Cancel);
    opened.settle();
    assert_eq!(first(), Some(2));
    rank.invoke_grade_settled(0, Keep::Mine);
    testing::advance(1000);
    opened.settle();
    assert_eq!(first(), Some(8));
}

#[test]
fn a_grade_taken_back_while_it_is_being_saved_stays_taken_back() {
    let bench = Bench::new("rank-in-flight");
    bench.add_blind("a");
    let opened = open_with(bench.clone(), 1280, 800);
    let rank = opened.window.global::<Rank>();
    opened.app.open("a");
    opened.settle();
    rank.invoke_graded(0, 8);
    testing::advance(1000);
    opened.settle();
    rank.invoke_graded(0, 9);
    // The save is sent, and its answer is not looked at before the screen is left.
    testing::advance(1000);
    rank.invoke_graded(0, 8);
    opened.app.go(Screen::Home);
    opened.settle();
    assert_eq!(grades(&bench.judge("a").unwrap())[0], Some(8));
    // Nothing is left to choose: it was no other window.
    assert!(opened.app.may_close());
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
        assert_eq!(result(&rank, 0).worse.text, text);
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
        assert_eq!(result(&rank, 0).worse.text, text);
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
