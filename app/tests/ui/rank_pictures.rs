//! The pictures of the user's own ranking, beside those in `pictures`.

use std::sync::Arc;
use std::time::{Duration, Instant};

use blender_bench::source::{Demo, Disk, Source as _};
use blender_bench::ui::{
    Answer, Details, New, Note, Question, Rank, RankView, Ranking, ReferencePlace, Screen,
    Viewports,
};
use blender_bench::viewport::{self, Engine, Event, Tell, Viewer};
use nuk::testing::{self, resize};
use slint::platform::Key;
use slint::{ComponentHandle as _, Model as _};

use crate::pictures::save;
use crate::support::{NOW, Opened, open, open_with};

/// All of a blind one, from the first look to the names.
fn walk(opened: &Opened, id: &str, name: &str, save: &dyn Fn(&str)) {
    let save = |what: &str| save(&format!("{name}-{what}"));
    let theme = |theme| opened.app.kit().set_theme(theme);
    opened.app.open(id);
    save("one-start-dark");
    let rank = opened.window.global::<Rank>();
    let count = rank.get_strip().row_count() as i32;
    for i in 0..count - 2 {
        rank.invoke_graded(i, [7, 4, 9, 6, 7][i as usize % 5]);
    }
    rank.invoke_opened(count - 2);
    opened.settle();
    rank.invoke_typed(
        Note::Better,
        count - 2,
        "The right proportions from every side.".into(),
    );
    rank.invoke_typed(
        Note::Worse,
        count - 2,
        "The edges are hard, and it has no wear.".into(),
    );
    testing::advance(1000);
    save("one-dark");
    rank.set_notes(1);
    save("one-notes-dark");
    rank.set_reference_place(ReferencePlace::Beside);
    save("one-notes-reference-dark");
    rank.set_notes(2);
    save("one-reference-dark");
    rank.set_reference_place(ReferencePlace::Corner);
    resize(900, 600);
    save("one-900-dark");
    theme(nuk::Theme::Light);
    save("one-900-light");
    rank.set_notes(1);
    save("one-notes-900-light");
    rank.set_notes(0);
    resize(1280, 800);
    save("one-light");
    theme(nuk::Theme::Dark);
    resize(1920, 1080);
    save("one-1920-dark");
    rank.invoke_view_picked(RankView::Two);
    save("two-1920-dark");
    resize(1280, 800);
    save("two-dark");
    rank.set_reference_aside(true);
    save("two-reference-dark");
    rank.set_reference_aside(false);
    resize(900, 600);
    save("two-900-dark");
    theme(nuk::Theme::Light);
    rank.invoke_view_picked(RankView::Overview);
    save("overview-900-light");
    resize(1280, 800);
    save("overview-light");
    theme(nuk::Theme::Dark);
    save("overview-dark");
    resize(1920, 1080);
    save("overview-1920-dark");
    resize(1280, 800);
    rank.invoke_view_picked(RankView::One);
    for i in count - 2..count {
        rank.invoke_graded(i, 5 + i % 4);
    }
    save("one-all-graded-dark");
    rank.invoke_submitted();
    save("finish-dark");
    let question = opened.window.global::<Question>();
    question.invoke_answered(Answer::Main);
    opened.settle();
    testing::advance(1500);
    save("versions-dark");
    resize(900, 600);
    save("versions-900-dark");
    resize(1280, 800);
    rank.invoke_view_picked(RankView::One);
    save("one-named-dark");
    rank.invoke_view_picked(RankView::Two);
    save("two-named-dark");
    rank.invoke_view_picked(RankView::Overview);
    save("overview-named-dark");
}

#[test]
fn a_blind_one() {
    let opened = open(1280, 800);
    walk(&opened, "9-crate", "human", &|name| save(&opened, name));
    opened.app.open_at("9-crate", Screen::Ranking);
    save(&opened, "human-beside-review-dark");
}

/// The real one. It says why, when it gives up.
pub fn engine(mut tell: Tell) -> Arc<dyn Engine> {
    Arc::new(Viewer::start(move |event| {
        if let Event::Lost(error) | Event::Failed { error, .. } = &event {
            println!("{error} {}", error.detail());
        }
        tell(event);
    }))
}

/// With models in 3D. Without `BENCH_REAL`, the id of a benchmark in the store that `BLENDER_BENCH_ROOT` names, it is
/// the demo.
#[test]
#[ignore = "it needs a graphics card"]
fn a_blind_one_in_3d() {
    let (opened, id, name) = match std::env::var("BENCH_REAL") {
        Ok(id) => (open_with(Arc::new(Disk::open()), 1280, 800), id, "real"),
        Err(_) => (open(1280, 800), "9-crate".into(), "demo"),
    };
    opened.app.draw_models_with(engine);
    walk(&opened, &id, &format!("3d-{name}"), &|name| {
        save_drawn(&opened, name);
    });
}

/// Once the real engine has drawn everything.
pub fn save_drawn(opened: &Opened, name: &str) {
    opened.settle();
    let start = Instant::now();
    while viewport::is_drawing(&opened.app) || start.elapsed() < Duration::from_millis(300) {
        assert!(start.elapsed() < Duration::from_secs(60), "{name}");
        std::thread::sleep(Duration::from_millis(5));
        opened.settle();
    }
    save(opened, name);
}

/// A drag in the overview, from the hand to the finished frame of the window.
#[test]
#[ignore = "it needs a graphics card and a release build"]
fn how_fast_a_drag_is() {
    let id = std::env::var("BENCH_REAL");
    let opened = match &id {
        Ok(_) => open_with(Arc::new(Disk::open()), 1280, 800),
        Err(_) => open(1280, 800),
    };
    opened.app.draw_models_with(engine);
    opened.app.open(id.as_deref().unwrap_or("9-crate"));
    opened.settle();
    let rank = opened.window.global::<Rank>();
    let viewports = opened.window.global::<Viewports>();
    for view in [RankView::Overview, RankView::One, RankView::Two] {
        rank.invoke_view_picked(view);
        opened.settle();
        while viewport::is_drawing(&opened.app) {
            std::thread::sleep(Duration::from_millis(5));
            opened.settle();
        }
        let pictures = || {
            let all = viewports.get_all();
            all.iter().map(|v| v.picture).collect::<Vec<_>>()
        };
        let turned = |old: &[slint::Image]| {
            let now = pictures();
            now.iter().zip(old).filter(|(new, old)| new != old).count()
        };
        // Those out of sight do not turn.
        let old = pictures();
        viewports.invoke_dragged(0, 4.0, 0.5, false);
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(500) {
            std::thread::sleep(Duration::from_millis(5));
            opened.settle();
        }
        let seen = turned(&old);
        // Without a rest it is the pace of a drag that goes on; after one, a first move, when the card may be asleep.
        for rest in [0, 15] {
            let (mut whole, mut frame) = (Vec::new(), Vec::new());
            for _ in 0..200 {
                if rest > 0 {
                    std::thread::sleep(Duration::from_millis(rest));
                    opened.settle();
                }
                let old = pictures();
                let start = Instant::now();
                viewports.invoke_dragged(0, 4.0, 0.5, false);
                while turned(&old) < seen {
                    assert!(start.elapsed() < Duration::from_secs(10));
                    std::thread::yield_now();
                    opened.app.wait();
                }
                let drawn = Instant::now();
                testing::render();
                frame.push(drawn.elapsed().as_secs_f64() * 1000.0);
                whole.push(start.elapsed().as_secs_f64() * 1000.0);
            }
            let middle = |mut all: Vec<f64>| {
                all.sort_by(f64::total_cmp);
                (all[100], all[190])
            };
            println!(
                "{view:?}, {seen} of {} models, rest {rest} ms: whole {:.1?} ms, of it the frame {:.1?} ms (middle, 95 %)",
                pictures().len(),
                middle(whole),
                middle(frame)
            );
        }
    }
}

#[test]
fn a_blind_one_that_is_still_building() {
    let opened = open(1280, 800);
    opened.app.open_at("10-stool", Screen::Runs);
    save(&opened, "human-building-runs-dark");
    opened.app.go(Screen::Compare);
    save(&opened, "human-building-compare-dark");
    opened.app.open_at("9-crate", Screen::Ranking);
    save(&opened, "human-hidden-ready-dark");
}

#[test]
fn a_ranked_one_and_a_draft() {
    let opened = open(1280, 800);
    opened.app.open_at("11-crate", Screen::Ranking);
    save(&opened, "human-disagrees-dark");
    resize(900, 600);
    save(&opened, "human-disagrees-900-dark");
    resize(1280, 800);
    opened.window.global::<Ranking>().invoke_clicked(0);
    save(&opened, "human-details-dark");
    opened.window.global::<Details>().invoke_closed();
    opened.settle();
    opened.app.go(Screen::Rank);
    opened.settle();
    let rank = opened.window.global::<Rank>();
    save(&opened, "human-named-dark");
    rank.invoke_view_picked(RankView::Versions);
    save(&opened, "human-versions-noted-dark");
    testing::wheel((700.0, 500.0), -3000.0);
    save(&opened, "human-versions-end-dark");
    resize(900, 600);
    save(&opened, "human-versions-900-dark");
    resize(1280, 800);
    opened.app.open_at("12-stool", Screen::Rank);
    save(&opened, "human-draft-dark");
    rank.invoke_names_toggled(true);
    save(&opened, "human-draft-names-dark");
    rank.invoke_skipped();
    save(&opened, "human-skip-dark");
    testing::press(Key::Escape);
    opened.settle();
    opened.app.go(Screen::Compare);
    save(&opened, "human-draft-compare-dark");
    resize(900, 600);
    save(&opened, "human-draft-compare-900-dark");
    resize(1280, 800);
    opened.app.go(Screen::Rank);
    opened.settle();
    for i in 0..rank.get_strip().row_count() as i32 {
        rank.invoke_graded(i, 9 - 2 * i);
    }
    rank.invoke_submitted();
    opened
        .window
        .global::<Question>()
        .invoke_answered(Answer::Main);
    opened.settle();
    opened.app.go(Screen::Ranking);
    save(&opened, "human-alone-dark");
    opened.app.go(Screen::Home);
    testing::wheel((500.0, 400.0), -700.0);
    save(&opened, "human-list-outcomes-dark");
}

#[test]
fn two_windows_write_the_same_note() {
    let demo = Arc::new(Demo::new(NOW));
    let opened = open_with(demo.clone(), 1280, 800);
    opened.app.open("9-crate");
    opened.settle();
    let rank = opened.window.global::<Rank>();
    rank.invoke_opened(1);
    opened.settle();
    let mut theirs = demo.judge("9-crate").unwrap();
    theirs.runs.push(bench::RunNote {
        run: theirs.labels[1].clone(),
        better: "Good planks.".into(),
        worse: String::new(),
    });
    demo.save_judgement("9-crate", &theirs).unwrap();
    rank.invoke_typed(Note::Better, 1, "The planks have real gaps.".into());
    let mut theirs = demo.judge("9-crate").unwrap();
    let run = theirs.labels[1].clone();
    theirs.grades.push(bench::Grade { run, grade: 4 });
    demo.save_judgement("9-crate", &theirs).unwrap();
    rank.invoke_graded(1, 7);
    rank.invoke_opened(1);
    rank.set_notes(1);
    testing::advance(1000);
    opened.settle();
    save(&opened, "human-conflict-dark");
    resize(900, 600);
    rank.invoke_view_picked(RankView::Two);
    save(&opened, "human-conflict-two-900-dark");
}

#[test]
fn when_the_user_ranks() {
    let opened = open(1280, 800);
    opened.app.go(Screen::New);
    opened.settle();
    let new = opened.window.global::<New>();
    new.invoke_version_toggled(0);
    new.invoke_version_toggled(1);
    save(&opened, "human-new-later-dark");
    new.invoke_own_picked(1);
    save(&opened, "human-new-first-dark");
}
