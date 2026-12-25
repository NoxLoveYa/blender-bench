//! The user's own ranking and notes: a grade from 1 to 10 for each result. Each goes by its letter; who made it shows
//! only when nothing is blind any more, or when the user asks for the names of a benchmark that never was.

mod keep;
mod merge;
mod order;

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use bench::figures::{Counts, human_ranking};
use bench::{Experiment, Judgement, Run, State as RunState, letter};
use slint::{ComponentHandle as _, ModelRc, SharedString, VecModel};

use super::turn::Held;
use super::{update, update_by};
use crate::App;
use crate::app::Ask;
use crate::pictures::Want;
use crate::reviews;
use crate::ui::{
    Benchmark, Keep, Note, NoteText, Rank, RankPicture, RankTile, RankView, ReferencePlace, Screen,
    VersionNotes,
};
use crate::viewport;
use crate::words;
use keep::{Page, Said};
use merge::{Field, Side};

/// Of the width of a tile to its height, for the choice of how many stand side by side: a wide one shows no more of
/// the model.
const WIDE: f32 = 1.25;

#[derive(Default)]
pub struct State {
    tiles: Rc<VecModel<RankTile>>,
    strip: Rc<VecModel<RankTile>>,
    large: Rc<VecModel<RankTile>>,
    versions: Rc<VecModel<VersionNotes>>,
    /// Of each version, in the same order.
    builds: RefCell<Vec<Rc<VecModel<RankTile>>>>,
    now: RefCell<Now>,
    /// The run another screen asked for, until its letter is known.
    wanted: RefCell<Option<String>>,
    /// The flat pictures that were asked for last.
    asked: RefCell<Vec<Want>>,
    /// The view whose viewports are on the screen.
    arranged: Cell<Option<RankView>>,
    keep: keep::State,
}

#[derive(Default)]
struct Now {
    view: RankView,
    /// The two large ones, by their letters, and which of them is meant.
    shown: [usize; 2],
    side: usize,
    /// By `RankPicture`.
    sizes: [(u32, u32); 3],
    held: Held,
    /// The user asked for the names of one that is not blind.
    names: bool,
    trouble: String,
}

pub fn connect(app: &App) {
    let window = app.window();
    let rank = window.global::<Rank>();
    let state = app.rank();
    rank.set_tiles(ModelRc::from(state.tiles.clone()));
    rank.set_strip(ModelRc::from(state.strip.clone()));
    rank.set_large(ModelRc::from(state.large.clone()));
    rank.set_versions(ModelRc::from(state.versions.clone()));
    let this = app.clone();
    rank.on_sized(move |kind, width, height| {
        let size = (width as u32, height as u32);
        let old = std::mem::replace(&mut this.rank().now.borrow_mut().sizes[kind as usize], size);
        if old != size {
            load(&this);
            draw_tiles(&this);
        }
    });
    let this = app.clone();
    rank.on_view_picked(move |view| show_view(&this, view));
    let this = app.clone();
    rank.on_opened(move |i| show_result(&this, i as usize));
    let this = app.clone();
    rank.on_stepped(move |by| step(&this, by as isize));
    let this = app.clone();
    rank.on_side_picked(move |side| {
        let old = std::mem::replace(&mut this.rank().now.borrow_mut().side, side as usize);
        if old != side as usize {
            keep::rest(&this);
            draw(&this);
        }
    });
    let this = app.clone();
    rank.on_graded(move |i, grade| {
        grade_result(
            &this,
            i as usize,
            u8::try_from(grade).ok().filter(|g| *g > 0),
        );
    });
    let this = app.clone();
    rank.on_grade_settled(move |i, choice| {
        if let Some(run) = run_at(&this, i as usize) {
            settle(&this, &Field::Grade(run), choice);
        }
    });
    let this = app.clone();
    rank.on_key(move |text, shift, control| key(&this, &text, shift, control));
    rank.on_across(|count, width, height, least| {
        across(count.max(0) as usize, (width, height), least) as i32
    });
    let this = app.clone();
    rank.on_typed(move |note, i, text| {
        if let Some(field) = field(&this, note, i as usize) {
            keep::change(&this, |page| {
                field.write(&mut page.mine, &text);
                page.writing = Some(field);
            });
            draw_status(&this);
            draw_tiles(&this);
        }
    });
    let this = app.clone();
    rank.on_settled(move |note, i, choice| {
        if let Some(field) = field(&this, note, i as usize) {
            settle(&this, &field, choice);
        }
    });
    let this = app.clone();
    rank.on_names_toggled(move |on| {
        {
            let mut now = this.rank().now.borrow_mut();
            now.names = on;
            if !on && now.view == RankView::Versions {
                now.view = RankView::One;
            }
        }
        draw(&this);
    });
    let this = app.clone();
    rank.on_action_clicked(move || show_dispute(&this));
    let this = app.clone();
    rank.on_submitted(move || ask_to_submit(&this));
    let this = app.clone();
    rank.on_skipped(move || {
        let ask = Ask {
            title: "Show the names without ranking?",
            text: "You see who made each result. You can still grade them afterwards, but that ranking is not blind.",
            main: "Show the names",
            cancel: "Stay blind",
            ..Ask::default()
        };
        this.ask(&ask, |app, _| keep::skip(app, |_| ()));
    });
}

/// Every build ended, and at least one has pictures.
pub fn is_ready(experiment: &Experiment) -> bool {
    let counts = Counts::of(experiment);
    counts.is_finished() && counts.done > 0
}

/// Another benchmark is open now.
pub fn opened(app: &App) {
    keep::leave(app);
    let state = app.rank();
    {
        let mut now = state.now.borrow_mut();
        *now = Now {
            shown: [0, 1],
            sizes: now.sizes,
            ..Now::default()
        };
    }
    state.asked.take();
    state.arranged.take();
    let window = app.window();
    let rank = window.global::<Rank>();
    rank.set_at(0.0);
    rank.set_versions_at(0.0);
    rank.set_loaded(false);
    rank.set_reference_place(ReferencePlace::Corner);
    // Names of the one before must not stay behind a blind one.
    rank.set_named(false);
    rank.set_overall(NoteText::default());
    state.tiles.set_vec(Vec::new());
    state.strip.set_vec(Vec::new());
    state.large.set_vec(Vec::new());
    state.versions.set_vec(Vec::new());
}

/// Another screen shows. What was written is saved.
pub fn left(app: &App) {
    keep::leave(app);
    app.rank().asked.take();
    app.rank().arranged.take();
    viewport::left(app);
}

/// Before the process ends.
pub fn is_saving(app: &App) -> bool {
    app.rank().keep.is_busy()
}

/// Texts that could not be saved are only here.
pub fn has_lost(app: &App) -> bool {
    app.rank().keep.has_lost()
}

/// Somebody deleted the open benchmark. True: it had grades or texts that are not saved, and they are kept.
pub fn gone(app: &App) -> bool {
    keep::gone(app)
}

/// The user removed this benchmark: texts of it that could not be saved go with it.
pub fn forget(app: &App, id: &str) {
    app.rank().keep.forget(id);
}

/// This result, large, with its notes.
pub fn open_run(app: &App, run: String) {
    app.rank().wanted.replace(Some(run));
    app.window().global::<Rank>().set_notes(1);
    app.go(Screen::Rank);
}

fn failed(app: &App, trouble: &str) {
    app.rank().now.borrow_mut().trouble = trouble.into();
    draw(app);
}

/// What the page is made of. `None` while it is not read.
fn read<R>(app: &App, read: impl FnOnce(&Experiment, &Page) -> R) -> Option<R> {
    app.data(|data| {
        let experiment = data.opened()?;
        let page = |page: &Page| (page.id == experiment.id).then(|| read(experiment, page));
        app.rank().keep.page(page)?
    })
}

fn is_named(app: &App, experiment: &Experiment, page: &Page) -> bool {
    let decided = page.stored.ranked.is_some() || page.stored.skipped.is_some();
    decided || (!experiment.human_first && app.rank().now.borrow().names)
}

fn run_at(app: &App, index: usize) -> Option<String> {
    read(app, |_, page| page.mine.labels.get(index).cloned())?
}

fn field(app: &App, note: Note, index: usize) -> Option<Field> {
    let version = || app.data(|d| Some(d.opened()?.versions.get(index)?.id.clone()));
    Some(match note {
        Note::Better => Field::Run(run_at(app, index)?, Side::Better),
        Note::Worse => Field::Run(run_at(app, index)?, Side::Worse),
        Note::VersionBetter => Field::Version(version()?, Side::Better),
        Note::VersionWorse => Field::Version(version()?, Side::Worse),
        Note::Overall => Field::Overall,
    })
}

// ---- What the user does ----

fn show_view(app: &App, view: RankView) {
    keep::rest(app);
    app.rank().now.borrow_mut().view = view;
    draw(app);
}

/// Large: alone, or on the side that is meant.
fn show_result(app: &App, index: usize) {
    keep::rest(app);
    {
        let mut now = app.rank().now.borrow_mut();
        let side = now.side;
        if now.view != RankView::Two {
            now.view = RankView::One;
        }
        if now.shown[1 - side] == index {
            if now.view == RankView::Two {
                // It is there already.
                now.side = 1 - side;
            } else {
                now.shown[1 - side] = now.shown[side];
                now.shown[side] = index;
            }
        } else {
            now.shown[side] = index;
        }
    }
    draw(app);
}

/// The next letter in place of the one that is meant.
fn step(app: &App, by: isize) {
    let count = read(app, |_, page| page.mine.labels.len()).unwrap_or(0) as isize;
    if count == 0 {
        return;
    }
    let next = {
        let now = app.rank().now.borrow();
        let mut next = (now.shown[now.side] as isize + by).rem_euclid(count);
        if now.view == RankView::Two && next == now.shown[1 - now.side] as isize {
            next = (next + by).rem_euclid(count);
        }
        next as usize
    };
    show_result(app, next);
}

/// `None` takes the grade back. The first grade of a result leads on to the next one without.
fn grade_result(app: &App, index: usize, grade: Option<u8>) {
    let Some(Some((run, old))) = read(app, |_, page| {
        let run = page.mine.labels.get(index)?.clone();
        let old = page.mine.grade(&run);
        page.stored.ranked.is_none().then_some((run, old))
    }) else {
        return;
    };
    if grade == old {
        return;
    }
    let field = Field::Grade(run.clone());
    keep::change(app, |page| {
        page.settle(&field, Keep::Mine);
        merge::set_grade(&mut page.mine, &run, grade);
    });
    let is_one = app.rank().now.borrow().view == RankView::One;
    let next = read(app, |_, page| ungraded_after(&page.grades(), index)).flatten();
    match next {
        Some(next) if is_one && old.is_none() => show_result(app, next),
        _ => draw(app),
    }
}

/// The next result without a grade, on from this one and then from the first.
fn ungraded_after(grades: &[Option<u8>], index: usize) -> Option<usize> {
    let count = grades.len();
    (1..count)
        .map(|by| (index + by) % count)
        .find(|i| grades[*i].is_none())
}

fn key(app: &App, text: &str, shift: bool, control: bool) -> bool {
    use slint::platform::Key;
    let is = |key: Key| text == SharedString::from(key).as_str();
    let view = app.rank().now.borrow().view;
    if view == RankView::Versions {
        return false;
    }
    if viewport::key(app, text, shift, control) {
        return true;
    }
    if control {
        return false;
    }
    let is_large = view != RankView::Overview;
    let meant = {
        let now = app.rank().now.borrow();
        now.shown[now.side]
    };
    if is_large && (is(Key::LeftArrow) || is(Key::RightArrow)) {
        step(app, if is(Key::LeftArrow) { -1 } else { 1 });
        return true;
    }
    if is_large && (is(Key::Backspace) || is(Key::Delete)) {
        grade_result(app, meant, None);
        return true;
    }
    let mut letters = text.chars();
    let (Some(first), None) = (letters.next(), letters.next()) else {
        return false;
    };
    if let Some(number) = first.to_digit(10) {
        if is_large {
            grade_result(
                app,
                meant,
                Some(if number == 0 { 10 } else { number as u8 }),
            );
        }
        return is_large;
    }
    let count = read(app, |_, page| page.mine.labels.len()).unwrap_or(0);
    let asked = first.to_uppercase().to_string();
    match (0..count).find(|i| letter(*i) == asked) {
        Some(index) => {
            show_result(app, index);
            true
        }
        None => false,
    }
}

fn settle(app: &App, field: &Field, choice: Keep) {
    keep::change(app, |page| page.settle(field, choice));
    draw(app);
}

/// The first grade or note that waits for a choice.
fn show_dispute(app: &App) {
    let first = read(app, |_, page| {
        let field = page.disputed.first()?;
        let at = match field {
            Field::Grade(run) | Field::Run(run, _) => {
                page.mine.labels.iter().position(|l| l == run)
            }
            _ => None,
        };
        Some((at, matches!(field, Field::Run(..))))
    });
    match first.flatten() {
        Some((Some(index), is_note)) => {
            if is_note {
                app.window().global::<Rank>().set_notes(1);
                app.rank().now.borrow_mut().view = RankView::One;
            }
            if app.rank().now.borrow().view != RankView::Two {
                app.rank().now.borrow_mut().view = RankView::One;
            }
            show_result(app, index);
        }
        Some((None, _)) => {
            app.rank().now.borrow_mut().names = true;
            show_view(app, RankView::Versions);
        }
        None => {}
    }
}

fn ask_to_submit(app: &App) {
    // Not while a result has two grades: the stored one would be fixed.
    let seen = read(app, |_, page| {
        missing(page).is_empty().then(|| page.grades())
    });
    let Some(seen) = seen.flatten() else {
        return;
    };
    let ask = Ask {
        title: "Finish the ranking?",
        text: words::FINISH,
        main: "Finish",
        cancel: "Not yet",
        ..Ask::default()
    };
    app.ask(&ask, |app, _| {
        keep::submit(app, seen, |app| show_view(app, RankView::Versions));
    });
}

/// Why it cannot be finished; "" when it can.
fn missing(page: &Page) -> String {
    let disputed = |f: &&Field| matches!(f, Field::Grade(_));
    let disputed = page.disputed.iter().filter(disputed).count();
    let left = page.grades().iter().filter(|g| g.is_none()).count();
    if left > 0 {
        words::ungraded(left)
    } else if disputed > 0 {
        "Choose between two grades first".into()
    } else {
        String::new()
    }
}

// ---- What shows ----

/// With what a look at the store brought.
pub fn redraw(app: &App) {
    let (id, ready, stored) = app.data(|d| {
        d.opened().map_or((None, false, None), |e| {
            (Some(e.id.clone()), is_ready(e), e.judgement.clone())
        })
    });
    keep::refreshed(app, stored.as_ref());
    if let Some(id) = id.filter(|id| ready && !app.rank().keep.has(id)) {
        app.rank().now.borrow_mut().trouble.clear();
        keep::open(app, id, |app| {
            begin(app);
            find_wanted(app);
            draw(app);
        });
    } else {
        find_wanted(app);
    }
    draw(app);
}

/// It opens where the user goes on: at the first result without a grade, or with what the finished ranking came to.
fn begin(app: &App) {
    let first = read(app, |_, page| {
        let first = page.grades().iter().position(Option::is_none);
        (first, page.stored.ranked.is_some())
    });
    let Some((first, is_ranked)) = first else {
        return;
    };
    let mut now = app.rank().now.borrow_mut();
    now.side = 0;
    now.view = if is_ranked {
        RankView::Versions
    } else {
        now.shown = [first.unwrap_or(0), usize::MAX];
        RankView::One
    };
}

/// The run another screen asked for, now that its letter is known.
fn find_wanted(app: &App) {
    let wanted = app.rank().wanted.borrow().clone();
    let at = wanted.and_then(|run| {
        read(app, |_, page| {
            page.mine.labels.iter().position(|l| *l == run)
        })
    });
    if let Some(at) = at {
        app.rank().wanted.take();
        if let Some(at) = at {
            show_result(app, at);
        }
    }
}

pub fn draw(app: &App) {
    let window = app.window();
    let rank = window.global::<Rank>();
    let shown = read(app, |experiment, page| {
        let named = is_named(app, experiment, page);
        let editable = page.stored.ranked.is_none();
        let mut now = app.rank().now.borrow_mut();
        if !named && now.view == RankView::Versions {
            now.view = RankView::One;
        }
        let count = page.mine.labels.len();
        let side = now.side;
        now.shown[side] = now.shown[side].min(count.saturating_sub(1));
        if now.shown[1 - side] >= count || now.shown[0] == now.shown[1] {
            now.shown[1 - side] = (now.shown[side] + 1) % count.max(1);
        }
        rank.set_named(named);
        let decided = !editable || page.stored.skipped.is_some();
        rank.set_open(!experiment.human_first && !decided);
        rank.set_editable(editable);
        rank.set_missing(missing(page).into());
        rank.set_side(side as i32);
        (now.view, models(experiment, page, &now))
    });
    let is_read = shown.is_some();
    // A screen that is not there has no viewports: this is also called when its benchmark changes.
    if let Some((view, (runs, ahead))) = shown.filter(|_| app.screen() == Screen::Rank) {
        if app.rank().arranged.replace(Some(view)) != Some(view) {
            viewport::rearranged(app);
        }
        rank.set_view(view);
        viewport::show(app, runs, ahead);
    }
    rank.set_loaded(is_read);
    let trouble = app.rank().now.borrow().trouble.clone();
    let (title, text) = app.data(|d| match d.opened() {
        Some(e) if !is_ready(e) => words::nothing_to_rank(Counts::of(e)),
        _ if trouble.is_empty() => Default::default(),
        _ => ("The ranking could not be read", trouble),
    });
    rank.set_trouble(title.into());
    rank.set_trouble_text(text.into());
    draw_status(app);
    load(app);
    draw_tiles(app);
}

/// The runs in the viewports of this view, and those that may come next.
fn models(experiment: &Experiment, page: &Page, now: &Now) -> (Vec<Run>, Vec<Run>) {
    let runs = by_letter(experiment, page);
    let of = |all: Vec<usize>| -> Vec<Run> {
        let run = |i: usize| runs.get(i).copied().flatten().cloned();
        all.into_iter().filter_map(run).collect()
    };
    match now.view {
        RankView::Versions => Default::default(),
        RankView::Overview => (of((0..runs.len()).collect()), Vec::new()),
        _ => {
            let shown = large(now);
            let (at, count) = (now.shown[now.side], runs.len().max(1));
            let mut ahead = Vec::new();
            let next = ungraded_after(&page.grades(), at);
            for next in next.into_iter().chain([at + 1, at + count - 1]) {
                let next = next % count;
                if !shown.contains(&next) && !ahead.contains(&next) {
                    ahead.push(next);
                }
            }
            (of(shown), of(ahead))
        }
    }
}

/// The line at the top: how far it is, and whether all is saved.
fn draw_status(app: &App) {
    let window = app.window();
    let rank = window.global::<Rank>();
    let said = app.rank().keep.said();
    let line = read(app, |experiment, page| {
        if let Some(first) = page.disputed.first() {
            let now = app.rank().now.borrow();
            let on_screen = match first {
                Field::Grade(run) | Field::Run(run, _) => {
                    let index = page.mine.labels.iter().position(|l| l == run);
                    let is_note = matches!(first, Field::Run(..));
                    index.is_some_and(|i| large(&now).contains(&i))
                        && (!is_note || (now.view == RankView::One && rank.get_notes() == 1))
                }
                _ => now.view == RankView::Versions,
            };
            let action = if on_screen { "" } else { "Look at it" };
            return (words::disputed(page.disputed.len()), true, action);
        }
        let grades = page.grades();
        let mut line = if page.stored.ranked.is_some() {
            words::own_kind(page.stored.blind).into()
        } else {
            words::graded(grades.iter().flatten().count(), grades.len())
        };
        // Said once it is decided; before that the user only looks.
        if page.stored.ranked.is_none() && page.stored.skipped.is_some() {
            line += ", not blind";
        } else if page.stored.ranked.is_none() && !experiment.human_first {
            line += ", counts as not blind";
        }
        match said {
            Said::Nothing => (line, false, ""),
            Said::Saved => (format!("{line}. Saved"), false, ""),
            Said::Failed => (format!("Not saved yet. {line}"), true, ""),
        }
    });
    let (sub, alert, action) = line.unwrap_or_default();
    rank.set_sub(sub.into());
    rank.set_alert(alert);
    rank.set_action(action.into());
}

fn note(page: &Page, field: &Field) -> NoteText {
    let disputed = page.disputed.contains(field);
    NoteText {
        text: field.text(&page.mine).into(),
        disputed,
        theirs: if disputed {
            field.text(&page.stored)
        } else {
            ""
        }
        .into(),
    }
}

/// The runs in the order of their letters. One that is gone has none.
fn by_letter<'a>(experiment: &'a Experiment, page: &Page) -> Vec<Option<&'a Run>> {
    let run = |id: &String| experiment.runs.iter().find(|r| r.id == *id);
    page.mine.labels.iter().map(run).collect()
}

/// The letters that are shown large.
fn large(now: &Now) -> Vec<usize> {
    match now.view {
        RankView::One => vec![now.shown[now.side]],
        RankView::Two if now.shown[0] == now.shown[1] => vec![now.shown[0]],
        RankView::Two => now.shown.to_vec(),
        _ => Vec::new(),
    }
}

/// All letters by their grades, the best first, or by their places; then those without, from here on.
fn by_grade(page: &Page) -> (Vec<usize>, usize) {
    let standing = |i: &usize| {
        let run = &page.mine.labels[*i];
        if page.has_places() {
            order::at(&page.mine.order, run)
        } else {
            page.mine.grade(run).map(|grade| 10 - grade as usize)
        }
    };
    let every = 0..page.mine.labels.len();
    let (mut all, left): (Vec<_>, Vec<_>) = every.partition(|i| standing(i).is_some());
    all.sort_by_key(standing);
    let graded = all.len();
    all.extend(left);
    (all, graded)
}

/// The name of the place that keeps this picture until the next one is there.
fn place(kind: RankPicture, index: usize) -> String {
    format!("{kind:?} {index}")
}

/// The small flat pictures on the screen now: where each stands, and what is there.
fn placed(app: &App, experiment: &Experiment, page: &Page, now: &Now) -> Vec<(String, Want)> {
    let want = |kind: RankPicture, path: PathBuf| {
        let (width, height) = now.sizes[kind as usize];
        Want {
            path,
            width,
            height,
            padded: false,
        }
    };
    let mut all = Vec::new();
    if matches!(now.view, RankView::One | RankView::Two)
        && let Some(reference) = viewport::angle(app).reference(experiment)
    {
        let kind = RankPicture::Reference;
        all.push((place(kind, 0), want(kind, reference.path)));
    }
    let kind = match now.view {
        RankView::Overview => return all,
        RankView::Versions => RankPicture::Build,
        _ => RankPicture::Tile,
    };
    let views = &experiment.case.views;
    // They do not turn with the models: that would be a lot to look at.
    let camera = viewport::first_angle(app);
    let runs = by_letter(experiment, page).into_iter().enumerate();
    all.extend(runs.filter_map(|(i, run)| {
        let path = camera.picture(views, run?);
        Some((place(kind, i), want(kind, path)))
    }));
    all
}

/// Asks for the flat pictures. True: they are others than those asked for last.
fn load(app: &App) -> bool {
    let wants = read(app, |experiment, page| {
        let now = app.rank().now.borrow();
        let small = placed(app, experiment, page, &now);
        let mut wants = viewport::wants(app);
        wants.extend(small.into_iter().map(|(_, want)| want));
        let mut known = std::collections::HashSet::new();
        wants.retain(|w| w.width > 0 && known.insert(w.clone()));
        wants
    });
    let wants = wants.unwrap_or_default();
    app.want(wants.clone());
    app.rank().asked.replace(wants.clone()) != wants
}

/// The models turned: the reference and the flat pictures go with them.
pub fn camera_moved(app: &App) {
    if load(app) {
        draw_tiles(app);
    }
}

/// The small pictures and the texts of the view.
pub fn draw_tiles(app: &App) {
    let window = app.window();
    let rank = window.global::<Rank>();
    let state = app.rank();
    read(app, |experiment, page| {
        let named = is_named(app, experiment, page);
        let mut now = state.now.borrow_mut();
        let now = &mut *now;
        let mut pictures = std::collections::HashMap::new();
        for (place, want) in placed(app, experiment, page, now) {
            pictures.insert(place.clone(), now.held.show(app, &place, &want));
        }
        now.held.keep(|place| pictures.contains_key(place));

        let runs = by_letter(experiment, page);
        let is_large = large(now);
        let tile = |kind: RankPicture, index: usize| {
            let run = runs[index];
            let id = &page.mine.labels[index];
            let version = run.and_then(|r| experiment.versions.iter().find(|v| v.id == r.version));
            let version = version.filter(|_| named);
            let shown = pictures.get(&place(kind, index)).cloned();
            let shown = shown.unwrap_or_default();
            let grade = page.mine.grade(id);
            let (mark, said) = standing(page, id);
            let theirs = page.stored.grade(id);
            let disputed = page.disputed.contains(&Field::Grade(id.clone()));
            let [dispute, keep, take] = if disputed {
                words::two_grades(grade, theirs)
            } else {
                Default::default()
            };
            let better = note(page, &Field::Run(id.clone(), Side::Better));
            let worse = note(page, &Field::Run(id.clone(), Side::Worse));
            RankTile {
                index: index as i32,
                letter: letter(index).into(),
                name: version.map_or("", |v| v.title.as_str()).into(),
                run: match (version, run) {
                    (Some(_), Some(run)) => words::run(run.number),
                    _ => String::new(),
                }
                .into(),
                grade: grade.unwrap_or(0).into(),
                mark: mark.into(),
                said: said.into(),
                dispute: dispute.into(),
                keep: keep.into(),
                take: take.into(),
                noted: !better.text.is_empty() || !worse.text.is_empty(),
                better,
                worse,
                shown: is_large.contains(&index),
                starts: false,
                picture: shown.image,
                ground: shown.ground,
            }
        };
        // The pictures of the overview are its viewports.
        let is_there = |i: &usize| runs[*i].is_some();
        let tiles = if now.view == RankView::Overview {
            let every = (0..runs.len()).filter(is_there);
            every.map(|i| tile(RankPicture::Tile, i)).collect()
        } else {
            Vec::new()
        };
        update(&state.tiles, tiles);
        let (all, graded) = by_grade(page);
        let strip = all.into_iter().enumerate().map(|(at, i)| RankTile {
            starts: at == graded,
            ..tile(RankPicture::Tile, i)
        });
        update(&state.strip, strip.collect());
        let shown = is_large.iter().copied().filter(|i| *i < runs.len());
        let shown = shown.map(|i| tile(RankPicture::Tile, i)).collect();
        // By the letter: the fields of one result never become those of another.
        update_by(&state.large, shown, |t: &RankTile| t.index);

        let reference = viewport::angle(app).reference(experiment);
        rank.set_has_reference(reference.is_some());
        rank.set_reference_line(reference.map(|r| r.line).unwrap_or_default().into());
        let shown = pictures.get(&place(RankPicture::Reference, 0)).cloned();
        let shown = shown.unwrap_or_default();
        rank.set_reference(shown.image);
        rank.set_reference_ground(shown.ground);

        rank.set_overall(note(page, &Field::Overall));
        let versions = if named && now.view == RankView::Versions {
            versions(app, experiment, page, |i| tile(RankPicture::Build, i))
        } else {
            Vec::new()
        };
        update(&state.versions, versions);
    });
}

/// What this result has, short and for assistive technology.
fn standing(page: &Page, run: &str) -> (String, String) {
    if page.has_places() {
        let order = &page.mine.order;
        let place = order::at(order, run).map(|at| words::place(order::number(order, at)));
        return match place {
            Some(place) => (place.clone(), place),
            None => (String::new(), "without a place".into()),
        };
    }
    match page.mine.grade(run) {
        Some(grade) => (grade.to_string(), format!("grade {grade}")),
        None => (String::new(), "no grade yet".into()),
    }
}

/// The best first, as far as there is a best.
fn versions(
    app: &App,
    experiment: &Experiment,
    page: &Page,
    tile: impl Fn(usize) -> RankTile,
) -> Vec<VersionNotes> {
    let ranks = human_ranking(experiment, &page.mine);
    let rank_of = |version: &str| ranks.iter().position(|r| r.version == version);
    let mut sorted: Vec<_> = experiment.versions.iter().enumerate().collect();
    sorted.sort_by_key(|(_, v)| rank_of(&v.id).unwrap_or(usize::MAX));
    let mut builds = app.rank().builds.borrow_mut();
    builds.resize_with(experiment.versions.len(), Rc::default);
    let one = |((index, version), model): ((usize, &bench::Version), &Rc<VecModel<RankTile>>)| {
        let of_version = || {
            let runs = experiment.runs.iter();
            runs.filter(|r| r.version == version.id)
        };
        let labels = page.mine.labels.iter().enumerate();
        let tiles = labels.filter(|(_, id)| of_version().any(|r| r.id == **id));
        update(model, tiles.map(|(i, _)| tile(i)).collect());
        let rank = rank_of(&version.id).map(|at| &ranks[at]);
        let is_out = reviews::is_out(experiment, &version.id);
        let failed = of_version().filter(|r| r.outcome.state == RunState::Failed);
        let failed = failed.count();
        VersionNotes {
            index: index as i32,
            title: version.title.as_str().into(),
            line: words::version_then(version).into(),
            standing: if is_out {
                "Left out".into()
            } else {
                rank.map(words::own_standing).unwrap_or_default().into()
            },
            failed: rank
                .filter(|r| !is_out && r.mean_grade.is_some())
                .map(|_| words::failed_as_nothing(failed))
                .unwrap_or_default()
                .into(),
            better: note(page, &Field::Version(version.id.clone(), Side::Better)),
            worse: note(page, &Field::Version(version.id.clone(), Side::Worse)),
            builds: ModelRc::from(model.clone()),
        }
    };
    sorted.into_iter().zip(builds.iter()).map(one).collect()
}

/// How many tiles stand side by side so that they are as large as they can be. When they get smaller than `least`, so
/// many that they are about that large, and the rest is scrolled to.
fn across(count: usize, (width, height): (f32, f32), least: f32) -> usize {
    const GAP: f32 = 12.0;
    let size = |across: usize| {
        let down = count.div_ceil(across);
        let wide = (width - (across - 1) as f32 * GAP) / across as f32;
        let high = (height - (down - 1) as f32 * GAP) / down as f32;
        // Of equal ones those that fill more of the window.
        (wide / WIDE).min(high) + (wide * high).max(0.0).sqrt() / 1000.0
    };
    let best = (1..=count).max_by(|a, b| size(*a).total_cmp(&size(*b)));
    let fits = ((width + GAP) / (least * WIDE + GAP)).floor().max(1.0) as usize;
    match best {
        Some(best) if size(best) >= least => best,
        _ => fits.min(count.max(1)),
    }
}

/// The way there from the other screens of the benchmark; "" when there is nothing to rank.
pub fn way(experiment: &Experiment) -> &'static str {
    let judgement = experiment.judgement.as_ref();
    let is_begun = |j: &Judgement| !j.grades.is_empty() || j.has_notes();
    match judgement {
        _ if !is_ready(experiment) => "",
        Some(j) if j.ranked.is_some() => "Your ranking",
        Some(j) if is_begun(j) => "Go on ranking",
        _ => "Rank yourself",
    }
}

/// What the user said of a run, for its details.
#[derive(Default)]
pub struct OfRun {
    /// The way to write; "" when there is nothing to rank.
    pub action: &'static str,
    pub line: String,
    pub better: String,
    pub worse: String,
}

pub fn of_run(experiment: &Experiment, run: &Run) -> OfRun {
    if !is_ready(experiment) || run.outcome.state != RunState::Done {
        return OfRun::default();
    }
    let none = OfRun {
        action: "Write notes",
        ..OfRun::default()
    };
    let Some(judgement) = &experiment.judgement else {
        return none;
    };
    let submitted = judgement.ranked.is_some();
    let place = order::at(&judgement.order, &run.id);
    let place = place.map(|at| order::number(&judgement.order, at));
    let place = place.map(|place| words::own_place(place, judgement.labels.len()));
    let grade = judgement.grade(&run.id).map(words::own_grade);
    let note = judgement.runs.iter().find(|n| n.run == run.id);
    OfRun {
        action: if note.is_some() {
            "Edit your notes"
        } else {
            none.action
        },
        line: grade.or(place).filter(|_| submitted).unwrap_or_default(),
        better: note.map(|n| n.better.trim().to_owned()).unwrap_or_default(),
        worse: note.map(|n| n.worse.trim().to_owned()).unwrap_or_default(),
    }
}

/// How the other screens tell of one that is still blind and does not run. While it runs, `live` does.
pub fn draw_hidden(app: &App, experiment: &Experiment) {
    let window = app.window();
    let benchmark = window.global::<Benchmark>();
    let hidden = experiment.hides_names();
    let counts = Counts::of(experiment);
    benchmark.set_hidden(hidden);
    benchmark.set_rankable(is_ready(experiment));
    benchmark.set_own(if hidden { "" } else { way(experiment) }.into());
    benchmark.set_hidden_share(counts.share());
    benchmark.set_hidden_count(words::progress(counts).into());
    if hidden {
        let (title, text) = words::hidden(experiment);
        benchmark.set_hidden_title(title.into());
        benchmark.set_hidden_text(text.into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_first_grade_leads_to_the_next_result_without_one() {
        let grades = [Some(4), None, Some(7), None];
        assert_eq!(ungraded_after(&grades, 1), Some(3));
        assert_eq!(ungraded_after(&grades, 3), Some(1));
        assert_eq!(ungraded_after(&[Some(4), None], 1), None);
        assert_eq!(ungraded_after(&[None], 0), None);
    }

    #[test]
    fn the_tiles_of_the_overview_are_as_large_as_fits() {
        let at = |count, width, height| across(count, (width, height), 230.0);
        assert_eq!(at(1, 1200.0, 670.0), 1);
        assert_eq!(at(4, 1200.0, 670.0), 2);
        assert_eq!(at(6, 1200.0, 670.0), 3);
        // More than fit: as many as are still large enough.
        assert_eq!(at(18, 1200.0, 670.0), 4);
        assert_eq!(at(0, 1200.0, 670.0), 1);
    }
}
