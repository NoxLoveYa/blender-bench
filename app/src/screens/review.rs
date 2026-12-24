//! Who reviews: the pickers, which the screen of a new benchmark shares, and the dialog that asks for a review.

use std::cell::RefCell;

use bench::figures::may_favour_own;
use bench::{Version, reviewers};
use slint::{ComponentHandle as _, ModelRc};

use crate::App;
use crate::preferences::Reviewing;
use crate::ui::{MenuRow, NewReview, ReviewerChoice};
use crate::words::{self, EFFORTS};

/// What is chosen in the dialog.
#[derive(Default)]
pub struct State(RefCell<Reviewing>);

pub fn connect(app: &App) {
    let window = app.window();
    let new = window.global::<NewReview>();
    let this = app.clone();
    new.on_asked(move || {
        let last = this.last_reviewer().get();
        // Who opens it wants one.
        this.review().0.replace(Reviewing { off: false, ..last });
        draw(&this);
        this.window().global::<NewReview>().set_open(true);
    });
    let this = app.clone();
    new.on_model_picked(move |i| change(&this, |now| pick_model(now, i)));
    let this = app.clone();
    new.on_effort_picked(move |i| change(&this, |now| pick_effort(now, i)));
    let this = app.clone();
    new.on_cancelled(move || this.window().global::<NewReview>().set_open(false));
    let this = app.clone();
    new.on_started(move || {
        this.window().global::<NewReview>().set_open(false);
        let reviewer = this.review().0.borrow().reviewer.clone();
        // A new benchmark goes without one still, if that was chosen.
        let off = this.last_reviewer().get().off;
        remember(
            &this,
            Reviewing {
                reviewer: reviewer.clone(),
                off,
            },
        );
        this.ask_for_review(reviewer);
    });
}

fn change(app: &App, change: impl FnOnce(&mut Reviewing)) {
    change(&mut app.review().0.borrow_mut());
    draw(app);
}

fn draw(app: &App) {
    let choice = app.data(|data| {
        let versions = data.opened().map_or(&[][..], |e| &e.versions);
        choice(&app.review().0.borrow(), versions, false)
    });
    app.window().global::<NewReview>().set_choice(choice);
}

/// `i`: the row in the picker; the one after the models is "No review".
pub fn pick_model(now: &mut Reviewing, i: i32) {
    let model = reviewers().into_iter().nth(i.max(0) as usize);
    now.off = model.is_none();
    if let Some(offered) = model {
        now.reviewer.model = offered.reviewer.model;
    }
}

pub fn pick_effort(now: &mut Reviewing, i: i32) {
    if let Some((_, effort)) = EFFORTS.get(i.max(0) as usize) {
        now.reviewer.effort = (*effort).into();
    }
}

/// For the next benchmark, in every window.
pub fn remember(app: &App, reviewing: Reviewing) {
    if let Err(e) = app.last_reviewer().set(reviewing) {
        app.kit()
            .error(&format!("The choice of the reviewer was not saved: {e}"));
    }
}

/// `later`: for a benchmark that is not built yet, which can also go without a review.
pub fn choice(now: &Reviewing, versions: &[Version], later: bool) -> ReviewerChoice {
    let offered = reviewers();
    let name = words::model(&now.reviewer.model);
    let mut models: Vec<_> = offered
        .iter()
        .map(|o| MenuRow {
            text: o.title.into(),
            checked: !now.off && o.reviewer.model == now.reviewer.model,
            ..MenuRow::default()
        })
        .collect();
    if later {
        models.push(MenuRow {
            text: words::NO_REVIEW.into(),
            checked: now.off,
            gap: true,
            ..MenuRow::default()
        });
    }
    let effort = |id: &str| id == now.reviewer.effort;
    let efforts: Vec<_> = EFFORTS
        .iter()
        .map(|(name, id)| MenuRow {
            text: (*name).into(),
            checked: effort(id),
            ..MenuRow::default()
        })
        .collect();
    let favours = !now.off && may_favour_own(versions, &now.reviewer);
    ReviewerChoice {
        models: ModelRc::from(models.as_slice()),
        model: if now.off { words::NO_REVIEW } else { name }.into(),
        efforts: ModelRc::from(efforts.as_slice()),
        effort: EFFORTS
            .iter()
            .find(|(_, id)| effort(id))
            .map_or("", |(name, _)| *name)
            .into(),
        off: now.off,
        line: words::review_costs(name, now.off, later).into(),
        favour: if favours {
            words::may_favour(name)
        } else {
            String::new()
        }
        .into(),
    }
}
