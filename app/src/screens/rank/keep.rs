//! What the owner writes saves itself: shortly after the last key, and when the screen is left. Another window that
//! saved first never costs a word or a grade: both are there until the owner chose.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use bench::Judgement;
use slint::{Timer, TimerMode};

use super::merge::{Field, is_same, merge};
use crate::App;
use crate::source::Source;
use crate::ui::Keep as Choice;
use crate::words;

/// After the last key.
const PAUSE: Duration = Duration::from_millis(800);
/// After a save that failed, such as on a full disk.
const AGAIN: Duration = Duration::from_secs(5);
/// Another window saves at most this often in between.
const TRIES: usize = 5;
/// The grades the owner said yes to are not those that would be fixed.
const CHANGED: &str = "Another window changed a grade. Look at it and finish again.";

/// The judgement of one benchmark, as it is stored and as it stands in this window.
#[derive(Clone, Debug)]
pub struct Page {
    pub id: String,
    pub stored: Judgement,
    pub mine: Judgement,
    /// Both windows changed them: `mine` has the text of this one, `stored` that of the other.
    pub disputed: Vec<Field>,
    /// The owner writes in it: what another window puts there does not replace it unasked, not even once it is saved.
    pub writing: Option<Field>,
}

impl Page {
    fn new(id: String, stored: Judgement) -> Self {
        Self {
            id,
            mine: stored.clone(),
            stored,
            disputed: Vec::new(),
            writing: None,
        }
    }

    /// The grade of each result, by its letter.
    pub fn grades(&self) -> Vec<Option<u8>> {
        let labels = self.mine.labels.iter();
        labels.map(|run| self.mine.grade(run)).collect()
    }

    /// Ranked before there were grades: it has places.
    pub fn has_places(&self) -> bool {
        self.stored.ranked.is_some() && self.stored.grades.is_empty()
    }

    /// What can be written now: a disputed grade or text stays as it is stored. The store makes the order.
    fn to_send(&self) -> Judgement {
        let mut next = Judgement {
            grades: self.mine.grades.clone(),
            runs: self.mine.runs.clone(),
            versions: self.mine.versions.clone(),
            overall: self.mine.overall.clone(),
            ..self.stored.clone()
        };
        for field in &self.disputed {
            field.copy(&self.stored, &mut next);
        }
        next
    }

    fn is_dirty(&self) -> bool {
        !is_same(&self.to_send(), &self.stored)
    }

    /// Another window saved `theirs`.
    fn take(&mut self, theirs: Judgement) {
        let (mut mine, mut disputed) = merge(&self.stored, &self.mine, &theirs);
        if let Some(field) = &self.writing
            && !field.is_same(&self.mine, &theirs)
        {
            field.copy(&self.mine, &mut mine);
            if !field.is_same(&self.stored, &theirs) {
                disputed.push(field.clone());
            }
        }
        self.mine = mine;
        for field in disputed {
            if !self.disputed.contains(&field) {
                self.disputed.push(field);
            }
        }
        self.stored = theirs;
        let stored = &self.stored;
        let mine = &self.mine;
        self.disputed.retain(|f| !f.is_same(mine, stored));
    }

    /// This window saved `sent`, and `stored` came of it. More may have been typed since.
    fn saved(&mut self, sent: &Judgement, stored: Judgement) {
        self.stored = sent.clone();
        self.take(stored);
    }

    /// A save that was on its way when the screen was left is not another window's.
    fn catch_up(&mut self, last: &Last) {
        let last = last.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(last) = &*last
            && last.id == self.id
            && last.stored.changed > self.stored.changed
        {
            self.saved(&last.sent, last.stored.clone());
        }
    }

    /// Something is not saved, or waits for the owner's choice.
    fn is_open(&self) -> bool {
        self.is_dirty() || !self.disputed.is_empty()
    }

    pub fn settle(&mut self, field: &Field, choice: Choice) {
        self.disputed.retain(|f| f != field);
        let theirs = field.text(&self.stored);
        match choice {
            Choice::Mine => {}
            Choice::Theirs => field.copy(&self.stored, &mut self.mine),
            // Of two grades one counts.
            Choice::Both if matches!(field, Field::Grade(_)) => {}
            Choice::Both => {
                let mine = field.text(&self.mine);
                let both = if mine.contains(theirs) {
                    mine.to_owned()
                } else if theirs.contains(mine) {
                    theirs.to_owned()
                } else {
                    format!("{mine}\n\n{theirs}")
                };
                field.write(&mut self.mine, &both);
            }
        }
    }

    /// Nobody is there to choose: of two texts both are kept. Of two grades only the owner can choose one, and until
    /// then the stored one stays.
    fn settle_all(&mut self) {
        for field in self.disputed.clone() {
            if !matches!(field, Field::Grade(_)) {
                self.settle(&field, Choice::Both);
            }
        }
    }
}

/// The last save of this window that was stored.
struct Written {
    id: String,
    sent: Judgement,
    stored: Judgement,
}

/// Set on the thread that saves, so that the save after it knows of it, also when the screen was left in between.
type Last = Arc<Mutex<Option<Written>>>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Said {
    #[default]
    Nothing,
    Saved,
    Failed,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Act {
    Save,
    Submit,
    Skip,
}

enum Answer {
    Stored(Judgement),
    /// Refused: another window saved this one meanwhile.
    Newer(Judgement),
    Failed(String),
}

#[derive(Default)]
pub struct State {
    page: RefCell<Option<Page>>,
    /// Those that could not be saved when their screens were left, or have a grade to choose, by the id of the
    /// benchmark.
    lost: RefCell<HashMap<String, Page>>,
    last: Last,
    /// The id of the one that is being read.
    opening: RefCell<Option<String>>,
    timer: Timer,
    /// What waits for the save before it: a submit, a skip or the next read.
    waiting: Timer,
    /// Saves and reads that are not back yet.
    open: Cell<usize>,
    said: Cell<Said>,
}

impl State {
    pub fn page<R>(&self, read: impl FnOnce(&Page) -> R) -> Option<R> {
        self.page.borrow().as_ref().map(read)
    }

    /// It is on the screen, or on its way there.
    pub fn has(&self, id: &str) -> bool {
        self.page(|p| p.id == id) == Some(true) || self.opening.borrow().as_deref() == Some(id)
    }

    pub fn is_busy(&self) -> bool {
        self.open.get() > 0
    }

    pub fn forget(&self, id: &str) {
        self.lost.borrow_mut().remove(id);
    }

    /// Texts of a screen that was left are not saved.
    pub fn has_lost(&self) -> bool {
        !self.lost.borrow().is_empty()
    }

    /// Whether one of those could not be saved: the others only wait for the owner's choice.
    pub fn has_unsaved(&self) -> bool {
        self.lost.borrow().values().any(Page::is_dirty)
    }

    pub fn said(&self) -> Said {
        self.said.get()
    }
}

fn answer(source: &dyn Source, id: &str, sent: &Judgement, act: Act) -> Answer {
    let written = match act {
        Act::Save => source.save_judgement(id, sent),
        Act::Submit => source.submit_ranking(id, sent),
        Act::Skip => source.skip_ranking(id, sent),
    };
    match written {
        Ok(stored) => Answer::Stored(stored),
        Err(trouble) => match source.judge(id) {
            Ok(now) if now.changed != sent.changed => Answer::Newer(now),
            _ => Answer::Failed(trouble),
        },
    }
}

/// Reads it, and draws the letters when it is the first time. `then` when it is there.
pub fn open(app: &App, id: String, then: impl FnOnce(&App) + Send + 'static) {
    let state = &app.rank().keep;
    state.said.set(Said::Nothing);
    state.opening.replace(Some(id.clone()));
    read(app, id, then);
}

fn read(app: &App, id: String, then: impl FnOnce(&App) + Send + 'static) {
    let state = &app.rank().keep;
    // What was written before the screen was left is still on its way.
    if state.is_busy() {
        return wait(app, move |app| read(app, id, then));
    }
    state.open.set(state.open.get() + 1);
    app.look_after(
        move |source| (source.judge(&id), id),
        |app, (read, id)| {
            let state = &app.rank().keep;
            state.open.set(state.open.get() - 1);
            // The screen was left meanwhile.
            if state.opening.borrow_mut().take_if(|o| *o == id).is_none() {
                return;
            }
            match read {
                Ok(stored) => {
                    let mut page = Page::new(id, stored);
                    let kept = state.lost.borrow_mut().remove(&page.id);
                    if let Some(mut kept) = kept {
                        kept.catch_up(&state.last);
                        let theirs = std::mem::replace(&mut page, kept).stored;
                        page.take(theirs);
                    }
                    let is_dirty = page.is_dirty();
                    state.page.replace(Some(page));
                    if is_dirty {
                        save_in(app, PAUSE);
                    }
                    then(app);
                }
                Err(trouble) => {
                    super::failed(app, &app.told(&id, trouble, words::NOT_READ));
                }
            }
        },
    );
}

/// The owner changed something: it is saved when nothing more comes for a moment.
pub fn change(app: &App, change: impl FnOnce(&mut Page)) {
    let state = &app.rank().keep;
    let is_dirty = {
        let mut page = state.page.borrow_mut();
        let Some(page) = page.as_mut() else { return };
        change(page);
        page.is_dirty()
    };
    if is_dirty {
        state.said.set(Said::Nothing);
        save_in(app, PAUSE);
    }
}

/// The owner turns to something else: no text is written in any more.
pub fn rest(app: &App) {
    if let Some(page) = app.rank().keep.page.borrow_mut().as_mut() {
        page.writing = None;
    }
}

/// The folder of the benchmark is gone. There is nowhere to save to, but it may come back: what is not saved is kept.
/// True: there is such a text or grade.
pub fn gone(app: &App) -> bool {
    let page = take(app).filter(Page::is_open);
    let has_text = page.is_some();
    let kept = page.map(|page| (page.id.clone(), page));
    app.rank().keep.lost.borrow_mut().extend(kept);
    has_text
}

/// Nothing more is written on the page that was open.
fn take(app: &App) -> Option<Page> {
    let state = &app.rank().keep;
    state.timer.stop();
    state.waiting.stop();
    state.opening.take();
    let mut page = state.page.take()?;
    page.writing = None;
    page.settle_all();
    Some(page)
}

fn save_in(app: &App, pause: Duration) {
    let this = app.clone();
    let timer = &app.rank().keep.timer;
    timer.start(TimerMode::SingleShot, pause, move || {
        if this.rank().keep.page(Page::is_dirty) == Some(true) {
            send(&this, Act::Save, |_| ());
        }
    });
}

/// `then` a little later: a save or a read is at work.
fn wait(app: &App, then: impl FnOnce(&App) + 'static) {
    let this = app.clone();
    let then = RefCell::new(Some(then));
    let soon = Duration::from_millis(50);
    let timer = &app.rank().keep.waiting;
    timer.start(TimerMode::SingleShot, soon, move || {
        if let Some(then) = then.take() {
            then(&this);
        }
    });
}

/// `then` when it is stored.
fn send(app: &App, act: Act, then: impl FnOnce(&App) + Send + 'static) {
    let state = &app.rank().keep;
    // One at a time: each needs what the one before it stored.
    if state.is_busy() {
        if act == Act::Save {
            return save_in(app, PAUSE);
        }
        return wait(app, move |app| send(app, act, then));
    }
    let Some((id, sent)) = state.page(|p| (p.id.clone(), p.to_send())) else {
        return;
    };
    state.timer.stop();
    state.open.set(state.open.get() + 1);
    let of = id.clone();
    let last = state.last.clone();
    app.look_after(
        move |source| {
            let answer = answer(source, &id, &sent, act);
            if let Answer::Stored(stored) = &answer {
                let stored = stored.clone();
                let sent = sent.clone();
                *last.lock().unwrap_or_else(PoisonError::into_inner) =
                    Some(Written { id, sent, stored });
            }
            (answer, sent)
        },
        move |app, (answer, sent)| {
            let state = &app.rank().keep;
            state.open.set(state.open.get() - 1);
            // The screen was left meanwhile, and what was on it is saved by that.
            if state.page(|p| p.id == of) == Some(true) {
                answered(app, act, &sent, answer, then);
            }
        },
    );
}

fn answered(
    app: &App,
    act: Act,
    sent: &Judgement,
    answer: Answer,
    then: impl FnOnce(&App) + Send + 'static,
) {
    let state = &app.rank().keep;
    let with_page = |change: &dyn Fn(&mut Page)| {
        if let Some(page) = state.page.borrow_mut().as_mut() {
            change(page);
        }
    };
    match answer {
        Answer::Stored(stored) => {
            with_page(&|page| page.saved(sent, stored.clone()));
            state.said.set(Said::Saved);
            if state.page(Page::is_dirty) == Some(true) {
                state.said.set(Said::Nothing);
                save_in(app, PAUSE);
            }
            then(app);
        }
        Answer::Newer(theirs) => {
            with_page(&|page| page.take(theirs.clone()));
            match act {
                Act::Skip if theirs.ranked.is_none() => send(app, act, then),
                // Also a skip after another window submitted: the names show by that.
                Act::Save | Act::Skip => save_in(app, Duration::ZERO),
                // What is fixed now must be what the owner saw.
                Act::Submit => app.kit().toast(if theirs.ranked.is_some() {
                    "Another window submitted the ranking first."
                } else {
                    CHANGED
                }),
            }
        }
        Answer::Failed(trouble) => {
            let id = state.page(|p| p.id.clone()).unwrap_or_default();
            let trouble = app.told(&id, trouble, words::NOT_WRITTEN);
            // Said once, unless the owner asked for more than a save.
            if state.said.replace(Said::Failed) != Said::Failed || act != Act::Save {
                app.kit().error(&format!("Not saved: {trouble}"));
            }
            save_in(app, AGAIN);
        }
    }
    super::draw(app);
}

/// Fixes the grades, if they are still those the owner said yes to: `seen`. `then` when the names may show.
pub fn submit(app: &App, seen: Vec<Option<u8>>, then: impl FnOnce(&App) + Send + 'static) {
    let state = &app.rank().keep;
    // What a save at work brings may change the grades.
    if state.is_busy() {
        return wait(app, move |app| submit(app, seen, then));
    }
    let is_disputed = |p: &Page| p.disputed.iter().any(|f| matches!(f, Field::Grade(_)));
    match state.page(|p| !is_disputed(p) && p.grades() == seen) {
        Some(true) => send(app, Act::Submit, then),
        Some(false) => app.kit().toast(CHANGED),
        None => {}
    }
}

/// The names show without a ranking. `then` when they may.
pub fn skip(app: &App, then: impl FnOnce(&App) + Send + 'static) {
    send(app, Act::Skip, then);
}

/// What a look at the store brought.
pub fn refreshed(app: &App, theirs: Option<&Judgement>) {
    let state = &app.rank().keep;
    // Of a save at work this may be the result.
    if state.is_busy() {
        return;
    }
    if let (Some(page), Some(theirs)) = (state.page.borrow_mut().as_mut(), theirs)
        && theirs.changed > page.stored.changed
    {
        page.take(theirs.clone());
    }
}

/// The screen is left, or the window goes: what is not saved is saved now, of two texts both are kept, and a grade
/// that waits for the owner's choice is kept until the ranking is opened again.
pub fn leave(app: &App) {
    let state = &app.rank().keep;
    // Behind a save that is still on its way, the page may not look as it will be then: taking a grade back to what
    // is stored is a change after it.
    let is_behind = state.is_busy();
    let Some(page) = take(app).filter(|p| is_behind || p.is_open()) else {
        return;
    };
    let last = state.last.clone();
    state.open.set(state.open.get() + 1);
    app.look_after(
        move |source| save_all(source, page, &last),
        |app, saved| {
            let state = &app.rank().keep;
            state.open.set(state.open.get() - 1);
            let keep = |page: Page| state.lost.borrow_mut().insert(page.id.clone(), page);
            match saved {
                Ok(undecided) => {
                    undecided.map(keep);
                }
                Err(failed) => {
                    let (page, trouble) = *failed;
                    let trouble = app.told(&page.id, trouble, words::NOT_WRITTEN);
                    keep(page);
                    app.kit().error(&format!(
                        "Your notes were not saved: {trouble} Open the ranking again to save them."
                    ));
                }
            }
        },
    );
}

/// Gives the page back when the owner has a grade to choose on it.
fn save_all(
    source: &dyn Source,
    mut page: Page,
    last: &Last,
) -> Result<Option<Page>, Box<(Page, String)>> {
    page.catch_up(last);
    for _ in 0..TRIES {
        if !page.is_dirty() {
            break;
        }
        let sent = page.to_send();
        match answer(source, &page.id, &sent, Act::Save) {
            Answer::Stored(stored) => page.saved(&sent, stored),
            Answer::Newer(theirs) => {
                page.take(theirs);
                page.settle_all();
            }
            Answer::Failed(trouble) => return Err(Box::new((page, trouble))),
        }
    }
    if page.is_dirty() {
        return Err(Box::new((page, "Another window keeps saving.".into())));
    }
    Ok((!page.disputed.is_empty()).then_some(page))
}
