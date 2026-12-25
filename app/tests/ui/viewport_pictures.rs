//! The live page, Compare and the ranking with models in 3D, of real benchmarks: `BLENDER_BENCH_ROOT` names a copy of a store. Each
//! benchmark in it that is blind and not over is shown as if it ran, and a `so-far.glb` in the folder of a run as the
//! model that its build has written so far.

use std::sync::Arc;

use bench::State;
use blender_bench::source::Source as _;
use blender_bench::ui::{Compare, Live, LiveAgent, Rank, RankView, Screen, Viewports};
use nuk::testing::{self, resize};
use slint::platform::Key;
use slint::{ComponentHandle as _, Model as _};

use crate::bench_on_disk::{Bench, a_second_later};
use crate::rank_pictures::{engine, save_drawn};
use crate::support::{Opened, open_with};

// The smallest window, and at 1240 the tightest one in which Compare has its two rows side by side.
const SIZES: [(u32, u32); 4] = [(900, 600), (1240, 800), (1280, 800), (1920, 1080)];
/// Of a large model also a maximised window on a wide screen.
const WIDEST: (u32, u32) = (2560, 1400);

fn store() -> Arc<Bench> {
    let root = std::env::var_os("BLENDER_BENCH_ROOT").expect("it names a copy of a store");
    Arc::new(Bench::at(root.into()))
}

/// Turns the models of the first two viewports, each its own way.
fn turn_two(opened: &Opened) {
    let viewports = opened.window.global::<Viewports>();
    for (slot, dx, dy) in [(0, 150.0, -30.0), (1, -260.0, 60.0)] {
        viewports.invoke_grabbed(slot);
        viewports.invoke_dragged(slot, dx, dy, false);
    }
}

fn each_size_and_theme(opened: &Opened, name: &str) {
    for (theme, of) in [(nuk::Theme::Dark, "dark"), (nuk::Theme::Light, "light")] {
        opened.app.kit().set_theme(theme);
        for (width, height) in SIZES {
            resize(width, height);
            save_drawn(opened, &format!("{name}-{width}-{of}"));
        }
    }
    opened.app.kit().set_theme(nuk::Theme::Dark);
    resize(1280, 800);
    opened.settle();
}

#[test]
#[ignore = "it needs a graphics card"]
fn the_live_page_in_3d() {
    let bench = store();
    for id in bench.ids().unwrap() {
        let experiment = bench.experiment(&id).unwrap();
        let is_done = |r: &bench::Run| r.outcome.state == State::Done;
        if !experiment.hides_names() || experiment.runs.iter().all(is_done) {
            continue;
        }
        bench.set_running(&id, true);
        // What the photographer saw stands for what the agent rendered.
        for run in &experiment.runs {
            if let Ok(model) = std::fs::read(run.dir.join("so-far.glb")) {
                bench.so_far.lock().unwrap().insert(run.id.clone(), model);
            }
            let render = bench.picture(&run.dir.join("shots/three-quarter.png"), 1024);
            if let Ok(render) = render.map(|r| image::imageops::thumbnail(&r, 1024, 1024)) {
                bench.renders.lock().unwrap().insert(run.id.clone(), render);
            }
        }
        let opened = open_with(bench.clone(), 1280, 800);
        opened.app.draw_models_with(engine);
        opened.app.open_at(&id, Screen::Runs);
        a_second_later(&opened);
        testing::advance(1000);
        each_size_and_theme(&opened, &id);
        let live = opened.window.global::<Live>();
        let agents: Vec<_> = live.get_agents().iter().collect();
        let is_building = |a: &LiveAgent| !a.time.is_empty();
        let views = opened.window.global::<Viewports>().get_all();
        let has_model = |a: &LiveAgent| {
            let view = usize::try_from(a.slot)
                .ok()
                .and_then(|slot| views.row_data(slot));
            view.is_some_and(|v| v.picture.size().width > 0)
        };
        for (what, at) in [
            ("model", agents.iter().position(has_model)),
            ("render", agents.iter().position(is_building)),
        ] {
            let Some(at) = at else { continue };
            live.invoke_opened(at as i32);
            for (width, height) in SIZES.into_iter().chain([WIDEST]) {
                resize(width, height);
                save_drawn(&opened, &format!("{id}-large-{what}-{width}-dark"));
            }
            live.invoke_opened(-1);
            resize(1280, 800);
        }
        // Opened by a click, as a person does it: the tiles that go must not say how large it is.
        resize(WIDEST.0, WIDEST.1);
        save_drawn(&opened, &format!("{id}-tiles-{}-dark", WIDEST.0));
        testing::click((600.0, 500.0));
        save_drawn(&opened, &format!("{id}-clicked-{}-dark", WIDEST.0));
        testing::press(Key::Escape);
        turn_two(&opened);
        resize(1920, 1080);
        save_drawn(&opened, &format!("{id}-two-angles-1920-dark"));
        resize(1280, 800);
        testing::wheel((600.0, 400.0), -3000.0);
        save_drawn(&opened, &format!("{id}-end-1280-dark"));
    }
}

#[test]
#[ignore = "it needs a graphics card"]
fn compare_in_3d() {
    let bench = store();
    for id in bench.ids().unwrap() {
        let experiment = bench.experiment(&id).unwrap();
        let is_done = |r: &bench::Run| r.outcome.state == State::Done;
        if experiment.hides_names() || !experiment.runs.iter().all(is_done) {
            continue;
        }
        let opened = open_with(bench.clone(), 1280, 800);
        opened.app.draw_models_with(engine);
        opened.app.open_at(&id, Screen::Compare);
        opened.settle();
        each_size_and_theme(&opened, &format!("{id}-some"));
        turn_two(&opened);
        each_size_and_theme(&opened, &format!("{id}-two-angles"));
        let viewports = opened.window.global::<Viewports>();
        viewports.invoke_together_toggled();
        viewports.invoke_zoomed(0, 1.6, 100.0, 100.0);
        each_size_and_theme(&opened, &format!("{id}-together"));
        viewports.invoke_together_toggled();
        let compare = opened.window.global::<Compare>();
        let picks = compare.get_results();
        for i in 0..picks.row_count() {
            if !picks.row_data(i).unwrap().checked {
                compare.invoke_result_toggled(i as i32);
            }
        }
        each_size_and_theme(&opened, &id);
        compare.invoke_angle_picked(1);
        save_drawn(&opened, &format!("{id}-angle-1280-dark"));
        compare.invoke_angle_picked(0);
        compare.set_reference_aside(false);
        save_drawn(&opened, &format!("{id}-no-reference-1280-dark"));
        testing::wheel((400.0, 400.0), -3000.0);
        save_drawn(&opened, &format!("{id}-end-1280-dark"));
    }
}

#[test]
#[ignore = "it needs a graphics card"]
fn several_of_a_ranking_in_3d() {
    let bench = store();
    for id in bench.ids().unwrap() {
        let experiment = bench.experiment(&id).unwrap();
        let is_done = |r: &bench::Run| r.outcome.state == State::Done;
        if !experiment.hides_names() || !experiment.runs.iter().all(is_done) {
            continue;
        }
        let opened = open_with(bench.clone(), 1280, 800);
        opened.app.draw_models_with(engine);
        opened.app.open_at(&id, Screen::Rank);
        opened.settle();
        let rank = opened.window.global::<Rank>();
        for (view, name) in [(RankView::Two, "two"), (RankView::Overview, "overview")] {
            rank.invoke_view_picked(view);
            opened.settle();
            turn_two(&opened);
            each_size_and_theme(&opened, &format!("{id}-{name}"));
        }
    }
}
