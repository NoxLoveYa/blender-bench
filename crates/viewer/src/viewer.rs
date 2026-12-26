//! The threads: one draws and tells, a few load. They share one list of what is wanted, which every ask replaces.

use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::thread;
use std::time::{Duration, Instant};
use std::{fs, mem};

use windows_sys::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_LOWEST,
};

use crate::camera::Camera;
use crate::draw::{Ask, Renderer, Turning};
use crate::error::{Error, Problem, Result, broken};
use crate::gpu::Gpu;
use crate::load::{self, Limits, Model};
use crate::morph::{self, Bridge, Lens, Morph};

/// What the viewer may take on the graphics card. The models shown share seven eighths of it equally, the rest is for
/// the pictures; models that are not shown stay while there is room.
const BUDGET: usize = 2 << 30;
/// What it takes to compare two versions, beside their meshes: its pictures and shadows.
const COMPARE: usize = 64 << 20;
const LOADERS: usize = 3;
/// A file over this is a large model. While one is loaded its file and its meshes are in memory beside what is counted
/// for it, so only one at a time is.
const LARGE: u64 = 64 << 20;
const LONGEST_SIDE: u32 = 4096;
/// Pixels that are drawn and fetched at once.
const BATCH: u32 = 32 << 20;
/// After so long without a picture, the memory that only drawing needs is let go.
const REST: Duration = Duration::from_secs(5);
/// How long a model takes to turn into its newer version, if you have no other wish.
pub const MORPH: Duration = Duration::from_millis(1200);
/// From one picture of that to the next.
const FRAME: Duration = Duration::from_micros(16_600);
/// How long the thread sleeps at a time until then. Windows wakes from the wait of a lock only every 16 ms.
const NAP: Duration = Duration::from_micros(500);

/// A viewport: what it should show now.
#[derive(Clone, Debug, PartialEq)]
pub struct View {
    /// Of your choice, another for each view.
    pub id: u64,
    pub model: PathBuf,
    /// In pixels. At most 4096 are drawn for a side.
    pub width: u32,
    pub height: u32,
    pub camera: Camera,
    /// Of the views of the case, which `photograph.py` counts in its framing.
    pub pitches: Vec<f32>,
    /// Counts when `model` changes while a model is drawn in this viewport: the other one is a newer version of it, in
    /// a file of its own. The old one stays, and follows `camera`, until the new one is ready; then it turns into it in
    /// about this time, or changes at once if it is zero. With None nothing is drawn until the other model is ready.
    ///
    /// `camera` is always that for `model`. What it changes together with `model` is not seen as a jump.
    pub update: Option<Duration>,
}

/// A finished picture.
#[derive(Clone, Debug)]
pub struct Drawn {
    pub id: u64,
    /// The newest one in it. Until an update is ready that is not the wanted one, which may still turn out broken.
    pub model: PathBuf,
    pub width: u32,
    pub height: u32,
    /// What it was drawn from: while the user drags, the wanted camera may be ahead.
    pub camera: Camera,
    /// RGBA, 8 bits each, sRGB, no gap between the rows, alpha always full.
    pub pixels: Vec<u8>,
}

#[derive(Clone, Debug)]
pub enum Event {
    Drawn(Drawn),
    /// This model cannot be shown. It is tried again when it is shown anew.
    Failed {
        model: PathBuf,
        error: Error,
    },
    /// There is no graphics card, or it was lost. Nothing comes after this: show flat pictures, or start another viewer.
    Lost(Error),
}

/// Draws models off the thread of the caller. No call but `forget` ever waits, and that only for a file being read.
pub struct Viewer {
    shared: Arc<Shared>,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    /// For the thread that draws, for those that load, and for `forget`.
    draw: Condvar,
    load: Condvar,
    closed: Condvar,
}

#[derive(Default)]
struct State {
    views: Vec<Wanted>,
    models: HashMap<PathBuf, Entry>,
    failures: Vec<(PathBuf, Error)>,
    lost: Option<Error>,
    /// Counts the calls of `show`.
    clock: u64,
    over: bool,
    /// `BUDGET`, but for tests.
    budget: usize,
    /// What the thread that draws holds for its pictures, and what the matches under way take.
    drawing: usize,
    matching: usize,
    /// Held by the thread that loads a large model until it ends, also one that nobody wants any more.
    large: Weak<()>,
}

struct Wanted {
    view: View,
    /// Its picture is not drawn yet.
    due: bool,
    /// What is drawn. After an update that is an older version until the wanted one is ready.
    drawn: Option<Version>,
    /// What it turns into just now. An update that comes meanwhile goes on top of it, so there may be two.
    turns: Vec<Turn>,
    /// When the last picture of that was due.
    moved: Instant,
    /// From the last of these to the wanted model.
    next: Next,
}

struct Version {
    model: PathBuf,
    lens: Lens,
}

struct Turn {
    to: Version,
    morph: Arc<Morph>,
    /// Over the turn before this one, if that was not over.
    bridge: Option<Arc<Bridge>>,
    begun: Instant,
    time: Duration,
}

impl Turn {
    /// How much of the time is over. It follows the clock, so a late picture is not a slower turn.
    fn part(&self, now: Instant) -> f32 {
        (now - self.begun).as_secs_f32() / self.time.as_secs_f32().max(1e-3)
    }
}

enum Next {
    Open,
    Making,
    Morph(Arc<Morph>, Option<Arc<Bridge>>),
    /// The two cannot be matched, or look the same.
    Swap,
}

/// Two versions that are to be matched for a viewport.
struct Pair {
    id: u64,
    paths: [PathBuf; 2],
    models: [Arc<Model>; 2],
    /// How the old one is still being made of the one before it.
    before: Option<Arc<Morph>>,
    /// What matching them takes on the card.
    takes: usize,
}

impl Pair {
    fn matched(&self, gpu: &Arc<Gpu>) -> Result<(Morph, Option<Bridge>)> {
        let [old, new] = &self.models;
        let morph = Morph::new(gpu, old, new)?;
        let bridge = match &self.before {
            Some(before) => Some(Bridge::new(gpu, before, &morph)?),
            None => None,
        };
        Ok((morph, bridge))
    }
}

#[derive(Default)]
struct Entry {
    model: Option<Arc<Model>>,
    /// What `model` was loaded for.
    limits: Option<Limits>,
    loading: Option<Loading>,
    failed: bool,
    /// When it was last shown.
    used: u64,
    /// Its file is over `LARGE`, as the last load that began saw it.
    large: bool,
}

struct Loading {
    stop: Arc<AtomicBool>,
    /// The file is open.
    reading: bool,
    /// What it takes on the card, and as much again on the way there. At first the most that it may.
    takes: usize,
    /// Its textures were looked at, so `takes` is no upper bound any more.
    known: bool,
}

impl Viewer {
    /// `tell` gets every event, on the one thread that draws: hand the pictures over and return soon.
    pub fn start(tell: impl FnMut(Event) + Send + 'static) -> Self {
        Self::within(BUDGET, tell)
    }

    pub(crate) fn within(budget: usize, tell: impl FnMut(Event) + Send + 'static) -> Self {
        let shared = Arc::new(Shared::default());
        shared.lock().budget = budget;
        let mine = shared.clone();
        thread::spawn(move || draw(&mine, tell));
        Self { shared }
    }

    /// What all viewports should show from now on. It replaces what was asked before: pictures that were not begun are
    /// dropped, and a view that did not change is not drawn again.
    pub fn show(&self, views: Vec<View>) {
        let mut state = self.shared.lock();
        let mut old: HashMap<u64, Wanted> = mem::take(&mut state.views)
            .into_iter()
            .map(|wanted| (wanted.view.id, wanted))
            .collect();
        state.views = views
            .into_iter()
            .filter(|view| view.width > 0 && view.height > 0)
            .map(|mut view| {
                view.width = view.width.min(LONGEST_SIDE);
                view.height = view.height.min(LONGEST_SIDE);
                view.camera = view.camera.sane();
                match old.remove(&view.id) {
                    Some(old) => old.with(view),
                    None => Wanted::new(view),
                }
            })
            .collect();
        state.clock += 1;
        state.tidy();
        drop(state);
        self.shared.draw.notify_one();
        self.shared.load.notify_all();
    }

    /// Lets go of a model, or of all models in a folder, and of the views that show them. Their files are not open any
    /// more when it returns.
    pub fn forget(&self, path: &Path) {
        let mut state = self.shared.lock();
        state.views.retain(|w| !w.view.model.starts_with(path));
        for wanted in &mut state.views {
            if wanted.paths().any(|model| model.starts_with(path)) {
                *wanted = Wanted::new(wanted.view.clone());
            }
        }
        state.failures.retain(|(model, _)| !model.starts_with(path));
        state.tidy();
        while state
            .models
            .iter()
            .any(|(model, entry)| model.starts_with(path) && entry.reads())
        {
            state = self
                .shared
                .closed
                .wait(state)
                .unwrap_or_else(|e| e.into_inner());
        }
        state.models.retain(|model, _| !model.starts_with(path));
        self.shared.load.notify_all();
    }

    /// The bytes that the loaded models take on the graphics card.
    pub fn memory(&self) -> usize {
        self.shared.lock().bytes()
    }
}

impl Drop for Viewer {
    fn drop(&mut self) {
        self.shared.end(&mut self.shared.lock());
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn end(&self, state: &mut State) {
        state.over = true;
        state.views.clear();
        state.tidy();
        self.draw.notify_all();
        self.load.notify_all();
    }
}

impl Wanted {
    fn new(view: View) -> Self {
        Self {
            view,
            due: true,
            drawn: None,
            turns: Vec::new(),
            moved: Instant::now(),
            next: Next::Open,
        }
    }

    /// The same viewport with another wish.
    fn with(mut self, mut view: View) -> Self {
        if self.view.model == view.model {
            view.update = view.update.or(self.view.update);
            self.view.update = view.update;
            self.due |= self.view != view;
        } else if view.update.is_some() && self.drawn.is_some() {
            let lens = Lens::between(view.camera, self.view.camera);
            let turns = self.turns.iter_mut().map(|turn| &mut turn.to);
            for version in self.drawn.iter_mut().chain(turns) {
                version.lens = version.lens.after(lens);
            }
            self.next = Next::Open;
            self.due = true;
        } else {
            return Self::new(view);
        }
        self.view = view;
        self
    }

    /// All models that it needs.
    fn paths(&self) -> impl Iterator<Item = &Path> {
        let turns = self.turns.iter().map(|turn| &turn.to);
        let versions = self
            .drawn
            .iter()
            .chain(turns)
            .map(|version| &*version.model);
        versions.chain([&*self.view.model])
    }

    /// What is drawn once nothing turns any more, if that is not the wanted model.
    fn behind(&self) -> Option<&Path> {
        let last = self.turns.last().map(|turn| &turn.to);
        let last = last.or(self.drawn.as_ref()).map(|version| &*version.model);
        last.filter(|model| *model != self.view.model)
    }

    /// Goes on with an update. True when an older version is not drawn any more.
    fn step(&mut self, is_there: impl Fn(&Path) -> bool, now: Instant) -> bool {
        let over = self.turns.iter().rposition(|turn| turn.part(now) >= 1.0);
        if let Some(over) = over {
            self.drawn = self.turns.drain(..=over).next_back().map(|turn| turn.to);
            self.due = true;
        }
        if self.behind().is_none() || !is_there(&self.view.model) {
            return over.is_some();
        }
        let whole = self.view.update.unwrap_or(MORPH);
        let ready = match &self.next {
            _ if whole.is_zero() => true,
            Next::Open | Next::Making => false,
            Next::Swap => self.turns.is_empty(),
            Next::Morph(_, bridge) => {
                self.turns.is_empty() || (self.turns.len() == 1 && bridge.is_some())
            }
        };
        if !ready {
            return over.is_some();
        }
        let wanted = Version {
            model: self.view.model.clone(),
            lens: Lens::SAME,
        };
        self.due = true;
        match mem::replace(&mut self.next, Next::Open) {
            Next::Morph(morph, bridge) if !whole.is_zero() => {
                self.turns.push(Turn {
                    to: wanted,
                    time: morph.time(whole),
                    morph,
                    bridge,
                    begun: now,
                });
                over.is_some()
            }
            _ => {
                self.turns.clear();
                self.drawn = Some(wanted);
                true
            }
        }
    }

    /// What to draw now, if it is loaded.
    fn picture(&mut self, models: &HashMap<PathBuf, Entry>, now: Instant) -> Option<Picture> {
        let model = |path: &Path| models.get(path)?.model.clone();
        let camera = |version: &Version| {
            if version.model == self.view.model {
                self.view.camera
            } else {
                version.lens.camera(self.view.camera)
            }
        };
        let Some(drawn) = &self.drawn else {
            let model = model(&self.view.model)?;
            self.drawn = Some(Version {
                model: self.view.model.clone(),
                lens: Lens::SAME,
            });
            return Some(Picture {
                camera: self.view.camera,
                newest: self.view.model.clone(),
                view: self.view.clone(),
                model,
                turns: Vec::new(),
            });
        };
        let mut picture = Picture {
            view: self.view.clone(),
            model: model(&drawn.model)?,
            newest: drawn.model.clone(),
            camera: camera(drawn),
            turns: Vec::new(),
        };
        let mut before = picture.model.clone();
        for (index, turn) in self.turns.iter().enumerate() {
            let to = model(&turn.to.model)?;
            let [old, new] = &turn.morph.mates;
            if !morph::fits(old, &before) || !morph::fits(new, &to) {
                break;
            }
            before = to.clone();
            picture.newest.clone_from(&turn.to.model);
            picture.turns.push(Step {
                to,
                camera: camera(&turn.to),
                morph: turn.morph.clone(),
                // Without the turn before it there is nothing to go over.
                bridge: turn.bridge.clone().filter(|_| index > 0),
                part: turn.part(now).min(1.0),
            });
        }
        Some(picture)
    }
}

impl State {
    fn bytes(&self) -> usize {
        let models = self.models.values().filter_map(|e| e.model.as_ref());
        let turns = self.views.iter().flat_map(|w| &w.turns);
        let next = self.views.iter().filter_map(|w| match &w.next {
            Next::Morph(morph, bridge) => Some((morph, bridge)),
            _ => None,
        });
        let morphs = turns.map(|turn| (&turn.morph, &turn.bridge)).chain(next);
        let morphs = morphs
            .map(|(morph, bridge)| morph.bytes + bridge.as_ref().map_or(0, |bridge| bridge.bytes));
        models.map(|model| model.bytes).sum::<usize>() + morphs.sum::<usize>()
    }

    /// What the loads and matches under way take; with `known` only what is no upper bound.
    fn coming(&self, known: bool) -> usize {
        let loads = self.models.values().filter_map(|e| e.loading.as_ref());
        let loads = loads.filter(|loading| loading.known || !known);
        loads.map(|loading| loading.takes).sum::<usize>() + self.matching
    }

    /// What the models may take in all.
    fn room(&self) -> usize {
        self.budget - self.budget / 8
    }

    /// What is left for a load or a match to take. Models that nobody looks at make room, so they do not count.
    fn free(&self) -> usize {
        let shown = self.shown();
        let unseen = self
            .models
            .iter()
            .filter(|(path, _)| !shown.contains(&***path));
        let unseen = unseen.filter_map(|(_, entry)| entry.model.as_ref());
        let unseen: usize = unseen.map(|model| model.bytes).sum();
        let taken = self.bytes() - unseen + self.coming(false) + self.drawing;
        self.budget.saturating_sub(taken)
    }

    /// Whether no load and no match is under way. Then one begins however much it takes, or nothing might ever load.
    fn is_idle(&self) -> bool {
        self.matching == 0 && self.models.values().all(|e| e.loading.is_none())
    }

    /// The paths of all models that a view needs.
    fn shown(&self) -> HashSet<&Path> {
        self.views.iter().flat_map(Wanted::paths).collect()
    }

    /// Goes on with the updates, and lets go of the versions that are over.
    fn step(&mut self, now: Instant) {
        let State { views, models, .. } = self;
        let is_there = |path: &Path| models.get(path).is_some_and(|e| e.model.is_some());
        let mut before: HashSet<PathBuf> = HashSet::new();
        for wanted in views.iter_mut() {
            let drawn = wanted.drawn.as_ref().map(|version| version.model.clone());
            if wanted.step(is_there, now) {
                before.extend(drawn);
            }
        }
        // If one of them needs its next picture, those that soon do too are drawn with it.
        let mut turning: Vec<_> = views.iter_mut().filter(|w| !w.turns.is_empty()).collect();
        if turning.iter().any(|w| now - w.moved >= FRAME) {
            for wanted in &mut turning {
                let late = now - wanted.moved;
                if late < FRAME / 2 {
                    continue;
                }
                wanted.moved = if late < FRAME * 2 {
                    wanted.moved + FRAME
                } else {
                    now
                };
                wanted.due = true;
            }
        }
        if before.is_empty() {
            return;
        }
        for path in self.shown() {
            before.remove(path);
        }
        for path in before {
            if let Some(entry) = self.models.get_mut(&path) {
                entry.model = None;
            }
        }
        self.tidy();
    }

    /// The next two versions to match.
    fn pair(&mut self) -> Option<Pair> {
        let (free, idle) = (self.free(), self.is_idle());
        let State { views, models, .. } = self;
        let model = |path: &Path| models.get(path)?.model.clone();
        let pair = views.iter_mut().find_map(|wanted| {
            let at_once = wanted.view.update.is_some_and(|time| time.is_zero());
            if at_once || !matches!(wanted.next, Next::Open) {
                return None;
            }
            let old = wanted.behind()?.to_path_buf();
            let new = wanted.view.model.clone();
            let models = [model(&old)?, model(&new)?];
            // The meshes are read back from the card, and the mates for them are put there.
            let meshes = models
                .each_ref()
                .map(|m| m.vertices.size() + m.indices.size());
            let takes = 2 * meshes.iter().sum::<u64>() as usize + COMPARE;
            if takes > free && !idle {
                return None;
            }
            let before = wanted.turns.last().map(|turn| turn.morph.clone());
            wanted.next = Next::Making;
            Some(Pair {
                id: wanted.view.id,
                paths: [old, new],
                models,
                before,
                takes,
            })
        });
        self.matching += pair.as_ref().map_or(0, |pair| pair.takes);
        pair
    }

    fn paired(
        &mut self,
        id: u64,
        [old, new]: [PathBuf; 2],
        result: Result<(Morph, Option<Bridge>)>,
    ) {
        let next = match result {
            Ok((morph, bridge)) if morph.change.is_seen() => {
                Next::Morph(Arc::new(morph), bridge.map(Arc::new))
            }
            Err(error) if error.problem == Problem::Graphics => {
                self.lost.get_or_insert(error);
                return;
            }
            Ok(_) | Err(_) => Next::Swap,
        };
        let wanted = self.views.iter_mut().find(|wanted| {
            wanted.view.id == id && wanted.view.model == new && wanted.behind() == Some(&*old)
        });
        if let Some(wanted) = wanted {
            wanted.next = next;
        }
    }

    /// Brings the models in line with the views.
    fn tidy(&mut self) {
        for wanted in &self.views {
            if !self.models.contains_key(&wanted.view.model) {
                self.models
                    .insert(wanted.view.model.clone(), Entry::default());
            }
        }
        let shown: HashSet<&Path> = self.views.iter().flat_map(Wanted::paths).collect();
        self.models.retain(|path, entry| {
            if shown.contains(&**path) {
                entry.used = self.clock;
                return true;
            }
            if let Some(loading) = &entry.loading {
                loading.stop.store(true, Ordering::Relaxed);
            }
            entry.loading.is_some() || entry.model.is_some()
        });
        // Those that nobody looks at make room, the longest unseen first.
        let mut unseen: Vec<(u64, PathBuf)> = self
            .models
            .iter()
            .filter(|(path, entry)| entry.model.is_some() && !shown.contains(&***path))
            .map(|(path, entry)| (entry.used, path.clone()))
            .collect();
        unseen.sort();
        for (_, path) in unseen {
            let taken = self.bytes() + self.coming(true) + self.drawing;
            if self.bytes() <= self.room() && taken <= self.budget && !self.over {
                break;
            }
            if let Some(entry) = self.models.get_mut(&path) {
                entry.model = None;
            }
        }
    }

    /// The next model to load, those of the first views first, for what, and the most that it takes meanwhile. None
    /// also while what there is to load does not fit beside what is under way.
    fn next(&self) -> Option<(PathBuf, Limits, usize)> {
        let share = self.room() / self.shown().len().max(1);
        let crowded = self.bytes() > self.room();
        let (free, idle) = (self.free(), self.is_idle());
        let find = |again: bool| {
            self.views.iter().find_map(|wanted| {
                let path = &wanted.view.model;
                let entry = self.models.get(path)?;
                if entry.failed || entry.loading.is_some() || entry.model.is_some() != again {
                    return None;
                }
                if entry.large && self.loads_large() {
                    return None;
                }
                let limits = Limits {
                    cap: self.cap(path),
                    share,
                };
                if again && !entry.unfit(limits, crowded) {
                    return None;
                }
                let takes = entry.most(limits);
                // Not for a picture that is only to be sharper: that one can do without.
                let alone = idle && (!again || crowded);
                (takes <= free || alone).then(|| (path.clone(), limits, takes))
            })
        };
        // What shows nothing yet comes before what could be sharper.
        find(false).or_else(|| find(true))
    }

    /// Whether a thread still has a large model in memory.
    fn loads_large(&self) -> bool {
        self.large.strong_count() > 0
    }

    /// The longest side of a texture that can be seen in the views of this model.
    fn cap(&self, path: &Path) -> u32 {
        self.views
            .iter()
            .map(|wanted| &wanted.view)
            .filter(|view| view.model == path)
            .map(|view| {
                view.camera
                    .pixels((view.width, view.height))
                    .max(view.shorter())
                    * 3.0
            })
            .fold(0.0, f32::max)
            .clamp(256.0, 8192.0)
            .ceil() as u32
    }
}

impl View {
    fn shorter(&self) -> f32 {
        self.width.min(self.height) as f32
    }
}

impl Entry {
    fn reads(&self) -> bool {
        self.loading.as_ref().is_some_and(|l| l.reading)
    }

    /// The most that a load of it takes: on the card, and as much again on the way there.
    fn most(&self, limits: Limits) -> usize {
        let bytes = self.model.as_ref().map_or(limits.share, |model| {
            // At most all of it grows as its textures do.
            let grown = (limits.cap.next_power_of_two() / model.cap).max(1) as usize;
            model.bytes.saturating_mul(grown * grown).min(limits.share)
        });
        bytes.saturating_mul(2)
    }

    /// Whether the loaded model should be loaded again: sharper, or smaller to make room.
    fn unfit(&self, limits: Limits, crowded: bool) -> bool {
        let (Some(model), Some(had)) = (&self.model, self.limits) else {
            return false;
        };
        if crowded && model.bytes > limits.share {
            return had != limits;
        }
        let squeezed = model.cap < had.cap;
        model.reduced
            && limits.cap.next_power_of_two() > model.cap
            && (!squeezed || limits.share / 2 >= had.share)
    }
}

/// A panic in here is a fault of the viewer, and no reason to end the program.
fn guarded<T>(work: impl FnOnce() -> Result<T>, problem: Problem) -> Result<T> {
    catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|_| Err(Error::new(problem, "a panic")))
}

fn draw(shared: &Arc<Shared>, mut tell: impl FnMut(Event)) {
    let result = guarded(|| draw_until_over(shared, &mut tell), Problem::Graphics);
    let mut state = shared.lock();
    let over = state.over;
    shared.end(&mut state);
    drop(state);
    if let (Err(error), false) = (result, over) {
        tell(Event::Lost(error));
    }
}

fn draw_until_over(shared: &Arc<Shared>, tell: &mut impl FnMut(Event)) -> Result<()> {
    let gpu = Arc::new(Gpu::new()?);
    let mut renderer = Renderer::new(gpu.clone());
    // Before anything is loaded beside it.
    shared.lock().drawing = renderer.bytes();
    for _ in 0..LOADERS {
        let (shared, gpu) = (shared.clone(), gpu.clone());
        thread::spawn(move || load(&shared, &gpu));
    }
    loop {
        let Some((failures, batch)) = wait(shared, &mut renderer)? else {
            return Ok(());
        };
        for (model, error) in failures {
            tell(Event::Failed { model, error });
        }
        let asks: Vec<_> = batch
            .iter()
            .map(|picture| Ask {
                model: &picture.model,
                camera: picture.camera,
                width: picture.view.width,
                height: picture.view.height,
                pitches: &picture.view.pitches,
                turns: picture
                    .turns
                    .iter()
                    .map(|step| Turning {
                        to: &step.to,
                        camera: step.camera,
                        morph: &step.morph,
                        bridge: step.bridge.as_deref(),
                        part: step.part,
                    })
                    .collect(),
                only: None,
            })
            .collect();
        let pictures = renderer.draw(&asks)?;
        drop(asks);
        for (Picture { view, newest, .. }, pixels) in batch.into_iter().zip(pictures) {
            // Its viewport may have changed meanwhile. An older camera is still good: it is a step of the drag.
            let fits = shared.lock().views.iter().any(|wanted| {
                let now = &wanted.view;
                (now.id, &now.model, now.width, now.height)
                    == (view.id, &view.model, view.width, view.height)
            });
            if fits {
                tell(Event::Drawn(Drawn {
                    id: view.id,
                    model: newest,
                    width: view.width,
                    height: view.height,
                    camera: view.camera,
                    pixels,
                }));
            }
        }
    }
}

/// A picture that is to be drawn, and what stands in it.
struct Picture {
    view: View,
    model: Arc<Model>,
    /// Of `model` and those it turns into.
    newest: PathBuf,
    /// For this model, which may be an older one than the view wants.
    camera: Camera,
    turns: Vec<Step>,
}

/// `Turning`, kept for as long as the picture is drawn.
struct Step {
    to: Arc<Model>,
    camera: Camera,
    morph: Arc<Morph>,
    bridge: Option<Arc<Bridge>>,
    part: f32,
}

type Work = (Vec<(PathBuf, Error)>, Vec<Picture>);

/// The next thing to do for the thread that draws. None when the viewer is dropped.
fn wait(shared: &Shared, renderer: &mut Renderer) -> Result<Option<Work>> {
    let mut state = shared.lock();
    let mut rested = false;
    loop {
        if state.over {
            return Ok(None);
        }
        if let Some(error) = state.lost.take() {
            return Err(error);
        }
        let failures = mem::take(&mut state.failures);
        let now = Instant::now();
        let before = state.bytes() + state.drawing;
        state.drawing = renderer.bytes();
        state.step(now);
        // A turn is over, or the pictures got smaller: there may be room to load.
        if state.bytes() + state.drawing < before {
            shared.load.notify_all();
        }
        let State { views, models, .. } = &mut *state;
        let mut batch = Vec::new();
        let mut pixels = 0;
        for wanted in views.iter_mut().filter(|wanted| wanted.due) {
            pixels += wanted.view.width * wanted.view.height;
            if pixels > BATCH && !batch.is_empty() {
                break;
            }
            if let Some(picture) = wanted.picture(models, now) {
                wanted.due = false;
                batch.push(picture);
            }
        }
        if !failures.is_empty() || !batch.is_empty() {
            return Ok(Some((failures, batch)));
        }
        if views.iter().any(|wanted| !wanted.turns.is_empty()) {
            drop(state);
            thread::sleep(NAP);
            state = shared.lock();
            continue;
        }
        if rested {
            state = shared.draw.wait(state).unwrap_or_else(|e| e.into_inner());
            continue;
        }
        let (after, waited) = shared
            .draw
            .wait_timeout(state, REST)
            .unwrap_or_else(|e| e.into_inner());
        state = after;
        if waited.timed_out() {
            renderer.rest();
            // Look once more before the long wait: something may have been asked for just then.
            rested = true;
        }
    }
}

fn load(shared: &Shared, gpu: &Arc<Gpu>) {
    // SAFETY: the handle of the own thread is always valid. If it fails, the thread is as urgent as others.
    unsafe {
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
    }
    let mut ready = false;
    let mut state = shared.lock();
    while !state.over {
        if let Some(pair) = state.pair() {
            drop(state);
            let result = guarded(|| pair.matched(gpu), Problem::Broken);
            let Pair {
                id, paths, takes, ..
            } = pair;
            state = shared.lock();
            state.matching -= takes;
            state.paired(id, paths, result);
            shared.draw.notify_one();
            shared.load.notify_all();
            continue;
        }
        let Some((path, limits, takes)) = state.next() else {
            // While there is time, so that the first update need not wait for it.
            if !ready && state.views.iter().any(|w| w.view.update.is_some()) {
                drop(state);
                gpu.morphing();
                ready = true;
                state = shared.lock();
                continue;
            }
            state = shared.load.wait(state).unwrap_or_else(|e| e.into_inner());
            continue;
        };
        let stop = state.begin(&path, takes);
        drop(state);

        // Off the lock: it asks the disk.
        let length = fs::metadata(&path).map_or(0, |data| data.len());
        state = shared.lock();
        let Some(large) = state.weigh(&path, &stop, length) else {
            shared.closed.notify_all();
            shared.load.notify_all();
            continue;
        };
        drop(state);

        let stopped = || stop.load(Ordering::Relaxed);
        let bytes = guarded(|| load::read(&path, &stopped), Problem::Unreadable);
        shared.lock().closed(&path, &stop);
        shared.closed.notify_all();
        let result = bytes.and_then(|bytes| {
            if stopped() {
                return Err(broken("cancelled"));
            }
            // Its size is known before anything of it is put on the card.
            let planned = |bytes: usize| {
                let mut state = shared.lock();
                let entry = state.entry(&path, &stop);
                if let Some(loading) = entry.and_then(|e| e.loading.as_mut()) {
                    (loading.takes, loading.known) = (bytes.saturating_mul(2), true);
                }
                state.tidy();
                shared.load.notify_all();
            };
            guarded(
                || load::load(gpu, &bytes, limits, &stopped, &planned),
                Problem::Broken,
            )
        });

        state = shared.lock();
        state.loaded(&path, limits, &stop, result);
        // Its file and its meshes are gone: the next large one may begin.
        drop(large);
        shared.draw.notify_one();
        // It may have made another model unfit.
        shared.load.notify_all();
    }
}

impl State {
    /// Notes that this model is being loaded now, and gives what stops that.
    fn begin(&mut self, path: &Path, takes: usize) -> Arc<AtomicBool> {
        let stop = Arc::new(AtomicBool::new(false));
        if let Some(entry) = self.models.get_mut(path) {
            entry.loading = Some(Loading {
                stop: stop.clone(),
                reading: true,
                takes,
                known: false,
            });
        }
        stop
    }

    /// The entry of a load, unless it was forgotten meanwhile.
    fn entry(&mut self, path: &Path, stop: &Arc<AtomicBool>) -> Option<&mut Entry> {
        self.models.get_mut(path).filter(|entry| {
            let loading = entry.loading.as_ref();
            loading.is_some_and(|l| Arc::ptr_eq(&l.stop, stop))
        })
    }

    /// Notes how long the file of a load that was begun is. None when it is a large model beside another: that load is
    /// given back, to be begun once the other is over. Else the thread of the load holds what comes back until it ends:
    /// with a large model that keeps the others out, whatever becomes of its entry.
    fn weigh(
        &mut self,
        path: &Path,
        stop: &Arc<AtomicBool>,
        length: u64,
    ) -> Option<Option<Arc<()>>> {
        let large = length > LARGE;
        let waits = large && self.loads_large();
        if let Some(entry) = self.entry(path, stop) {
            entry.large = large;
            if waits {
                entry.loading = None;
            }
        }
        if waits {
            return None;
        }
        let held = large.then(Arc::default);
        if let Some(held) = &held {
            self.large = Arc::downgrade(held);
        }
        Some(held)
    }

    fn closed(&mut self, path: &Path, stop: &Arc<AtomicBool>) {
        if let Some(loading) = self.entry(path, stop).and_then(|e| e.loading.as_mut()) {
            loading.reading = false;
        }
    }

    fn loaded(
        &mut self,
        path: &Path,
        limits: Limits,
        stop: &Arc<AtomicBool>,
        result: Result<Model>,
    ) {
        let Some(entry) = self.entry(path, stop) else {
            return;
        };
        entry.loading = None;
        match result {
            // It may be shown again since; then it is loaded anew.
            _ if stop.load(Ordering::Relaxed) => {}
            Ok(model) => {
                entry.model = Some(Arc::new(model));
                entry.limits = Some(limits);
                for wanted in &mut self.views {
                    let drawn = wanted.drawn.as_ref().map(|version| &version.model);
                    wanted.due |= drawn.unwrap_or(&wanted.view.model) == path;
                }
            }
            Err(error) if error.problem == Problem::Graphics => {
                self.lost.get_or_insert(error);
            }
            // One that is there already stays: it could only have become sharper.
            Err(_) if entry.model.is_some() => entry.limits = Some(limits),
            Err(error) => {
                entry.failed = true;
                self.failures.push((path.to_path_buf(), error));
            }
        }
        self.tidy();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Six views, each of another model, and none of them loaded.
    fn six(budget: usize) -> State {
        let mut state = State {
            budget,
            // The shadows.
            drawing: 32 << 20,
            ..State::default()
        };
        state.views = (0..6)
            .map(|id| {
                Wanted::new(View {
                    id,
                    model: format!("{id}.glb").into(),
                    width: 64,
                    height: 48,
                    camera: Camera::default(),
                    pitches: Vec::new(),
                    update: None,
                })
            })
            .collect();
        state.tidy();
        state
    }

    /// What the loaders begin without one of them ending.
    fn begun(budget: usize) -> (usize, usize) {
        let mut state = six(budget);
        let mut count = 0;
        while let Some((path, _, takes)) = state.next() {
            state.begin(&path, takes);
            count += 1;
        }
        (count, state.coming(false) + state.drawing)
    }

    #[test]
    fn loads_that_do_not_fit_together_wait_but_one_always_begins() {
        let (count, taken) = begun(96 << 20);
        assert!(
            count == 2 && taken <= 96 << 20,
            "{count} loads, {} MB",
            taken >> 20
        );
        assert_eq!(begun(1 << 20).0, 1);
    }

    #[test]
    fn of_the_large_models_one_loads_at_a_time_and_small_ones_beside_it() {
        let mut state = six(BUDGET);
        // Begins the next one, whose file is so long: which, what its thread holds if it goes on, and how.
        let begin = |state: &mut State, length: u64| {
            let (path, limits, takes) = state.next().unwrap();
            let stop = state.begin(&path, takes);
            let held = state.weigh(&path, &stop, length);
            let name = path.to_string_lossy().into_owned();
            (name, held, (path, limits, stop))
        };
        let (name, first, (path, limits, stop)) = begin(&mut state, LARGE + 1);
        assert_eq!((name.as_str(), first.is_some()), ("0.glb", true));
        let (name, held, _) = begin(&mut state, LARGE + 1);
        assert_eq!((name.as_str(), held.is_some()), ("1.glb", false));
        for expected in ["2.glb", "3.glb"] {
            let (name, held, _) = begin(&mut state, 40 << 20);
            assert_eq!((name.as_str(), held.is_some()), (expected, true));
        }
        // The first is over.
        state.loaded(&path, limits, &stop, Err(broken("no model")));
        drop(first);
        let (name, held, _) = begin(&mut state, LARGE + 1);
        assert_eq!((name.as_str(), held.is_some()), ("1.glb", true));
    }

    /// Its thread still has the file when the entry of a forgotten model is gone.
    #[test]
    fn a_forgotten_large_model_keeps_the_others_out_until_its_thread_ends() {
        let mut state = six(BUDGET);
        let (path, _, takes) = state.next().unwrap();
        let stop = state.begin(&path, takes);
        let held = state.weigh(&path, &stop, LARGE + 1);
        state.closed(&path, &stop);
        // Without the threads, which need a graphics card.
        let viewer = Viewer {
            shared: Arc::default(),
        };
        *viewer.shared.lock() = state;
        viewer.forget(&path);
        let mut state = viewer.shared.lock();
        assert!(!state.models.contains_key(&path));
        let goes_on = |state: &mut State| {
            let (path, _, takes) = state.next().unwrap();
            let stop = state.begin(&path, takes);
            state.weigh(&path, &stop, LARGE + 1).is_some()
        };
        assert!(!goes_on(&mut state));
        // It ends.
        drop(held);
        assert!(goes_on(&mut state));
    }
}
