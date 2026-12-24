//! The pictures a person judges the window by. They go to `BENCH_PICTURES`, else to the target folder.

use std::env;
use std::path::PathBuf;
use std::sync::Arc;

use blender_bench::source::Demo;
use blender_bench::ui::{Compare, NewVersion, Runs, Screen};
use nuk::testing::{self, resize};
use slint::ComponentHandle as _;

use crate::support::{NOW, Opened, open, open_with};

fn save(opened: &Opened, name: &str) {
    opened.settle();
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
    opened.window.global::<Compare>().invoke_turned(12);
    save(&opened, "compare-turned-dark");
    testing::click((1190.0, 579.0));
    save(&opened, "compare-run-menu-dark");
    testing::press(slint::platform::Key::Escape);
    opened.settle();
    testing::click((300.0, 764.0));
    save(&opened, "compare-results-list-dark");
    testing::press(slint::platform::Key::Escape);
    opened.settle();
    opened.window.global::<Compare>().invoke_results_cleared();
    save(&opened, "compare-none-dark");
    opened.app.open("1-stool");
    save(&opened, "compare-no-reference-dark");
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

#[test]
fn averages_and_settings() {
    let opened = open(1280, 800);
    opened.app.open_at("3-crate", Screen::Averages);
    save(&opened, "averages-dark");
    resize(900, 600);
    save(&opened, "averages-900-dark");
    resize(1280, 800);
    opened.app.go(Screen::Settings);
    save(&opened, "settings-dark");
}
