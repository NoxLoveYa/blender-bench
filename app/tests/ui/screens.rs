//! What the screens do.

use blender_bench::source::Source as _;
use blender_bench::ui::{
    Answer, Compare, Home, Nav, New, Question, Ranking, Runs, Screen, Viewports,
};
use blender_bench::viewport::Camera;
use nuk::testing;
use slint::platform::Key;
use slint::{ComponentHandle as _, Model as _};

use crate::bench_on_disk::Bench;
use crate::pictures::save;
use crate::support::{Stand, open, open_with};

#[test]
fn the_demo_opens_each_screen() {
    let opened = open(1280, 800);
    let window = &opened.window;
    assert_eq!(window.global::<Home>().get_rows().row_count(), 17);
    opened.app.open("3-crate");
    for screen in [
        Screen::Compare,
        Screen::Runs,
        Screen::Ranking,
        Screen::New,
        Screen::Settings,
        Screen::Home,
    ] {
        opened.app.go(screen);
        opened.settle();
        assert_eq!(window.global::<Nav>().get_screen(), screen);
    }
    // Three versions with a name over the five runs of each.
    assert_eq!(window.global::<Runs>().get_rows().row_count(), 18);
    assert_eq!(window.global::<Ranking>().get_rows().row_count(), 3);
    assert_eq!(window.global::<New>().get_cases().row_count(), 2);
}

#[test]
fn each_result_turns_on_its_own_until_they_turn_together() {
    let opened = open(1280, 800);
    let stand = Stand::under(&opened);
    opened.app.open("3-crate");
    opened.settle();
    let window = &opened.window;
    let compare = window.global::<Compare>();
    let viewports = window.global::<Viewports>();
    let cameras = || {
        let views = stand.views.lock().unwrap();
        views.iter().map(|v| v.camera).collect::<Vec<_>>()
    };
    // Which of them are seen from elsewhere than `before`.
    let turned = |before: &[Camera]| {
        let now = cameras();
        let pairs = now.iter().zip(before).enumerate();
        let turned = pairs.filter(|(_, (a, b))| (a.yaw, a.pitch) != (b.yaw, b.pitch));
        turned.map(|(i, _)| i).collect::<Vec<_>>()
    };
    let drag = |slot: i32| {
        viewports.invoke_grabbed(slot);
        viewports.invoke_dragged(slot, 100.0, 0.0, false);
        opened.settle();
    };
    // Flat pictures are square, and the viewports are not.
    let flat = || {
        let views = viewports.get_all();
        let sizes = views.iter().map(|v| v.picture.size());
        sizes.filter(|s| s.width > 0 && s.width == s.height).count()
    };
    // One result of each version, and the reference beside them.
    assert_eq!(compare.get_tiles().row_count(), 3);
    assert!(compare.get_has_reference());
    stand.draw();
    opened.settle();
    assert_eq!((flat(), compare.get_angle()), (0, 0));
    let start = cameras();
    assert_eq!(start.len(), 3);
    let line = compare.get_reference_line();

    // With the mouse, too, only the one under it.
    testing::drag((640.0, 350.0), (700.0, 350.0));
    opened.settle();
    assert_eq!(turned(&start).len(), 1);
    viewports.invoke_angle_picked(0);
    viewports.invoke_grabbed(0);
    opened.settle();
    assert_eq!(cameras(), start);

    // A drag turns the one it is on. The keys and the reference go with it.
    drag(1);
    assert_eq!(turned(&start), [1]);
    assert!(compare.get_reference_line() != line);
    let before = cameras();
    testing::press(Key::RightArrow);
    opened.settle();
    assert_eq!(turned(&before), [1]);
    viewports.invoke_grabbed(2);
    opened.settle();
    assert_eq!(compare.get_reference_line(), line);
    let before = cameras();
    testing::press(Key::RightArrow);
    opened.settle();
    assert_eq!(turned(&before), [2]);

    // Together they have the angle of the one used last, and each keeps its zoom and place.
    viewports.invoke_zoomed(0, 2.0, 40.0, 30.0);
    viewports.invoke_dragged(1, 30.0, 20.0, true);
    viewports.invoke_grabbed(2);
    opened.settle();
    // Which of them have another zoom or place than `before`.
    let moved = |before: &[Camera]| {
        let now = cameras();
        let pairs = now.iter().zip(before).enumerate();
        let moved = pairs.filter(|(_, (a, b))| {
            let ((x, y), (was_x, was_y)) = (a.middle((900, 900)), b.middle((900, 900)));
            (a.zoom - b.zoom).abs() > 0.01 || (x - was_x).abs() > 0.5 || (y - was_y).abs() > 0.5
        });
        moved.map(|(i, _)| i).collect::<Vec<_>>()
    };
    let same = || {
        let angles: Vec<_> = cameras().iter().map(|c| (c.yaw, c.pitch)).collect();
        angles.windows(2).all(|pair| pair[0] == pair[1])
    };
    let before = cameras();
    viewports.invoke_together_toggled();
    opened.settle();
    assert!(viewports.get_together() && same());
    assert_eq!((turned(&before), moved(&before)), (vec![0, 1], vec![]));
    let before = cameras();
    drag(0);
    testing::press_with(Key::Shift, Key::RightArrow);
    opened.settle();
    assert!(same());
    assert_eq!((turned(&before), moved(&before)), (vec![0, 1, 2], vec![]));
    // Wheel, keys and right button move one.
    let before = cameras();
    viewports.invoke_zoomed(1, 2.0, 40.0, 30.0);
    testing::press("+");
    opened.settle();
    assert_eq!((turned(&before), moved(&before)), (vec![], vec![1]));
    let before = cameras();
    viewports.invoke_dragged(2, 30.0, 20.0, true);
    opened.settle();
    assert_eq!((turned(&before), moved(&before)), (vec![], vec![2]));
    viewports.invoke_together_toggled();
    opened.settle();
    let before = cameras();
    drag(0);
    assert_eq!(turned(&before), [0]);
    // An angle is for all, each at its own zoom and place, and is marked only while all are there. The zoom of a camera
    // also has what fills the viewport from there: the place is what tells.
    let before = cameras();
    viewports.invoke_angle_picked(1);
    opened.settle();
    for (now, was) in cameras().iter().zip(&before) {
        let ((x, y), (was_x, was_y)) = (now.middle((900, 900)), was.middle((900, 900)));
        assert!((x - was_x).abs() < 0.5 && (y - was_y).abs() < 0.5);
        assert!(was_x.abs() > 1.0);
    }
    assert!(cameras().iter().all(|c| (c.yaw, c.pitch) == (0.0, 0.0)));
    assert_eq!(viewports.get_angle(), 1);
    drag(0);
    assert_eq!(viewports.get_angle(), -1);

    // The pictures a reviewer sees, until a model is turned again.
    compare.invoke_angle_picked(2);
    opened.settle();
    assert_eq!((flat(), compare.get_angle()), (3, 2));
    testing::press(Key::RightArrow);
    opened.settle();
    stand.draw();
    opened.settle();
    assert_eq!((flat(), compare.get_angle()), (0, 0));

    // Without 3D only the pictures are left to choose.
    let choices = compare.get_angles().row_count();
    stand.lose();
    opened.settle();
    assert_eq!((flat(), compare.get_angles().row_count()), (3, choices - 1));
    assert!(viewports.get_flat());
}
/// A model that is held open could stop a removal, or a build of the same benchmark.
#[test]
fn compare_lets_go_of_the_models() {
    let bench = Bench::new("compare-lets-go");
    bench.add("a", "Which one?", "", 100, false);
    for run in ["opus-1", "opus-2"] {
        bench.write_outcome("a", run, r#"{"state":"done","seconds":60}"#);
        bench.write_model("a", run);
    }
    let opened = open_with(bench.clone(), 1280, 800);
    let stand = Stand::under(&opened);
    let shown = || stand.views.lock().unwrap().len();
    let forgotten = || std::mem::take(&mut *stand.forgotten.lock().unwrap());
    opened.app.open("a");
    opened.settle();
    assert_eq!(shown(), 1);
    opened.app.go(Screen::Runs);
    opened.settle();
    assert_eq!((shown(), forgotten().len()), (0, 1));

    opened.app.go(Screen::Compare);
    opened.settle();
    assert_eq!(shown(), 1);
    opened.app.ask_to_remove("a".into());
    let question = opened.window.global::<Question>();
    question.invoke_answered(Answer::Far);
    opened.settle();
    assert_eq!(shown(), 0);
    assert!(forgotten().contains(&bench.folder("a")));
    assert!(!bench.root.join("experiments/a").exists());
}

#[test]
fn a_version_is_removed_only_after_the_question() {
    let opened = open(1280, 800);
    opened.app.go(Screen::New);
    opened.settle();
    let new = opened.window.global::<New>();
    let question = opened.window.global::<Question>();
    let titles = || -> Vec<_> { new.get_versions().iter().map(|v| v.title).collect() };
    let before = titles();
    new.invoke_version_toggled(1);
    assert!(new.get_ready());

    new.invoke_version_remove_asked(1);
    assert!(question.get_open() && question.get_text().contains(before[1].as_str()));
    save(&opened, "version-remove-dark");
    nuk::testing::press(slint::platform::Key::Escape);
    opened.settle();
    assert!(!question.get_open() && new.get_ready());
    assert_eq!(titles(), before);

    new.invoke_version_remove_asked(1);
    question.invoke_answered(Answer::Main);
    opened.settle();
    // It was chosen, and nothing else is.
    assert!(!new.get_ready());
    assert_eq!(titles(), [&before[..1], &before[2..]].concat());
}

#[test]
fn a_new_benchmark_starts_and_shows_its_runs() {
    let opened = open(1280, 800);
    opened.app.go(Screen::New);
    opened.settle();
    let window = &opened.window;
    let new = window.global::<New>();
    assert!(!new.get_ready());
    new.invoke_version_toggled(0);
    new.invoke_version_toggled(2);
    new.invoke_repeats_picked(5);
    assert!(new.get_ready());
    assert_eq!(new.get_builds(), "10 builds");
    assert!(
        new.get_longest().contains("2 h 30 min"),
        "{}",
        new.get_longest()
    );

    // Other minutes than the case's 30, until another case is picked.
    for wrong in ["0", "1441", "ten", "-5"] {
        new.invoke_minutes_edited(wrong.into());
        assert!(!new.get_ready(), "{wrong}");
    }
    new.invoke_minutes_edited("60".into());
    assert!(new.get_ready());
    assert!(new.get_longest().contains("5 h of building"));
    assert_eq!(new.get_minutes_line(), "The case says 30.");
    new.invoke_case_picked(1);
    assert_eq!(
        (new.get_minutes(), new.get_case_minutes()),
        ("".into(), "20".into())
    );
    new.invoke_case_picked(0);

    new.invoke_started();
    opened.settle();
    assert_eq!(window.global::<Nav>().get_screen(), Screen::Runs);
    let live = window
        .global::<Runs>()
        .get_rows()
        .iter()
        .filter(|r| r.live)
        .count();
    assert_eq!(live, 2);
}

#[test]
fn a_benchmark_is_removed_only_after_the_question() {
    let opened = open(1280, 800);
    let home = opened.window.global::<Home>();
    let question = opened.window.global::<Question>();
    let ids = || -> Vec<_> { home.get_rows().iter().map(|r| r.id).collect() };
    let before = ids();
    let i = home.get_rows().iter().position(|r| r.removable).unwrap();
    let title = home.get_rows().row_data(i).unwrap().title;

    home.invoke_remove_asked(i as i32);
    opened.settle();
    assert!(question.get_open() && question.get_title().contains(title.as_str()));
    // Enter is the button that keeps it.
    nuk::testing::press(slint::platform::Key::Return);
    opened.settle();
    assert!(!question.get_open());
    assert_eq!(ids(), before);

    home.invoke_remove_asked(i as i32);
    question.invoke_answered(Answer::Far);
    opened.settle();
    assert_eq!(ids(), [&before[..i], &before[i + 1..]].concat());

    // From inside one, as by its menu: the window goes back to the list, without it.
    let id = home.get_rows().iter().find(|r| r.removable).unwrap().id;
    opened.app.open(&id);
    opened.settle();
    assert_ne!(opened.app.screen(), Screen::Home);
    opened.app.ask_to_remove(id.to_string());
    question.invoke_answered(Answer::Far);
    opened.settle();
    assert_eq!(opened.app.screen(), Screen::Home);
    assert!(!ids().contains(&id));
}
