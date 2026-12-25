//! What the screens do.

use blender_bench::ui::{Answer, Compare, Home, Nav, New, Question, Ranking, Runs, Screen};
use slint::{ComponentHandle as _, Model as _};

use crate::pictures::save;
use crate::support::open;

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
fn the_slider_turns_every_picture() {
    let opened = open(1280, 800);
    opened.app.open("3-crate");
    opened.settle();
    let window = &opened.window;
    let compare = window.global::<Compare>();
    let pictures = || {
        compare
            .get_tiles()
            .iter()
            .map(|t| t.picture)
            .collect::<Vec<_>>()
    };
    // The reference and one result of each version.
    assert_eq!(pictures().len(), 4);
    let before = pictures();
    assert!(before.iter().all(|p| p.size().width > 0));
    // The slider has the focus when the screen opens.
    let frame = compare.get_frame();
    nuk::testing::press(slint::platform::Key::RightArrow);
    opened.settle();
    assert_eq!(compare.get_frame(), frame + 1);
    assert!(
        before[1..]
            .iter()
            .zip(&pictures()[1..])
            .all(|(a, b)| a != b),
        "a result did not turn"
    );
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
