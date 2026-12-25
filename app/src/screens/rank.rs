//! The user's own ranking and notes. Each result goes by its letter; who made it shows only when nothing is blind any
//! more, or when the user asks for the names of a benchmark that never was.

mod keep;
mod merge;
mod order;

use std::cell::RefCell;
use std::rc::Rc;

use bench::figures::{Counts, HumanRank, human_ranking};
use bench::{Experiment, Judgement, Run, State as RunState, View, letter};
use slint::{ComponentHandle as _, ModelRc, SharedString, VecModel};

use super::turn::{Camera, FRAMES, Held};
use super::{shot, update, update_by};
use crate::App;
use crate::app::Ask;
use crate::pictures::Want;
use crate::reviews;
use crate::ui::{
    Benchmark, Choice, Keep, MenuRow, Note, NoteText, OrderLetter, Rank, RankPicture, RankTile,
    RankView, Screen, VersionNotes,
};
use crate::words;
use keep::{Page, Said};
use merge::{Field, Side};
use order::Order;

/// So much of the turn is loaded ahead: the memory for pictures holds more than that.
const AHEAD: usize = 110 << 20;

type Move = fn(&mut Order, &str);
/// A picture on the screen: the kind of its place, the name of that place, and what is there.
type Placed = (RankPicture, String, std::path::PathBuf);

#[derive(Default)]
pub struct State {
    tiles: Rc<VecModel<RankTile>>,
    large: Rc<VecModel<RankTile>>,
    letters: Rc<VecModel<OrderLetter>>,
    angles: Rc<VecModel<Choice>>,
    versions: Rc<VecModel<VersionNotes>>,
    /// Of each version, in the same order.
    builds: RefCell<Vec<Rc<VecModel<RankTile>>>>,
    now: RefCell<Now>,
    /// The run another screen asked for, until its letter is known.
    wanted: RefCell<Option<String>>,
    keep: keep::State,
}

#[derive(Default)]
struct Now {
    view: RankView,
    /// The two large ones, by their letters, and which of them was chosen last.
    shown: [usize; 2],
    last: usize,
    camera: Camera,
    /// By `RankPicture`.
    sizes: [(u32, u32); 4],
    held: Held,
    /// The user asked for the names of one that is not blind.
    names: bool,
    /// The orders before the changes made here.
    undo: Vec<Order>,
    /// What the rows of the open menu do, and to which run.
    moves: (String, Vec<Move>),
    trouble: String,
}

pub fn connect(app: &App) {
    let window = app.window();
    let rank = window.global::<Rank>();
    let state = app.rank();
    rank.set_tiles(ModelRc::from(state.tiles.clone()));
    rank.set_large(ModelRc::from(state.large.clone()));
    rank.set_letters(ModelRc::from(state.letters.clone()));
    rank.set_angles(ModelRc::from(state.angles.clone()));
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
    rank.on_turned(move |frame| turn(&this, Camera::turned(frame)));
    let this = app.clone();
    rank.on_angle_picked(move |i| {
        let at = this.data(|d| Camera::at_angle(&d.opened()?.case.views, i as usize));
        if let Some(camera) = at {
            turn(&this, camera);
        }
    });
    let this = app.clone();
    rank.on_view_picked(move |view| show_view(&this, view));
    let this = app.clone();
    rank.on_opened(move |i| show_result(&this, i as usize));
    let this = app.clone();
    rank.on_key(move |text| key(&this, &text));
    let this = app.clone();
    rank.on_placed(move |i| {
        change_order(&this, i as usize, |order, run| {
            order::put(order, run, usize::MAX);
        });
    });
    let this = app.clone();
    rank.on_tied(move |i| change_order(&this, i as usize, order::share_above));
    let this = app.clone();
    rank.on_moves_asked(move |i| ask_for_moves(&this, i as usize));
    let this = app.clone();
    rank.on_move_picked(move |i| {
        let (run, picked) = {
            let now = this.rank().now.borrow();
            (now.moves.0.clone(), now.moves.1.get(i as usize).copied())
        };
        if let Some(picked) = picked {
            change_order_of(&this, &run, picked);
        }
    });
    let this = app.clone();
    rank.on_undone(move || {
        let before = this.rank().now.borrow_mut().undo.pop();
        if let Some(before) = before {
            keep::change(&this, |page| page.mine.order = before);
            draw(&this);
        }
    });
    let this = app.clone();
    rank.on_order_settled(move |choice| settle(&this, &Field::Order, choice));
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
                now.view = RankView::All;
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
            text: "You see who made each result. You can still rank them afterwards, but that ranking is not blind.",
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

/// Another benchmark is open now: all its results, from the first angle of the case.
pub fn opened(app: &App) {
    keep::leave(app);
    let camera = app.data(|d| d.opened().map(|e| Camera::first(&e.case.views)));
    let mut now = app.rank().now.borrow_mut();
    *now = Now {
        camera: camera.unwrap_or_default(),
        shown: [0, 1],
        sizes: now.sizes,
        ..Now::default()
    };
    drop(now);
    let window = app.window();
    let rank = window.global::<Rank>();
    rank.set_at(0.0);
    rank.set_versions_at(0.0);
    rank.set_loaded(false);
    // Names of the one before must not stay behind a blind one.
    rank.set_named(false);
    rank.set_overall(NoteText::default());
    let state = app.rank();
    state.tiles.set_vec(Vec::new());
    state.large.set_vec(Vec::new());
    state.letters.set_vec(Vec::new());
    state.versions.set_vec(Vec::new());
}

/// Another screen shows. What was written is saved.
pub fn left(app: &App) {
    keep::leave(app);
}

/// Before the process ends.
pub fn is_saving(app: &App) -> bool {
    app.rank().keep.is_busy()
}

/// Texts that could not be saved are only here.
pub fn has_lost(app: &App) -> bool {
    app.rank().keep.has_lost()
}

/// Somebody deleted the open benchmark. True: it had texts that are not saved, and they are kept.
pub fn gone(app: &App) -> bool {
    keep::gone(app)
}

/// The user removed this benchmark: texts of it that could not be saved go with it.
pub fn forget(app: &App, id: &str) {
    app.rank().keep.forget(id);
}

/// One step back: from the large results to all of them. False: the screen itself is left.
pub fn back(app: &App) -> bool {
    let is_deep = app.rank().now.borrow().view != RankView::All;
    if is_deep {
        show_view(app, RankView::All);
    }
    is_deep
}

/// This result, large, with its notes.
pub fn open_run(app: &App, run: String) {
    app.rank().wanted.replace(Some(run));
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

/// Large: alone, or in place of the one of the two that was chosen before the other.
fn show_result(app: &App, index: usize) {
    keep::rest(app);
    {
        let mut now = app.rank().now.borrow_mut();
        let last = now.last;
        if now.view != RankView::Two {
            now.view = RankView::One;
            if now.shown[1 - last] == index {
                now.shown[1 - last] = now.shown[last];
            }
            now.shown[last] = index;
        } else if let Some(at) = now.shown.iter().position(|s| *s == index) {
            now.last = at;
        } else {
            now.shown[1 - last] = index;
            now.last = 1 - last;
        }
    }
    draw(app);
}

/// The next letter in place of the one chosen last.
fn step(app: &App, by: isize) {
    let count = read(app, |_, page| page.mine.labels.len()).unwrap_or(0) as isize;
    if count == 0 {
        return;
    }
    keep::rest(app);
    {
        let mut now = app.rank().now.borrow_mut();
        let last = now.last;
        let mut next = (now.shown[last] as isize + by).rem_euclid(count);
        let beside = now.shown[1 - last] as isize;
        if now.view == RankView::Two && next == beside {
            next = (next + by).rem_euclid(count);
        } else if next == beside {
            now.shown[1 - last] = now.shown[last];
        }
        now.shown[last] = next as usize;
    }
    draw(app);
}

fn key(app: &App, text: &str) -> bool {
    use slint::platform::Key;
    let is = |key: Key| text == SharedString::from(key).as_str();
    let is_large = matches!(app.rank().now.borrow().view, RankView::One | RankView::Two);
    if is_large && (is(Key::LeftArrow) || is(Key::RightArrow)) {
        step(app, if is(Key::LeftArrow) { -1 } else { 1 });
        return true;
    }
    let mut letters = text.chars();
    let (Some(first), None) = (letters.next(), letters.next()) else {
        return false;
    };
    if let Some(number) = first.to_digit(10).filter(|n| *n > 0) {
        let now = app.rank().now.borrow();
        let shown = (now.view == RankView::One).then(|| now.shown[now.last]);
        drop(now);
        if let Some(run) = shown.and_then(|i| run_at(app, i)) {
            change(app, |order| order::put(order, &run, number as usize));
            return true;
        }
        return false;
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

fn change_order(app: &App, index: usize, change: impl FnOnce(&mut Order, &str)) {
    if let Some(run) = run_at(app, index) {
        change_order_of(app, &run, change);
    }
}

fn change_order_of(app: &App, run: &str, how: impl FnOnce(&mut Order, &str)) {
    change(app, |order| how(order, run));
}

fn change(app: &App, change: impl FnOnce(&mut Order)) {
    let Some((mut order, true)) = read(app, |_, page| {
        (page.mine.order.clone(), page.stored.ranked.is_none())
    }) else {
        return;
    };
    let before = order.clone();
    change(&mut order);
    if order != before {
        app.rank().now.borrow_mut().undo.push(before);
        keep::change(app, |page| page.mine.order = order);
        draw(app);
    }
}

/// Only what would change something is offered.
fn ask_for_moves(app: &App, index: usize) {
    let Some(run) = run_at(app, index) else {
        return;
    };
    let moves = read(app, |_, page| {
        let order = &page.mine.order;
        let above = order::above(order, &run).map(|at| letters_of(page, &order[at]));
        let all: [(String, bool, Move); 5] = [
            ("Make it the favourite".into(), false, |order, run| {
                order::put(order, run, 1);
            }),
            ("One place up".into(), false, order::up),
            ("One place down".into(), false, order::down),
            (
                format!("Same place as {}", above.unwrap_or_default()),
                false,
                order::share_above,
            ),
            ("Take it out of the order".into(), true, order::take_out),
        ];
        let does = |change: Move| {
            let mut after = order.clone();
            change(&mut after, &run);
            after != *order
        };
        let row = |(text, gap, change): (String, bool, Move)| {
            let row = MenuRow {
                text: text.into(),
                gap,
                ..MenuRow::default()
            };
            (row, change)
        };
        let moves = all.into_iter().filter(|(_, _, change)| does(*change));
        moves.map(row).unzip::<_, _, Vec<_>, Vec<_>>()
    });
    if let Some((rows, moves)) = moves {
        app.window()
            .global::<Rank>()
            .set_moves(ModelRc::from(rows.as_slice()));
        app.rank().now.borrow_mut().moves = (run, moves);
    }
}

fn settle(app: &App, field: &Field, choice: Keep) {
    keep::change(app, |page| page.settle(field, choice));
    if *field == Field::Order {
        app.rank().now.borrow_mut().undo.clear();
    }
    draw(app);
}

/// The first note that waits for a choice.
fn show_dispute(app: &App) {
    let first = read(app, |_, page| {
        let mut disputed = page.disputed.iter();
        let field = disputed.find(|f| **f != Field::Order)?;
        Some(match field {
            Field::Run(run, _) => page.mine.labels.iter().position(|l| l == run),
            _ => None,
        })
    });
    match first.flatten() {
        Some(Some(index)) => {
            app.rank().now.borrow_mut().view = RankView::One;
            show_result(app, index);
        }
        Some(None) => {
            app.rank().now.borrow_mut().names = true;
            show_view(app, RankView::Versions);
        }
        None => {}
    }
}

fn ask_to_submit(app: &App) {
    // Not while there are two orders: the stored one would be submitted.
    let Some((seen, left)) = read(app, |_, page| {
        let order = &page.mine.order;
        let left = page.mine.labels.len() - order.iter().map(Vec::len).sum::<usize>();
        (!page.disputed.contains(&Field::Order)).then(|| (order.clone(), left))
    })
    .flatten() else {
        return;
    };
    let text = words::submit(left);
    let ask = Ask {
        title: "Submit the ranking?",
        text: &text,
        main: "Submit the ranking",
        cancel: "Not yet",
        ..Ask::default()
    };
    app.ask(&ask, |app, _| {
        keep::submit(app, seen, |app| {
            {
                let mut now = app.rank().now.borrow_mut();
                now.undo.clear();
                // Each letter gets its name.
                now.view = RankView::All;
            }
            draw(app);
        });
    });
}

fn turn(app: &App, camera: Camera) {
    if std::mem::replace(&mut app.rank().now.borrow_mut().camera, camera) == camera {
        return;
    }
    draw_camera(app);
    load(app);
    draw_tiles(app);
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
            find_wanted(app);
            draw(app);
        });
    } else {
        find_wanted(app);
    }
    draw(app);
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
    let is_read = read(app, |experiment, page| {
        let named = is_named(app, experiment, page);
        let editable = page.stored.ranked.is_none();
        let order = &page.mine.order;
        let mut now = app.rank().now.borrow_mut();
        if !named && now.view == RankView::Versions {
            now.view = RankView::All;
        }
        let count = page.mine.labels.len();
        if now.shown[0] == now.shown[1] || now.shown.iter().any(|s| *s >= count) {
            let kept = now.shown[now.last].min(count.saturating_sub(1));
            let last = now.last;
            now.shown[last] = kept;
            now.shown[1 - last] = if count > 1 { (kept + 1) % count } else { kept };
        }
        rank.set_view(now.view);
        rank.set_named(named);
        let decided = !editable || page.stored.skipped.is_some();
        rank.set_open(!experiment.human_first && !decided);
        rank.set_editable(editable);
        rank.set_has_order(!order.is_empty());
        rank.set_can_undo(editable && !now.undo.is_empty());
        let next = order::number(order, order.len());
        rank.set_next(if next == 1 {
            "Favourite".into()
        } else {
            format!("Place {}", words::place(next)).into()
        });
        let tie = order.last().map(|last| match last.as_slice() {
            [only] => format!("Tie with {}", letter_of(page, only)),
            _ => format!(
                "Tie at {}",
                words::place(order::number(order, order.len() - 1))
            ),
        });
        rank.set_tie(tie.unwrap_or_default().into());
        let theirs = page.disputed.contains(&Field::Order);
        rank.set_their_order(
            if theirs {
                order_in_words(page)
            } else {
                String::new()
            }
            .into(),
        );
        let angles = experiment.case.views.iter().map(|v| Choice {
            text: words::angle(v).into(),
            ..Choice::default()
        });
        update(&app.rank().angles, angles.collect());
        update(&app.rank().letters, letters(page, &now));
    })
    .is_some();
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
    draw_camera(app);
    load(app);
    draw_tiles(app);
}

fn draw_camera(app: &App) {
    let window = app.window();
    let rank = window.global::<Rank>();
    let camera = app.rank().now.borrow().camera;
    rank.set_frame(camera.frame);
    rank.set_angle(camera.view.map_or(-1, |v| v as i32));
    let degrees = app.data(|d| d.opened().map(|e| camera.degrees(&e.case.views)));
    rank.set_degrees(degrees.unwrap_or_default().into());
}

/// The line under the title: what this ranking is worth, and whether all is saved.
fn draw_status(app: &App) {
    let window = app.window();
    let rank = window.global::<Rank>();
    let said = app.rank().keep.said();
    let line = read(app, |experiment, page| {
        let disputed = page.disputed.iter().filter(|f| **f != Field::Order).count();
        if disputed > 0 {
            let now = app.rank().now.borrow();
            let on_screen = |f: &Field| match f {
                Field::Run(run, _) => {
                    let index = page.mine.labels.iter().position(|l| l == run);
                    index.is_some_and(|i| large(&now).contains(&i))
                }
                _ => now.view == RankView::Versions,
            };
            let first = page.disputed.iter().find(|f| **f != Field::Order);
            let action = if first.is_some_and(on_screen) {
                ""
            } else {
                "Look at it"
            };
            return (words::disputed(disputed), true, action);
        }
        let is_blind = if page.stored.ranked.is_some() {
            page.stored.blind
        } else {
            experiment.human_first && page.stored.skipped.is_none()
        };
        let kind = words::own_kind(is_blind, page.stored.ranked.is_some());
        match said {
            Said::Nothing => (kind.into(), false, ""),
            Said::Saved => (format!("{kind}. Saved"), false, ""),
            Said::Failed => (format!("Not saved yet. {kind}"), true, ""),
        }
    });
    let (sub, alert, action) = line.unwrap_or_default();
    rank.set_sub(sub.into());
    rank.set_alert(alert);
    rank.set_action(action.into());
}

fn letter_of(page: &Page, run: &str) -> String {
    let at = page.mine.labels.iter().position(|l| l == run);
    at.map(letter).unwrap_or_default()
}

fn letters_of(page: &Page, runs: &[String]) -> String {
    let mut letters: Vec<_> = runs.iter().map(|run| letter_of(page, run)).collect();
    letters.sort();
    words::list(letters.iter().map(String::as_str))
}

/// Of the other window: "1st B, 2nd A and C".
fn order_in_words(page: &Page) -> String {
    let order = &page.stored.order;
    let place = |(at, tie): (usize, &Vec<String>)| {
        let place = words::place(order::number(order, at));
        format!("{place} {}", letters_of(page, tie))
    };
    let places: Vec<_> = order.iter().enumerate().map(place).collect();
    if places.is_empty() {
        "no order".into()
    } else {
        places.join(", ")
    }
}

fn letters(page: &Page, now: &Now) -> Vec<OrderLetter> {
    let shown = match now.view {
        RankView::One => &now.shown[now.last..=now.last],
        RankView::Two => &now.shown[..],
        _ => &[],
    };
    let order = &page.mine.order;
    let index = |run: &String| page.mine.labels.iter().position(|l| l == run);
    let one = |index: usize| OrderLetter {
        index: index as i32,
        letter: letter(index).into(),
        shown: shown.contains(&index),
        ..OrderLetter::default()
    };
    let mut all = Vec::new();
    for (at, tie) in order.iter().enumerate() {
        let mut tie: Vec<_> = tie.iter().filter_map(index).collect();
        tie.sort_unstable();
        all.extend(tie.into_iter().enumerate().map(|(i, index)| OrderLetter {
            starts: i == 0,
            number: order::number(order, at).to_string().into(),
            placed: true,
            ..one(index)
        }));
    }
    let placed = all.len();
    let left = (0..page.mine.labels.len())
        .filter(|i| order::at(order, &page.mine.labels[*i]).is_none())
        .map(one);
    all.extend(left);
    if let Some(first) = all.get_mut(placed) {
        first.starts = true;
    }
    all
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

/// All that has a picture on the screen now, the letters it needs first.
fn placed(experiment: &Experiment, page: &Page, now: &Now) -> Vec<Placed> {
    let runs = by_letter(experiment, page);
    let views = &experiment.case.views;
    let mut all = Vec::new();
    let result = |kind: RankPicture, index: usize| {
        let run = runs.get(index).copied().flatten()?;
        let place = format!("{kind:?} {index}");
        Some((kind, place, now.camera.picture(views, run)))
    };
    let kind = match now.view {
        RankView::All => RankPicture::Reference,
        _ => RankPicture::Large,
    };
    let reference = now.camera.reference(experiment);
    if now.view != RankView::Versions
        && let Some(reference) = reference
    {
        all.push((kind, format!("{kind:?}"), reference.path));
    }
    let every = 0..runs.len();
    match now.view {
        RankView::All => all.extend(every.filter_map(|i| result(RankPicture::Tile, i))),
        RankView::Versions => all.extend(every.filter_map(|i| result(RankPicture::Build, i))),
        _ => all.extend(
            large(now)
                .into_iter()
                .filter_map(|i| result(RankPicture::Large, i)),
        ),
    }
    all
}

/// The letters that are shown large.
fn large(now: &Now) -> Vec<usize> {
    match now.view {
        RankView::One => vec![now.shown[now.last]],
        RankView::Two if now.shown[0] == now.shown[1] => vec![now.shown[0]],
        RankView::Two => now.shown.to_vec(),
        _ => Vec::new(),
    }
}

fn want_of(now: &Now, kind: RankPicture, path: std::path::PathBuf) -> Want {
    let (width, height) = now.sizes[kind as usize];
    Want {
        path,
        width,
        height,
        padded: false,
    }
}

/// Asks for what is shown now, then for what the next step or turn shows, as far as there is memory for it.
fn load(app: &App) {
    let wants = read(app, |experiment, page| {
        let now = app.rank().now.borrow();
        let views: &[View] = &experiment.case.views;
        let shown = placed(experiment, page, &now);
        let runs = by_letter(experiment, page);
        let mut wants: Vec<_> = shown
            .into_iter()
            .map(|(kind, _, path)| want_of(&now, kind, path))
            .collect();
        let (kind, turning): (_, Vec<&Run>) = match now.view {
            RankView::All => (RankPicture::Tile, runs.iter().flatten().copied().collect()),
            RankView::Versions => (RankPicture::Build, runs.iter().flatten().copied().collect()),
            _ => {
                let shown = large(&now);
                (
                    RankPicture::Large,
                    shown.iter().filter_map(|i| runs[*i]).collect(),
                )
            }
        };
        if kind == RankPicture::Large && !runs.is_empty() {
            let at = now.shown[now.last];
            for beside in [at + 1, at + runs.len() - 1] {
                if let Some(run) = runs[beside % runs.len()] {
                    wants.push(want_of(&now, kind, now.camera.picture(views, run)));
                }
            }
        }
        let (width, height) = now.sizes[kind as usize];
        let round = width as usize * height as usize * 4 * turning.len().max(1) * 2;
        let steps = (AHEAD / round.max(1)).min(FRAMES as usize / 2) as i32;
        let ahead = now.camera.around(&turning, steps).into_iter();
        let angles = views
            .iter()
            .flat_map(|v| turning.iter().map(|run| shot(run, &v.name)));
        let more: Vec<_> = angles
            .take(if steps > 2 { usize::MAX } else { 0 })
            .chain(ahead)
            .map(|path| want_of(&now, kind, path))
            .collect();
        wants.extend(more);
        let mut known = std::collections::HashSet::new();
        wants.retain(|w| w.width > 0 && known.insert(w.clone()));
        wants
    });
    app.want(wants.unwrap_or_default());
}

/// The pictures and texts of the view.
pub fn draw_tiles(app: &App) {
    let window = app.window();
    let rank = window.global::<Rank>();
    let state = app.rank();
    read(app, |experiment, page| {
        let named = is_named(app, experiment, page);
        let mut now = state.now.borrow_mut();
        let now = &mut *now;
        let mut pictures = std::collections::HashMap::new();
        for (kind, place, path) in placed(experiment, page, now) {
            let want = want_of(now, kind, path);
            pictures.insert(place.clone(), now.held.show(app, &place, &want));
        }
        now.held.keep(|place| pictures.contains_key(place));

        let order = &page.mine.order;
        let runs = by_letter(experiment, page);
        let tile = |kind: RankPicture, index: usize| {
            let run = runs[index];
            let id = &page.mine.labels[index];
            let version = run.and_then(|r| experiment.versions.iter().find(|v| v.id == r.version));
            let version = version.filter(|_| named);
            let place = order::at(order, id).map(|at| words::place(order::number(order, at)));
            let shown = pictures.get(&format!("{kind:?} {index}"));
            let shown = shown.cloned().unwrap_or_default();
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
                place: place.unwrap_or_default().into(),
                noted: !better.text.is_empty() || !worse.text.is_empty(),
                better,
                worse,
                picture: shown.image,
                ground: shown.ground,
            }
        };
        let tiles = (0..runs.len())
            .map(|i| tile(RankPicture::Tile, i))
            .collect();
        update(&state.tiles, tiles);
        let shown = large(now).into_iter().filter(|i| *i < runs.len());
        let shown = shown.map(|i| tile(RankPicture::Large, i)).collect();
        // By the letter: the fields of one result never become those of another.
        update_by(&state.large, shown, |t: &RankTile| t.index);

        let reference = now.camera.reference(experiment);
        rank.set_has_reference(reference.is_some());
        rank.set_reference_line(reference.map(|r| r.line).unwrap_or_default().into());
        let kind = match now.view {
            RankView::All => RankPicture::Reference,
            _ => RankPicture::Large,
        };
        let shown = pictures.get(&format!("{kind:?}")).cloned();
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

fn versions(
    app: &App,
    experiment: &Experiment,
    page: &Page,
    tile: impl Fn(usize) -> RankTile,
) -> Vec<VersionNotes> {
    let ranks = human_ranking(experiment, &page.mine);
    let mut builds = app.rank().builds.borrow_mut();
    builds.resize_with(experiment.versions.len(), Rc::default);
    let one = |(version, model): (&bench::Version, &Rc<VecModel<RankTile>>)| {
        let of_version = |id: &String| {
            let mut runs = experiment.runs.iter();
            runs.any(|r| r.id == *id && r.version == version.id)
        };
        let labels = page.mine.labels.iter().enumerate();
        let tiles = labels.filter(|(_, id)| of_version(id));
        update(model, tiles.map(|(i, _)| tile(i)).collect());
        VersionNotes {
            title: version.title.as_str().into(),
            line: words::version_then(version).into(),
            standing: if reviews::is_out(experiment, &version.id) {
                "Left out".into()
            } else {
                standing(&ranks, &version.id).into()
            },
            better: note(page, &Field::Version(version.id.clone(), Side::Better)),
            worse: note(page, &Field::Version(version.id.clone(), Side::Worse)),
            builds: ModelRc::from(model.clone()),
        }
    };
    experiment
        .versions
        .iter()
        .zip(builds.iter())
        .map(one)
        .collect()
}

fn standing(ranks: &[HumanRank], version: &str) -> String {
    let rank = ranks.iter().find(|r| r.version == version);
    rank.map(|r| words::own_standing(r.place, r.wins))
        .unwrap_or_default()
}

/// The way there from the other screens of the benchmark; "" when there is nothing to rank.
pub fn way(experiment: &Experiment) -> &'static str {
    let judgement = experiment.judgement.as_ref();
    let is_begun = |j: &Judgement| !j.order.is_empty() || j.has_notes();
    match judgement {
        _ if !is_ready(experiment) => "",
        Some(j) if j.ranked.is_some() => "Your notes",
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
    let place = order::at(&judgement.order, &run.id).filter(|_| submitted);
    let place = place.map(|at| order::number(&judgement.order, at));
    let note = judgement.runs.iter().find(|n| n.run == run.id);
    OfRun {
        action: if note.is_some() {
            "Edit your notes"
        } else {
            none.action
        },
        line: place
            .map(|place| words::own_place(place, judgement.labels.len()))
            .unwrap_or_default(),
        better: note.map(|n| n.better.trim().to_owned()).unwrap_or_default(),
        worse: note.map(|n| n.worse.trim().to_owned()).unwrap_or_default(),
    }
}

/// How the other screens tell of one that is still blind.
pub fn draw_hidden(app: &App, experiment: &Experiment, running: bool) {
    let window = app.window();
    let benchmark = window.global::<Benchmark>();
    let hidden = experiment.hides_names();
    let counts = Counts::of(experiment);
    benchmark.set_hidden(hidden);
    benchmark.set_rankable(is_ready(experiment));
    benchmark.set_own(if hidden { "" } else { way(experiment) }.into());
    benchmark.set_hidden_share(counts.share());
    benchmark.set_hidden_count(words::progress(counts).into());
    let now = match counts.building {
        n if running && n > 0 => format!("{n} building"),
        _ => String::new(),
    };
    benchmark.set_hidden_now(now.into());
    if hidden {
        let (title, text) = words::hidden(experiment, running);
        benchmark.set_hidden_title(title.into());
        benchmark.set_hidden_text(text.into());
    }
}
