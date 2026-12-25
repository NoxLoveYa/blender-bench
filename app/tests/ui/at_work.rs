//! The page of a blind benchmark while it runs: what it keeps hidden, when it looks, and its pictures.

use std::fmt::Write as _;
use std::sync::Arc;

use blender_bench::source::Demo;
use blender_bench::ui::{Benchmark, Live, Screen};
use nuk::testing::{self, resize};
use slint::{ComponentHandle as _, Model as _};

use crate::bench_on_disk::{Bench, a_second_later};
use crate::pictures::save;
use crate::support::{NOW, Opened, open_with};

/// Everything the page is given to show or to say.
fn told(opened: &Opened) -> String {
    let live = opened.window.global::<Live>();
    let mut all = format!(
        "{}\n{}\n{}\n{}\n{}\n{}",
        opened.window.global::<Benchmark>().get_sub(),
        live.get_pause(),
        live.get_pause_text(),
        live.get_finished(),
        live.get_building(),
        live.get_note()
    );
    for build in live.get_builds().iter() {
        write!(all, "\n{build:?}").unwrap();
    }
    for version in live.get_versions().iter() {
        write!(all, "\n{version:?}").unwrap();
        for cell in version.builds.iter() {
            write!(all, "\n{cell:?}").unwrap();
        }
    }
    all
}

/// It names versions, so no number, file or word of a result may stand beside them.
#[test]
fn the_page_of_a_blind_one_that_runs_tells_nothing_of_a_result() {
    let bench = Bench::new("at-work-blind");
    bench.add_blind("a");
    let checks = r#"{"triangles":4321,"objects":7,"materials":3,"textures":2,"non_manifold_edges":0,"size":[1.25,1.5,1.75]}"#;
    let ended = |state: &str| {
        format!(
            r#"{{"state":"{state}","reason":"No crate_final.blend","seconds":754,"model_seconds":611,"cost_usd":2.37,"turns":88,"checks":{checks}}}"#
        )
    };
    let building = format!(r#"{{"state":"building","started":{}}}"#, NOW - 95);
    let opened = open_with(bench.clone(), 1280, 800);
    bench.set_running("a", true);
    for (first, second) in [
        (ended("done"), building.clone()),
        (ended("failed"), building),
        (ended("built"), ended("photographing")),
        (ended("done"), ended("failed")),
    ] {
        bench.write_outcome("a", "opus-1", &first);
        bench.write_outcome("a", "opus-2", &second);
        for screen in [Screen::Runs, Screen::Compare, Screen::Ranking] {
            opened.app.open_at("a", screen);
            a_second_later(&opened);
            let told = told(&opened);
            assert!(told.contains("Opus"), "{told}");
            for hidden in [
                "crate_final",
                "12 min",
                "754",
                "10 min",
                "611",
                "$",
                "2.37",
                "88",
                "4321",
                "4,321",
                "triangles",
                "1.25",
                "opus-1",
                "opus-2",
                "runs",
            ] {
                assert!(!told.contains(hidden), "{screen:?}: {hidden} in {told}");
            }
        }
    }
    // Nothing of it stays behind when it stops.
    bench.set_running("a", false);
    a_second_later(&opened);
    assert!(!told(&opened).contains("Opus"));
}

#[test]
fn the_agents_are_looked_at_only_while_a_page_shows_them() {
    let bench = Bench::new("at-work-looks");
    bench.add_blind("a");
    bench.write_outcome("a", "opus-2", r#"{"state":"building","started":1}"#);
    bench.set_running("a", true);
    let opened = open_with(bench.clone(), 1280, 800);
    let looks = || {
        opened.settle();
        bench.looked.lock().unwrap().clear();
        a_second_later(&opened);
        a_second_later(&opened);
        bench.looked.lock().unwrap().len()
    };
    assert_eq!(looks(), 0);
    opened.app.open_at("a", Screen::Runs);
    assert!(looks() >= 2);
    opened.app.go(Screen::Home);
    assert_eq!(looks(), 0);
    opened.app.go(Screen::Settings);
    assert_eq!(looks(), 0);
    opened.app.open_at("a", Screen::Compare);
    assert!(looks() >= 2);
    bench.set_running("a", false);
    a_second_later(&opened);
    assert_eq!(looks(), 0);
}

fn at_work(id: &str, width: u32, height: u32) -> Opened {
    let opened = open_with(Arc::new(Demo::blind_at_work(NOW)), width, height);
    opened.app.open_at(id, Screen::Runs);
    opened.settle();
    opened
}

#[test]
fn pictures_of_the_usual_case() {
    let opened = at_work("usual", 1280, 800);
    save(&opened, "live-usual-dark");
    opened.app.kit().set_theme(nuk::Theme::Light);
    save(&opened, "live-usual-light");
    resize(900, 600);
    save(&opened, "live-usual-900-light");
    opened.app.kit().set_theme(nuk::Theme::Dark);
    save(&opened, "live-usual-900-dark");
    testing::wheel((400.0, 400.0), -3000.0);
    save(&opened, "live-usual-900-end-dark");
    resize(1920, 1080);
    save(&opened, "live-usual-1920-dark");
}

#[test]
fn pictures_of_eight_at_once() {
    let opened = at_work("many", 1280, 800);
    save(&opened, "live-many-dark");
    testing::wheel((500.0, 500.0), -3000.0);
    save(&opened, "live-many-end-dark");
    resize(900, 600);
    save(&opened, "live-many-900-dark");
    testing::wheel((400.0, 400.0), -3000.0);
    save(&opened, "live-many-900-end-dark");
    resize(1920, 1080);
    opened.app.kit().set_theme(nuk::Theme::Light);
    save(&opened, "live-many-1920-light");
}

#[test]
fn pictures_of_the_other_stages() {
    for id in ["first", "hundreds", "pictures", "review"] {
        let opened = at_work(id, 1280, 800);
        save(&opened, &format!("live-{id}-dark"));
        opened.app.kit().set_theme(nuk::Theme::Light);
        save(&opened, &format!("live-{id}-light"));
        if id == "review" {
            resize(900, 600);
            save(&opened, "live-review-900-light");
        }
    }
    // One with names: the line of a build that is at work says what it does.
    let opened = crate::support::open(1280, 800);
    opened.app.open_at("5-crate", Screen::Runs);
    save(&opened, "live-runs-with-names-dark");
}
