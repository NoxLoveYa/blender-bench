//! The versions, the best first, by a review and the time they took; without a review, their averages.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use bench::figures::{
    Averages, Counts, HumanRank, QUALITY_SHARE, Rank, averages, compared, human_ranking,
    may_favour_own, ranking,
};
use bench::{Experiment, PASSES, Review, ReviewState, Run, State as RunState, Version};
use slint::{ComponentHandle as _, ModelRc, VecModel};

use super::{first_shot, runs, update};
use crate::App;
use crate::pictures::Want;
use crate::reviews;
use crate::ui::{Glyphs, Icons, MenuRow, OwnRanking, RankRow, Ranking, ReviewNow};
use crate::words::{self, NONE, duration, money, number, version_then};

pub struct State {
    /// In the order of the benchmark; each row knows its place, so that it glides there.
    rows: Rc<VecModel<RankRow>>,
    size: Cell<(u32, u32)>,
    /// How much quality counts against speed, 0 to 1.
    share: Cell<f32>,
    /// The id of the review the user switched to; else the newest finished one counts.
    picked: RefCell<Option<String>>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            rows: Rc::default(),
            size: Cell::default(),
            share: Cell::new(QUALITY_SHARE),
            picked: RefCell::default(),
        }
    }
}

pub fn connect(app: &App) {
    let window = app.window();
    let global = window.global::<Ranking>();
    global.set_rows(ModelRc::from(app.ranking().rows.clone()));
    let this = app.clone();
    global.on_shared(move |percent| {
        this.ranking().share.set(percent.round() / 100.0);
        this.remember(this.last_quality(), &percent.round().to_string());
        draw(&this);
    });
    let this = app.clone();
    global.on_review_picked(move |i| {
        let id = this.data(|d| {
            let mut done = finished(d.revealed()?);
            done.nth(i as usize).map(|r| r.id.clone())
        });
        this.ranking().picked.replace(id);
        // Another result can be the best one.
        redraw(&this);
    });
    let this = app.clone();
    global.on_clicked(move |i| {
        let best = this.data(|d| {
            let experiment = d.revealed()?;
            let version = experiment.versions.get(i as usize)?;
            best(experiment, chosen(&this, experiment), &version.id).map(|r| r.id.clone())
        });
        if let Some(run) = best {
            runs::show_run(&this, &run);
        }
    });
    let this = app.clone();
    global.on_sized(move |width, height| {
        let size = (width as u32, height as u32);
        if this.ranking().size.replace(size) != size {
            redraw(&this);
        }
    });
}

/// Another benchmark is open now.
pub fn opened(app: &App) {
    app.ranking().picked.replace(None);
    // As it was left, here or in another window.
    let share = app.last_quality().get().parse::<f32>().ok();
    let share = share.filter(|s| (0.0..=100.0).contains(s));
    let share = share.map_or(QUALITY_SHARE, |percent| percent / 100.0);
    app.ranking().share.set(share);
    // Its rows are others: nothing glides.
    app.ranking().rows.set_vec(Vec::new());
    app.window().global::<Ranking>().set_at(0.0);
}

/// The finished reviews, the newest first.
fn finished(experiment: &Experiment) -> impl Iterator<Item = &Review> {
    let reviews = experiment.reviews.iter().rev();
    reviews.filter(|r| r.state == ReviewState::Done)
}

/// The review that counts in this window.
pub fn chosen<'a>(app: &App, experiment: &'a Experiment) -> Option<&'a Review> {
    let picked = app.ranking().picked.borrow();
    finished(experiment)
        .find(|r| Some(&r.id) == picked.as_ref())
        .or_else(|| reviews::newest(experiment))
}

/// The user's own ranking, once it is submitted.
fn own_ranks(experiment: &Experiment) -> Vec<HumanRank> {
    let judgement = experiment.judgement.as_ref();
    let submitted = judgement.filter(|j| j.ranked.is_some());
    submitted.map_or_else(Vec::new, |j| human_ranking(experiment, j))
}

fn title_of<'a>(experiment: &'a Experiment, id: &str) -> &'a str {
    let mut versions = experiment.versions.iter();
    let version = versions.find(|v| v.id == id);
    version.map_or("", |v| v.title.as_str())
}

/// For the list: "You prefer Opus".
pub fn own_outcome(experiment: &Experiment) -> Option<String> {
    let verdict = words::own_verdict(&own_ranks(experiment), |id| title_of(experiment, id));
    (!verdict.is_empty()).then_some(verdict)
}

/// What the user came to, and whether the review that counts says the same.
fn own(
    experiment: &Experiment,
    own: &[HumanRank],
    review: Option<(&Review, &[Rank])>,
) -> OwnRanking {
    let Some(judgement) = experiment.judgement.as_ref().filter(|_| !own.is_empty()) else {
        return OwnRanking::default();
    };
    let title = |id: &str| title_of(experiment, id);
    let mut text = words::own_result(judgement.blind, own);
    if let Some((review, ranks)) = review.filter(|(_, ranks)| ranks.len() > 1) {
        let best: Vec<_> = ranks[..reviews::leaders(ranks)].iter().collect();
        let mine: Vec<_> = own.iter().filter(|r| r.place == 1).collect();
        let is_same = best.len() == mine.len()
            && best
                .iter()
                .all(|b| mine.iter().any(|m| m.version == b.version));
        let best: Vec<_> = best.iter().map(|r| title(&r.version)).collect();
        let reviewer = words::model(&review.reviewer.model);
        text = format!("{text} {}", words::agreement(is_same, &best, reviewer));
    }
    OwnRanking {
        there: true,
        graded: own.iter().any(|r| r.mean_grade.is_some()),
        title: words::own_verdict(own, title).into(),
        text: text.into(),
        overall: judgement.overall.trim().into(),
    }
}

/// The run that stands for a version: its best result, else the first one that is not left out, else any run.
fn best<'a>(experiment: &'a Experiment, review: Option<&Review>, version: &str) -> Option<&'a Run> {
    let runs = || experiment.runs.iter().filter(|r| r.version == version);
    let quality = |run: &Run| {
        let score = review.and_then(|r| reviews::score(r, &run.id));
        score.map_or(0.0, |s| s.quality)
    };
    let done = runs().filter(|r| r.outcome.state == RunState::Done);
    // The first of equal ones: `max_by` would take the last.
    let done: Vec<_> = done.collect();
    let best = done
        .iter()
        .rev()
        .copied()
        .max_by(|a, b| quality(a).total_cmp(&quality(b)));
    best.or_else(|| runs().find(|r| r.outcome.state != RunState::LeftOut))
        .or_else(|| runs().next())
}

fn want(app: &App, experiment: &Experiment, run: Option<&Run>) -> Option<Want> {
    let (width, height) = app.ranking().size.get();
    let run = run.filter(|r| r.outcome.state == RunState::Done && width > 0)?;
    Some(Want {
        path: first_shot(experiment, run)?,
        width,
        height,
        padded: false,
    })
}

pub fn wants(app: &App) -> Vec<Want> {
    app.data(|data| {
        let Some(experiment) = data.revealed() else {
            return Vec::new();
        };
        let review = chosen(app, experiment);
        let versions = experiment.versions.iter();
        versions
            .filter_map(|v| want(app, experiment, best(experiment, review, &v.id)))
            .collect()
    })
}

/// Asks for the pictures too.
pub fn redraw(app: &App) {
    runs::ask_for_pictures(app);
    draw(app);
    runs::redraw_details(app);
}

pub fn draw(app: &App) {
    let window = app.window();
    let global = window.global::<Ranking>();
    let icons = window.global::<Icons>();
    let share = app.ranking().share.get();
    app.data(|data| {
        let Some(experiment) = data.revealed() else {
            return;
        };
        let review = chosen(app, experiment);
        let ranks = review.map_or_else(Vec::new, |r| ranking(experiment, r, share));
        let running = data.is_running(&experiment.id);
        let mine = own_ranks(experiment);
        let placed = !ranks.is_empty() || !mine.is_empty();
        global.set_now(now(app, &icons, experiment, running, placed));
        global.set_ranked(!ranks.is_empty());
        global.set_placed(placed);
        global.set_cost_unknown(words::has_unknown_cost(experiment));
        global.set_own(own(experiment, &mine, review.map(|r| (r, &ranks[..]))));
        let (verdict, line) = words::verdict(&ranks, |id| title_of(experiment, id));
        global.set_verdict(verdict.into());
        global.set_verdict_line(line.into());
        global.set_share((share * 100.0).round());
        global.set_share_line(words::share(share).into());

        if let Some(review) = review {
            let by = words::reviewer(&review.reviewer);
            let when = |r: &Review| words::ago(app.now().saturating_sub(r.started.unwrap_or(0)));
            global.set_reviewer(format!("{by}, {}", words::small(&when(review))).into());
            let row = |of: &Review| MenuRow {
                text: words::reviewer(&of.reviewer).into(),
                sub: when(of).into(),
                checked: of.id == review.id,
                ..MenuRow::default()
            };
            let rows: Vec<_> = finished(experiment).map(row).collect();
            global.set_reviews(ModelRc::from(rows.as_slice()));
            let favours = may_favour_own(&compared(experiment), &review.reviewer);
            let line = favours.then(|| words::may_favour(words::model(&review.reviewer.model)));
            global.set_favour(line.unwrap_or_default().into());
        }

        global.set_some_out(Counts::of(experiment).left_out > 0);
        // The versions without a place go last, in their own order.
        let mut last = if ranks.is_empty() {
            mine.len()
        } else {
            ranks.len()
        }..;
        let left_out = window.global::<Glyphs>().get_left_out();
        let places = reviews::places(&ranks);
        let leaders = reviews::leaders(&ranks);
        let row = |version: &Version| {
            let at = ranks.iter().position(|r| r.version == version.id);
            // Alone it gives the order.
            let of_mine = mine.iter().position(|r| r.version == version.id);
            let place = of_mine.map(|at| mine[at].place);
            let of = best(experiment, review, &version.id);
            let shown = want(app, experiment, of)
                .and_then(|w| app.picture(&w))
                .unwrap_or_default();
            let out = reviews::is_out(experiment, &version.id);
            let stands = at.or(of_mine.filter(|_| ranks.is_empty()));
            let row = RankRow {
                at: stands.or_else(|| last.next()).unwrap_or_default() as i32,
                out,
                blank: if out {
                    left_out.clone()
                } else {
                    icons.get_clock()
                },
                picture: shown.image,
                ground: shown.ground,
                quality: if out { NONE } else { "" }.into(),
                place: place.map_or(String::new(), |p| p.to_string()).into(),
                leads: place == Some(1),
                own: place
                    .map_or(NONE.into(), |p| words::place(p as usize))
                    .into(),
                own_value: of_mine
                    .map_or(String::new(), |at| match mine[at].mean_grade {
                        Some(mean) => words::mean_grade(mean),
                        None => format!("{} %", words::whole(mine[at].wins)),
                    })
                    .into(),
                ..averages_row(experiment, version)
            };
            let Some(at) = at else {
                return if ranks.is_empty() {
                    row
                } else {
                    RankRow {
                        place: "".into(),
                        leads: false,
                        ..row
                    }
                };
            };
            ranked(row, &ranks[at], places[at], at < leaders, share)
        };
        let rows = experiment.versions.iter().map(row).collect();
        update(&app.ranking().rows, rows);
    });
}

fn averages_row(experiment: &Experiment, version: &Version) -> RankRow {
    let averages: Averages = averages(experiment, &version.id);
    let left_out = reviews::left_out(experiment, &version.id);
    let text = |value: Option<f64>, say: fn(f64) -> String| value.map_or(NONE.into(), say);
    // With one build there is nothing between.
    let range = averages.time.filter(|t| t.fastest < t.slowest);
    RankRow {
        name: version.title.as_str().into(),
        line: version_then(version).into(),
        builds: words::ended(averages.done, averages.failed, left_out).into(),
        // Without a quality to stand beside, `builds` says it.
        missing: if reviews::is_out(experiment, &version.id) {
            String::new()
        } else {
            words::missing(averages.failed, left_out)
        }
        .into(),
        time: text(averages.time.map(|t| t.average), duration).into(),
        range: range
            .map(|t| format!("{} to {}", duration(t.fastest), duration(t.slowest)))
            .unwrap_or_default()
            .into(),
        cost: text(averages.cost, money).into(),
        triangles: text(averages.triangles, number).into(),
        ..RankRow::default()
    }
}

fn ranked(row: RankRow, rank: &Rank, place: u32, leads: bool, share: f32) -> RankRow {
    RankRow {
        place: place.to_string().into(),
        leads,
        close: rank.close,
        score: words::whole(rank.score).into(),
        quality: words::whole(rank.quality).into(),
        by_quality: rank.quality as f32 / 100.0 * share,
        by_speed: rank.speed as f32 / 100.0 * (1.0 - share),
        ..row
    }
}

/// What there is to say about the review that is not there yet.
fn now(
    app: &App,
    icons: &Icons,
    experiment: &Experiment,
    running: bool,
    is_placed: bool,
) -> ReviewNow {
    let counts = Counts::of(experiment);
    let is_built = counts.is_finished();
    let Some(review) = reviews::pending(experiment, running) else {
        if is_placed {
            return ReviewNow::default();
        }
        let (title, text) = words::no_review(counts);
        return ReviewNow {
            there: true,
            invites: is_built,
            title: title.into(),
            text: text.into(),
            action: if is_built && counts.done > 0 {
                "Review the results"
            } else {
                ""
            }
            .into(),
            ..ReviewNow::default()
        };
    };
    let spent = is_built && reviews::is_spent(review, running);
    let halted = spent || is_built && words::is_review_halted(review, running);
    let live = is_built && running && review.state == ReviewState::Reviewing;
    let (title, text) = words::pending_review(review, running, is_built);
    let seconds = app.now().saturating_sub(review.started.unwrap_or(0));
    ReviewNow {
        there: true,
        invites: false,
        icon: if live {
            icons.get_eye()
        } else if halted && !reviews::is_new(review) {
            icons.get_alert()
        } else {
            icons.get_clock()
        },
        title: title.into(),
        text: text.into(),
        live,
        pass: if live {
            words::pass(review)
        } else {
            String::new()
        }
        .into(),
        share: review.passes as f32 / PASSES as f32,
        time: if live {
            duration(seconds as f64)
        } else {
            String::new()
        }
        .into(),
        action: if spent && !running {
            "Ask for a new review"
        } else if halted && !running {
            "Ask another reviewer"
        } else {
            ""
        }
        .into(),
    }
}
