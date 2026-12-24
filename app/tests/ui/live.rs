//! What others do on disk shows by itself, and what the window asks before it touches their benchmarks.

use std::cell::RefCell;
use std::fs;
use std::rc::Rc;

use bench::{Skills, Version};
use blender_bench::source::Source as _;
use blender_bench::ui::{Benchmark, CardMenu, Home, NewVersion, Question, Screen};
use blender_bench::{App, Args};
use nuk::testing;
use slint::platform::Key;
use slint::{ComponentHandle as _, Model as _};

use crate::bench_on_disk::{Bench, a_second_later};
use crate::support::{Opened, open_with};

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
    // Nothing is built now, so nothing is lost.
    assert!(!question.get_text().contains("lost"));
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
    assert!(question.get_text().contains("lost"));
    question.invoke_answered(blender_bench::ui::Answer::Main);
    opened.settle();
    assert_eq!(*bench.stopped.lock().unwrap(), ["mine", "theirs"]);
    assert!(!opened.window.global::<Benchmark>().get_running());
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
