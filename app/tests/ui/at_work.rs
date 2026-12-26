//! The page of a blind benchmark while it runs: what it keeps hidden, when it looks, and its pictures.

use std::fs;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bench::{Activity, Step};
use blender_bench::source::Demo;
use blender_bench::ui::{
    Answer, Benchmark, Live, LiveAgent, Question, Rank, RankView, Screen, Viewports,
};
use image::{Rgba, RgbaImage};
use nuk::testing::{self, resize};
use slint::platform::Key;
use slint::{ComponentHandle as _, Model as _};

use crate::bench_on_disk::{Bench, a_second_later};
use crate::pictures::save;
use crate::support::{NOW, Opened, Stand, open_with, until};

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

/// 0.1.0 built the versions in the order they were chosen, so the build at work would tell its version.
#[test]
fn a_blind_one_made_by_0_1_0_tells_only_counts_while_it_runs() {
    let bench = Bench::new("at-work-unmixed");
    bench.add_blind("a");
    let file = bench.root.join("experiments/a/experiment.json");
    let new = fs::read_to_string(&file).unwrap();
    fs::write(&file, new.replace(r#""mixed":true,"#, "")).unwrap();
    bench.write_outcome("a", "opus-1", r#"{"state":"building","started":1}"#);
    bench.write_outcome("a", "opus-2", r#"{"state":"waiting"}"#);
    let picture = RgbaImage::from_pixel(40, 30, Rgba([200, 0, 0, 255]));
    bench
        .renders
        .lock()
        .unwrap()
        .insert("opus-1".into(), picture);
    bench.set_running("a", true);
    let opened = open_with(bench.clone(), 1280, 800);
    for screen in [Screen::Runs, Screen::Compare, Screen::Ranking, Screen::Rank] {
        opened.app.open_at("a", screen);
        a_second_later(&opened);
        a_second_later(&opened);
        assert!(agents(&opened).is_empty(), "{screen:?}");
        let live = opened.window.global::<Live>();
        assert_eq!(live.get_pause(), "The builds are at work");
        assert_eq!(live.get_finished(), "0 of 2 builds finished");
        assert_eq!(live.get_left(), "1 building, 1 waiting");
    }
    assert!(bench.looked.lock().unwrap().is_empty());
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

/// A GLB of one triangle of this size, as a build writes its model.
fn glb(size: u8) -> Vec<u8> {
    let corners: [f32; 9] = [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0];
    let corners = corners
        .map(|c| (c * f32::from(size)).to_le_bytes())
        .concat();
    let mut json = format!(
        r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"byteLength":36}}],"bufferViews":[{{"buffer":0,"byteLength":36}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[{size},{size},0]}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}}}}]}}],"nodes":[{{"mesh":0}}],"scenes":[{{"nodes":[0]}}],"scene":0}}"#
    );
    json.extend(std::iter::repeat_n(' ', (4 - json.len() % 4) % 4));
    let chunk =
        |kind: &[u8], data: &[u8]| [&(data.len() as u32).to_le_bytes()[..], kind, data].concat();
    let chunks = [chunk(b"JSON", json.as_bytes()), chunk(b"BIN\0", &corners)].concat();
    let length = (12 + chunks.len() as u32).to_le_bytes();
    [b"glTF\x02\0\0\0", &length[..], &chunks].concat()
}

/// From the render to the model so far, to each newer one, and to the final model; also of a build that was cut and
/// goes on. And no copy stays behind.
#[test]
fn a_build_at_work_shows_the_model_it_has_written_so_far() {
    let bench = Bench::new("at-work-so-far");
    bench.add_blind("a");
    let building = |start: u8| format!(r#"{{"state":"building","started":{start}}}"#);
    let waiting = r#"{"state":"waiting"}"#;
    bench.write_outcome("a", "opus-1", &building(1));
    bench.write_outcome("a", "opus-2", waiting);
    bench.set_running("a", true);
    let opened = open_with(bench.clone(), 1280, 800);
    let stand = Stand::under(&opened);
    let write = |run: &str, bytes: Vec<u8>| {
        bench.so_far.lock().unwrap().insert(run.into(), bytes);
        a_second_later(&opened);
    };
    // A build keeps its start when it is over.
    let end = |run: &str, start: u8, bytes: Vec<u8>| {
        let model = bench.write_model("a", run);
        std::fs::write(&model, bytes).unwrap();
        let built = format!(r#"{{"state":"built","started":{start}}}"#);
        bench.write_outcome("a", run, &built);
        a_second_later(&opened);
        model
    };
    let views = || {
        let views = stand.views.lock().unwrap();
        views.iter().map(|v| v.model.clone()).collect::<Vec<_>>()
    };
    let view = || {
        let views = views();
        assert_eq!(views.len(), 1, "{views:?}");
        views[0].clone()
    };
    let copies = || {
        let folders = std::fs::read_dir(bench.root.join("copies")).unwrap();
        let files = folders.flatten().filter(|f| f.path().is_dir());
        files
            .map(|f| std::fs::read_dir(f.path()).unwrap().count())
            .sum::<usize>()
    };
    // The tile of the build at work, and whether its viewport has a picture.
    let tile = || {
        let agent = agents(&opened).into_iter().find(|a| !a.time.is_empty());
        let agent = agent.expect("a build at work");
        let viewports = opened.window.global::<Viewports>();
        let drawn = usize::try_from(agent.slot).is_ok_and(|slot| {
            let view = viewports.get_all().row_data(slot);
            view.is_some_and(|v| v.picture.size().width > 0)
        });
        (agent.so_far.to_string(), drawn)
    };
    let draw = || {
        stand.draw();
        opened.settle();
    };

    opened.app.open_at("a", Screen::Compare);
    bench.renders.lock().unwrap().insert(
        "opus-1".into(),
        RgbaImage::from_pixel(40, 30, Rgba([200, 0, 0, 255])),
    );
    a_second_later(&opened);
    assert_eq!((tile(), views()), ((String::new(), false), Vec::new()));

    write("opus-1", glb(1));
    let first = view();
    assert!(first.starts_with(bench.root.join("copies")) && first.is_file());
    draw();
    assert_eq!(tile(), ("So far".into(), true));
    // Nothing of it was read from the folder of the run.
    assert!(bench.models.lock().unwrap().is_empty());

    // Half of the next one: the last good one stays.
    let half = glb(2)[..100].to_vec();
    write("opus-1", half);
    assert_eq!((view(), copies()), (first.clone(), 1));

    write("opus-1", glb(2));
    let second = view();
    assert_ne!(second, first);
    // The one on screen stays until the new one is drawn.
    assert_eq!((tile().1, copies()), (true, 2));
    // It turns into the new one, and also until that is ready it is drawn, as when the camera moves.
    let is_update = || stand.views.lock().unwrap()[0].update.is_some();
    stand.draw_older(&first);
    opened.settle();
    assert_eq!((is_update(), copies()), (true, 2));
    draw();
    assert_eq!(copies(), 1);

    // One that the viewer cannot show: the last good one is back.
    write("opus-1", glb(3));
    let broken = view();
    stand.draw_older(&second);
    opened.settle();
    stand.fail(broken);
    opened.settle();
    assert_eq!((view(), tile()), (second.clone(), ("So far".into(), true)));

    // It is cut, waits, and goes on in its session.
    bench.write_outcome("a", "opus-1", waiting);
    a_second_later(&opened);
    a_second_later(&opened);
    assert!(views().is_empty());
    bench.write_outcome("a", "opus-1", &building(2));
    a_second_later(&opened);
    a_second_later(&opened);
    write("opus-1", glb(4));
    draw();
    assert_eq!(tile(), ("So far".into(), true));

    // Its final model is another one: it takes over, and the one before shows until then. The other one is at work,
    // so the page goes on looking.
    bench.write_outcome("a", "opus-2", &building(3));
    a_second_later(&opened);
    let model = end("opus-1", 2, glb(5));
    assert_eq!(view(), model);
    let shown = opened.window.global::<Viewports>().get_all();
    assert!(shown.row_data(0).unwrap().picture.size().width > 0);
    draw();
    assert!(agents(&opened).iter().all(|a| a.so_far.is_empty()));
    // The build is over and its model is drawn: no copy of its time at work stays.
    assert_eq!(copies(), 0);

    // That of the other one is the same as the last copy, which stays in its view.
    write("opus-2", glb(6));
    draw();
    let copy = views().into_iter().find(|v| *v != model).unwrap();
    assert!(copy.starts_with(bench.root.join("copies")));
    end("opus-2", 3, glb(6));
    assert!(views().contains(&copy), "{:?}", views());

    // Left: the copies go.
    opened.app.go(Screen::Home);
    opened.settle();
    assert_eq!(copies(), 0);

    // And when the app ends: also the copy of a look whose answer the window has not taken yet.
    bench.write_outcome("a", "opus-2", &building(4));
    a_second_later(&opened);
    opened.app.open_at("a", Screen::Compare);
    let asked = Instant::now();
    while copies() == 0 {
        assert!(asked.elapsed() < Duration::from_secs(10), "no copy");
        std::thread::yield_now();
    }
    opened.app.finish();
    assert_eq!(copies(), 0);
}

/// It stays with its mark until there are flat pictures of the finished build, or for good. And a lost graphics card
/// leaves no copy behind.
#[test]
fn a_final_model_that_cannot_be_shown_leaves_the_last_good_one() {
    let bench = Bench::new("at-work-broken-final");
    bench.add_blind("a");
    let building = r#"{"state":"building","started":1}"#;
    bench.write_outcome("a", "opus-1", building);
    bench.write_outcome("a", "opus-2", r#"{"state":"waiting"}"#);
    bench.set_running("a", true);
    let opened = open_with(bench.clone(), 1280, 800);
    let stand = Stand::under(&opened);
    let views = || {
        let views = stand.views.lock().unwrap();
        views.iter().map(|v| v.model.clone()).collect::<Vec<_>>()
    };
    let copies = || {
        let folders = fs::read_dir(bench.root.join("copies")).unwrap();
        let files = folders.flatten().filter(|f| f.path().is_dir());
        files
            .map(|f| fs::read_dir(f.path()).unwrap().count())
            .sum::<usize>()
    };
    // What the tile of this model shows: its mark, whether it is only a picture, and whether there is one.
    let tile = |model: usize| {
        let agents = agents(&opened);
        let slots = agents.iter().filter_map(|a| usize::try_from(a.slot).ok());
        let viewports = opened.window.global::<Viewports>().get_all();
        let slot = slots.into_iter().nth(model).expect("a viewport");
        let view = viewports.row_data(slot).unwrap();
        let there = view.picture.size().width > 0;
        (view.so_far.to_string(), view.stuck, there)
    };
    // The last copy that was drawn, and then a final model that the viewer cannot show.
    let fail_at_the_end = |run: &str| {
        let before = views();
        bench.so_far.lock().unwrap().insert(run.into(), glb(1));
        a_second_later(&opened);
        let copy = views().into_iter().find(|v| !before.contains(v));
        stand.draw();
        opened.settle();
        let model = bench.write_model("a", run);
        fs::write(&model, glb(2)).unwrap();
        bench.write_outcome("a", run, r#"{"state":"built","started":1}"#);
        a_second_later(&opened);
        assert!(views().contains(&model));
        stand.fail(model);
        opened.settle();
        copy.expect("a copy")
    };

    opened.app.open_at("a", Screen::Compare);
    a_second_later(&opened);
    let copy = fail_at_the_end("opus-1");
    for _ in 0..3 {
        stand.draw();
        opened.settle();
        a_second_later(&opened);
    }
    assert_eq!((views(), copies()), (vec![copy], 1));
    assert_eq!(tile(0), ("So far".into(), false, true));

    // With flat pictures of the finished build they take its place.
    let turn = bench.root.join("experiments/a/runs/opus-2/shots/turn");
    fs::create_dir_all(&turn).unwrap();
    for frame in 0..36 {
        let picture = RgbaImage::from_pixel(8, 8, Rgba([0, 0, 200, 255]));
        picture.save(turn.join(format!("{frame:02}.png"))).unwrap();
    }
    bench.write_outcome("a", "opus-2", r#"{"state":"building","started":1}"#);
    a_second_later(&opened);
    fail_at_the_end("opus-2");
    a_second_later(&opened);
    // The copy of the other one is all that is left.
    assert_eq!(copies(), 1);
    let mut tiles = [tile(0), tile(1)];
    tiles.sort();
    assert_eq!(
        tiles,
        [("".into(), true, true), ("So far".into(), false, true)]
    );

    // The card is lost while one is at work again: neither its copy stays nor the one that stands in.
    bench.write_outcome("a", "opus-2", r#"{"state":"building","started":2}"#);
    bench.so_far.lock().unwrap().insert("opus-2".into(), glb(3));
    a_second_later(&opened);
    a_second_later(&opened);
    assert_eq!(copies(), 2);
    stand.lose();
    opened.settle();
    a_second_later(&opened);
    assert_eq!(copies(), 0);
}

/// It stays as if the final model could not be shown: there is just as little to show in its place. One that never had
/// a preview has none now.
#[test]
fn a_build_that_ends_without_a_model_keeps_the_last_preview() {
    let bench = Bench::new("at-work-no-final");
    bench.add_blind("a");
    let building = r#"{"state":"building","started":1}"#;
    let failed = r#"{"state":"failed","started":1,"seconds":60}"#;
    bench.write_outcome("a", "opus-1", building);
    bench.write_outcome("a", "opus-2", r#"{"state":"waiting"}"#);
    bench.set_running("a", true);
    let opened = open_with(bench.clone(), 1280, 800);
    let stand = Stand::under(&opened);
    let views = || {
        let views = stand.views.lock().unwrap();
        views.iter().map(|v| v.model.clone()).collect::<Vec<_>>()
    };
    let copies = || {
        let folders = fs::read_dir(bench.root.join("copies")).unwrap();
        let files = folders.flatten().filter(|f| f.path().is_dir());
        files
            .map(|f| fs::read_dir(f.path()).unwrap().count())
            .sum::<usize>()
    };
    // Of each tile with a viewport: its mark, whether it says that there is no model, and whether it has a picture.
    let tiles = || {
        let viewports = opened.window.global::<Viewports>().get_all();
        let slots = agents(&opened).into_iter();
        let mut tiles: Vec<_> = slots
            .filter_map(|a| viewports.row_data(usize::try_from(a.slot).ok()?))
            .map(|v| (v.so_far.to_string(), v.none, v.picture.size().width > 0))
            .collect();
        tiles.sort();
        tiles
    };
    let at_work = (String::new(), false, true);
    let kept = ("So far".to_string(), false, true);
    let looks = || {
        for _ in 0..3 {
            stand.draw();
            opened.settle();
            a_second_later(&opened);
        }
    };
    let preview = |run: &str| {
        bench.so_far.lock().unwrap().insert(run.into(), glb(1));
        a_second_later(&opened);
        stand.draw();
        opened.settle();
    };

    opened.app.open_at("a", Screen::Compare);
    a_second_later(&opened);
    preview("opus-1");
    let copy = views();
    assert_eq!((copy.len(), tiles()), (1, vec![at_work.clone()]));
    // The other one is at work, so the page goes on looking.
    bench.write_outcome("a", "opus-2", building);
    bench.write_outcome("a", "opus-1", failed);
    looks();
    assert_eq!((views(), copies()), (copy.clone(), 1));
    assert_eq!(tiles(), std::slice::from_ref(&kept));

    // Another tile gets a viewport: those without a model are asked for again, and this one keeps its preview.
    preview("opus-2");
    looks();
    assert_eq!(copies(), 2);
    assert_eq!(tiles(), [at_work.clone(), kept.clone()]);

    // Flat pictures of the finished build take its place. It never had another model.
    let turn = bench.root.join("experiments/a/runs/opus-2/shots/turn");
    fs::create_dir_all(&turn).unwrap();
    for frame in 0..36 {
        let picture = RgbaImage::from_pixel(8, 8, Rgba([0, 0, 200, 255]));
        picture.save(turn.join(format!("{frame:02}.png"))).unwrap();
    }
    // Not failed: with nothing to rank the names would show, and the page would go.
    let built = r#"{"state":"built","started":1,"seconds":60}"#;
    bench.write_outcome("a", "opus-2", built);
    // Its benchmark still runs, but no build is at work.
    looks();
    assert_eq!((views(), copies()), (copy, 1));
    assert_eq!(tiles(), [at_work, kept]);
}

/// Without a preview before, the tile of a build that ends without a model says so, as ever.
#[test]
fn a_build_without_a_preview_ends_without_one() {
    let bench = Bench::new("at-work-never");
    bench.add_blind("a");
    bench.write_outcome(
        "a",
        "opus-1",
        r#"{"state":"failed","started":1,"seconds":60}"#,
    );
    bench.write_outcome("a", "opus-2", r#"{"state":"building","started":1}"#);
    bench.set_running("a", true);
    let opened = open_with(bench.clone(), 1280, 800);
    let stand = Stand::under(&opened);
    opened.app.open_at("a", Screen::Compare);
    a_second_later(&opened);
    assert!(stand.views.lock().unwrap().is_empty());
    let viewports = opened.window.global::<Viewports>().get_all();
    let view = viewports.row_data(0).unwrap();
    assert_eq!((view.so_far.as_str(), view.none), ("", true));
}

/// A conversion for the page before, or for a benchmark that is being stopped, ends then and not at a later look.
#[test]
fn converting_ends_with_the_page_and_with_stop() {
    let bench = Bench::new("at-work-converting");
    for id in ["a", "b"] {
        bench.add_blind(id);
        bench.write_outcome(id, "opus-1", r#"{"state":"building","started":1}"#);
        bench.write_outcome(id, "opus-2", r#"{"state":"waiting"}"#);
        bench.set_running(id, true);
    }
    let opened = open_with(bench.clone(), 1280, 800);
    let _stand = Stand::under(&opened);
    let told = || std::mem::take(&mut *bench.converting.lock().unwrap());
    opened.app.open_at("a", Screen::Compare);
    a_second_later(&opened);
    assert_eq!(told().last(), Some(&true));
    // Before anything is said of the new one.
    opened.app.open_at("b", Screen::Compare);
    assert_eq!(told().first(), Some(&false));
    a_second_later(&opened);
    assert_eq!(told().last(), Some(&true));

    opened.app.ask_to_stop("b".into());
    let question = opened.window.global::<Question>();
    question.invoke_answered(Answer::Main);
    assert_eq!(told().first(), Some(&false));
    // A second goes by before the window has what came of it.
    testing::advance(1000);
    let during = told();
    assert!(!during.is_empty() && !during.contains(&true), "{during:?}");
}

/// A look that is late can ask for a conversion for the page it was made for, so none is allowed while it is under way.
#[test]
fn nothing_is_converted_while_a_look_of_the_page_before_is_under_way() {
    let bench = Bench::new("at-work-late-look");
    for id in ["a", "b"] {
        bench.add_blind(id);
        bench.write_outcome(id, "opus-1", r#"{"state":"building","started":1}"#);
        bench.set_running(id, true);
    }
    let opened = open_with(bench.clone(), 1280, 800);
    let _stand = Stand::under(&opened);
    let said = || std::mem::take(&mut *bench.converting.lock().unwrap());
    opened.app.open_at("a", Screen::Compare);
    a_second_later(&opened);
    // A look that the last second brought is handed back, so that the next one begins anew.
    opened.app.wait();

    let hangs = bench.hangs.lock().unwrap();
    bench.looked.lock().unwrap().clear();
    testing::advance(1000);
    until("look at A", || !bench.looked.lock().unwrap().is_empty());
    said();
    // Left and back, and then on to the other one.
    opened.app.go(Screen::Home);
    opened.app.open_at("a", Screen::Compare);
    opened.app.open_at("b", Screen::Compare);
    testing::advance(1000);
    let during = said();
    assert!(!during.is_empty() && !during.contains(&true), "{during:?}");

    drop(hangs);
    // No second goes by: the late look itself leads on to that of B.
    opened.settle();
    assert_eq!(said().last(), Some(&true));
    assert_eq!(bench.looked.lock().unwrap().last().unwrap(), "b");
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

/// A tile and the large view are one slot, one after the other: only the one that shows says how large it is. And what
/// was turned large stays so in its tile.
#[test]
fn the_large_view_and_the_tiles_are_each_drawn_in_their_own_size() {
    let bench = Bench::new("at-work-large-size");
    bench.add_blind("a");
    for run in ["opus-1", "opus-2"] {
        bench.write_outcome("a", run, r#"{"state":"building","started":1}"#);
    }
    bench.set_running("a", true);
    let opened = open_with(bench.clone(), 2560, 1400);
    let stand = Stand::under(&opened);
    opened.app.open_at("a", Screen::Compare);
    let write = |size: u8| {
        for run in ["opus-1", "opus-2"] {
            bench.so_far.lock().unwrap().insert(run.into(), glb(size));
        }
        a_second_later(&opened);
    };
    write(1);
    // Of what shows, not of what is loaded ahead.
    let shown = || {
        let views = stand.views.lock().unwrap();
        let shown = views.iter().filter(|v| v.id < 1000);
        shown.cloned().collect::<Vec<_>>()
    };
    let sizes = || {
        let views = shown().into_iter();
        views.map(|v| (v.width, v.height)).collect::<Vec<_>>()
    };
    let yaws = || {
        let views = shown().into_iter();
        views.map(|v| v.camera.yaw).collect::<Vec<_>>()
    };
    let tiles = sizes();
    assert!(tiles.len() == 2 && tiles[0].0 < 1300, "{tiles:?}");
    let start = yaws()[0];

    let large_fills = |after: &str| {
        let large = sizes();
        let fills = large.len() == 1 && large[0].0 > 2400 && large[0].1 > 1200;
        assert!(fills, "{after}: {large:?}");
    };
    testing::press("1");
    opened.settle();
    large_fills("opened");
    testing::press(Key::RightArrow);
    opened.settle();
    large_fills("the next one");
    testing::press(Key::Escape);
    opened.settle();
    assert_eq!(sizes(), tiles);
    // By a click, too.
    testing::click((600.0, 500.0));
    opened.settle();
    large_fills("clicked");
    testing::drag((1200.0, 700.0), (1300.0, 700.0));
    opened.settle();
    let turned = yaws()[0];
    assert!(turned != start);
    let before = shown()[0].model.clone();
    write(2);
    assert!(shown()[0].model != before);
    large_fills("a newer model");
    assert_eq!(yaws(), [turned]);
    testing::press(Key::Escape);
    opened.settle();
    assert_eq!(sizes(), tiles);
    let mut yaws = yaws();
    yaws.sort_by_key(|yaw| *yaw != start);
    assert_eq!(yaws, [start, turned]);
}

/// One that was turned or enlarged while it was at work would not be judged as the others are. Within the ranking each
/// keeps its own camera.
#[test]
fn in_the_ranking_all_start_in_the_same_whole_view() {
    // The page gives way to the ranking when the last build ends, or the user goes there from another screen later.
    for by_itself in [true, false] {
        let bench = Bench::new(&format!("at-work-then-rank-{by_itself}"));
        bench.add_blind("a");
        for run in ["opus-1", "opus-2"] {
            bench.write_outcome("a", run, r#"{"state":"building","started":1}"#);
            bench.so_far.lock().unwrap().insert(run.into(), glb(1));
        }
        bench.set_running("a", true);
        let opened = open_with(bench.clone(), 1280, 800);
        let stand = Stand::under(&opened);
        let cameras = || {
            let views = stand.views.lock().unwrap();
            let shown = views.iter().filter(|v| v.id < 1000);
            shown.map(|v| v.camera).collect::<Vec<_>>()
        };
        let live = opened.window.global::<Live>();
        let rank = opened.window.global::<Rank>();
        opened.app.open_at("a", Screen::Rank);
        a_second_later(&opened);
        a_second_later(&opened);
        testing::press("1");
        opened.settle();
        assert_eq!(live.get_large(), 0);
        let before = cameras();
        testing::drag((500.0, 400.0), (650.0, 330.0));
        testing::wheel((400.0, 300.0), 600.0);
        opened.settle();
        assert!(before.len() == 1 && cameras() != before);

        if !by_itself {
            opened.app.go(Screen::Home);
            opened.settle();
        }
        for run in ["opus-1", "opus-2"] {
            let model = bench.write_model("a", run);
            fs::write(model, glb(1)).unwrap();
            bench.write_outcome("a", run, r#"{"state":"done","started":1,"seconds":60}"#);
        }
        bench.set_running("a", false);
        a_second_later(&opened);
        if !by_itself {
            opened.app.open_at("a", Screen::Rank);
        }
        a_second_later(&opened);
        assert!(rank.get_loaded() && rank.get_trouble().is_empty());
        rank.invoke_view_picked(RankView::Overview);
        opened.settle();
        let first = cameras();
        assert_eq!(first.len(), 2);
        // Where Home takes all of them.
        testing::press(Key::Home);
        opened.settle();
        assert_eq!(first, cameras(), "by itself: {by_itself}");

        testing::drag((300.0, 400.0), (380.0, 400.0));
        opened.settle();
        let turned = cameras();
        assert!(turned != first);
        for view in [RankView::One, RankView::Overview] {
            rank.invoke_view_picked(view);
            opened.settle();
        }
        assert_eq!(cameras(), turned);
    }
}

/// The angles and the help stay as they are without it, in every size of the window, and it shows above them.
#[test]
fn what_an_agent_does_covers_no_button_of_the_large_view() {
    let bench = Bench::new("at-work-large-status");
    bench.add_blind("a");
    let case = bench.root.join("experiments/a/case/case.json");
    fs::write(case, r#"{"title":"Crate","minutes":170,"views":[]}"#).unwrap();
    // The longest there is.
    let building = format!(r#"{{"state":"building","started":{}}}"#, NOW - 10_000);
    for run in ["opus-1", "opus-2"] {
        bench.write_outcome("a", run, &building);
        let activity = Activity {
            now: Step::Looking,
            steps: Vec::new(),
            heard: Some(NOW - 9_500),
        };
        bench.doing.lock().unwrap().insert(run.into(), activity);
    }
    bench.so_far.lock().unwrap().insert("opus-1".into(), glb(1));
    bench.set_running("a", true);
    let opened = open_with(bench.clone(), 1280, 800);
    let stand = Stand::under(&opened);
    opened.app.open_at("a", Screen::Compare);
    a_second_later(&opened);
    a_second_later(&opened);
    let open_large = |with_model: bool| {
        // Only among all of them each one with a model has a slot. Without a large one, Escape would leave the page.
        if opened.window.global::<Live>().get_large() >= 0 {
            testing::press(Key::Escape);
            opened.settle();
        }
        let agents = agents(&opened);
        let at = agents.iter().position(|a| (a.slot >= 0) == with_model);
        testing::press((at.unwrap() + 1).to_string());
        opened.settle();
    };
    // The rows of the window from `from` to `to` above its lower edge.
    let rows = |from: u32, to: u32| {
        let picture = testing::render();
        let (width, height) = (picture.width() as usize, picture.height() as usize);
        let all = picture.as_slice();
        all[(height - from as usize) * width..(height - to as usize) * width].to_vec()
    };
    let sizes = [(1280, 800), (900, 600), (1920, 1080), (2560, 1400)];
    let look = |name: &str| {
        sizes.map(|(width, height)| {
            resize(width, height);
            opened.settle();
            stand.draw();
            save(&opened, &format!("live-large-{name}-{width}"));
            (rows(56, 28), rows(100, 64))
        })
    };
    open_large(false);
    look("no-model");
    open_large(true);
    let agent = agents(&opened).into_iter().find(|a| a.slot >= 0).unwrap();
    assert_eq!(
        [&agent.now, &agent.silence, &agent.time, &agent.limit],
        [
            "Looking at a picture",
            "No sign for 2 h 38 min",
            "2 h 46 min",
            "of 2 h 50 min"
        ]
    );
    let at_work = look("status");
    // Its build ends and says nothing any more; the other one goes on.
    bench.write_model("a", "opus-1");
    bench.write_outcome("a", "opus-1", &building.replace("building", "built"));
    a_second_later(&opened);
    let over = look("over");
    for ((size, at_work), over) in sizes.iter().zip(&at_work).zip(&over) {
        assert!(at_work.0 == over.0, "{size:?}: it lies over the buttons");
        assert!(at_work.1 != over.1, "{size:?}: it does not show");
    }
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
