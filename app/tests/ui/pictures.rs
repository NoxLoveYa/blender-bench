//! The pictures a person judges the window by. They go to `BENCH_PICTURES`, else to the target folder.

use std::env;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use blender_bench::source::{Demo, Source as _};
use blender_bench::ui::{
    Answer, Benchmark, Compare, Details, Home, New, NewReview, NewVersion, Question, Ranking, Runs,
    Screen,
};
use nuk::testing::{self, resize};
use slint::{ComponentHandle as _, Model as _};

use crate::bench_on_disk::Bench;
use crate::support::{NOW, Opened, open, open_with};

pub fn save(opened: &Opened, name: &str) {
    opened.settle();
    save_now(name);
}

/// Without moving the clock, for a message that goes by itself.
fn save_now(name: &str) {
    let folder = env::var_os("BENCH_PICTURES").map_or_else(
        || PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("pictures"),
        PathBuf::from,
    );
    testing::shot(folder, name);
}

#[test]
fn home() {
    let opened = open(1280, 800);
    save(&opened, "home-dark");
    testing::wheel((500.0, 400.0), -2000.0);
    save(&opened, "home-end-dark");
    testing::wheel((500.0, 400.0), 2000.0);
    resize(900, 600);
    save(&opened, "home-900-dark");
    resize(1280, 800);
    testing::right_click((500.0, 330.0));
    save(&opened, "home-menu-dark");
    testing::press(slint::platform::Key::Escape);
    opened.settle();
    opened.app.quit(|_| ());
    save(&opened, "quit-dark");
    testing::press(slint::platform::Key::Escape);
    opened.settle();
    opened.app.ask_to_stop("5-crate".into());
    save(&opened, "stop-of-another-dark");
    testing::press(slint::platform::Key::Escape);
    opened.settle();
    opened.app.kit().set_theme(nuk::Theme::Light);
    save(&opened, "home-light");
    let empty = Demo::empty(NOW);
    drop(opened);
    let opened = open_with(Arc::new(empty), 1280, 800);
    save(&opened, "home-empty-dark");
}

#[test]
fn new() {
    let opened = open(1280, 800);
    opened.app.go(Screen::New);
    opened.settle();
    opened
        .window
        .global::<blender_bench::ui::New>()
        .invoke_version_toggled(0);
    opened
        .window
        .global::<blender_bench::ui::New>()
        .invoke_version_toggled(1);
    save(&opened, "new-dark");
    resize(900, 600);
    save(&opened, "new-900-dark");
    testing::wheel((400.0, 400.0), -2000.0);
    save(&opened, "new-900-end-dark");
    resize(1280, 800);
    opened.window.global::<NewVersion>().invoke_asked();
    save(&opened, "new-version-dark");
}

#[test]
fn compare() {
    let opened = open(1280, 800);
    opened.app.open("3-crate");
    save(&opened, "compare-dark");
    opened.app.kit().set_theme(nuk::Theme::Light);
    save(&opened, "compare-light");
    resize(900, 600);
    save(&opened, "compare-900-light");
    opened.app.kit().set_theme(nuk::Theme::Dark);
    save(&opened, "compare-900-dark");
    resize(1280, 800);
    opened.window.global::<Compare>().invoke_angle_picked(1);
    save(&opened, "compare-angle-dark");
    testing::click((450.0, 422.0));
    save(&opened, "compare-run-menu-dark");
    testing::press(slint::platform::Key::Escape);
    opened.settle();
    testing::click((890.0, 770.0));
    save(&opened, "compare-results-list-dark");
    testing::press(slint::platform::Key::Escape);
    opened.settle();
    opened.window.global::<Compare>().invoke_results_cleared();
    save(&opened, "compare-none-dark");
    opened.app.open("1-stool");
    save(&opened, "compare-no-reference-dark");
}

/// Models of both providers: who pays, what a GPT build leaves unknown, and one provider that halted.
#[test]
fn claude_and_gpt() {
    let opened = open(1280, 800);
    let window = &opened.window;
    let both_themes_and_small = |name: &str| {
        save(&opened, &format!("{name}-dark"));
        opened.app.kit().set_theme(nuk::Theme::Light);
        save(&opened, &format!("{name}-light"));
        opened.app.kit().set_theme(nuk::Theme::Dark);
    };
    opened.app.go(Screen::New);
    opened.settle();
    let new = window.global::<New>();
    new.invoke_version_toggled(0);
    new.invoke_version_toggled(4);
    new.invoke_version_toggled(5);
    new.invoke_reviewer_picked(6);
    both_themes_and_small("gpt-new");
    resize(900, 600);
    save(&opened, "gpt-new-900-dark");
    testing::wheel((400.0, 400.0), -2000.0);
    save(&opened, "gpt-new-900-end-dark");
    resize(1280, 800);
    testing::click((1000.0, 351.0));
    save(&opened, "gpt-reviewer-open-dark");
    testing::press(slint::platform::Key::Escape);
    opened.settle();

    window.global::<NewVersion>().invoke_asked();
    window.global::<NewVersion>().invoke_model_picked(6);
    opened.settle();
    testing::click((797.0, 379.0));
    both_themes_and_small("gpt-version");
    testing::press(slint::platform::Key::Escape);
    resize(900, 600);
    opened.settle();
    testing::click((607.0, 279.0));
    save(&opened, "gpt-version-900-dark");
    testing::press(slint::platform::Key::Escape);
    window.global::<NewVersion>().invoke_cancelled();
    resize(1280, 800);

    opened.app.open_at("13-crate", Screen::Ranking);
    save(&opened, "gpt-ranking-dark");
    resize(900, 600);
    save(&opened, "gpt-ranking-900-dark");
    resize(1280, 800);
    opened.app.go(Screen::Runs);
    save(&opened, "gpt-runs-dark");
    window.global::<Runs>().invoke_clicked(7);
    save(&opened, "gpt-details-dark");
    window.global::<Details>().invoke_closed();
    opened.app.open_at("14-stool", Screen::Runs);
    save(&opened, "gpt-halted-dark");
    resize(900, 600);
    save(&opened, "gpt-halted-900-dark");
    opened.app.go(Screen::Home);
    save(&opened, "gpt-home-900-dark");
    resize(1280, 800);
    save(&opened, "gpt-home-dark");
    opened.app.open_at("14-stool", Screen::Runs);
    resize(900, 600);
    opened.app.ask_to_stop("14-stool".into());
    window.global::<Question>().invoke_answered(Answer::Main);
    save(&opened, "gpt-stopped-900-dark");
    testing::wheel((400.0, 400.0), -2000.0);
    save(&opened, "gpt-stopped-900-end-dark");
}

/// One that an agent started, with the title of its case.
#[test]
fn of_an_agent() {
    let opened = open(1280, 800);
    opened.app.open("4-stool");
    save(&opened, "agent-compare-dark");
    testing::click((1236.0, 84.0));
    save(&opened, "agent-head-menu-dark");
    testing::press(slint::platform::Key::Escape);
    opened.settle();
    opened.app.open_at("5-crate", Screen::Runs);
    save(&opened, "agent-runs-dark");
    resize(900, 600);
    save(&opened, "agent-runs-900-dark");
}

#[test]
fn runs() {
    let opened = open(1280, 800);
    opened.app.open_at("3-crate", Screen::Runs);
    save(&opened, "runs-dark");
    opened.app.kit().set_theme(nuk::Theme::Light);
    save(&opened, "runs-light");
    opened.app.kit().set_theme(nuk::Theme::Dark);
    resize(900, 600);
    save(&opened, "runs-900-dark");
    testing::wheel((400.0, 400.0), -2000.0);
    save(&opened, "runs-900-end-dark");
    resize(1280, 800);
    opened.window.global::<Runs>().invoke_outside_asked(3);
    save(&opened, "run-details-dark");
}

/// Files that do not read, builds that were cut off, and a review that may not go on.
#[test]
fn what_went_wrong() {
    let opened = open_with(Arc::new(Demo::troubled(NOW)), 1280, 800);
    let window = &opened.window;
    let each_size_and_theme = |name: &str| {
        for (theme, of) in [(nuk::Theme::Dark, "dark"), (nuk::Theme::Light, "light")] {
            opened.app.kit().set_theme(theme);
            for (width, height) in [(1280, 800), (1100, 700), (900, 600)] {
                resize(width, height);
                save(&opened, &format!("{name}-{width}-{of}"));
            }
        }
        opened.app.kit().set_theme(nuk::Theme::Dark);
        resize(1280, 800);
        opened.settle();
    };
    let answer_no = || {
        window.global::<Question>().invoke_answered(Answer::Cancel);
        opened.settle();
    };
    each_size_and_theme("wrong-home");
    testing::right_click((500.0, 190.0));
    save(&opened, "wrong-home-menu-dark");
    testing::press(slint::platform::Key::Escape);
    opened.settle();
    opened.app.ask_to_stop("5-crate".into());
    save(&opened, "wrong-stop-dark");
    answer_no();
    testing::wheel((500.0, 400.0), -4000.0);
    each_size_and_theme("wrong-home-end");

    opened.app.open_at("15-stool", Screen::Runs);
    each_size_and_theme("cut-off-runs");
    let runs = window.global::<Runs>();
    runs.invoke_clicked(2);
    save(&opened, "cut-off-resumed-dark");
    window.global::<Details>().invoke_closed();
    opened.settle();
    runs.invoke_clicked(7);
    save(&opened, "left-out-details-dark");
    window.global::<Details>().invoke_closed();
    opened.settle();
    runs.invoke_clicked(6);
    save(&opened, "cut-off-details-dark");
    opened.app.kit().set_theme(nuk::Theme::Light);
    save(&opened, "cut-off-details-light");
    opened.app.kit().set_theme(nuk::Theme::Dark);
    window.global::<Details>().invoke_closed();
    opened.settle();
    testing::right_click((500.0, 590.0));
    save(&opened, "cut-off-menu-dark");
    testing::press(slint::platform::Key::Escape);
    opened.settle();
    runs.invoke_again_asked(6);
    save(&opened, "cut-off-ask-dark");
    opened.app.kit().set_theme(nuk::Theme::Light);
    save(&opened, "cut-off-ask-light");
    answer_no();
    runs.invoke_leave_asked(6);
    save(&opened, "leave-out-ask-light");
    opened.app.kit().set_theme(nuk::Theme::Dark);
    save(&opened, "leave-out-ask-dark");
    answer_no();
    runs.invoke_leave_asked(6);
    window.global::<Question>().invoke_answered(Answer::Main);
    each_size_and_theme("left-out-runs");
    opened.app.go(Screen::Compare);
    each_size_and_theme("cut-off-compare");

    opened.app.open_at("16-crate", Screen::Ranking);
    each_size_and_theme("spent-ranking");
    opened.app.go(Screen::Runs);
    save(&opened, "spent-runs-dark");
    opened.app.open_at("10-stool", Screen::Runs);
    each_size_and_theme("cut-off-blind");
    window.global::<Benchmark>().invoke_again_asked();
    save(&opened, "cut-off-blind-ask-dark");
    answer_no();
    window.global::<Benchmark>().invoke_leave_asked();
    save(&opened, "leave-out-blind-ask-dark");
    answer_no();

    // It goes away while it is open.
    drop(opened);
    let demo = Arc::new(Demo::new(NOW));
    let opened = open_with(demo.clone(), 1280, 800);
    opened.app.open_at("5-crate", Screen::Runs);
    opened.settle();
    demo.damage("5-crate");
    while opened.app.screen() != Screen::Home {
        testing::advance(200);
        opened.app.wait();
    }
    for _ in 0..5 {
        testing::render();
        testing::advance(100);
        opened.app.wait();
    }
    save_now("wrong-while-open-dark");
}

/// Versions with some, and with all, of their builds left out.
#[test]
fn what_was_left_out() {
    let opened = open_with(Arc::new(Demo::with_left_out(NOW)), 1280, 800);
    let each_size_and_theme = |name: &str| {
        for (theme, of) in [(nuk::Theme::Dark, "dark"), (nuk::Theme::Light, "light")] {
            opened.app.kit().set_theme(theme);
            for (width, height) in [(1280, 800), (1100, 700), (900, 600)] {
                resize(width, height);
                save(&opened, &format!("{name}-{width}-{of}"));
            }
        }
        opened.app.kit().set_theme(nuk::Theme::Dark);
        resize(1280, 800);
        opened.settle();
    };
    let rows = opened.window.global::<Home>().get_rows();
    let at = rows
        .iter()
        .position(|r| r.title == "Small model, new skills");
    testing::wheel((500.0, 400.0), 150.0 - 124.0 * at.unwrap() as f32);
    each_size_and_theme("left-out-home");
    for (id, name) in [
        ("6-crate", "review"),
        ("11-crate", "both"),
        ("2-crate", "all"),
    ] {
        opened.app.open_at(id, Screen::Ranking);
        each_size_and_theme(&format!("left-out-ranking-{name}"));
        opened.app.go(Screen::Compare);
        each_size_and_theme(&format!("left-out-compare-{name}"));
    }
    opened.app.open_at("11-crate", Screen::Rank);
    opened.settle();
    let rank = opened.window.global::<blender_bench::ui::Rank>();
    rank.invoke_view_picked(blender_bench::ui::RankView::Versions);
    opened.settle();
    testing::wheel((300.0, 600.0), -4000.0);
    each_size_and_theme("left-out-rank-versions");
}

#[test]
fn averages_without_a_review_and_settings() {
    let opened = open(1280, 800);
    opened.app.open_at("3-crate", Screen::Ranking);
    save(&opened, "averages-dark");
    resize(900, 600);
    save(&opened, "averages-900-dark");
    resize(1280, 800);
    opened.app.go(Screen::Settings);
    save(&opened, "settings-dark");
}

#[test]
fn a_ranking() {
    let opened = open(1280, 800);
    opened.app.open_at("6-crate", Screen::Ranking);
    save(&opened, "ranking-dark");
    let ranking = opened.window.global::<Ranking>();
    ranking.invoke_clicked(0);
    save(&opened, "ranking-details-dark");
    opened.window.global::<Details>().invoke_closed();
    opened.settle();
    opened.app.kit().set_theme(nuk::Theme::Light);
    save(&opened, "ranking-light");
    resize(900, 600);
    save(&opened, "ranking-900-light");
    opened.app.kit().set_theme(nuk::Theme::Dark);
    save(&opened, "ranking-900-dark");
    ranking.invoke_clicked(0);
    save(&opened, "ranking-details-900-dark");
    opened.window.global::<Details>().invoke_closed();
    resize(1280, 800);
    opened.settle();
    ranking.invoke_shared(40.0);
    testing::advance(600);
    save(&opened, "ranking-speed-dark");
    ranking.invoke_shared(75.0);
    ranking.invoke_review_picked(1);
    testing::advance(600);
    save(&opened, "ranking-own-dark");
    testing::click((230.0, 231.0));
    save(&opened, "ranking-reviews-menu-dark");
    testing::press(slint::platform::Key::Escape);
    opened.settle();
    opened.app.go(Screen::Compare);
    save(&opened, "compare-quality-dark");
    opened.app.go(Screen::Runs);
    save(&opened, "runs-quality-dark");
    opened.app.open_at("7-stool", Screen::Ranking);
    save(&opened, "ranking-tie-dark");
}

#[test]
fn a_review() {
    let opened = open(1280, 800);
    opened.app.open_at("8-crate", Screen::Ranking);
    save(&opened, "review-at-work-dark");
    opened.app.open_at("1-stool", Screen::Ranking);
    save(&opened, "review-none-dark");
    let new = opened.window.global::<NewReview>();
    new.invoke_asked();
    new.invoke_model_picked(2);
    save(&opened, "review-dialog-dark");
    drop(opened);

    let opened = open_with(Arc::new(Demo::halted(NOW)), 1280, 800);
    opened.app.open_at("8-crate", Screen::Ranking);
    save(&opened, "review-halted-dark");
    resize(900, 600);
    save(&opened, "review-halted-900-dark");
    opened.app.open_at("1-stool", Screen::Ranking);
    save(&opened, "review-none-900-dark");
    resize(1280, 800);
    opened.app.go(Screen::New);
    opened.settle();
    opened.window.global::<New>().invoke_reviewer_picked(10);
    save(&opened, "new-no-review-dark");
}

/// A build that was cut and could go on: what its menu, its details and the two questions say.
#[test]
fn a_build_that_was_cut() {
    let demo = Arc::new(Demo::new(NOW));
    let opened = open_with(demo.clone(), 1280, 800);
    let window = &opened.window;
    let question = window.global::<Question>();
    let details = window.global::<Details>();
    let answer_no = || {
        question.invoke_answered(Answer::Cancel);
        opened.settle();
    };
    // Stopped by another window, so that its cut builds are those of a blind one.
    demo.stop("10-stool").unwrap();
    opened.app.refresh();
    opened.settle();
    for (theme, of) in [(nuk::Theme::Dark, "dark"), (nuk::Theme::Light, "light")] {
        opened.app.kit().set_theme(theme);
        for (width, height) in [(1280, 800), (900, 600)] {
            resize(width, height);
            let save = |name: &str| save(&opened, &format!("cut-{name}-{width}-{of}"));
            opened.app.open_at("2-crate", Screen::Runs);
            opened.settle();
            testing::right_click((400.0, 398.0));
            save("menu");
            testing::press(slint::platform::Key::Escape);
            opened.settle();
            window.global::<Runs>().invoke_clicked(3);
            save("details");
            details.invoke_again_asked();
            save("ask-again");
            answer_no();
            opened.app.ask_to_leave_out("haiku-skills-3".into());
            save("ask-leave");
            answer_no();

            opened.app.open_at("10-stool", Screen::Runs);
            save("blind");
            opened.app.ask_to_build_again("opus-skills-2".into());
            save("blind-ask-again");
            answer_no();
            opened.app.ask_to_leave_out("opus-skills-2".into());
            save("blind-ask-leave");
            answer_no();
        }
    }
}

/// The bins of the list, the question, a row that is being removed, and one that was stopped after a few builds.
#[test]
fn removal() {
    let bench = Bench::new("pictures-removal");
    bench.add("running", "Do the skills help?", "", 100, true);
    bench.add("stopped", "Stopped after a few builds", "", 200, false);
    bench.write_outcome(
        "stopped",
        "opus-1",
        r#"{"state":"built","started":1,"seconds":600}"#,
    );
    bench.write_outcome(
        "stopped",
        "opus-2",
        r#"{"state":"waiting","started":1,"reason":"Stopped"}"#,
    );
    bench.add("fresh", "Never begun", "blender-agent", 300, false);
    bench.add("damaged", "Damaged", "", 400, false);
    fs::write(bench.root.join("experiments/damaged/experiment.json"), "{").unwrap();

    let opened = open_with(bench.clone(), 900, 600);
    save(&opened, "remove-list-900-dark");
    opened.app.kit().set_theme(nuk::Theme::Light);
    save(&opened, "remove-list-900-light");
    opened.app.kit().set_theme(nuk::Theme::Dark);
    opened.settle();

    let home = opened.window.global::<Home>();
    let row = |id: &str| home.get_rows().iter().position(|r| r.id == id).unwrap();
    assert!(!home.get_rows().row_data(row("running")).unwrap().removable);
    // Its bin is there but locked, and a click on it does not open the row either.
    testing::click((802.0, 194.0));
    testing::advance(1000);
    save(&opened, "remove-locked-900-dark");
    assert!(!opened.window.global::<Question>().get_open());
    assert_eq!(opened.app.screen(), Screen::Home);
    home.invoke_remove_asked(row("stopped") as i32);
    save(&opened, "remove-question-900-dark");
    let held = bench.removal.lock().unwrap();
    opened
        .window
        .global::<Question>()
        .invoke_answered(Answer::Far);
    // Not `settle`, which waits for the removal.
    testing::settle();
    save_now("remove-row-900-dark");
    assert!(home.get_rows().row_data(row("stopped")).unwrap().removing);
    drop(held);
    opened.settle();
    assert!(home.get_rows().iter().all(|r| r.id != "stopped"));
    save(&opened, "remove-after-900-dark");
}
