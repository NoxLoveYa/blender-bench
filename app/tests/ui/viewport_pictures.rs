//! The live page and Compare with models in 3D, of real benchmarks: `BLENDER_BENCH_ROOT` names a copy of a store. Each
//! benchmark in it that is blind and not over is shown as if it ran, and a `so-far.glb` in the folder of a run as the
//! model that its build has written so far.

use std::sync::Arc;

use bench::State;
use blender_bench::source::Source as _;
use blender_bench::ui::{Compare, Live, LiveAgent, Screen, Viewports};
use nuk::testing::{self, resize};
use slint::{ComponentHandle as _, Model as _};

use crate::bench_on_disk::{Bench, a_second_later};
use crate::rank_pictures::{engine, save_drawn};
use crate::support::{Opened, open_with};

const SIZES: [(u32, u32); 3] = [(900, 600), (1280, 800), (1920, 1080)];

fn store() -> Arc<Bench> {
    let root = std::env::var_os("BLENDER_BENCH_ROOT").expect("it names a copy of a store");
    Arc::new(Bench::at(root.into()))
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
        if !experiment.hides_names() {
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
            for (width, height) in SIZES {
                resize(width, height);
                save_drawn(&opened, &format!("{id}-large-{what}-{width}-dark"));
            }
            live.invoke_opened(-1);
            resize(1280, 800);
        }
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
