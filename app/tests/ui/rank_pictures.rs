//! The pictures of the user's own ranking, beside those in `pictures`.

use std::sync::Arc;

use blender_bench::source::{Demo, Source as _};
use blender_bench::ui::{Answer, Details, New, Note, Question, Rank, RankView, Ranking, Screen};
use nuk::testing::{self, resize};
use slint::ComponentHandle as _;
use slint::platform::Key;

use crate::pictures::save;
use crate::support::{NOW, open, open_with};

#[test]
fn a_blind_one() {
    let opened = open(1280, 800);
    save(&opened, "human-list-dark");
    opened.app.open("9-crate");
    save(&opened, "human-rank-all-dark");
    opened.app.kit().set_theme(nuk::Theme::Light);
    save(&opened, "human-rank-all-light");
    resize(900, 600);
    save(&opened, "human-rank-all-900-light");
    opened.app.kit().set_theme(nuk::Theme::Dark);
    save(&opened, "human-rank-all-900-dark");
    resize(1280, 800);

    let rank = opened.window.global::<Rank>();
    rank.invoke_placed(3);
    rank.invoke_placed(0);
    rank.invoke_tied(1);
    save(&opened, "human-favourite-and-tie-dark");
    rank.invoke_opened(3);
    opened.settle();
    rank.invoke_typed(
        Note::Better,
        3,
        "The planks have real gaps between them, and the corner posts sit where they should."
            .into(),
    );
    rank.invoke_typed(Note::Worse, 3, "The nails are too large.".into());
    testing::advance(1000);
    save(&opened, "human-one-dark");
    opened.app.kit().set_theme(nuk::Theme::Light);
    save(&opened, "human-one-light");
    resize(900, 600);
    save(&opened, "human-one-900-light");
    opened.app.kit().set_theme(nuk::Theme::Dark);
    rank.invoke_view_picked(RankView::Two);
    save(&opened, "human-two-900-dark");
    resize(1280, 800);
    save(&opened, "human-two-dark");
    rank.invoke_skipped();
    save(&opened, "human-skip-dark");
    testing::press(Key::Escape);
    opened.settle();
    rank.invoke_submitted();
    save(&opened, "human-submit-dark");
    opened
        .window
        .global::<Question>()
        .invoke_answered(Answer::Main);
    opened.settle();
    testing::advance(1500);
    save(&opened, "human-reveal-dark");
    rank.invoke_view_picked(RankView::Versions);
    save(&opened, "human-versions-dark");
    opened.app.open_at("9-crate", Screen::Ranking);
    save(&opened, "human-beside-review-dark");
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
    opened.app.go(Screen::Compare);
    save(&opened, "human-draft-compare-dark");
    resize(900, 600);
    save(&opened, "human-draft-compare-900-dark");
    resize(1280, 800);
    opened.app.go(Screen::Rank);
    opened.settle();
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
    testing::advance(1000);
    opened.settle();
    save(&opened, "human-conflict-dark");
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
