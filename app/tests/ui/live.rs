//! What others do on disk shows by itself, and what the window asks before it touches their benchmarks.

use std::cell::RefCell;
use std::fs;
use std::rc::Rc;
use std::thread;
use std::time::{Duration, Instant};

use bench::{Skills, Version};
use blender_bench::source::Source as _;
use blender_bench::ui::{Answer, Benchmark, CardMenu, Home, NewVersion, Question, Runs, Screen};
use blender_bench::{App, Args};
use nuk::testing;
use slint::platform::Key;
use slint::{ComponentHandle as _, Model as _};

use crate::bench_on_disk::{Bench, a_second_later};
use crate::support::{Opened, Stand, open_with};

fn titles(opened: &Opened) -> Vec<String> {
    let rows = opened.window.global::<Home>().get_rows();
    rows.iter().map(|r| r.title.to_string()).collect()
}

#[test]
fn what_others_do_on_disk_appears_and_the_chosen_row_stays() {
    let bench = Bench::new("list");
    bench.add("old", "Old", "", 500, false);
    bench.add("mine", "Mine", "", 400, true);
    let opened = open_with(bench.clone(), 1280, 800);
    assert_eq!(titles(&opened), ["Mine", "Old"]);
    let home = opened.window.global::<Home>();
    // "Old" is the chosen row, and the menu of it is open.
    home.set_current(1);
    testing::right_click((500.0, 330.0));
    let menu = opened.window.global::<CardMenu>();
    assert_eq!((menu.get_group().as_str(), menu.get_index()), ("home", 1));

    bench.add("theirs", "Theirs", "blender-agent", 10, true);
    bench.write_outcome("mine", "opus-1", r#"{"state":"building","started":1}"#);
    bench.read.lock().unwrap().clear();
    a_second_later(&opened);
    assert_eq!(titles(&opened), ["Theirs", "Mine", "Old"]);
    assert_eq!((home.get_current(), menu.get_index()), (2, 2));
    let row = |i| home.get_rows().row_data(i).unwrap();
    assert_eq!(row(0).by, "by blender-agent");
    assert_eq!(row(1).state, "Running");
    // Only what changed was read, and then nothing.
    let mut read = std::mem::take(&mut *bench.read.lock().unwrap());
    read.sort();
    assert_eq!(read, ["mine", "theirs"]);
    a_second_later(&opened);
    assert!(bench.read.lock().unwrap().is_empty());

    // It ends, and another one is deleted.
    bench.running.lock().unwrap().clear();
    fs::remove_dir_all(bench.root.join("experiments/mine")).unwrap();
    a_second_later(&opened);
    assert_eq!(titles(&opened), ["Theirs", "Old"]);
    assert_eq!((home.get_current(), menu.get_index()), (1, 1));
}

#[test]
fn a_window_says_in_its_title_what_it_shows_and_opens_others() {
    let bench = Bench::new("titles");
    bench.add("a", "Do the skills help?", "", 100, false);
    let opened = open_with(bench, 1280, 800);
    let asked = Rc::new(RefCell::new(Vec::new()));
    let opener = asked.clone();
    opened.app.on_new_window(move |args: &Args| {
        opener.borrow_mut().push(args.clone());
        Ok(())
    });
    assert_eq!(opened.window.get_caption(), "Blender Bench");
    testing::press_with(Key::Control, "n");
    // One that is not there leaves the list open.
    opened.app.open_asked("b", Some(Screen::Compare));
    assert_eq!(opened.app.screen(), Screen::Home);
    opened.app.open_asked("a", None);
    opened.settle();
    assert_eq!(opened.app.screen(), Screen::Runs, "it has no results");
    assert_eq!(
        opened.window.get_caption(),
        "Do the skills help? - Blender Bench"
    );
    testing::press_with(Key::Control, "n");
    let list = Args {
        window: true,
        ..Args::default()
    };
    let same = Args {
        benchmark: Some("a".into()),
        screen: Some(Screen::Runs),
        ..list.clone()
    };
    assert_eq!(*asked.borrow(), [list, same]);
}

#[test]
fn stopping_the_benchmark_of_another_asks_and_names_them() {
    let bench = Bench::new("stop");
    bench.add("theirs", "Theirs", "blender-agent", 20, true);
    bench.add("mine", "Mine", "", 10, true);
    let opened = open_with(bench.clone(), 1280, 800);
    let question = opened.window.global::<Question>();
    opened.app.open("theirs");
    opened.settle();
    opened.window.global::<Benchmark>().invoke_stopped();
    assert!(question.get_open());
    assert!(question.get_text().contains("started by blender-agent"));
    // Nothing is built now, so nothing is cut off.
    assert!(!question.get_text().contains("cut off"));
    testing::press(Key::Escape);
    opened.settle();
    assert!(!question.get_open() && bench.stopped.lock().unwrap().is_empty());
    // One of the user with nothing at work just stops.
    opened.app.ask_to_stop("mine".into());
    opened.settle();
    assert!(!question.get_open());
    assert_eq!(*bench.stopped.lock().unwrap(), ["mine"]);

    bench.write_outcome("theirs", "opus-1", r#"{"state":"building","started":1}"#);
    a_second_later(&opened);
    opened.window.global::<Benchmark>().invoke_stopped();
    assert!(question.get_text().contains("cut off"));
    question.invoke_answered(blender_bench::ui::Answer::Main);
    opened.settle();
    assert_eq!(*bench.stopped.lock().unwrap(), ["mine", "theirs"]);
    assert!(!opened.window.global::<Benchmark>().get_running());
}

#[test]
fn a_damaged_benchmark_that_runs_is_listed_and_can_be_stopped() {
    let bench = Bench::new("damaged");
    bench.add("bad", "Broken", "", 300, true);
    bench.add("good", "Good", "", 100, false);
    let file = bench.root.join("experiments/bad/experiment.json");
    let sound = fs::read_to_string(&file).unwrap();
    let opened = open_with(bench.clone(), 1280, 800);
    let home = opened.window.global::<Home>();
    let row = |i| home.get_rows().row_data(i).unwrap();
    opened.app.open("bad");
    opened.settle();
    assert_eq!(opened.app.screen(), Screen::Runs);

    fs::write(&file, "{").unwrap();
    // Not at the first look: another program may only hold the file for a moment.
    a_second_later(&opened);
    a_second_later(&opened);
    assert_eq!(opened.app.screen(), Screen::Home);
    assert_eq!(titles(&opened), ["bad", "Good"]);
    assert_eq!(home.get_sub(), "2 benchmarks, 1 running, 1 damaged");
    let damage = row(0).damage;
    assert!(
        damage.starts_with("experiment.json cannot be read: "),
        "{damage}"
    );
    assert_eq!(
        (row(0).state.as_str(), row(0).action.as_str()),
        ("Running", "Stop")
    );

    // It counts for a quit too.
    let question = opened.window.global::<Question>();
    opened.app.quit(|_| ());
    opened.settle();
    assert_eq!(question.get_title(), "Quit while a benchmark runs?");
    testing::press(Key::Escape);
    opened.settle();

    home.invoke_acted(0);
    assert!(question.get_open() && bench.stopped.lock().unwrap().is_empty());
    question.invoke_answered(blender_bench::ui::Answer::Main);
    opened.settle();
    assert_eq!(*bench.stopped.lock().unwrap(), ["bad"]);
    // At rest it goes behind the others.
    assert_eq!(titles(&opened), ["Good", "bad"]);
    assert_eq!(row(1).action, "Open its folder");

    fs::write(&file, sound).unwrap();
    opened.app.refresh();
    opened.settle();
    assert_eq!(titles(&opened), ["Good", "Broken"]);
    // Alone and damaged, it is still no empty list.
    fs::write(&file, "{").unwrap();
    fs::remove_dir_all(bench.root.join("experiments/good")).unwrap();
    opened.app.refresh();
    a_second_later(&opened);
    assert_eq!(titles(&opened), ["bad"]);
}

#[test]
fn a_lost_build_is_built_again_only_after_a_question_and_continue_is_not_offered_for_it() {
    let bench = Bench::new("lost");
    bench.add("a", "Cut off", "", 100, false);
    bench.write_outcome("a", "opus-1", r#"{"state":"done","seconds":60}"#);
    bench.write_outcome("a", "opus-2", r#"{"state":"waiting","lost":true}"#);
    let opened = open_with(bench.clone(), 1280, 800);
    let benchmark = opened.window.global::<Benchmark>();
    let question = opened.window.global::<Question>();
    let runs = opened.window.global::<Runs>();
    let row = opened.window.global::<Home>().get_rows();
    assert_eq!(row.row_data(0).unwrap().held, "1 build cut off");
    opened.app.open_at("a", Screen::Runs);
    opened.settle();
    // Nor a review: a build is missing.
    assert!(!benchmark.get_unfinished() && !benchmark.get_built());
    let again = || runs.get_rows().iter().map(|r| r.again).collect::<Vec<_>>();
    assert_eq!(again(), [false, false, true]);

    runs.invoke_again_asked(2);
    let text = question.get_text();
    assert!(
        text.contains("one more session of Opus 5.6 on your Claude allowance"),
        "{text}"
    );
    question.invoke_answered(blender_bench::ui::Answer::Cancel);
    opened.settle();
    assert!(bench.built_again.lock().unwrap().is_empty());
    runs.invoke_again_asked(2);
    question.invoke_answered(blender_bench::ui::Answer::Main);
    opened.settle();
    let asked = [("a".to_owned(), "opus-2".to_owned())];
    assert_eq!(*bench.built_again.lock().unwrap(), asked);
    // It runs now: nothing can be built again.
    assert_eq!(again(), [false; 3]);

    // With another build left, Continue is there for that one.
    bench.write_outcome("a", "opus-1", r#"{"state":"waiting"}"#);
    bench.set_running("a", false);
    a_second_later(&opened);
    assert!(benchmark.get_unfinished());
}

#[test]
fn a_lost_build_is_left_out_only_after_a_question_and_then_its_review_can_go_on() {
    use blender_bench::ui::{Answer, Details, RowMenu};
    let bench = Bench::new("left-out");
    bench.add("a", "Cut off", "", 100, false);
    bench.write_outcome("a", "opus-1", r#"{"state":"done","seconds":60}"#);
    bench.write_outcome("a", "opus-2", r#"{"state":"waiting","lost":true}"#);
    bench.write_review(
        "a",
        r#"{"reviewer":{"model":"claude-fable-5-2","effort":"high"},"state":"waiting","sessions":0}"#,
    );
    let opened = open_with(bench.clone(), 1280, 800);
    let window = &opened.window;
    let benchmark = window.global::<Benchmark>();
    let question = window.global::<Question>();
    let runs = window.global::<Runs>();
    let details = window.global::<Details>();
    opened.app.open_at("a", Screen::Runs);
    opened.settle();
    assert!(!benchmark.get_unfinished());

    // From its menu, from its details and from its row.
    let menu = window.global::<RowMenu>();
    menu.invoke_opening("runs".into(), 2);
    let rows = menu.get_rows();
    let at = rows.iter().position(|r| r.text == "Leave it out");
    let at = at.unwrap();
    menu.invoke_picked(at as i32);
    assert!(question.get_open());
    question.invoke_answered(Answer::Cancel);
    opened.settle();
    runs.invoke_clicked(2);
    opened.settle();
    assert!(details.get_again());
    details.invoke_leave_asked();
    assert!(question.get_open() && !details.get_open());
    question.invoke_answered(Answer::Cancel);
    opened.settle();
    assert!(bench.left_out.lock().unwrap().is_empty());
    runs.invoke_leave_asked(2);
    assert_eq!(question.get_title(), "Leave it out?");
    question.invoke_answered(Answer::Main);
    opened.settle();
    let asked = [("a".to_owned(), "opus-2".to_owned())];
    assert_eq!(*bench.left_out.lock().unwrap(), asked);

    // Nothing started, and what is left is the review.
    assert!(bench.running.lock().unwrap().is_empty());
    let row = runs.get_rows().row_data(2).unwrap();
    assert_eq!(
        (row.line.as_str(), row.time.as_str(), row.again),
        ("Left out", "", false)
    );
    assert!(benchmark.get_built() && benchmark.get_unfinished());
    let sub = benchmark.get_sub();
    assert!(sub.contains("1 of 2 done, 1 left out"), "{sub}");
}

/// Making a benchmark takes a while, and it is in the list before it starts.
#[test]
fn a_stop_between_the_making_of_a_benchmark_and_its_start_wins() {
    use blender_bench::source::Demo;
    use blender_bench::ui::New;
    let demo = std::sync::Arc::new(Demo::new(crate::support::NOW));
    let before = demo.ids().unwrap().len();
    let opened = open_with(demo.clone(), 1280, 800);
    opened.app.go(Screen::New);
    opened.settle();
    let new = opened.window.global::<New>();
    new.invoke_version_toggled(0);
    new.invoke_started();
    // Another thread makes it. What comes back from there waits for this one.
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while demo.ids().unwrap().len() == before {
        assert!(std::time::Instant::now() < until, "it was not made");
        std::thread::yield_now();
    }
    let id = demo.ids().unwrap()[0].clone();
    demo.stop(&id).unwrap();
    opened.settle();
    assert_eq!(opened.app.screen(), Screen::Runs);
    assert!(!demo.is_running(&id));
    // A later click starts it.
    opened.window.global::<Benchmark>().invoke_continued();
    opened.settle();
    assert!(demo.is_running(&id));
}

#[test]
fn a_quit_leaves_benchmarks_running_unless_told_to_stop_them() {
    use blender_bench::ui::Answer;
    let bench = Bench::new("quit");
    let opened = open_with(bench.clone(), 1280, 800);
    let question = opened.window.global::<Question>();
    let quit = |app: &App| {
        app.quit(|_| ());
        opened.settle();
    };
    quit(&opened.app);
    assert!(!question.get_open(), "nothing runs");
    bench.add("theirs", "Theirs", "blender-agent", 20, true);
    bench.add("mine", "Mine", "", 10, true);
    for (answer, stopped) in [
        (Answer::Cancel, 0),
        // The first choice.
        (Answer::Main, 0),
        (Answer::Far, 2),
    ] {
        quit(&opened.app);
        assert!(question.get_open());
        assert_eq!(question.get_main(), "Quit, keep them running");
        assert!(
            question
                .get_text()
                .contains("1 of the 2 was started by blender-agent")
        );
        question.invoke_answered(answer);
        opened.settle();
        assert_eq!(bench.stopped.lock().unwrap().len(), stopped, "{answer:?}");
    }
}

#[test]
fn two_windows_that_make_a_version_with_one_title_keep_both() {
    let bench = Bench::new("versions-two");
    let opened = open_with(bench.clone(), 1280, 800);
    let new = opened.window.global::<NewVersion>();
    opened.app.go(Screen::New);
    opened.settle();
    new.invoke_asked();
    opened.settle();
    new.set_title("Mine".into());
    new.invoke_title_edited("Mine".into());
    new.invoke_skills_picked(0);
    // The other window was quicker, after this one read the versions. Windows takes "mine" for the same file.
    let theirs = Version {
        id: "Mine".into(),
        title: "Mine".into(),
        model: "claude-opus-5-6".into(),
        effort: "low".into(),
        skills: Skills::None,
    };
    bench.add_version(&theirs).unwrap();
    new.invoke_saved();
    opened.settle();
    let versions = bench.versions().unwrap();
    let mut all: Vec<_> = versions
        .iter()
        .map(|v| (v.id.as_str(), v.effort.as_str()))
        .collect();
    all.sort_unstable();
    assert_eq!(all, [("Mine", "low"), ("mine-2", "high")]);
    assert!(!new.get_open());
}

#[test]
fn a_cut_build_that_could_go_on_is_given_up_only_from_its_menu_and_its_details() {
    use blender_bench::ui::{Answer, Details, RowMenu};
    let bench = Bench::new("cut");
    bench.add("a", "Stopped", "", 100, false);
    // The engine's note of a session that has run for a minute. The other build only waits.
    bench.write_outcome("a", "opus-1", r#"{"state":"waiting","started":1}"#);
    let note = bench.root.join("experiments/a/runs/opus-1/session.txt");
    fs::write(note, "11111111-2222-4333-8444-555555555555\n60\n").unwrap();
    bench.write_outcome("a", "opus-2", r#"{"state":"waiting"}"#);
    let opened = open_with(bench.clone(), 1280, 800);
    let window = &opened.window;
    let question = window.global::<Question>();
    let runs = window.global::<Runs>();
    let details = window.global::<Details>();
    let menu = window.global::<RowMenu>();
    opened.app.open_at("a", Screen::Runs);
    opened.settle();
    let in_menu = |row: i32| {
        menu.invoke_opening("runs".into(), row);
        let rows = menu.get_rows();
        ["Leave it out", "Build again"].map(|text| rows.iter().position(|r| r.text == text))
    };
    let in_details = |row: i32| {
        runs.invoke_clicked(row);
        opened.settle();
        details.get_again()
    };
    assert_eq!(in_menu(2), [None; 2]);
    assert!(!in_details(2));
    assert!(in_menu(1).iter().all(Option::is_some));
    assert!(in_details(1));
    // Its row stays as it was, with Continue over it.
    assert!(runs.get_rows().iter().all(|r| !r.again));
    assert!(window.global::<Benchmark>().get_unfinished());

    // Not while anything works on the benchmark, and the open details follow.
    bench.set_running("a", true);
    a_second_later(&opened);
    opened.app.refresh();
    opened.settle();
    assert!(!details.get_again());
    assert_eq!(in_menu(1), [None; 2]);
    bench.set_running("a", false);
    a_second_later(&opened);
    assert!(details.get_again());

    details.invoke_again_asked();
    let text = question.get_text();
    assert!(text.contains("Continue may still go on"), "{text}");
    question.invoke_answered(Answer::Cancel);
    opened.settle();
    assert!(bench.built_again.lock().unwrap().is_empty());
    let [leave_out, _] = in_menu(1);
    menu.invoke_picked(leave_out.unwrap() as i32);
    let text = question.get_text();
    assert!(text.contains("Continue may still go on"), "{text}");
    question.invoke_answered(Answer::Main);
    opened.settle();
    let asked = [("a".to_owned(), "opus-1".to_owned())];
    assert_eq!(*bench.left_out.lock().unwrap(), asked);
}

/// Waits for what another thread does.
fn until(what: &str, done: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < end, "no {what}");
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn stop_does_not_wait_for_a_live_read_that_hangs() {
    let bench = Bench::new("hang");
    bench.add("build", "Crate", "", 100, true);
    bench.write_outcome("build", "opus-1", r#"{"state":"building","started":1}"#);
    let opened = open_with(bench.clone(), 1280, 800);
    opened.app.open_at("build", Screen::Runs);
    opened.settle();
    // A look that the last second brought is handed back, so that the next one begins anew.
    opened.app.wait();

    let hangs = bench.hangs.lock().unwrap();
    let looks = || bench.looked.lock().unwrap().len();
    let before = looks();
    testing::advance(1000);
    until("look at the agents", || looks() > before);
    let asked = bench.asked.lock().unwrap().len();
    opened.window.global::<Benchmark>().invoke_stopped();
    let question = opened.window.global::<Question>();
    if question.get_open() {
        question.invoke_answered(Answer::Main);
    }
    until("stop", || *bench.stopped.lock().unwrap() == ["build"]);

    // What the look had not begun when the page was left is dropped.
    opened.app.go(Screen::Home);
    drop(hangs);
    opened.settle();
    assert_eq!(bench.asked.lock().unwrap().len(), asked);
}

#[test]
fn stop_does_not_wait_for_a_model_that_is_read() {
    let bench = Bench::new("slow-model");
    bench.add_blind("a");
    for run in ["opus-1", "opus-2"] {
        bench.write_model("a", run);
    }
    bench.set_running("a", true);
    let opened = open_with(bench.clone(), 1280, 800);
    // Without one that draws the models, none is read.
    let _stand = Stand::under(&opened);

    let slow = bench.slow.lock().unwrap();
    let reads = || bench.models.lock().unwrap().len();
    opened.app.open_at("a", Screen::Compare);
    testing::advance(1000);
    until("read of a model", || reads() > 0);
    opened.window.global::<Benchmark>().invoke_stopped();
    let question = opened.window.global::<Question>();
    if question.get_open() {
        question.invoke_answered(Answer::Main);
    }
    until("stop", || *bench.stopped.lock().unwrap() == ["a"]);

    // And once the page is left, the other model is not read for nobody.
    opened.app.go(Screen::Home);
    drop(slow);
    opened.settle();
    assert_eq!(reads(), 1);
}
