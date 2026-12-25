//! The page of a blind benchmark while it runs: what it keeps hidden, when it looks, and its pictures.

use std::sync::Arc;

use blender_bench::source::Demo;
use blender_bench::ui::{Benchmark, Live, LiveAgent, Screen, Viewports};
use image::{Rgba, RgbaImage};
use nuk::testing::{self, resize};
use slint::platform::Key;
use slint::{ComponentHandle as _, Model as _};

use crate::bench_on_disk::{Bench, a_second_later};
use crate::pictures::save;
use crate::support::{NOW, Opened, Stand, open_with};

fn agents(opened: &Opened) -> Vec<LiveAgent> {
    let live = opened.window.global::<Live>();
    live.get_agents().iter().collect()
}

/// Everything the page is given to show or to say.
fn told(opened: &Opened) -> String {
    let window = &opened.window;
    let (benchmark, live) = (window.global::<Benchmark>(), window.global::<Live>());
    let page = [
        benchmark.get_title(),
        benchmark.get_sub(),
        live.get_pause(),
        live.get_pause_text(),
        live.get_finished(),
        live.get_left(),
        live.get_note(),
    ];
    let agents = agents(opened).into_iter();
    let agents =
        agents.flat_map(|a| [a.name, a.number, a.empty, a.now, a.silence, a.time, a.limit]);
    let all: Vec<_> = page.into_iter().chain(agents).collect();
    all.join("\n")
}

/// It shows what the agents make, so nothing on it may tell whose it is, nor anything of a result.
#[test]
fn the_page_of_a_blind_one_that_runs_names_no_version() {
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
    let stand = Stand::under(&opened);
    bench.write_model("a", "opus-1");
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
            stand.draw();
            opened.settle();
            // A failed build and a finished one say the same.
            for agent in agents(&opened).iter().filter(|a| a.slot >= 0) {
                assert_eq!(
                    [&agent.now, &agent.silence, &agent.time, &agent.limit],
                    [""; 4]
                );
            }
            let told = told(&opened).to_lowercase();
            assert!(!opened.window.get_name().contains("Opus"));
            for hidden in [
                "opus",
                "claude",
                "high",
                "skill",
                "build 1",
                "build 2",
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
                "runs",
            ] {
                assert!(!told.contains(hidden), "{screen:?}: {hidden} in {told}");
            }
        }
    }
}

#[test]
fn a_build_never_shows_the_render_of_the_one_before() {
    let bench = Bench::new("at-work-renders");
    bench.add_blind("a");
    let render = |run: &str, colour: [u8; 4]| {
        let picture = RgbaImage::from_pixel(40, 30, Rgba(colour));
        bench.renders.lock().unwrap().insert(run.into(), picture);
    };
    // The build at work, or the other one.
    let shown = |opened: &Opened, at_work: bool| {
        let agents = agents(opened);
        assert_eq!(agents.len(), 2);
        let is_it = |a: &LiveAgent| a.time.is_empty() != at_work;
        let agent = agents.into_iter().find(is_it).unwrap();
        let layers = [agent.first, agent.second];
        let [before, latest] = if agent.turned {
            layers
        } else {
            let [latest, before] = layers;
            [before, latest]
        };
        [latest, before].map(|image| {
            let pixels = image.to_rgba8()?;
            pixels.as_slice().first().map(|p| [p.r, p.g, p.b, p.a])
        })
    };
    let (red, green, blue) = ([200, 0, 0, 255], [0, 200, 0, 255], [0, 0, 200, 255]);
    bench.write_outcome("a", "opus-1", r#"{"state":"building","started":1}"#);
    bench.write_outcome("a", "opus-2", r#"{"state":"waiting"}"#);
    bench.set_running("a", true);
    let opened = open_with(bench.clone(), 1280, 800);
    opened.app.open_at("a", Screen::Runs);
    a_second_later(&opened);
    assert_eq!(shown(&opened, true), [None, None]);
    render("opus-1", red);
    a_second_later(&opened);
    assert_eq!(shown(&opened, true), [Some(red), None]);
    render("opus-1", green);
    a_second_later(&opened);
    assert_eq!(shown(&opened, true), [Some(green), Some(red)]);

    bench.write_outcome(
        "a",
        "opus-1",
        r#"{"state":"done","started":1,"seconds":60}"#,
    );
    bench.write_outcome("a", "opus-2", r#"{"state":"building","started":2}"#);
    render("opus-1", red);
    a_second_later(&opened);
    a_second_later(&opened);
    assert_eq!(shown(&opened, true), [None, None]);
    // It has no model: what it rendered last stays in its place.
    assert_eq!(shown(&opened, false), [Some(green), Some(red)]);
    render("opus-2", blue);
    a_second_later(&opened);
    assert_eq!(shown(&opened, true), [Some(blue), None]);

    // Nothing of it stays behind when it stops.
    bench.set_running("a", false);
    a_second_later(&opened);
    assert!(agents(&opened).is_empty());
}

/// Its files may be half written before that. And once nobody looks, nothing holds them.
#[test]
fn a_model_is_read_only_after_its_build_is_over() {
    let bench = Bench::new("at-work-models");
    bench.add_blind("a");
    let models = ["opus-1", "opus-2"].map(|run| bench.write_model("a", run));
    let building = r#"{"state":"building","started":1}"#;
    bench.write_outcome("a", "opus-1", building);
    bench.write_outcome("a", "opus-2", r#"{"state":"waiting"}"#);
    bench.set_running("a", true);
    let opened = open_with(bench.clone(), 1280, 800);
    let stand = Stand::under(&opened);
    let live = opened.window.global::<Live>();
    let drawn = || {
        let views = stand.views.lock().unwrap();
        views.iter().map(|v| v.model.clone()).collect::<Vec<_>>()
    };
    let numbers = || {
        agents(&opened)
            .into_iter()
            .map(|a| a.number)
            .collect::<Vec<_>>()
    };
    opened.app.open_at("a", Screen::Compare);
    a_second_later(&opened);
    let places = numbers();
    // Nothing of them shows large either, before it is over.
    testing::press("1");
    testing::press("2");
    a_second_later(&opened);
    assert!(live.get_large() >= 0);
    assert!(bench.models.lock().unwrap().is_empty() && drawn().is_empty());
    testing::press(Key::Escape);
    opened.settle();
    assert_eq!(
        (live.get_large(), opened.app.screen()),
        (-1, Screen::Compare)
    );

    bench.write_outcome("a", "opus-1", r#"{"state":"built","started":1}"#);
    bench.write_outcome("a", "opus-2", building);
    a_second_later(&opened);
    assert_eq!(drawn(), models[..1]);
    assert_eq!(bench.models.lock().unwrap().len(), 1);
    stand.draw();
    opened.settle();
    let viewports = opened.window.global::<Viewports>();
    assert!(
        viewports
            .get_all()
            .row_data(0)
            .unwrap()
            .picture
            .size()
            .width
            > 0
    );
    assert_eq!(numbers(), places);

    // It stops, and the page goes.
    bench.set_running("a", false);
    a_second_later(&opened);
    assert!(drawn().is_empty());
    assert_eq!(*stand.forgotten.lock().unwrap(), models[..1]);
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
fn pictures_of_one_two_and_four_agents() {
    for id in ["one", "usual", "four"] {
        let opened = at_work(id, 1280, 800);
        save(&opened, &format!("live-{id}-dark"));
        opened.app.kit().set_theme(nuk::Theme::Light);
        save(&opened, &format!("live-{id}-light"));
        resize(900, 600);
        save(&opened, &format!("live-{id}-900-light"));
        testing::wheel((400.0, 400.0), -3000.0);
        save(&opened, &format!("live-{id}-900-end-light"));
        resize(1920, 1080);
        opened.app.kit().set_theme(nuk::Theme::Dark);
        save(&opened, &format!("live-{id}-1920-dark"));
    }
}

#[test]
fn pictures_of_eight_agents() {
    let opened = at_work("many", 1280, 800);
    save(&opened, "live-many-dark");
    resize(900, 600);
    save(&opened, "live-many-900-dark");
    resize(1920, 1080);
    opened.app.kit().set_theme(nuk::Theme::Light);
    save(&opened, "live-many-1920-light");
}

#[test]
fn pictures_of_the_other_stages() {
    for id in ["first", "pictures", "review"] {
        let opened = at_work(id, 1280, 800);
        save(&opened, &format!("live-{id}-dark"));
        opened.app.kit().set_theme(nuk::Theme::Light);
        save(&opened, &format!("live-{id}-light"));
        resize(900, 600);
        save(&opened, &format!("live-{id}-900-light"));
    }
    // One with names: a build that is at work says what it does and has its latest render.
    let opened = crate::support::open(1280, 800);
    opened.app.open_at("5-crate", Screen::Runs);
    save(&opened, "live-runs-with-names-dark");
}
